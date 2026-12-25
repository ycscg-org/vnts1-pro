# 1.2.28 网页后台清理/删除组网 token（踢下线并释放虚拟 IP）

## 背景与目标

此前网页后台只能新增、导入、导出/恢复 token，**已启用的 token 无法删除**；也没有办法只把某个
token 下的设备重新注册一次。

实际场景里，一台设备此前申请并占用了某个固定虚拟 IP 后又下线，这条占用记录仍留在服务端，导致
之后想用同一固定 IP 注册的新设备一直注册失败。要解决这类问题，需要的不是删掉 token，而是
**清掉它的活动状态**：把设备踢下线、释放该 token 已分配的虚拟 IP，让设备重新注册。

1.2.28 在「token 管理」页左侧 token 列表的每个条目右侧加一个入口（×）：点击后弹出对话框，询问
**是否同步删除白名单中的此 token**，提供三个选择。

## 三个选择

| 选择 | 行为 |
| --- | --- |
| **否**（默认，仅清活动状态） | 把该 token 名下设备全部踢下线，并释放该 token 已分配的所有虚拟 IP；白名单记录原样保留、总开关保持不变，设备随后仍可重新注册 |
| **是**（同步删白名单） | 在上面清理之外，同时把该 token 从白名单中删除并立即写盘 |
| **取消** | 返回，不做任何操作和修改 |

- 「释放已分配虚拟 IP」= 清空该组网的设备记录（记录键即已分配的虚拟 IP），设备重新注册时可以
  重新分配、或拿回此前的固定 IP。左侧列表按「活动中的组网」展示，清空后该 token 暂时不显示，
  设备重新注册后即恢复显示；白名单里的记录仍在，可在「token 白名单」弹窗里查看和管理。
- 断开方式沿用既有约定：服务端向设备下发 **Disconnect 错误包**，客户端收到后立即重新握手并重新
  注册。TCP 通道的设备在记录被清掉时其写端一并关闭。
- 选择「是」且白名单总开关处于启用状态时，该 token 已不在列表中，设备重新注册会被拒绝，等于
  「停用并删除了这个 token」。
- 该组网残留的子网人工设置一并清理。

## 服务端改动

| 文件 | 改动 |
| --- | --- |
| `src/core/store/token_store.rs` | `remove(&self, token: &str) -> bool`（删一条记录、删后落盘、返回是否删到）；单测 `remove_token_keeps_switch`（确认删 token 不动总开关） |
| `src/core/store/subnet_store.rs` | `remove_group(&self, group: &str) -> usize`（按组网整组清理子网记录） |
| `src/core/server/web/vo/req.rs` | `WhiteTokenDeleteReq` 增加字段 `sync_white: bool`（`#[serde(default)]`，缺省 false） |
| `src/core/server/web/vo/res.rs` | `WhiteTokenDeleteInfo` 增加 `sync_white`、`in_white` 两个字段 |
| `src/core/server/web/service/mod.rs` | `VntsWebService` 注入 UDP 句柄；`white_token_delete` 仅在 `sync_white` 为真时才删白名单记录，始终清空该组网设备记录（释放虚拟 IP）并下发断开包；`disconnect_packet` 组装断开错误包 |
| `src/core/server/web/mod.rs` | `#[post("/api/white_token_delete")]` 处理函数并注册路由（路径不变）；`web::start` 增加 udp 句柄参数 |
| `src/core/server/mod.rs` | 装配处把 udp 句柄传入 `web::start` |
| `static/index.html` | 新增 `delTokenModal` 对话框（否 / 是 / 取消 三个按钮） |
| `static/js/vnts.js` | 左侧列表 × 改为打开该对话框：`askDeleteToken` / `doDeleteToken` / `cancelDeleteToken`，按选择发送 `sync_white` |
| `static/css/vnts.css` | `.group-item .group-del` 及 hover 样式 |

## 接口

```
POST /api/white_token_delete
请求：{"token":"abc123","sync_white":false}   // sync_white 缺省 false，即只清活动状态
响应：{"code":200,"message":"ok","data":{
  "token":"abc123",
  "sync_white":false,      // 本次是否要求同步删白名单
  "removed_record":false,  // 是否真的从白名单删掉了记录
  "in_white":true,         // 操作后该 token 是否仍在白名单
  "kicked":3,              // 被断开的在线设备数
  "devices":5,             // 该组网设备记录数（含已离线）= 被释放的已分配虚拟 IP 数
  "enabled":true,          // 当前白名单总开关
  "tokens":{ "enabled":true, "tokens":[ ... ] }
}}
```

`token` 为空时服务端返回错误，前端在对话框内提示「操作失败」。

## 前端交互

1. 点击左侧 token 条目右侧的 ×（阻止冒泡，不触发选中该条目）；
2. 弹出「清理组网 token 的活动状态」对话框，写明三种选择，默认焦点在「否」；
3. 点「否」→ 发 `sync_white:false`；点「是」→ 发 `sync_white:true`；点「取消」→ 直接关闭、不发请求；
4. 成功后提示踢下线设备数、释放的虚拟 IP 数、白名单处理结果（保留 / 已同步删除 / 原本不在列表），
   并刷新左侧列表与计数；失败提示留在对话框内。

## 验证要点

- **静态资源在编译时嵌入**：`build.rs` 用 `static_files::resource_dir("./static").build()` 把 `static/`
  整个目录编进二进制，因此改 `static/` 下的文件**必须重新编译**才会生效。
- 编译：`cargo build --release --features web`（web 为可选 feature，默认只开 `normal`）。
- 单测：`cargo test --features web`。
- 功能自测：
  - 建 token → 设备注册上线 → 点 × 选「否」→ 设备掉线并重新注册，白名单里该 token 仍在（开关不变）；
  - 固定 IP 场景：让一台设备占住某固定 IP 后下线，另一台设同一固定 IP 的设备此前注册失败，
    点 × 选「否」后再注册应成功；
  - 点 × 选「是」→ 白名单该 token 消失并落盘；白名单启用状态下该 token 的设备注册失败。
