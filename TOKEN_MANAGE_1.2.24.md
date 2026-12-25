# vnts 1.2.24 token 管理（有效期 / 启用日期 / 中继开关 / 批量导入）

## 一句话说明

在 1.2.22 的 token 白名单、1.2.23 的在线设备数上限之上，把网页后台的「token 白名单」升级为
「token 管理」：每条 token 都能单独设**有效期(天)**、自动记**启用日期**、设**是否允许中继**，
并支持**上传 YAML/CSV 文件批量导入**。落盘仍是一个文件（`white_tokens.yaml`），旧格式照常读取。

## 三条口径

| 项目 | 记法 / 做法 |
| --- | --- |
| 有效期与启用日期 | 有效期按**天数**记；启用日期**从首次注册起算**，即该 token 第一次注册成功当天由服务端自动写入，管理员不用手填 |
| 关闭中继 | 服务端**丢弃**该 token 的客户端间转发数据（注册、拉取设备列表等组网信息照常提供）；其在线设备**不受影响、不会被断开** |
| 批量导入 | 网页**上传 YAML/CSV 文件**，解析后与现有列表合并 |
| 移除 token | 点列表里的 `×` 会**先弹确认框**；确认后仅从本地列表移除，仍需点「保存」才写入服务端生效 |

## 有效期怎么算

- 列表里填「有效期天数」，填 `0` 表示永久有效。
- 该 token 第一次注册成功的那天记作**启用日期**；含启用当天共「有效期天数」天可用，
  即**到期日 = 启用日期 + 有效期天数 - 1**。
- 今天 > 到期日 → 该 token 的注册请求被拒绝（与不在白名单一样回 `TokenError`），
  服务端日志会打印有效期、启用日期与到期日，便于排查。
- 永久有效的 token 不写启用日期、也不会过期；把有效期从 `0` 改成非 `0` 时，从改后第一次注册那天起算。
- 网页列表会显示启用日期与到期日，已过期的行标红。

## 中继开关怎么生效

- 每条 token 有「中继」开关，默认开启；开启时行为与之前完全一致。
- 关闭后（保存或导入时由开转关，立即生效）：
  - 服务端**丢弃**该 token 的转发数据：①客户端之间点对点直连路径（含其中转发的单播与广播）；
    ②经虚拟网关中转的路径（`IpTurn`：广播、wg 数据等）。
  - 只丢弃上面这两类**数据转发**；设备注册、拉取设备列表、心跳、p2p 打洞等组网信息**照常提供**，
    该 token 的在线设备**保持在线、不会被断开**（关闭中继不再触发任何踢设备动作）。
- 关闭状态是持久的：设备重连后转发数据依旧被丢弃，直到把中继重新打开。

## 批量导入的文件格式

YAML 两种写法都认，纯列表：

```yaml
- token-a
- token-b
```

整份配置（与落盘文件同构）：

```yaml
enabled: true
tokens:
- token: token-a
  valid_days: 30
  relay: true
- token: token-b
  valid_days: 0
  relay: false
```

CSV 每行 `token[,有效期天数[,是否中继]]`，可带表头：

```csv
token,有效期天数,是否中继
token-a,30,1
token-b,,否
```

- 是否中继：`0/false/no/off/否/关闭/禁止` 视为**不允许**，其余（含留空）视为允许。
- 有效期留空或 `0` 表示永久。
- 导入与现有列表**合并**：已存在的 token 只更新有效期与中继，**启用日期保留**；新 token 追加。
- 表头行（首行首列为 `token`/`卡密`/`卡号`/`密钥`）、空行、`#` 注释行自动跳过；
  解析不了的行计入「跳过」数并在界面上提示。
- 导入时页面上的「启用白名单限制」勾选状态一并生效。

## 新增/变更的接口

| 接口 | 方法 | 说明 |
| --- | --- | --- |
| `/api/white_token` | POST | 读取设置，返回 `{enabled, tokens:[{token, valid_days, activate_date, expire_date, expired, relay}]}` |
| `/api/white_token_save` | POST | 保存设置，请求体 `{enabled, tokens:[{token, valid_days, relay}]}`；关闭中继的 token 只停止数据转发，其在线设备保持在线 |
| `/api/white_token_import` | POST | 批量导入，请求体 `{content, format, enabled}`，返回 `{imported, updated, skipped, total, tokens}` |

三个接口都需要登录（`Authorization: Bearer <auth>`），与其它管理接口一致。

## 改动清单

| 文件 | 改动 |
| --- | --- |
| `src/core/store/token_store.rs` | 新增记录结构 `TokenRecord`（token / valid_days / activate_date / relay）；兼容旧的纯字符串列表；有效期校验、首次注册写启用日期、中继查询、YAML 与 CSV 解析 |
| `src/core/service/server.rs` | 注册时校验有效期；**注册成功后写入启用日期**（首次注册起算）；网关侧转发路径（`IpTurn`）与广播转发前判断中继开关 |
| `src/core/service/client.rs` | 客户端间转发通道判断中继开关，关闭时仅丢弃 IP 数据（`IpTurn`）；打洞协商（`OtherTurn`）照常转发 |
| `src/core/server/web/service/mod.rs` | `white_token` / `white_token_save` 改用记录结构；新增 `white_token_import`；保存与导入立即生效（关闭中继不再断开在线设备） |
| `src/core/server/web/mod.rs` | 新增路由 `/api/white_token_import` |
| `src/core/server/web/vo/req.rs`、`vo/res.rs` | 新增 token 记录、导入请求与导入结果结构 |
| `static/index.html`、`static/js/vnts.js` | 「token 白名单」按钮与弹窗升级为「token 管理」：有效期、启用日期、中继开关、批量导入 |

## 与 1.2.21 / 1.2.22 / 1.2.23 的关系

- 1.2.21 的子网代理管理（`subnets.yaml`、`/api/subnet_switch`）不受影响。
- 1.2.22 白名单「哪些 token 能连」、1.2.23 在线设备数上限「每个 token 能连多少台」语义不变；
  本版只是把白名单升级成带有效期与中继的记录，旧 `white_tokens.yaml`（`tokens: [a, b]`）照常读取，
  等价于「永久有效、允许中继、尚未启用」。
- 四项互相独立：白名单决定能连的 token、有效期决定能连多久、中继决定能不能走服务端转发、
  上限决定每个 token 能连多少台；`--ip-start` 决定自动分配虚拟 IP 的起点。

## 编译

```bash
cargo build --release --features web
```

## 升级提醒

- `white_tokens.yaml` 会写成新格式（多行记录）。若要回退到 1.2.22，请在升级前备份该文件：
  旧版本读到新格式会按「解析失败 → 不限制」处理。
- 本版不涉及组网协议，客户端（vnt-cli）无需升级。
