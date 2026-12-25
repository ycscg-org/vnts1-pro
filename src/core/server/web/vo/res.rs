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

/// token 管理中的单条记录
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenItem {
    /// 组网 token
    pub token: String,
    /// 有效期(天)；0 表示永久有效
    pub valid_days: u16,
    /// 启用日期(YYYY-MM-DD)：首次注册成功当天由服务端写入，为空表示尚未启用
    pub activate_date: Option<String>,
    /// 到期日(YYYY-MM-DD)：永久有效或尚未启用时为 null
    pub expire_date: Option<String>,
    /// 是否已过期
    pub expired: bool,
    /// 是否允许中继；关闭后只是不再代为转发客户端间的数据流量，注册与组网信息照常提供
    pub relay: bool,
    /// 该 token 自己的在线设备数量限制；null 表示未单独设置(按缺省值 255)
    pub max_online: Option<u16>,
}

/// token 管理设置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenInfo {
    /// 是否启用白名单限制
    pub enabled: bool,
    /// token 列表
    pub tokens: Vec<WhiteTokenItem>,
    /// 是否启用在线设备数限制
    pub limit_enabled: bool,
    /// 系统级单 token 在线设备数上限：作用于所有 token
    pub limit_system: u16,
    /// 单条上限允许的最小值
    pub limit_min: u16,
    /// 单条上限允许的最大值
    pub limit_max: u16,
}

/// 批量导入 / 恢复的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenImportInfo {
    /// 新增的 token 数（导入）/ 备份里原本不在列表的 token 数（恢复）
    pub imported: usize,
    /// 覆盖更新的 token 数：导入恒为 0（导入不改动已有 token）；
    /// 恢复时为原本已在列表、被备份数据覆盖的 token 数
    pub updated: usize,
    /// 解析时被跳过的条目数
    pub skipped: usize,
    /// 操作后的 token 总数
    pub total: usize,
    /// 操作后的完整设置
    pub tokens: WhiteTokenInfo,
}

/// 导出 token 备份的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenExportInfo {
    /// 备份文件内容（YAML，可直接保存成文件）
    pub content: String,
    /// 建议的文件名
    pub filename: String,
    /// 当前白名单总开关（备份内容里同样记着，但恢复时以现场开关为准）
    pub enabled: bool,
    /// 导出的 token 条数
    pub total: usize,
}

/// 清理组网 token 活动状态的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhiteTokenDeleteInfo {
    /// 被清理活动状态的组网 token
    pub token: String,
    /// 本次是否要求同步删除白名单记录（请求里的 sync_white）
    pub sync_white: bool,
    /// 是否确实从白名单列表中删掉了记录（仅 sync_white 且原本在列表时为 true）
    pub removed_record: bool,
    /// 该 token 操作后是否仍在白名单列表中
    pub in_white: bool,
    /// 被断开的在线设备数
    pub kicked: usize,
    /// 该组网原来的设备记录数（含已离线），即被释放的已分配虚拟 IP 数
    pub devices: usize,
    /// 当前白名单总开关：启用且该 token 已不在列表时，设备无法再注册
    pub enabled: bool,
    /// 操作后的白名单设置
    pub tokens: WhiteTokenInfo,
}

/// token 在线设备数上限设置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenLimitInfo {
    /// 是否启用数量限制；false 表示不限制任何 token
    pub enabled: bool,
    /// 系统级单 token 在线设备数上限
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
