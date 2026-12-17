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

use crate::core::entity::WireGuardConfig;

use crate::core::server::web::vo::req::{CreateWGData, CreateWgConfig, LoginData, RemoveClientReq};
use crate::core::server::web::vo::res::{
    ClientInfo, ClientStatusInfo, GroupList, NetworkInfo, VersionInfo, WGData, WgConfig,
};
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
            white_token: self.config.white_token.as_ref().map(|tokens| {
                let mut list: Vec<String> = tokens.iter().cloned().collect();
                list.sort();
                list
            }),
            check_finger: self.config.check_finger,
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
