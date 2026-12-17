# vnts 1.2.13 订阅配置功能说明（改造版）

在 vnts 1.2.12 的基础上增加「生成订阅配置」功能。改动全部集中在 Web 管理端，
**不涉及任何组网协议**，旧版本客户端可照常连接。

## 改动清单

- `Cargo.toml`
  - 版本 `1.2.12` -> `1.2.13`
  - 新增依赖 `serde_yaml = "0.9"`（用于生成 YAML 配置）
- `src/core/server/web/mod.rs`
  - 新增路由 `POST /api/subscription`（需登录）：生成订阅
  - 新增路由 `GET /sub/{payload}`（无需登录）：按链接返回配置内容
- `src/core/server/web/vo/req.rs`
  - 新增 `SubscriptionReq`（生成订阅的入参，字段与客户端 FileConfig 一致）
- `src/core/server/web/vo/res.rs`
  - 新增 `SubscriptionInfo`（返回：配置内容 + 订阅链接 + 默认服务端地址）
- `src/core/server/web/service/mod.rs`
  - 新增 `ClientFileConfig` 与 `gen_subscription`，生成完整客户端配置
- `static/index.html`、`static/js/api-post.js`
  - 新增「生成订阅配置」按钮与弹窗

## 编译

```bash
cargo build --release --features web
```

> 首次编译会因新增 `serde_yaml` 依赖刷新 Cargo.lock，联网拉取一次即可。

## 使用

1. 打开 Web 管理端（默认 `http://<服务器ip>:29870`，账号密码默认 `admin/admin`）
2. 点右上角「生成订阅配置」
3. 填写组网 token 等参数，点「生成」
4. 得到两样东西：
   - **订阅链接**：形如 `http://<host>:29870/sub/<base64>`，浏览器直接打开即返回一份客户端配置
   - **配置内容**：与客户端 `config.yaml` 字段一致的完整配置

## 与客户端配合

- **现有客户端**：把「配置内容」保存为 `config.yaml`，用 `-f` 指定，行为与手工配置完全一致。
- **后续支持订阅的客户端**：只需保存「订阅链接」，由客户端拉取链接得到配置。

## 兼容性说明

- 未改动注册、握手、加密、转发等任何组网逻辑，旧客户端不受影响。
- 订阅功能是可选旁路：不启用 web、或不使用订阅时，服务端行为与 1.2.12 一致。
- `/sub/...` 链接本身即访问凭据（配置被 base64 编码进链接），不额外做鉴权；
  `POST /api/subscription` 仍受 Web 登录保护。
