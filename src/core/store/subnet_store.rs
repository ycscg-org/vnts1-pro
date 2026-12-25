//! 客户端上报的子网代理网段：管理员手动启用/停用的持久化
//!
//! 只保存"人工设置过"的条目；未人工干预的条目每次注册时按同组其它设备的情况自动重算，
//! 因此不落盘，避免自动判定结果与实际情况脱节。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// 一条人工设置记录
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubnetRecord {
    /// 组网 token
    pub group: String,
    /// 上报该网段的设备虚拟 IP(u32)
    pub virtual_ip: u32,
    /// 网络地址(已按掩码对齐)
    pub network: u32,
    /// 掩码
    pub mask: u32,
    /// 是否下发（false 表示停用）
    pub enabled: bool,
}

#[derive(Clone)]
pub struct SubnetStore {
    path: PathBuf,
    /// key: group|virtual_ip|network|mask
    data: Arc<Mutex<HashMap<String, SubnetRecord>>>,
}

fn key_of(group: &str, virtual_ip: u32, network: u32, mask: u32) -> String {
    format!("{}|{}|{}|{}", group, virtual_ip, network, mask)
}

impl SubnetStore {
    /// 从文件加载（不存在或损坏时按空处理，不影响启动）
    pub fn new(path: PathBuf) -> Self {
        let mut map: HashMap<String, SubnetRecord> = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_yaml::from_str::<Vec<SubnetRecord>>(&text) {
                Ok(list) => {
                    for rec in list {
                        map.insert(
                            key_of(&rec.group, rec.virtual_ip, rec.network, rec.mask),
                            rec,
                        );
                    }
                }
                Err(e) => log::warn!("子网设置文件解析失败(按空处理) {:?}: {}", path, e),
            }
        }
        Self {
            path,
            data: Arc::new(Mutex::new(map)),
        }
    }

    /// 查询人工设置的启用状态；None 表示未人工设置过
    pub fn get(&self, group: &str, virtual_ip: u32, network: u32, mask: u32) -> Option<bool> {
        self.data
            .lock()
            .get(&key_of(group, virtual_ip, network, mask))
            .map(|rec| rec.enabled)
    }

    /// 写入/更新人工设置并立即落盘
    pub fn set(&self, group: &str, virtual_ip: u32, network: u32, mask: u32, enabled: bool) {
        {
            let mut guard = self.data.lock();
            guard.insert(
                key_of(group, virtual_ip, network, mask),
                SubnetRecord {
                    group: group.to_string(),
                    virtual_ip,
                    network,
                    mask,
                    enabled,
                },
            );
        }
        self.flush();
    }

    /// 删除单条记录
    pub fn remove(&self, group: &str, virtual_ip: u32, network: u32, mask: u32) {
        let changed = {
            let mut guard = self.data.lock();
            guard
                .remove(&key_of(group, virtual_ip, network, mask))
                .is_some()
        };
        if changed {
            self.flush();
        }
    }

    /// 删除某个组网 token 的全部人工设置记录，返回删除条数
    pub fn remove_group(&self, group: &str) -> usize {
        let removed = {
            let mut guard = self.data.lock();
            let before = guard.len();
            guard.retain(|_, rec| rec.group != group);
            before - guard.len()
        };
        if removed > 0 {
            self.flush();
        }
        removed
    }

    /// 列出某台设备人工设置过的网段
    pub fn list_device(&self, group: &str, virtual_ip: u32) -> Vec<SubnetRecord> {
        self.data
            .lock()
            .values()
            .filter(|rec| rec.group == group && rec.virtual_ip == virtual_ip)
            .cloned()
            .collect()
    }

    fn flush(&self) {
        let list: Vec<SubnetRecord> = self.data.lock().values().cloned().collect();
        match serde_yaml::to_string(&list) {
            Ok(text) => {
                if let Err(e) = std::fs::write(&self.path, text) {
                    log::warn!("子网设置落盘失败 {:?}: {}", self.path, e);
                }
            }
            Err(e) => log::warn!("子网设置序列化失败: {}", e),
        }
    }
}
