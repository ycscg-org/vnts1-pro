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

/// 保存 token 白名单的请求
#[derive(Debug, Serialize, Deserialize)]
pub struct WhiteTokenSaveReq {
    /// 是否启用白名单限制；false 表示不限制任何 token
    #[serde(default)]
    pub enabled: bool,
    /// 允许组网的 token 列表
    #[serde(default)]
    pub tokens: Vec<String>,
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
