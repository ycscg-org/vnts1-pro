# vnts 1.2.22 token 白名单（网页可管理、落盘持久化）

## 一句话说明

把网页顶部原来的“生成订阅”按钮换成了“token 白名单”：管理员在网页上增删允许组网的 token，
保存后立即生效并写入服务端程序目录，重启服务端依然有效。

## 功能与语义

- **开关**：`启用白名单限制`。关闭（默认）= 不限制，任何 token 都能组网，与旧行为一致；
  开启 = 只有白名单内的 token 能完成注册，其余客户端注册被拒（回 `TokenError`）。
- **白名单列表**：网页上添加/移除 token，点击“保存”后一次性提交并落盘。
- **当前组网 token**：弹窗内直接列出服务端当前已知的组网 token，点一下即可加入白名单，
  不用手抄 token。
- 白名单为空的说明：开启开关但列表为空时，等于拒绝所有 token 组网；如需不限制请把开关关掉。

## 落盘文件

程序所在目录下的 `white_tokens.yaml`：

```yaml
enabled: true
tokens:
- mytoken1
- mytoken2
```

- 保存时自动去掉首尾空白、排序、去重。
- 文件不存在或解析失败时按“不限制”处理，不影响服务端启动。
- 首次运行且启动参数带了 `--white-token`（可多次）时，用它初始化该文件；
  之后一律以网页上的设置为准，`--white-token` 只是首次的初始值。

> `--white-token` 参数保留可用，方便容器/脚本一次性初始化；日常维护建议直接用网页。

## 新增/变更的接口

| 接口 | 方法 | 说明 |
| --- | --- | --- |
| `/api/white_token` | POST | 读取当前白名单设置，返回 `{enabled, tokens}` |
| `/api/white_token_save` | POST | 保存白名单设置，请求体 `{enabled, tokens}`，落盘并立即生效 |

两个接口都需要登录（与其它管理接口一致，走 `Authorization: Bearer <auth>`）。

`/api/version` 返回的 `white_token` 字段改为反映网页上的设置：未启用限制时为 `null`，
启用时为 token 数组，供“系统信息”弹窗显示。

## 改动清单

| 文件 | 改动 |
| --- | --- |
| `src/core/store/token_store.rs` | 新增：白名单读写与落盘 |
| `src/core/store/mod.rs` | 注册 `token_store` 模块 |
| `src/core/store/cache.rs` | `AppCache` 增加 `token_store` 字段并初始化 |
| `src/core/service/server.rs` | 注册校验改从运行期白名单读取，保存后立即生效 |
| `src/core/server/web/service/mod.rs` | 新增 `white_token()` / `white_token_save()`；`version()` 白名单改读 store |
| `src/core/server/web/mod.rs` | 新增 `/api/white_token`、`/api/white_token_save` 两条路由 |
| `src/core/server/web/vo/req.rs` | 新增 `WhiteTokenSaveReq` |
| `src/core/server/web/vo/res.rs` | 新增 `WhiteTokenInfo` |
| `src/main.rs` | 删除 `ConfigInfo.white_token`；首次运行用 `--white-token` 初始化白名单文件 |
| `static/index.html` | 顶栏“生成订阅”按钮改为“token 白名单”，新增白名单弹窗，移除订阅弹窗 |
| `static/js/vnts.js` | 移除订阅生成逻辑，新增白名单读取/编辑/保存逻辑 |
| `static/css/vnts.css` | 新增白名单标签、开关等样式 |

## 兼容性

- 协议未做任何改动，新服务端与旧/新客户端互通不受影响。
- 此前用 `--white-token` 的部署方式继续有效（首次初始化用）。
- 生成订阅的接口 `/api/subscription` 与 `/sub/{payload}` 保留，仍可被其它脚本调用，
  只是网页上不再有入口。
