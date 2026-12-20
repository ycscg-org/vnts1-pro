//! 组网 token 的在线设备数上限：管理员在网页上维护，落盘保存
//!
//! 语义：
//! - enabled = false 时不限制任何 token 的在线设备数；
//! - enabled = true 时，每个 token 可单独设置最大在线设备数(1-255)，
//!   未单独设置的 token 使用 `default`(默认 100)；上限为 0 表示该 token 不限制。
//!
//! 在线设备数达到上限后，新的客户端注册会被拒绝(回 AddressExhausted)；
//! 已在线的设备重连时不占用新名额，不受影响。
//!
//! 落盘文件默认在程序目录下的 `token_limits.yaml`，网页上的每次保存都会立即写盘，
//! 重启服务端后设置依然生效。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// 上限允许的最小值
pub const LIMIT_MIN: u16 = 1;
/// 上限允许的最大值
pub const LIMIT_MAX: u16 = 255;
/// 未单独设置时使用的默认上限
pub const LIMIT_DEFAULT: u16 = 100;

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
    /// 未单独设置的 token 使用的默认上限(1-255)
    #[serde(default = "default_limit")]
    pub default: u16,
    /// token -> 上限(1-255)；0 表示该 token 不限制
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
        // 0 视为"不限制"，按默认值处理，避免误把某个 token 设成完全不限制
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

    /// 某 token 的最大在线设备数；0 表示不限制
    pub fn limit_for(&self, token: &str) -> u16 {
        let guard = self.data.read();
        if !guard.enabled {
            return 0;
        }
        let limit = guard.tokens.get(token).copied().unwrap_or(guard.default);
        if limit == 0 {
            0
        } else {
            limit.clamp(LIMIT_MIN, LIMIT_MAX)
        }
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
