use tokio::sync::mpsc::Sender;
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

use tokio::net::UdpSocket;

use crate::protocol::body::ENCRYPTION_RESERVED;
use crate::protocol::{error_packet, NetPacket, Protocol, MAX_TTL};

use crate::core::server::web::vo::req::{
    CreateWGData, CreateWgConfig, LoginData, RemoveClientReq, SubnetSwitchReq, TokenLimitSaveReq,
    WhiteTokenDeleteReq, WhiteTokenImportReq, WhiteTokenRestoreReq, WhiteTokenSaveReq,
};
use crate::core::server::web::vo::res::{
    ClientInfo, ClientStatusInfo, GroupList, NetworkInfo, SubnetInfo, TokenLimitInfo,
    VersionInfo, WhiteTokenDeleteInfo, WhiteTokenExportInfo, WhiteTokenImportInfo, WhiteTokenInfo,
    WhiteTokenItem, WGData, WgConfig,
};
use crate::core::store::token_limit_store::{TokenLimitConfig, LIMIT_MAX, LIMIT_MIN};
use crate::core::store::token_store::{merge_add_only, TokenRecord, TokenStore, DATE_FMT};
use crate::core::service::server::{generate_ip, RegisterClientRequest};
use crate::core::store::cache::AppCache;
use crate::ConfigInfo;

/// 页面展示统一按北京时间（UTC+8）格式化，不受服务端系统时区设置影响。
fn fmt_beijing(dt: &chrono::DateTime<chrono::Local>) -> String {
    let offset = chrono::FixedOffset::east_opt(8 * 3600).expect("UTC+8 偏移总是合法");
    dt.with_timezone(&offset).format("%Y-%m-%d %H:%M:%S").to_string()
}

#[derive(Clone)]
pub struct VntsWebService {
    cache: AppCache,
    config: ConfigInfo,
    /// web 后台端口，由监听地址取得
    web_port: u16,
    /// 组网数据端口的 UDP 句柄：删除 token 时用它向被踢的设备下发断连通知
    udp: Arc<UdpSocket>,
    login_time: Arc<AtomicCell<(Instant, usize)>>,
}

impl VntsWebService {
    pub fn new(cache: AppCache, config: ConfigInfo, web_port: u16, udp: Arc<UdpSocket>) -> Self {
        Self {
            cache,
            config,
            web_port,
            udp,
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
                    // 此处只输出 token 字符串（旧接口兼容），有效期等明细走 white_token 接口
                    Some(cfg.tokens.into_iter().map(|r| r.token).collect())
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
    /// 记录转界面结构；limit 为设备数量限制的落盘设置(用于兼容读取旧版单条设置)
    fn token_item(rec: &TokenRecord, limit: &TokenLimitConfig) -> WhiteTokenItem {
        WhiteTokenItem {
            token: rec.token.clone(),
            valid_days: rec.valid_days,
            activate_date: rec.activate_date.clone(),
            expire_date: rec
                .expire_date()
                .map(|d| d.format(DATE_FMT).to_string()),
            expired: rec.expired(),
            relay: rec.relay,
            // 该 token 自己的上限：记录里没设置就上报 null(前端按缺省值 255 显示)；
            // 同时兼容读取旧版 token_limits.yaml 里的设置。不再与系统级上限联动
            max_online: rec
                .max_online
                .or_else(|| limit.tokens.get(&rec.token).copied())
                .filter(|v| *v >= LIMIT_MIN && *v <= LIMIT_MAX),
        }
    }

    /// 读取 token 管理设置：白名单 + 有效期/启用日期 + 中继开关 + 设备数量限制
    pub fn white_token(&self) -> WhiteTokenInfo {
        let cfg = self.cache.token_store.get();
        let limit = self.cache.token_limit_store.get();
        WhiteTokenInfo {
            enabled: cfg.enabled,
            tokens: cfg
                .tokens
                .iter()
                .map(|r| Self::token_item(r, &limit))
                .collect(),
            limit_enabled: limit.enabled,
            limit_system: limit.default,
            limit_min: LIMIT_MIN,
            limit_max: LIMIT_MAX,
        }
    }

    /// 保存 token 管理设置（立即落盘、立即生效）
    ///
    /// 一次保存同时落两处：token 记录（有效期、中继、该 token 自己的设备数量限制）写入
    /// `white_tokens.yaml`，在线设备数限制总开关与系统级单 token 上限写入 `token_limits.yaml`。
    ///
    /// 校验口径：
    /// - 系统级单 token 上限必须是 1-255 之间的整数，缺省表示沿用现有值；
    /// - 各 token 自己的设备数量限制也必须是 1-255 之间的整数，留空即按缺省值 255；
    /// - 两级上限相互独立、互不联动，保存时不做跨级比较，改系统级上限不会改动
    ///   各 token 自己的设置。
    pub fn white_token_save(&self, req: WhiteTokenSaveReq) -> Result<WhiteTokenInfo, String> {
        let old = self.cache.token_limit_store.get();
        let limit_enabled = req.limit_enabled.unwrap_or(old.enabled);
        let limit_system = req.limit_system.unwrap_or(old.default);
        if limit_system < LIMIT_MIN || limit_system > LIMIT_MAX {
            return Err(format!(
                "系统级单 token 设备上限需要填写 {}-{} 之间的整数",
                LIMIT_MIN, LIMIT_MAX
            ));
        }
        // 每条 token 只校验自己的取值范围；两级互不影响，不跨级比较
        for t in &req.tokens {
            let Some(v) = t.max_online else { continue };
            let token = t.token.trim().to_string();
            if v < LIMIT_MIN || v > LIMIT_MAX {
                return Err(format!(
                    "token「{}」的设备数量限制需要填写 {}-{} 之间的整数",
                    token, LIMIT_MIN, LIMIT_MAX
                ));
            }
        }
        let records: Vec<TokenRecord> = req
            .tokens
            .into_iter()
            .map(|t| TokenRecord {
                token: t.token,
                valid_days: t.valid_days,
                activate_date: None,
                relay: t.relay,
                // 填了就按填写的值存，留空即缺省；不再与系统级上限联动
                max_online: t.max_online,
            })
            .collect();
        self.cache.token_store.save(req.enabled, records);
        // 单条上限已随 token 记录落盘，这里只保存总开关与系统级上限，
        // 并清空旧版文件里遗留的单条设置（保存一次即完成迁移）
        self.cache
            .token_limit_store
            .save(limit_enabled, limit_system, Default::default());
        let info = self.white_token();
        log::info!(
            "token管理已更新: enabled={}, 共 {} 条；设备上限 enabled={}, 系统级={}",
            info.enabled,
            info.tokens.len(),
            info.limit_enabled,
            info.limit_system
        );
        Ok(info)
    }

    /// 批量导入 token（上传 YAML/CSV 文件内容）：只做「加」
    ///
    /// 只把内容里的新 token 追加到现有列表，**不修改任何已有 token**；
    /// 内容里只要出现已存在于列表的 token，整份导入会被拒绝、不做任何改动。
    /// 导入不改变白名单总开关。
    pub fn white_token_import(
        &self,
        req: WhiteTokenImportReq,
    ) -> Result<WhiteTokenImportInfo, String> {
        if req.content.trim().is_empty() {
            return Err("导入内容为空".to_string());
        }
        let parse = TokenStore::parse_import(&req.content, &req.format);
        if parse.records.is_empty() {
            return Err(format!(
                "没有解析到可用的 token（已跳过 {} 条），请检查文件格式",
                parse.skipped
            ));
        }
        let mut merged = self.cache.token_store.records();
        // 纯增量合并：出现任何一个已存在的 token 就整体拒绝（不做任何改动）
        let added = merge_add_only(&mut merged, parse.records)?;
        let enabled = self.cache.token_store.get().enabled;
        self.cache.token_store.save(enabled, merged);
        let info = self.white_token();
        log::info!(
            "token批量导入完成: 新增 {}，跳过 {}，共 {} 条（原有 token 未改动，开关未改动）",
            added,
            parse.skipped,
            info.tokens.len()
        );
        Ok(WhiteTokenImportInfo {
            imported: added,
            updated: 0,
            skipped: parse.skipped,
            total: info.tokens.len(),
            tokens: info,
        })
    }

    /// 导出 token 备份：生成整份白名单设置的 YAML 文本，供前端保存成文件
    ///
    /// 内容含每条 token 的有效期、启用日期与中继开关，可在另一台服务端用「恢复」导回。
    pub fn white_token_export(&self) -> WhiteTokenExportInfo {
        let cfg = self.cache.token_store.get();
        let content = self.cache.token_store.to_yaml();
        let filename = format!(
            "white_tokens_{}.yaml",
            chrono::Local::now().format("%Y%m%d%H%M%S")
        );
        let total = cfg.tokens.len();
        log::info!(
            "token白名单已导出备份: enabled={}, 共 {} 条",
            cfg.enabled,
            total
        );
        WhiteTokenExportInfo {
            content,
            filename,
            enabled: cfg.enabled,
            total,
        }
    }

    /// 从备份文件恢复 token 列表：用备份里的记录整体覆盖现有列表
    ///
    /// **只恢复列表，白名单总开关保持不变**：备份文件里记的开关值会被忽略，
    /// 是否启用限制仍按现场设置，避免异机恢复时把开关一起带过来。
    pub fn white_token_restore(
        &self,
        req: WhiteTokenRestoreReq,
    ) -> Result<WhiteTokenImportInfo, String> {
        if req.content.trim().is_empty() {
            return Err("恢复内容为空".to_string());
        }
        let parse = TokenStore::parse_import(&req.content, &req.format);
        if parse.records.is_empty() {
            return Err(format!(
                "没有解析到可用的 token（已跳过 {} 条），请检查备份文件",
                parse.skipped
            ));
        }
        let before: Vec<String> = self
            .cache
            .token_store
            .records()
            .into_iter()
            .map(|r| r.token)
            .collect();
        let records = parse.records;
        // 备份里原本已在列表中的算「覆盖」，其余算「新增」
        let updated = records
            .iter()
            .filter(|r| before.iter().any(|t| t == &r.token))
            .count();
        let imported = records.len() - updated;
        // 只覆盖列表，开关保持当前值
        self.cache.token_store.restore_list(records);
        let info = self.white_token();
        log::info!(
            "token白名单已从备份恢复: 新增 {}，覆盖 {}，跳过 {}，共 {} 条；开关保持不变(enabled={})",
            imported,
            updated,
            parse.skipped,
            info.tokens.len(),
            info.enabled
        );
        Ok(WhiteTokenImportInfo {
            imported,
            updated,
            skipped: parse.skipped,
            total: info.tokens.len(),
            tokens: info,
        })
    }

    /// 清理一个组网 token 的活动状态：把该 token 下的设备全部断开，并释放它已分配的虚拟 IP
    ///
    /// 默认只清「活动状态」：清空该组网的设备记录（记录键即已分配的虚拟 IP，随之
    /// 一并释放，设备重新注册即可重新分配或拿回这些 IP），白名单里的记录原样保留、
    /// 总开关不变。请求带 `sync_white = true` 时，额外把该 token 从白名单中删除并
    /// 立即写盘，此时白名单已启用且已无该 token，设备将无法再注册。
    ///
    /// 断开方式与客户端约定一致：向设备下发服务端 Disconnect 错误包，客户端收到后
    /// 会立即重新握手并重新注册；TCP 设备在记录被清掉时写端一并关闭。
    pub async fn white_token_delete(
        &self,
        req: WhiteTokenDeleteReq,
    ) -> Result<WhiteTokenDeleteInfo, String> {
        let token = req.token.trim().to_string();
        if token.is_empty() {
            return Err("token 不能为空".to_string());
        }
        let sync_white = req.sync_white;
        // 1) 仅在需要同步删白名单时动列表；默认保留白名单记录，只清活动状态
        let removed_record = if sync_white {
            self.cache.token_store.remove(&token)
        } else {
            false
        };

        // 2) 把使用该 token 的设备全部断开，并释放该 token 已分配的虚拟 IP
        //    （整组设备记录被清空，记录键即虚拟 IP，等于全部释放，设备可重新注册拿回）
        let mut kicked = 0usize;
        let mut devices = 0usize;
        // 待断开设备：来源地址、是否加密、虚拟IP、该设备的TCP写端(UDP设备为 None)
        let mut pending: Vec<(SocketAddr, bool, Ipv4Addr, Option<Sender<Vec<u8>>>)> = Vec::new();
        if let Some(network_info) = self.cache.virtual_network.remove(&token) {
            let mut guard = network_info.write();
            devices = guard.clients.len();
            for (ip, mut client) in guard.clients.drain() {
                if client.online {
                    kicked += 1;
                    // 登记待断开来源：设备下次发包时会被就地通知断开，
                    // 即使本次断开包丢失或走错通道，也不会停在"假在线"状态
                    self.cache.mark_pending_disconnect(client.address);
                    pending.push((
                        client.address,
                        client.server_secret,
                        Ipv4Addr::from(ip),
                        client.tcp_sender.take(),
                    ));
                }
                if let Some(key) = client.wireguard {
                    self.cache.wg_group_map.remove(&key);
                }
                // 记录被丢弃后 tcp_sender 一并释放，TCP 设备的写端随之关闭
                self.cache.ip_session.remove(&(token.clone(), ip));
            }
            guard.epoch += 1;
        }

        // 3) 下发断开通知：按设备自己的通道下发；TCP/websocket 设备顺带真正关闭连接
        for (addr, server_secret, virtual_ip, tcp_sender) in pending {
            match self.disconnect_packet(virtual_ip, addr, server_secret) {
                Ok(bytes) => {
                    if let Some(sender) = tcp_sender {
                        let udp_fallback = bytes.clone();
                        if sender.send(bytes).await.is_err() {
                            // 写端已关闭(连接已断)：退回 UDP 兜底
                            let _ = self.udp.send_to(&udp_fallback, addr).await;
                        } else {
                            // 空包 = 关闭信号，写端据此 shutdown 切断连接
                            let _ = sender.send(Vec::new()).await;
                        }
                    } else if let Err(e) = self.udp.send_to(&bytes, addr).await {
                        log::warn!("踢下线下发失败 {:?} {}: {}", addr, token, e);
                    }
                }
                Err(e) => log::warn!("踢下线组装失败 {:?} {}: {}", addr, token, e),
            }
        }

        // 4) 清理该组网遗留的子网人工设置
        let removed_subnet = self.cache.subnet_store.remove_group(&token);

        let info = self.white_token();
        let in_white = info.tokens.iter().any(|t| t.token == token);
        log::info!(
            "已清理组网token活动状态: {}，同步删白名单: {}，白名单记录: {}，踢下线 {} 台，释放虚拟IP {} 个，清理子网设置 {} 条；开关enabled={}，仍在白名单={}",
            token,
            sync_white,
            removed_record,
            kicked,
            devices,
            removed_subnet,
            info.enabled,
            in_white
        );
        Ok(WhiteTokenDeleteInfo {
            token,
            sync_white,
            removed_record,
            in_white,
            kicked,
            devices,
            enabled: info.enabled,
            tokens: info,
        })
    }

    /// 组装「断开连接」错误包：字段与数据通道响应保持一致（common_param），
    /// 设备侧启用加密时用该来源地址已存的会话密钥加密
    fn disconnect_packet(
        &self,
        virtual_ip: Ipv4Addr,
        addr: SocketAddr,
        server_secret: bool,
    ) -> anyhow::Result<Vec<u8>> {
        let rs = vec![0u8; 12 + ENCRYPTION_RESERVED];
        let mut packet = NetPacket::new_encrypt(rs)?;
        packet.set_transport_protocol(error_packet::Protocol::Disconnect.into());
        packet.set_protocol(Protocol::Error);
        packet.set_default_version();
        packet.set_destination(virtual_ip);
        packet.set_source(self.config.gateway);
        packet.first_set_ttl(MAX_TTL);
        packet.set_gateway_flag(true);
        if server_secret {
            match self.cache.cipher_session.get(&addr) {
                Some(aes) => aes.encrypt_ipv4(&mut packet)?,
                None => log::warn!("缺少会话密钥，明文下发断开通知 {:?}", addr),
            }
        }
        Ok(packet.buffer().to_vec())
    }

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
                        update_time: fmt_beijing(&client_status.update_time),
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
                    last_join_time: fmt_beijing(&info.last_join_time),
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
