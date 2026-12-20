# vnts 服务端 1.2.21 —— 子网代理网段的人工管理

在 1.2.19/1.2.20「上报—登记—下发」主链路之上，本版补上三件管理员关心的事：

1. **人工设置落盘**：管理员在网页上对某台设备的某个网段做的启用/停用，会写入
   程序目录下的 `subnets.yaml`，重启服务端后依然生效。未人工干预的网段仍按“先到先得”
   自动判定，不落盘。
2. **撞车启用先确认再抢占**：若某网段正被同组另一台设备代理，管理员点“启用”时服务端先
   返回提示（不改变任何状态），网页弹窗要求确认；确认后把Occupying方该网段停用、本设备启用，
   双方状态都落盘。弹窗点“取消”则不做任何修改。
3. **长期离线设备自动停止下发**：设备连续离线超过 **3 天**（`last_join_time` 起算）后，
   它上报的网段不再随设备列表下发给其它客户端，也不再占用该网段（其它设备可接管）。
   设备重新上线并再次注册后，恢复与其人工设置一致的状态。

## 界面

设备列表新增“子网网段”一列，每个网段是一个可点击的标签：

- 蓝色 = 正在下发（点击停用）；灰色 = 已停用（点击启用）。
- 鼠标悬停提示该网段是“人工设置”还是“自动判定”；设备已长期离线时额外提示“网段不再下发”。

## Web 接口

```
POST /api/subnet_switch
{
  "group": "<组网 token>",
  "virtual_ip": "10.26.0.5",
  "network": "192.168.5.0",
  "prefix": 24,
  "enabled": true,
  "force": false
}
```

- `force=false`：若网段被其它设备占用，返回 `code=400` 与提示文案，不改状态。
- `force=true`：管理员已确认，执行抢占。
- 变更后服务端纪元号自增，在线客户端下一次心跳即拉到新路由，**无需重启或重连客户端**。

## 改动文件

| 文件 | 修改 |
| --- | --- |
| `src/core/entity/mod.rs` | 新增 `OutIpEntry`（网段+`enabled`+`manual`）；`out_ips` 由 `(u32,u32)` 改为 `Vec<OutIpEntry>`；新增 `is_out_ip_stale()` 与 3 天阈值 |
| `src/core/store/subnet_store.rs` | 新增：人工设置的读写与 `subnets.yaml` 落盘 |
| `src/core/store/{mod,cache}.rs` | 注册 `subnet_store` 模块并在 `AppCache` 中初始化 |
| `src/core/service/server.rs` | `generate_ip()` 改为“人工设置优先、否则自动查重”，登记带状态；仅下发 `enabled` 网段；长期离线设备不占用网段 |
| `src/core/server/web/{mod,vo/req,vo/res}.rs` | 新增 `POST /api/subnet_switch`；返回中每台设备带 `out_ips` 与 `stale` |
| `src/core/server/web/service/mod.rs` | 实现 `subnet_switch()`：人工设置落盘、撞车确认/抢占、纪元号自增 |
| `static/index.html`、`static/js/vnts.js` | 设备列表新增“子网网段”列与启用/停用交互（含撞车确认弹窗） |
| `Cargo.toml`、`Cargo.lock` | 版本 1.2.20 → 1.2.21 |

## 编译与升级

```bash
cd ~/vnts1-pro && tar xzf vnts-1.2.21-subnet-manage-source.tar.gz
cargo build --release --features ring-cipher,web --target x86_64-unknown-linux-musl
# 也可以带 --locked，包内 Cargo.lock 已同步到 1.2.21
cargo build --release --features ring-cipher,web --locked --target x86_64-unknown-linux-musl
```

## 兼容性

协议未做破坏性改动，1.2.19 / 1.2.20 / 1.2.21 与新旧客户端都能互通；人工管理只在
1.2.21 服务端的网页上可见，旧客户端不影响其生效。
