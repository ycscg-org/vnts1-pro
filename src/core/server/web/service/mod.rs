use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use base64::engine::general_purpose;
use base64::Engine;
use crossbeam_utils::atomic::AtomicCell;
use ipnetwork::Ipv4Network;
use rsa::rand_core::RngCore;

use crate::core::entity::{is_out_ip_stale, WireGuardConfig};

use crate::core::server::web::vo::req::{
    CreateWGData, CreateWgConfig, LoginData, RemoveClientReq, SubnetSwitchReq, TokenLimitSaveReq,
    WhiteTokenSaveReq,
};
use crate::core::server::web::vo::res::{
    ClientInfo, ClientStatusInfo, GroupList, NetworkInfo, SubnetInfo, TokenLimitInfo, VersionInfo,
    WhiteTokenInfo, WGData, WgConfig,
};
use crate::core::store::token_limit_store::{LIMIT_MAX, LIMIT_MIN};
use crate::core::service::server::{generate_ip, RegisterClientRequest};
use crate::core::store::cache::AppCache;
use crate::ConfigInfo;

#[derive(Clone)]
pub struct VntsWebService {
    cache: AppCache,
    config: ConfigInfo,
    /// web 后台端口，由监听地址取得
    web_port: u16,
    login_time: Arc<AtomicCell<(Instant, usize)>>,
}

impl VntsWebService {
    pub fn new(cache: AppCache, config: ConfigInfo, web_port: u16) -> Self {
        Self {
            cache,
            config,
            web_port,
            login_time: Arc::new(AtomicCell::new((Instant::now(), 0))),
        }
    }
}

impl VntsWebService {
    /// 服务端版本与运行参数，供 web 后台显示服务端版本号等信息(不含任何密钥)
    pub fn version(&self) -> VersionInfo {
        VersionInfo {
            version: crate::VNT_VERSION.to_string(),
            serial_number: crate::generated_serial_number::SERIAL_NUMBER.to_string(),
            port: self.config.port,
            web_port: self.web_port,
            gateway: self.config.gateway,
            netmask: self.config.netmask,
            broadcast: self.config.broadcast,
            white_token: {
                let cfg = self.cache.token_store.get();
                if cfg.enabled {
                    Some(cfg.tokens)
                } else {
                    None
                }
            },
            check_finger: self.config.check_finger,
            token_limit: self.token_limit(),
        }
    }
}

impl VntsWebService {
    pub async fn login(&self, login_data: LoginData) -> Result<String, String> {
        let (time, count) = self.login_time.load();
        if count >= 3 && time.elapsed() < Duration::from_secs(60) {
            return Err("一分钟后再试".into());
        }
        if login_data.username == self.config.username
            && login_data.password == self.config.password
        {
            self.login_time.store((time, 0));
            let auth = uuid::Uuid::new_v4().to_string().replace("-", "");
            self.cache
                .auth_map
                .insert(auth.clone(), (), Duration::from_secs(3600 * 24))
                .await;
            Ok(auth)
        } else {
            self.login_time.store((Instant::now(), count + 1));
            Err("账号或密码错误".into())
        }
    }
    pub fn check_auth(&self, auth: &String) -> bool {
        self.cache.auth_map.get(auth).is_some()
    }
    /// 读取 token 白名单设置
    pub fn white_token(&self) -> WhiteTokenInfo {
        let cfg = self.cache.token_store.get();
        WhiteTokenInfo {
            enabled: cfg.enabled,
            tokens: cfg.tokens,
        }
    }

    /// 保存 token 白名单设置（立即落盘、立即生效）
    pub fn white_token_save(&self, req: WhiteTokenSaveReq) -> WhiteTokenInfo {
        self.cache.token_store.save(req.enabled, req.tokens);
        let info = self.white_token();
        log::info!(
            "token白名单已更新: enabled={}, tokens={:?}",
            info.enabled,
            info.tokens
        );
        info
    }

    /// 读取 token 在线设备数上限设置
    pub fn token_limit(&self) -> TokenLimitInfo {
        let cfg = self.cache.token_limit_store.get();
        TokenLimitInfo {
            enabled: cfg.enabled,
            default: cfg.default,
            tokens: cfg.tokens,
            min: LIMIT_MIN,
            max: LIMIT_MAX,
        }
    }

    /// 保存 token 在线设备数上限设置（立即落盘、立即生效）
    pub fn token_limit_save(&self, req: TokenLimitSaveReq) -> TokenLimitInfo {
        self.cache
            .token_limit_store
            .save(req.enabled, req.default, req.tokens);
        let info = self.token_limit();
        log::info!(
            "token在线设备数上限已更新: enabled={}, default={}, tokens={:?}",
            info.enabled,
            info.default,
            info.tokens
        );
        info
    }

    pub fn group_list(&self) -> GroupList {
        let group_list: Vec<String> = self
            .cache
            .virtual_network
            .key_values()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        GroupList { group_list }
    }
    pub fn remove_client(&self, req: RemoveClientReq) {
        if let Some(ip) = req.virtual_ip {
            if let Some(network_info) = self.cache.virtual_network.get(&req.group_id) {
                if let Some(client_info) = network_info.write().clients.remove(&ip.into()) {
                    if let Some(key) = client_info.wireguard {
                        self.cache.wg_group_map.remove(&key);
                    }
                }
            }
        } else {
            if let Some(network_info) = self.cache.virtual_network.remove(&req.group_id) {
                for (_, client_info) in network_info.write().clients.drain() {
                    if let Some(key) = client_info.wireguard {
                        self.cache.wg_group_map.remove(&key);
                    }
                }
            }
        }
    }
    pub fn gen_wg_private_key(&self) -> String {
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        return general_purpose::STANDARD.encode(bytes);
    }
    pub async fn create_wg_config(&self, wg_data: CreateWGData) -> anyhow::Result<WGData> {
        let device_id = wg_data.device_id.trim().to_string();
        let group_id = wg_data.group_id.trim().to_string();
        if group_id.is_empty() {
            Err(anyhow!("组网id不能为空"))?;
        }
        if device_id.is_empty() {
            Err(anyhow!("设备id不能为空"))?;
        }
        let cache = &self.cache;
        let (secret_key, public_key) = Self::check_wg_config(&wg_data.config)?;
        let gateway = self.config.gateway;
        let netmask = self.config.netmask;
        let network = Ipv4Network::with_netmask(gateway, netmask)?;
        let network = Ipv4Network::with_netmask(network.network(), netmask)?;
        let virtual_ip = if wg_data.virtual_ip.trim().is_empty() {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::from_str(&wg_data.virtual_ip).context("虚拟IP错误")?
        };
        let register_client_request = RegisterClientRequest {
            group_id: group_id.clone(),
            virtual_ip,
            gateway,
            netmask,
            ip_start: self.config.ip_start,
            allow_ip_change: false,
            device_id: device_id.clone(),
            version: String::from("wg"),
            name: wg_data.name.clone(),
            client_secret: true,
            client_secret_hash: vec![],
            server_secret: true,
            address: SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0).into(),
            tcp_sender: None,
            online: false,
            wireguard: Some(public_key),
            out_ips: vec![],
        };
        let response = generate_ip(cache, register_client_request).await?;
        let wireguard_config = WireGuardConfig {
            vnts_endpoint: wg_data.config.vnts_endpoint.clone(),
            vnts_allowed_ips: network.to_string(),
            group_id: group_id.clone(),
            device_id: device_id.clone(),
            ip: response.virtual_ip,
            prefix: network.prefix(),
            persistent_keepalive: wg_data.config.persistent_keepalive,
            secret_key,
            public_key,
        };
        cache.wg_group_map.insert(public_key, wireguard_config);
        let config = WgConfig {
            vnts_endpoint: wg_data.config.vnts_endpoint,
            vnts_public_key: general_purpose::STANDARD.encode(&self.config.wg_public_key),
            vnts_allowed_ips: network.to_string(),
            public_key: general_purpose::STANDARD.encode(public_key),
            private_key: general_purpose::STANDARD.encode(secret_key),
            ip: response.virtual_ip,
            prefix: network.prefix(),
            persistent_keepalive: wg_data.config.persistent_keepalive,
        };
        let wg_data = WGData {
            group_id,
            virtual_ip: response.virtual_ip,
            device_id,
            name: wg_data.name,
            config,
        };
        Ok(wg_data)
    }
    fn check_wg_config(config: &CreateWgConfig) -> anyhow::Result<([u8; 32], [u8; 32])> {
        match config.vnts_endpoint.to_socket_addrs() {
            Ok(mut addr) => {
                if let Some(addr) = addr.next() {
                    if addr.ip().is_unspecified() || addr.port() == 0 {
                        Err(anyhow!("服务端地址错误"))?
                    }
                }
            }
            Err(e) => Err(anyhow!("服务端地址解析失败:{}", e))?,
        }

        let private_key = general_purpose::STANDARD
            .decode(&config.private_key)
            .context("私钥错误")?;
        let private_key: [u8; 32] = private_key.try_into().map_err(|_| anyhow!("私钥错误"))?;
        let secret_key = boringtun::x25519::StaticSecret::from(private_key);
        let public_key = *boringtun::x25519::PublicKey::from(&secret_key).as_bytes();

        Ok((private_key, public_key))
    }
    pub fn group_info(&self, group: String) -> Option<NetworkInfo> {
        if let Some(info) = self.cache.virtual_network.get(&group) {
            let guard = info.read();
            let mut network = NetworkInfo::new(
                guard.network_ip.into(),
                guard.mask_ip.into(),
                guard.gateway_ip.into(),
                general_purpose::STANDARD.encode(&self.config.wg_public_key),
            );
            for info in guard.clients.values() {
                let address = match info.address {
                    SocketAddr::V4(_) => info.address,
                    SocketAddr::V6(ipv6) => {
                        if let Some(ipv4) = ipv6.ip().to_ipv4_mapped() {
                            SocketAddr::V4(SocketAddrV4::new(ipv4, ipv6.port()))
                        } else {
                            info.address
                        }
                    }
                };
                let status_info = if let Some(client_status) = &info.client_status {
                    Some(ClientStatusInfo {
                        p2p_list: client_status.p2p_list.clone(),
                        up_stream: client_status.up_stream,
                        down_stream: client_status.down_stream,
                        is_cone: client_status.is_cone,
                        update_time: format!(
                            "{}",
                            client_status.update_time.format("%Y-%m-%d %H:%M:%S")
                        ),
                    })
                } else {
                    None
                };
                let mut wg_config = None;
                if let Some(key) = &info.wireguard {
                    if let Some(v) = self.cache.wg_group_map.get(key) {
                        wg_config.replace(v.clone());
                    }
                }
                let client_info = ClientInfo {
                    device_id: info.device_id.clone(),
                    version: info.version.clone(),
                    name: info.name.clone(),
                    client_secret: info.client_secret,
                    server_secret: info.server_secret,
                    address,
                    online: info.online,
                    virtual_ip: info.virtual_ip.into(),
                    status_info,
                    last_join_time: info.last_join_time.format("%Y-%m-%d %H:%M:%S").to_string(),
                    out_ips: info
                        .out_ips
                        .iter()
                        .map(|e| SubnetInfo {
                            network: e.network.into(),
                            prefix: e.mask.count_ones() as u8,
                            cidr: e.cidr(),
                            enabled: e.enabled,
                            manual: e.manual,
                        })
                        .collect(),
                    stale: is_out_ip_stale(info),
                    wg_config: wg_config.map(|v| v.into()),
                };
                network.clients.push(client_info);
            }
            network
                .clients
                .sort_by(|v1, v2| v1.virtual_ip.cmp(&v2.virtual_ip));
            Some(network)
        } else {
            None
        }
    }

    /// 启用/停用某台设备上报的子网代理网段
    ///
    /// - 首次操作记为人工设置并立即落盘，之后该网段不再按规则自动重算；
    /// - 启用时若同组已有其它设备在用同一网段：未确认(force=false)直接返回错误由界面弹窗，
    ///   确认后(force=true)把占用方停用并落盘，即抢占；
    /// - 变更后递增纪元号，在线客户端下一次心跳即可拉到新的路由，无需重连。
    pub fn subnet_switch(&self, req: SubnetSwitchReq) -> Result<(), String> {
        let group = req.group.clone();
        let virtual_ip: u32 = req.virtual_ip.into();
        let prefix = req.prefix;
        if prefix == 0 || prefix > 32 {
            return Err("掩码不合法".to_string());
        }
        let mask: u32 = if prefix >= 32 {
            u32::MAX
        } else {
            (!0u32) << (32 - prefix)
        };
        let network: u32 = u32::from(req.network) & mask;

        if let Some(info) = self.cache.virtual_network.get(&group) {
            let mut guard = info.write();
            // 启用时先看同组是否有别的设备正在使用该网段
            let mut taken: Vec<(u32, String)> = Vec::new();
            if req.enabled {
                for (ip, client) in guard.clients.iter() {
                    if *ip == virtual_ip {
                        continue;
                    }
                    if client
                        .out_ips
                        .iter()
                        .any(|e| e.enabled && e.mask == mask && (e.network & mask) == network)
                    {
                        taken.push((*ip, client.name.clone()));
                    }
                }
            }
            if !taken.is_empty() && !req.force {
                let names = taken
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<&str>>()
                    .join("、");
                return Err(format!(
                    "网段 {}/{} 正在被设备[{}]使用，确认后将从其处移出",
                    req.network, prefix, names
                ));
            }
            // 管理员已确认：把占用方的这条网段停用并落盘
            for (ip, _) in taken.iter() {
                if let Some(other) = guard.clients.get_mut(ip) {
                    if let Some(entry) = other
                        .out_ips
                        .iter_mut()
                        .find(|e| e.mask == mask && (e.network & mask) == network)
                    {
                        entry.enabled = false;
                        entry.manual = true;
                    }
                }
                self.cache.subnet_store.set(&group, *ip, network, mask, false);
            }
            // 更新本条记录的状态
            if let Some(client) = guard.clients.get_mut(&virtual_ip) {
                if let Some(entry) = client
                    .out_ips
                    .iter_mut()
                    .find(|e| e.network == network && e.mask == mask)
                {
                    entry.enabled = req.enabled;
                    entry.manual = true;
                }
            }
            // 纪元号自增，触发在线客户端重新拉取设备列表
            guard.epoch += 1;
        }
        self.cache
            .subnet_store
            .set(&group, virtual_ip, network, mask, req.enabled);
        Ok(())
    }
}

/// 与客户端 FileConfig 字段一致的配置结构，用于生成客户端配置文件
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ClientFileConfig {
    token: String,
    device_id: String,
    name: String,
    server_address: Vec<String>,
    stun_server: Vec<String>,
    dns: Vec<String>,
    in_ips: Vec<String>,
    out_ips: Vec<String>,
    auto_subnet: bool,
    password: Option<String>,
    mtu: Option<u32>,
    tcp: bool,
    ip: Option<String>,
    use_channel: String,
    no_proxy: bool,
    server_encrypt: bool,
    cipher_model: Option<String>,
    finger: bool,
    punch_model: String,
    ports: Option<Vec<u16>>,
    cmd: bool,
    first_latency: bool,
    device_name: Option<String>,
    packet_loss: Option<f64>,
    packet_delay: u32,
    mapping: Vec<String>,
    compressor: Option<String>,
    vnt_mapping: Vec<String>,
    disable_stats: bool,
    allow_wire_guard: bool,
    local_dev: Option<String>,
}

impl Default for ClientFileConfig {
    fn default() -> Self {
        Self {
            token: String::new(),
            device_id: String::new(),
            name: String::new(),
            server_address: Vec::new(),
            stun_server: default_stun(),
            dns: Vec::new(),
            in_ips: Vec::new(),
            out_ips: Vec::new(),
            auto_subnet: false,
            password: None,
            mtu: None,
            tcp: false,
            ip: None,
            use_channel: "all".to_string(),
            no_proxy: false,
            server_encrypt: false,
            cipher_model: None,
            finger: false,
            punch_model: "all".to_string(),
            ports: None,
            cmd: false,
            first_latency: false,
            device_name: None,
            packet_loss: None,
            packet_delay: 0,
            mapping: Vec::new(),
            compressor: None,
            vnt_mapping: Vec::new(),
            disable_stats: false,
            allow_wire_guard: false,
            local_dev: None,
        }
    }
}

fn default_stun() -> Vec<String> {
    vec![
        "stun.miwifi.com".to_string(),
        "stun.chat.bilibili.com".to_string(),
        "stun.hitv.com".to_string(),
        "stun.cdnbye.com".to_string(),
    ]
}

impl VntsWebService {
    /// 生成一份完整的客户端配置，并给出可直接拉取的订阅链接
    pub fn gen_subscription(
        &self,
        req: crate::core::server::web::vo::req::SubscriptionReq,
        web_scheme: &str,
        web_host: &str,
    ) -> anyhow::Result<crate::core::server::web::vo::res::SubscriptionInfo> {
        let token = req.token.trim().to_string();
        if token.is_empty() {
            return Err(anyhow!("组网 token 不能为空"));
        }
        // 从 web 访问地址中取出主机名，拼出默认的数据通道地址
        let host_only = web_host.split(':').next().unwrap_or(web_host).to_string();
        let default_server = format!("{}:{}", host_only, self.config.port);
        let server_address = if req.server_address.is_empty() {
            vec![default_server.clone()]
        } else {
            req.server_address.clone()
        };
        let config = ClientFileConfig {
            token,
            device_id: req.device_id.clone().unwrap_or_default(),
            name: req.name.clone().unwrap_or_default(),
            server_address: server_address.clone(),
            stun_server: if req.stun_server.is_empty() {
                default_stun()
            } else {
                req.stun_server.clone()
            },
            dns: req.dns.clone(),
            in_ips: req.in_ips.clone(),
            out_ips: req.out_ips.clone(),
            auto_subnet: req.auto_subnet,
            password: req.password.clone(),
            mtu: req.mtu,
            tcp: req.tcp.unwrap_or(false),
            ip: req.ip.clone(),
            use_channel: req.use_channel.clone().unwrap_or_else(|| "all".to_string()),
            no_proxy: req.no_proxy.unwrap_or(false),
            server_encrypt: req.server_encrypt.unwrap_or(false),
            cipher_model: req.cipher_model.clone(),
            finger: req.finger.unwrap_or(self.config.check_finger),
            punch_model: req.punch_model.clone().unwrap_or_else(|| "all".to_string()),
            ports: req.ports.clone(),
            cmd: req.cmd.unwrap_or(false),
            first_latency: req.first_latency.unwrap_or(false),
            device_name: req.device_name.clone(),
            packet_loss: req.packet_loss,
            packet_delay: req.packet_delay.unwrap_or(0),
            mapping: req.mapping.clone(),
            compressor: req.compressor.clone(),
            vnt_mapping: req.vnt_mapping.clone(),
            disable_stats: req.disable_stats.unwrap_or(false),
            allow_wire_guard: req.allow_wire_guard.unwrap_or(false),
            local_dev: req.local_dev.clone(),
        };
        let yaml = serde_yaml::to_string(&config).context("序列化客户端配置失败")?;
        let encoded = general_purpose::URL_SAFE_NO_PAD.encode(yaml.as_bytes());
        let url = format!("{}://{}/sub/{}", web_scheme, web_host, encoded);
        Ok(crate::core::server::web::vo::res::SubscriptionInfo {
            config: yaml,
            url,
            server_address: default_server,
        })
    }
}
