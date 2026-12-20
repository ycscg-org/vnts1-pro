use crate::core::entity::WireGuardConfig;
use base64::engine::general_purpose;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};

#[derive(Debug, Serialize, Deserialize)]
pub struct WGData {
    pub group_id: String,
    pub virtual_ip: Ipv4Addr,
    pub device_id: String,
    pub name: String,
    pub config: WgConfig,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct WgConfig {
    pub vnts_endpoint: String,
    pub vnts_public_key: String,
    pub vnts_allowed_ips: String,

    pub public_key: String,
    pub private_key: String,
    // 合一起是 Address = ip/prefix
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub persistent_keepalive: u16,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ClientInfo {
    // 设备ID
    pub device_id: String,
    // 客户端版本
    pub version: String,
    // 名称
    pub name: String,
    // 客户端间是否加密
    pub client_secret: bool,
    // 客户端和服务端是否加密
    pub server_secret: bool,
    // 链接服务器的来源地址
    pub address: SocketAddr,
    // 是否在线
    pub online: bool,
    // 分配的ip
    pub virtual_ip: Ipv4Addr,
    pub status_info: Option<ClientStatusInfo>,
    pub last_join_time: String,
    // 该设备上报的子网代理网段，可在界面上启用/停用
    pub out_ips: Vec<SubnetInfo>,
    // 该设备是否已长期离线(超过 3 天)，其网段已不再下发
    pub stale: bool,
    // wg配置
    pub wg_config: Option<WireGuardConfigRes>,
}

/// 客户端上报的子网代理网段
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubnetInfo {
    /// 网络地址
    pub network: Ipv4Addr,
    /// 掩码位数，如 24
    pub prefix: u8,
    /// 形如 192.168.1.0/24
    pub cidr: String,
    /// 当前是否随设备列表下发给其它客户端
    pub enabled: bool,
    /// 是否由管理员手动设置过
    pub manual: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WireGuardConfigRes {
    pub vnts_endpoint: String,
    pub vnts_allowed_ips: String,
    pub group_id: String,
    pub device_id: String,
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub persistent_keepalive: u16,
    pub secret_key: String,
    pub public_key: String,
}
impl From<WireGuardConfig> for WireGuardConfigRes {
    fn from(value: WireGuardConfig) -> Self {
        Self {
            vnts_endpoint: value.vnts_endpoint,
            vnts_allowed_ips: value.vnts_allowed_ips,
            group_id: value.group_id,
            device_id: value.device_id,
            ip: value.ip,
            prefix: value.prefix,
            persistent_keepalive: value.persistent_keepalive,
            secret_key: general_purpose::STANDARD.encode(&value.secret_key),
            public_key: general_purpose::STANDARD.encode(&value.public_key),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ClientStatusInfo {
    pub p2p_list: Vec<Ipv4Addr>,
    pub up_stream: u64,
    pub down_stream: u64,
    pub is_cone: bool,
    pub update_time: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NetworkInfo {
    // 网段
    pub network_ip: Ipv4Addr,
    // 掩码
    pub mask_ip: Ipv4Addr,
    // 网关
    pub gateway_ip: Ipv4Addr,
    // vnts的公钥
    pub vnts_public_key: String,
    // 网段下的客户端列表
    pub clients: Vec<ClientInfo>,
}

impl NetworkInfo {
    pub fn new(
        network_ip: Ipv4Addr,
        mask_ip: Ipv4Addr,
        gateway_ip: Ipv4Addr,
        vnts_public_key: String,
    ) -> Self {
        Self {
            network_ip,
            mask_ip,
            gateway_ip,
            vnts_public_key,
            clients: Default::default(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GroupList {
    pub group_list: Vec<String>,
}

/// web 后台版本与运行参数，供界面顶部显示服务端版本号等信息
#[derive(Debug, Serialize, Deserialize)]
pub struct VersionInfo {
    /// 服务端版本号(编译时的包版本)
    pub version: String,
    /// 构建序列号
    pub serial_number: String,
    /// 组网数据端口(TCP/UDP/WS)
    pub port: u16,
    /// web 后台端口
    pub web_port: u16,
    /// 虚拟网关
    pub gateway: Ipv4Addr,
    /// 子网掩码
    pub netmask: Ipv4Addr,
    /// 广播地址
    pub broadcast: Ipv4Addr,
    /// token 白名单，None 表示不限制
    pub white_token: Option<Vec<String>>,
    /// token 在线设备数上限设置
    pub token_limit: TokenLimitInfo,
    /// 是否开启指纹校验
    pub check_finger: bool,
}

/// token 白名单设置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenInfo {
    /// 是否启用白名单限制
    pub enabled: bool,
    /// 允许组网的 token 列表
    pub tokens: Vec<String>,
}

/// token 在线设备数上限设置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenLimitInfo {
    /// 是否启用数量限制；false 表示不限制任何 token
    pub enabled: bool,
    /// 未单独设置的 token 使用的默认上限
    pub default: u16,
    /// token -> 上限(1-255)
    pub tokens: BTreeMap<String, u16>,
    /// 允许的最小值
    pub min: u16,
    /// 允许的最大值
    pub max: u16,
}

/// 生成的订阅结果：完整客户端配置 + 可直接拉取的订阅链接
#[derive(Debug, Serialize, Deserialize)]
pub struct SubscriptionInfo {
    /// 客户端配置文件内容(YAML)，与客户端的 FileConfig 字段一致
    pub config: String,
    /// 订阅链接，GET 该链接即返回上面的配置内容
    pub url: String,
    /// 服务端数据通道地址(server_address 默认值)
    pub server_address: String,
}
