> ⚠️ 本文件中关于“客户端重新注册”的结论已被 1.2.17 取代，请以同目录 `1.2.17_DEVICE_REREGISTER_FIX.md` 为准。
> 其中 Web 后台界面改版部分仍然有效。

# VNT 服务端 v1.2.16 改动说明（设备列表修复 + 后台界面重做 + 版本号显示）

本版本共三处改动，建议按下面的顺序各自单独提交。

---

## 一、修复：服务端重启后 web 后台看不到任何设备（重要）

### 现象
服务端（1.2.15）重启后，客户端仍在运行并显示“已连接”，但服务端设备表为空：
web 后台组网里有 token，点进去设备列表却是空的，等于所有客户端都变成了“假在线”。

### 根因
1. 服务端重启后内存里的设备表与密钥表被清空（`AppCache.virtual_network` / `auth_map`）。
2. 客户端在“自认为还在线”时不会重新注册——客户端 `register` 一进来就判断
   `current_device.status.online()`，已在线直接短路返回。
3. 客户端唯一能让自己重新握手的路径，是它的掉线判据：**网关路由 10 秒内没有入站流量**
   （`vnt/src/core/conn.rs` 里 `Idle::new(Duration::from_secs(10), ...)`）。
4. 但这个判据被服务端自己的回包不断清零：客户端每收到一个来自虚拟网关的包，都会在协议
   分派之前刷新该路由的入站时间戳（`server.rs` 的 `update_read_time`）。
5. 而假在线客户端并不安静，它会周期性地发四类包：心跳 `Control/Ping`（约 3 秒）、
   地址探测 `Control/AddrRequest`（约 3/9 秒）、打洞协商 `OtherTurn/PunchRequest`
   （约 6/7 秒）、状态上报 `Service/ClientStatusInfo`（约 10 分钟）。只要其中任意一类
   被服务端应答，10 秒判据就永远触发不了，客户端就一直假在线、永不注册。

### 修法
对**未注册来源**（服务端内存中没有该来源连接上下文）的数据包**一律静默丢弃，一个包都不回**。

- `src/core/service/server.rs` → `handle0`：原来只有 `Control/Ping` 一类被挡，
  现改为所有协议类型统一丢弃，并删除已无用的 `is_control_ping`。
- `src/core/service/server.rs` → `not_context`：地址探测包原来是“未知来源也照答
  `AddrResponse`”，现改为只对已注册来源应答，未注册来源丢弃。

以下流程不受影响，因为都在更前面处理：
- 握手请求 `HandshakeRequest` / `SecretHandshakeRequest`：在解密分支之前处理；
- 注册请求 `RegistrationRequest`：在 `not_context` 中优先处理；
- 地址探测：只对已注册来源应答，也由 `not_context` 处理。

效果：客户端从此收不到任何回包 → 10 秒超时判据正常生效 → 客户端自行重新握手并注册 →
设备列表恢复。全程不改组网协议，旧客户端（含 1.4.1 及更早）同样受益。

---

## 二、Web 后台界面重做（参考 vnts2 形态）

原来是“下拉框选组网 + 拓扑图 + 列表”的简陋页面，现改为 vnts2 风格的
**左侧组网 token 标签 + 右侧该 token 的设备列表**。

### 界面结构
- 顶栏：`VNT 服务端管理后台`、服务端版本徽标、自动刷新开关、系统信息、刷新、生成订阅、退出登录。
- 左栏：组网 token 列表（可过滤），每个 token 后面显示 `在线数 / 总设备数`。
- 右栏：
  - 组网概览卡片：虚拟网关、网段/掩码、在线设备数、服务端公钥；
  - 设备表格：虚拟 IP、名称、设备 ID、客户端版本、在线状态、来源地址、加密情况、
    流量/NAT 类型、最后注册时间、操作（接入 WireGuard / 删除）；
  - 表格空态会提示“客户端尚未在服务端完成注册”，便于区分是协议问题还是真没设备。
- 弹窗：系统信息、WireGuard 接入配置（含二维码）、生成订阅配置。

### 说明
- 每 5 秒自动刷新组网列表与当前组网的设备列表，可在顶栏关闭。
- 除首次进入，不再全量刷新所有组网的设备数，避免定时轮询放大请求量。
- 旧的页面保留为 `static/index-old.html`，可随时回退对照。
- 原有静态资源（jQuery / G6 / qrcode 等）未删除；新页面只额外用到 `qrcode.min.js`。

### 相关文件
- 新增 `static/index.html`（新首页）、`static/css/vnts.css`、`static/js/vnts.js`
- `static/index-old.html`（旧首页原样保留）
- 接口调用与服务端字段严格对齐：`/api/group_list`、`/api/group_info`（`{group}`）、
  `/api/remove_client`（`{group_id, virtual_ip}`）、`/api/subscription`。

---

## 三、服务端版本号显示

- 新增 `GET /api/version` 与 `POST /api/version`（同一个 `VersionInfo`），无需登录即可访问，
  所以**登录页也能显示版本号**。
- 返回字段：`version`（编译时的包版本）、`serial_number`（构建序列号）、`port`（组网数据端口）、
  `web_port`、`gateway`、`netmask`、`broadcast`、`white_token`、`check_finger`。
- 后台顶栏显示 `服务端 v1.2.16 · 序列号 xxx · 数据端口 29872 / Web 29870`，
  点“系统信息”可看到完整运行参数。
- 登录页底部也会显示 `服务端版本 v1.2.16 · 构建序列号 xxx`。

---

## 编译与验证

```bash
# 1. 编译（musl 静态版）
cargo build --release --locked --target x86_64-unknown-linux-musl

# 2. 替换容器里的二进制（保留原有密钥、挂载卷与启动参数）
podman cp target/x86_64-unknown-linux-musl/release/vnts vnts:/usr/bin/vnts
podman restart vnts

# 3. 打开后台
#    http://<服务器IP>:29870/   登录后顶栏应显示 服务端 v1.2.16
```

验证设备列表自愈：

1. 客户端保持运行，重启服务端；
2. 约 10 秒后客户端应自行重新握手注册；
3. 后台对应 token 下应出现该设备，状态为“在线”。

> 注意：客户端侧不需要任何改动。若客户端此前已处于假在线状态，服务端换成 1.2.16 后
> 10 秒内即会自行恢复。
