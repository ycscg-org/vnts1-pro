//! 组网 token 白名单：管理员在网页上维护，落盘保存
//!
//! 语义与命令行 `--white-token` 一致：
//! - 未启用限制时（enabled = false）任何 token 均可组网；
//! - 启用后只有列表内的 token 能完成注册，其余回 TokenError。
//!
//! 落盘文件默认在程序目录下的 `white_tokens.yaml`，网页上的每次保存都会立即写盘，
//! 重启服务端后设置依然生效。首次运行且命令行带了 `--white-token` 时，用它初始化该文件。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// 落盘结构
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WhiteTokenConfig {
    /// 是否启用白名单限制；false 表示不限制任何 token
    #[serde(default)]
    pub enabled: bool,
    /// 允许组网的 token 列表
    #[serde(default)]
    pub tokens: Vec<String>,
}

#[derive(Clone)]
pub struct TokenStore {
    path: PathBuf,
    data: Arc<RwLock<WhiteTokenConfig>>,
}

impl TokenStore {
    /// 从文件加载（不存在或损坏时按“不限制”处理，不影响启动）
    pub fn new(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_yaml::from_str::<WhiteTokenConfig>(&text) {
                Ok(cfg) => cfg,
                Err(e) => {
                    log::warn!("token白名单文件解析失败(按不限制处理) {:?}: {}", path, e);
                    WhiteTokenConfig::default()
                }
            },
            Err(_) => WhiteTokenConfig::default(),
        };
        Self {
            path,
            data: Arc::new(RwLock::new(data)),
        }
    }

    /// 当前生效的白名单集合；None 表示不限制
    pub fn active(&self) -> Option<HashSet<String>> {
        let guard = self.data.read();
        if !guard.enabled {
            return None;
        }
        Some(guard.tokens.iter().cloned().collect())
    }

    /// 该 token 是否允许组网
    pub fn allowed(&self, token: &str) -> bool {
        match self.active() {
            None => true,
            Some(set) => set.contains(token),
        }
    }

    /// 读取当前设置
    pub fn get(&self) -> WhiteTokenConfig {
        self.data.read().clone()
    }

    /// 保存设置并立即落盘（去空白、排序、去重）
    pub fn save(&self, enabled: bool, tokens: Vec<String>) {
        let mut tokens: Vec<String> = tokens
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        tokens.sort();
        tokens.dedup();
        {
            let mut guard = self.data.write();
            guard.enabled = enabled;
            guard.tokens = tokens;
        }
        self.flush();
    }

    /// 首次运行（文件不存在）且命令行给了 `--white-token` 时，用它初始化白名单文件
    pub fn init_from_args_if_absent(path: &Path, tokens: Option<Vec<String>>) {
        if path.exists() {
            return;
        }
        let tokens: Vec<String> = tokens
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return;
        }
        TokenStore::new(path.to_path_buf()).save(true, tokens);
        log::info!("已用 --white-token 初始化 token 白名单文件 {:?}", path);
    }

    fn flush(&self) {
        let cfg = self.data.read().clone();
        match serde_yaml::to_string(&cfg) {
            Ok(text) => {
                if let Err(e) = std::fs::write(&self.path, text) {
                    log::warn!("token白名单落盘失败 {:?}: {}", self.path, e);
                }
            }
            Err(e) => log::warn!("token白名单序列化失败: {}", e),
        }
    }
}
