//! 组网 token 的在线设备数上限：管理员在网页上维护，落盘保存
//!
//! 语义（两级上限，相互独立、互不联动）：
//! - `enabled` 是总开关：false 时不限制任何 token 的在线设备数；
//! - enabled = true 时，所有 token 先受本文件里的「系统级单 token 上限」约束，
//!   默认 255；
//! - 每个 token 还可各自设置自己的设备数量上限（默认同为 255），与有效期、启用日期、
//!   中继等属性一同记在 token 记录里（见 `token_store` 的 `TokenRecord::max_online`），
//!   与系统级上限互不影响；
//! - 设备注册时先判系统级、再判该 token 自己的上限，任一超限即被拒绝。
//!
//! 因此备份、恢复甚至换到另一台服务端时只需带上 token 记录本身，不必处理两级联动。
//!
//! 在线设备数达到上限后，新的客户端注册会被拒绝(回 AddressExhausted)；
//! 已在线的设备重连时不占用新名额，不受影响。
//!
//! 落盘文件默认在程序目录下的 `token_limits.yaml`，网页上的每次保存都会立即写盘，
//! 重启服务端后设置依然生效。文件里的 `tokens` 字段是旧版遗留：单条上限已移到
//! token 记录中管理，这里只作为兼容读取，网页保存时会写成空表。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// 上限允许的最小值
pub const LIMIT_MIN: u16 = 1;
/// 上限允许的最大值
pub const LIMIT_MAX: u16 = 255;
/// 系统级单 token 在线设备数上限，同时是各 token 自身上限的缺省值
pub const LIMIT_DEFAULT: u16 = 255;

fn default_enabled() -> bool {
    true
}

fn default_limit() -> u16 {
    LIMIT_DEFAULT
}

/// 落盘结构
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenLimitConfig {
    /// 是否启用数量限制；false 表示不限制任何 token
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 系统级单 token 在线设备数上限(1-255)，作用于所有 token
    #[serde(default = "default_limit")]
    pub default: u16,
    /// 旧版遗留：token -> 上限(1-255)。单条上限已改由 token 记录维护，
    /// 这里仅在记录里读不到单条上限时作为兼容兜底；网页保存会把它清空。
    #[serde(default)]
    pub tokens: BTreeMap<String, u16>,
}

impl Default for TokenLimitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default: LIMIT_DEFAULT,
            tokens: BTreeMap::new(),
        }
    }
}

fn clamp_limit(value: u16) -> u16 {
    if value == 0 {
        // 0 视为未设置，按上限缺省值处理，避免误把某个 token 设成完全不限制
        LIMIT_DEFAULT
    } else {
        value.clamp(LIMIT_MIN, LIMIT_MAX)
    }
}

fn normalize_tokens(tokens: BTreeMap<String, u16>) -> BTreeMap<String, u16> {
    tokens
        .into_iter()
        .map(|(k, v)| (k.trim().to_string(), clamp_limit(v)))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

impl TokenLimitConfig {
    fn normalized(mut self) -> Self {
        self.default = clamp_limit(self.default);
        self.tokens = normalize_tokens(self.tokens);
        self
    }
}

#[derive(Clone)]
pub struct TokenLimitStore {
    path: PathBuf,
    data: Arc<RwLock<TokenLimitConfig>>,
}

impl TokenLimitStore {
    /// 从文件加载（不存在或损坏时按默认设置处理，不影响启动）
    pub fn new(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_yaml::from_str::<TokenLimitConfig>(&text) {
                Ok(cfg) => cfg.normalized(),
                Err(e) => {
                    log::warn!("token上限文件解析失败(按默认设置处理) {:?}: {}", path, e);
                    TokenLimitConfig::default()
                }
            },
            Err(_) => TokenLimitConfig::default(),
        };
        Self {
            path,
            data: Arc::new(RwLock::new(data)),
        }
    }

    /// 当前设置
    pub fn get(&self) -> TokenLimitConfig {
        self.data.read().clone()
    }

    /// 保存设置并立即落盘
    pub fn save(&self, enabled: bool, default: u16, tokens: BTreeMap<String, u16>) {
        let cfg = TokenLimitConfig {
            enabled,
            default: clamp_limit(default),
            tokens: normalize_tokens(tokens),
        };
        {
            let mut guard = self.data.write();
            *guard = cfg.clone();
        }
        self.flush();
    }

    fn flush(&self) {
        let cfg = self.data.read().clone();
        match serde_yaml::to_string(&cfg) {
            Ok(text) => {
                if let Err(e) = std::fs::write(&self.path, text) {
                    log::warn!("token上限落盘失败 {:?}: {}", self.path, e);
                }
            }
            Err(e) => log::warn!("token上限序列化失败: {}", e),
        }
    }
}
