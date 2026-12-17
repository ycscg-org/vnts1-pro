# vnts 服务端 1.2.18 —— 保留新 web 后台与服务端版本号，回退全部重连改动

## 这版是什么

自动重连已经由客户端 `vnt-web` 的连接看门狗解决，因此服务端侧为了"促使客户端重新注册"
所做的改动全部撤销，服务端回到 1.2.13 的组网逻辑，只保留两样东西：

- **保留**：参考 vnts2 重做的新 web 后台。
- **保留**：服务端版本号显示。
- **回退**：1.2.14 / 1.2.15 / 1.2.16 / 1.2.17 里所有与重连、重新注册相关的改动。

## 回退了什么

只有 `src/core/service/server.rs` 一个文件，恢复到 **1.2.13** 的内容（794 行），即删除了：

- 1.2.14：心跳/地址探测相关的挡包处理；
- 1.2.15：针对心跳与地址探测的重新注册补丁；
- 1.2.16：对未注册来源"一律静默丢弃"的处理（含 `is_control_ping`）；
- 1.2.17：未注册来源按"有无密钥"回 `NoKey` / `Disconnect` 的分层回包。

核对方式：

```bash
diff <(git show v1.2.13:src/core/service/server.rs) src/core/service/server.rs
```

现在服务端对未注册来源的处理，完全回到 1.2.13 的原始行为，组网协议未做任何改动。

## 保留了什么

**web 后台（参考 vnts2 形态）**：

- `src/core/server/web/mod.rs`：新增 `/api/version`（GET/POST），并把该路径加入免登录白名单。
- `src/core/server/web/service/mod.rs`：`VntsWebService` 增加 `web_port` 字段与 `version()` 方法。
- `src/core/server/web/vo/res.rs`：新增 `VersionInfo` 结构体。
- `static/index.html`：新后台主页面——左栏是组网 token 标签列表（可过滤，标注"在线数/总设备数"），
  右栏是选中 token 的组网概览与设备列表（虚拟 IP、名称、设备 ID、客户端版本、在线状态、
  来源地址、加密情况、流量、NAT 类型、最后注册时间；操作列支持删除客户端与打开 WireGuard 接入配置）。
- `static/js/vnts.js`、`static/css/vnts.css`：新后台脚本与样式。
- `static/login.html`：登录页底部显示服务端版本与构建序列号。
- `static/index-old.html`：旧后台页面留档，可随时回退对照。

**服务端版本号显示**（三处）：

- 顶栏版本徽标：`服务端 v1.2.18 · 序列号 xxx · 数据端口 / Web 端口`。
- "系统信息"弹窗：版本、序列号、组网端口、Web 端口、虚拟网关、掩码、广播地址、指纹校验、token 白名单。
- 登录页底部：`服务端版本 v1.2.18 · 构建序列号 xxx`。

**订阅配置生成**：`SUBSCRIPTION_CHANGE.md` 描述的订阅功能保持不变。

## 版本号

`Cargo.toml` 的 `version` 为 **1.2.18**（`VNT_VERSION`、构建序列号均由编译期取得，
会在后台自动显示为新值）。

## 编译

```bash
cd ~/vnts1-pro
cargo build --release --features ring-cipher,web --target x86_64-unknown-linux-musl
```

- 必须带 `--features web`，否则编出来的二进制没有 web 后台（`-W` 参数也不会存在）。
- 首次编译**不要加 `--locked`**（包内 `Cargo.lock` 的根包版本与 `Cargo.toml` 不一致，
  需要 cargo 自动同步一次），之后可以再加 `--locked`。

替换二进制并重启容器（保留原有密钥、挂载卷与启动参数）：

```bash
podman cp target/x86_64-unknown-linux-musl/release/vnts vnts:/usr/bin/vnts
podman restart vnts
```

## 与客户端的分工

- 服务端不再有任何"主动让客户端重新注册"的逻辑，服务端重启后能否自动恢复设备列表，
  由客户端 `vnt-web` 1.4.6+ 的连接看门狗负责（长时间"连接中"自动重启 `vnt-cli`）。
- 因此建议服务端用本版（1.2.18）+ 客户端 `vnt-web` 看门狗版本（1.4.6/1.4.7）配套使用。

## 验证

1. 打开 `http://<服务器IP>:29870/`，顶栏应显示 `服务端 v1.2.18`。
2. 登录后左侧应列出组网 token 标签，点入可见设备列表；无设备时显示"客户端尚未在服务端完成注册"。
3. 重启服务端后，客户端 `vnt-web` 看门狗会在阈值时间后自动重启 `vnt-cli`，设备重新出现在列表中。
