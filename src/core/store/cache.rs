use dashmap::DashMap;
use parking_lot::RwLock;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use crate::cipher::Aes256GcmCipher;
use crate::core::entity::{NetworkInfo, WireGuardConfig};
use crate::core::store::expire_map::ExpireMap;
use crate::core::store::subnet_store::SubnetStore;
use crate::core::store::token_limit_store::{TokenLimitStore, LIMIT_DEFAULT, LIMIT_MIN};
use crate::core::store::token_store::TokenStore;

#[derive(Clone)]
pub struct AppCache {
    // group -> NetworkInfo
    pub virtual_network: ExpireMap<String, Arc<RwLock<NetworkInfo>>>,
    // (group,ip) -> addr  用于客户端过期，只有客户端离线才设置
    pub ip_session: ExpireMap<(String, u32), SocketAddr>,
    // 加密密钥
    pub cipher_session: Arc<DashMap<SocketAddr, Arc<Aes256GcmCipher>>>,
    // web登录状态
    pub auth_map: ExpireMap<String, ()>,
    // wg公钥 -> wg配置
    pub wg_group_map: Arc<DashMap<[u8; 32], WireGuardConfig>>,
    // 子网代理网段的人工设置(启用/停用)，落盘保存
    pub subnet_store: SubnetStore,
    // 已被清理、待设备下次发包时通知断开的来源地址：命中即把该来源的连接上下文置空，
    // 使其后续请求返回 Disconnect；会话密钥(cipher_session)不随之删除，
    // 保证下发的断开包仍能用原会话密钥加密、被客户端正常解密
    pub pending_disconnect: Arc<DashMap<SocketAddr, ()>>,
    // 组网 token 白名单，落盘保存
    pub token_store: TokenStore,
    // 组网 token 的在线设备数上限，落盘保存
    pub token_limit_store: TokenLimitStore,
}

pub struct VntContext {
    pub link_context: Option<LinkVntContext>,
    pub server_cipher: Option<Aes256GcmCipher>,
    pub link_address: SocketAddr,
}
pub struct LinkVntContext {
    pub network_info: Arc<RwLock<NetworkInfo>>,
    pub group: String,
    pub virtual_ip: u32,
    pub broadcast: Ipv4Addr,
    pub timestamp: i64,
}
impl VntContext {
    pub async fn leave(self, cache: &AppCache) {
        if self.server_cipher.is_some() {
            cache.cipher_session.remove(&self.link_address);
        }
        if let Some(context) = self.link_context {
            if let Some(network_info) = cache.virtual_network.get(&context.group) {
                {
                    let mut guard = network_info.write();
                    if let Some(client_info) = guard.clients.get_mut(&context.virtual_ip) {
                        if client_info.address != self.link_address
                            && client_info.timestamp != context.timestamp
                        {
                            return;
                        }
                        client_info.online = false;
                        client_info.tcp_sender = None;
                        guard.epoch += 1;
                    }
                    drop(guard);
                }
                cache
                    .insert_ip_session((context.group, context.virtual_ip), self.link_address)
                    .await;
            }
        }
    }
}

impl AppCache {
    pub fn new() -> Self {
        let wg_group_map: Arc<DashMap<[u8; 32], WireGuardConfig>> = Default::default();
        // 网段7天未使用则回收
        let virtual_network: ExpireMap<String, Arc<RwLock<NetworkInfo>>> =
            ExpireMap::new(|_k, v: &Arc<RwLock<NetworkInfo>>| {
                let lock = v.read();
                if !lock.clients.is_empty() {
                    // 存在客户端的不过期
                    return Some(Duration::from_secs(7 * 24 * 3600));
                }
                None
            });
        let virtual_network_ = virtual_network.clone();
        // ip一天未使用则回收
        let ip_session: ExpireMap<(String, u32), SocketAddr> = ExpireMap::new(move |key, addr| {
            let (group_id, ip) = &key;
            log::info!(
                "ip_session eviction group_id={},ip={},addr={}",
                group_id,
                Ipv4Addr::from(*ip),
                addr
            );
            if let Some(v) = virtual_network_.get(group_id) {
                let mut lock = v.write();
                if let Some(dev) = lock.clients.get(ip) {
                    if !dev.online && &dev.address == addr {
                        lock.clients.remove(ip);
                        lock.epoch += 1;
                    }
                }
            }
            None
        });

        let auth_map = ExpireMap::new(|_k, _v| None);
        Self {
            virtual_network,
            ip_session,
            cipher_session: Default::default(),
            auth_map,
            wg_group_map,
            subnet_store: SubnetStore::new(crate::app_root().join("subnets.yaml")),
            pending_disconnect: Default::default(),
            token_store: TokenStore::new(crate::app_root().join("white_tokens.yaml")),
            token_limit_store: TokenLimitStore::new(crate::app_root().join("token_limits.yaml")),
        }
    }
}

impl AppCache {
    /// 系统级单 token 在线设备数上限；0 表示不限制
    ///
    /// 由总开关与 `token_limits.yaml` 里的系统级上限决定，默认 255，作用于所有 token；
    /// 设备注册时先按它判断。
    pub fn system_online_limit(&self) -> u16 {
        let cfg = self.token_limit_store.get();
        if !cfg.enabled {
            return 0;
        }
        cfg.default
    }

    /// 某个 token 自己的在线设备数上限；0 表示不限制
    ///
    /// 与系统级上限相互独立、互不影响：记录里设置过就用设置值，没设置按缺省上限
    /// (LIMIT_DEFAULT=255)；同时兼容读取旧版 `token_limits.yaml` 里的单条设置。
    /// 总开关(enabled)关闭时返回 0，即不限制任何 token。
    pub fn token_online_limit(&self, token: &str) -> u16 {
        let cfg = self.token_limit_store.get();
        if !cfg.enabled {
            return 0;
        }
        match self
            .token_store
            .max_online_of(token)
            .or_else(|| cfg.tokens.get(token).copied())
        {
            Some(v) if v >= LIMIT_MIN => v,
            _ => LIMIT_DEFAULT,
        }
    }

    pub async fn insert_cipher_session(&self, key: SocketAddr, value: Aes256GcmCipher) {
        self.cipher_session.insert(key, Arc::new(value));
    }
    pub async fn insert_ip_session(&self, key: (String, u32), value: SocketAddr) {
        self.ip_session
            .insert(key, value, Duration::from_secs(24 * 3600))
            .await
    }

    /// 标记某个来源已被清理：待其下次发包时就地通知断开，避免停在"假在线"状态
    pub fn mark_pending_disconnect(&self, addr: SocketAddr) {
        self.pending_disconnect.insert(addr, ());
    }

    /// 取出并移除标记；返回 true 表示该来源所属的组网已被清理
    pub fn take_pending_disconnect(&self, addr: &SocketAddr) -> bool {
        self.pending_disconnect.remove(addr).is_some()
    }
}
