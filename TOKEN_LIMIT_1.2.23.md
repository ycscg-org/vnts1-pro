# vnts 1.2.23 自动分配虚拟IP起始地址 + token 在线设备数上限

> 注意：其中「token 在线设备数上限」的入口、存储位置与判定口径已在 **1.2.28** 调整，
> 上限不再有独立弹窗，改为并入「token 管理」弹窗、单条上限随 token 记录落盘，详见
> 本目录下的 `TOKEN_LIMIT_IN_MANAGE_1.2.28.md`。本节保留作历史说明；
> `--ip-start` 启动参数部分仍然有效。

## 一句话说明

两项管理能力：一是新增启动参数 `--ip-start`（默认 `100`），自动分配虚拟 IP 从虚拟网段内第
100 个地址起，把低位地址（1-99）留给注册时自带虚拟 IP 的设备；二是网页顶栏新增「token 上限」，
可限制每个组网 token 同时在线的设备数，默认 100、范围 1-255，按 token 单独设置，保存后落盘持久化。

## 自动分配虚拟 IP 起始地址

- 新启动参数 `--ip-start <N>`，默认 `100`，建议取值 `2-254`（类型为 u8，即 0-255）。
- 含义：自动分配从虚拟网段内第 N 个地址开始往后找。默认虚拟网段 `10.26.0.0/24` 时，
  自动分配的地址从 `10.26.0.100` 开始，`10.26.0.2` ~ `10.26.0.99` 留给自带虚拟 IP（`-i`）的设备。
- 传 `0` 或 `1`，或偏移超出网段可用范围时，回退为「从网段最小可用地址开始」，与旧版本行为一致。
- 网关地址与广播地址不会被自动分配。
- 端口、网关等其它参数不变，升级后不需要改启动命令（默认值即 100）。

```
vnts --port 29872 --gateway 10.26.0.1 --netmask 255.255.255.0 --ip-start 100
```

## token 在线设备数上限

- 网页顶栏新增「token 上限」按钮，弹窗内可：
  - 开关「启用在线设备数限制」（默认开启）；
  - 设置默认上限（默认 `100`，允许 `1-255`）；
  - 按 token 单独设置上限，留空表示使用默认上限。
- 语义：同一个组网 token 同时在线的设备数**达到上限**后，新设备注册被拒绝（回 `AddressExhausted`）；
  已经在线的设备重连不占用新名额，不会被踢下线。
- 「系统信息」弹窗中增加「在线设备数上限」一行，显示当前是否启用与默认值。
- 关闭开关 = 不限制任何 token，与旧版本行为一致。

## 落盘文件

程序所在目录下的 `token_limits.yaml`：

```yaml
enabled: true
default: 100
tokens:
  mytoken1: 10
```

- 每次在网页点「保存」都会立即写盘，重启服务端后设置依然生效。
- 文件不存在或解析失败时按默认设置处理（启用、默认 100），不影响服务端启动。
- 超出 1-255 的值会被收敛到边界；token 名会自动去掉首尾空白并去重。

## 新增/变更的接口

| 接口 | 方法 | 说明 |
| --- | --- | --- |
| `/api/token_limit` | POST | 读取上限设置，返回 `{enabled, default, tokens, min, max}` |
| `/api/token_limit_save` | POST | 保存上限设置，请求体 `{enabled, default, tokens}`，落盘并立即生效 |

两个接口都需要登录（与其它管理接口一致，走 `Authorization: Bearer <auth>`）。
`/api/version` 增加 `token_limit` 字段，供「系统信息」弹窗显示。

## 改动清单

| 文件 | 改动 |
| --- | --- |
| `src/core/store/token_limit_store.rs` | 新增：在线设备数上限的读写与落盘 |
| `src/core/store/mod.rs` | 注册 `token_limit_store` 模块 |
| `src/core/store/cache.rs` | `AppCache` 增加 `token_limit_store` 字段并初始化 |
| `src/core/service/server.rs` | `RegisterClientRequest` 增加 `ip_start`；自动分配起点按 `ip_start` 偏移；写锁内按 token 上限拒绝超额注册 |
| `src/main.rs` | 新增启动参数 `--ip-start`（默认 100）；`ConfigInfo` 增加 `ip_start` |
| `src/core/server/web/service/mod.rs` | 新增 `token_limit()` / `token_limit_save()`；`version()` 增加 `token_limit` |
| `src/core/server/web/mod.rs` | 新增 `/api/token_limit`、`/api/token_limit_save` 两条路由 |
| `src/core/server/web/vo/req.rs` | 新增 `TokenLimitSaveReq` |
| `src/core/server/web/vo/res.rs` | 新增 `TokenLimitInfo`；`VersionInfo` 增加 `token_limit` |
| `static/index.html` | 顶栏新增「token 上限」按钮与弹窗 |
| `static/js/vnts.js` | 上限弹窗的读取/渲染/保存；系统信息增加上限显示 |
| `static/css/vnts.css` | 上限弹窗相关样式 |

## 与 1.2.21 / 1.2.22 的关系

- 1.2.21 的子网代理管理（`subnets.yaml`、`/api/subnet_switch`）不受影响。
- 1.2.22 的 token 白名单（`white_tokens.yaml`、`/api/white_token*`）不受影响。
- 三者相互独立：白名单决定「哪些 token 能连」，上限决定「每个 token 能连多少台」，
  `--ip-start` 决定「自动分配的地址从哪开始」。
