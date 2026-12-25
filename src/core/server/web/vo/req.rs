use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateWGData {
    pub group_id: String,
    pub virtual_ip: String,
    pub device_id: String,
    pub name: String,
    pub config: CreateWgConfig,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateWgConfig {
    pub vnts_endpoint: String,
    pub private_key: String,
    pub persistent_keepalive: u16,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LoginData {
    pub username: String,
    pub password: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct RemoveClientReq {
    pub group_id: String,
    pub virtual_ip: Option<Ipv4Addr>,
}

/// 生成订阅配置的请求参数，字段与客户端配置文件(FileConfig)一致，均为可选
#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SubscriptionReq {
    /// 组网 token（必填）
    pub token: String,
    /// 设备唯一标识，留空由客户端自行生成
    pub device_id: Option<String>,
    /// 设备名称
    pub name: Option<String>,
    /// 服务端数据通道地址，留空则由服务端按当前访问地址自动填充
    pub server_address: Vec<String>,
    /// stun 服务器，留空使用内置默认列表
    pub stun_server: Vec<String>,
    /// dns 服务器
    pub dns: Vec<String>,
    /// 点对网入站网段
    pub in_ips: Vec<String>,
    /// 点对网出站网段
    pub out_ips: Vec<String>,
    /// 子网代理自动纳管：上报本机 out_ips 并自动生成其它设备的路由
    pub auto_subnet: bool,
    /// 客户端间加密密码
    pub password: Option<String>,
    /// mtu
    pub mtu: Option<u32>,
    /// 强制 tcp
    pub tcp: Option<bool>,
    /// 指定虚拟 ip
    pub ip: Option<String>,
    /// 使用通道 relay/p2p/all
    pub use_channel: Option<String>,
    /// 关闭内置代理
    pub no_proxy: Option<bool>,
    /// 加密客户端与服务端的通信
    pub server_encrypt: Option<bool>,
    /// 加密模式
    pub cipher_model: Option<String>,
    /// 数据指纹校验
    pub finger: Option<bool>,
    /// 打洞方式
    pub punch_model: Option<String>,
    /// 本地监听端口
    pub ports: Option<Vec<u16>>,
    /// 开启交互式命令
    pub cmd: Option<bool>,
    /// 优先低延迟通道
    pub first_latency: Option<bool>,
    /// 本地虚拟网卡名称
    pub device_name: Option<String>,
    /// 模拟丢包
    pub packet_loss: Option<f64>,
    /// 模拟延迟(毫秒)
    pub packet_delay: Option<u32>,
    /// 端口映射
    pub mapping: Vec<String>,
    /// 压缩算法
    pub compressor: Option<String>,
    /// vnt 端口映射
    pub vnt_mapping: Vec<String>,
    /// 关闭流量统计
    pub disable_stats: Option<bool>,
    /// 允许接入 WireGuard 客户端
    pub allow_wire_guard: Option<bool>,
    /// 本地出口网卡名称
    pub local_dev: Option<String>,
}

/// token 管理中的单条记录（保存时提交）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenSaveItem {
    /// 组网 token
    pub token: String,
    /// 有效期(天)；0 表示永久有效，从首次注册当天起算
    #[serde(default)]
    pub valid_days: u16,
    /// 是否允许中继；缺省 true。关闭后只是不再代为转发客户端间的数据流量，
    /// 注册、拉取设备列表等组网信息照常提供，在线设备不受影响
    #[serde(default = "default_relay_true")]
    pub relay: bool,
    /// 该 token 自己的在线设备数量限制(1-255)；缺省或留空表示 255。
    /// 与系统级单 token 上限相互独立、互不影响
    #[serde(default)]
    pub max_online: Option<u16>,
}

fn default_relay_true() -> bool {
    true
}

/// 保存 token 管理设置的请求
#[derive(Debug, Serialize, Deserialize)]
pub struct WhiteTokenSaveReq {
    /// 是否启用白名单限制；false 表示不限制任何 token
    #[serde(default)]
    pub enabled: bool,
    /// token 列表：含有效期、中继开关与该 token 自己的设备数量限制
    /// （启用日期由服务端维护，不在此提交）
    #[serde(default)]
    pub tokens: Vec<WhiteTokenSaveItem>,
    /// 是否启用在线设备数限制；缺省表示不修改
    #[serde(default)]
    pub limit_enabled: Option<bool>,
    /// 系统级单 token 在线设备数上限(1-255)；缺省表示不修改。
    /// 作用于所有 token，与各 token 自己的上限互不影响
    #[serde(default)]
    pub limit_system: Option<u16>,
}

/// 批量导入 token 的请求（前端读入 YAML/CSV 文件内容后一并提交）
///
/// 导入只做「加」：仅把内容里的新 token 追加到现有列表，不修改任何已有 token；
/// 内容里只要出现已存在的 token，整份导入会被拒绝、不做任何改动。
/// 导入不改变白名单总开关。
#[derive(Debug, Serialize, Deserialize)]
pub struct WhiteTokenImportReq {
    /// 文件内容
    pub content: String,
    /// 格式：yaml / csv；留空表示自动识别
    #[serde(default)]
    pub format: String,
}

/// 从备份文件恢复 token 列表的请求
///
/// 恢复是「整体覆盖」：用备份文件里的 token 数据替换现有列表，
/// 但**只恢复列表，白名单总开关保持不变**（备份文件里的开关值会被忽略）。
#[derive(Debug, Serialize, Deserialize)]
pub struct WhiteTokenRestoreReq {
    /// 备份文件内容（通常为导出得到的 YAML，也支持 YAML 纯列表 / CSV）
    pub content: String,
    /// 格式：yaml / csv；留空表示自动识别
    #[serde(default)]
    pub format: String,
}

/// 清理某个组网 token 活动状态的请求
///
/// 默认(`sync_white = false`)只清「活动状态」：把使用该 token 的设备全部踢下线，
/// 并释放该 token 下所有已分配的虚拟 IP —— 设备随后可重新注册，从而重新分配或
/// 拿回此前被占用的虚拟 IP（例如某台设备此前占了固定 IP 又下线，新设备就能注册
/// 该 IP）；白名单里的记录原样保留。
///
/// `sync_white = true` 时，在上述清理之外还把该 token 从白名单列表中移除并立即
/// 写盘；白名单已启用时，重新注册会被拒绝，等于停用并删除了这个 token。
#[derive(Debug, Serialize, Deserialize)]
pub struct WhiteTokenDeleteReq {
    /// 要清理活动状态的组网 token
    pub token: String,
    /// 是否同步把该 token 从白名单中删除并落盘；缺省 false（只清活动状态）
    #[serde(default)]
    pub sync_white: bool,
}

/// 保存 token 在线设备数上限的请求
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TokenLimitSaveReq {
    /// 是否启用数量限制；false 表示不限制任何 token
    pub enabled: bool,
    /// 未单独设置的 token 使用的默认上限(1-255)
    pub default: u16,
    /// token -> 上限(1-255)
    pub tokens: BTreeMap<String, u16>,
}

impl Default for TokenLimitSaveReq {
    fn default() -> Self {
        Self {
            enabled: true,
            default: crate::core::store::token_limit_store::LIMIT_DEFAULT,
            tokens: BTreeMap::new(),
        }
    }
}

/// 子网代理网段启用/停用请求
#[derive(Debug, Serialize, Deserialize)]
pub struct SubnetSwitchReq {
    /// 组网 token
    pub group: String,
    /// 上报该网段的设备虚拟 IP
    pub virtual_ip: Ipv4Addr,
    /// 网络地址
    pub network: Ipv4Addr,
    /// 掩码位数，如 24
    pub prefix: u8,
    /// true 启用下发，false 停用
    pub enabled: bool,
    /// 启用时该网段已被其它设备占用，管理员确认后置 true 表示抢占
    #[serde(default)]
    pub force: bool,
}
