# vnts 1.2.28 在线设备数上限并入「token 管理」（两级独立、不联动）

## 一句话说明

把「每个 token 在线设备数上限」并入「token 管理」弹窗，与白名单开关、系统级上限放在同一层，
每条 token 自己的上限与有效期、启用日期、到期日、中继开关在同一行维护。
本轮改为**两级上限相互独立、互不联动**：系统级单 token 上限与各 token 自己的上限各自设置、
各自校验（默认均为 255、均可修改），设备注册时先判系统级、再判该 token 自己的上限，任一超限即拒绝。
因此备份、恢复，甚至把导出的 token 数据换到另一台服务端，都不必处理两级限制之间的联动。

本文件取代 `TOKEN_LIMIT_1.2.23.md` 的独立入口方案，也取代本文件早前「单条不得超过总体默认、改默认后同步」的联动口径。

到期日口径另有一处修正：到期日改为**启用日期 + 有效期天数**（最后可用日），该日当天仍可注册、到该日 24:00（次日 0 点）才失效；
判定由「到达到期日即算过期」改为「过了到期日才过期」，因此 1 天卡在启用当天与次日都能用。

## 入口与界面的变化

- 顶栏「token 上限」按钮及其独立弹窗**已删除**，入口并入「token 管理」弹窗。
- 「token 管理」弹窗内「总体设置」一行包含：
  - 启用白名单限制（位置不变）；
  - 启用在线设备数限制（总开关）；
  - **系统级单 token 设备上限**（默认 `255`，允许 `1-255`）。
- token 列表每行包含：
  - 有效期（天）、允许中继；
  - **该 token 自己的设备数量限制**输入框，**留空即按 255 执行**，可填 `1-255`；
  - 启用日期与到期日（本次改为可见）。
- 「系统信息」弹窗中的在线设备数上限一行保留，由 `/api/version` 的 `token_limit` 字段提供。

## 取值与校验口径

- 系统级上限与每条 token 自己的上限，取值范围都是 `1-255`，默认均为 `255`。
- **两级不联动**：保存时各自只校验自己的范围，不做跨级比较；改系统级上限不会改动各 token 自己的设置，
  也不会把某条 token 的上限自动改成「跟随默认」。
- 任一值越界（小于 1 或大于 255）即**拒绝保存并提示**，整个请求不做任何改动、不落盘，例如：
  `系统级单 token 设备上限需要填写 1-255 之间的整数`、
  `token「xxx」的设备数量限制需要填写 1-255 之间的整数`。
- 注册判定为两次独立判断：该 token 原有的在线设备数（不含本次申请的设备）
  **先与系统级上限比较**，达到或超过即拒绝（回 `AddressExhausted`，日志写明「系统级上限」）；
  **再与该 token 自己的上限比较**，达到或超过同样拒绝（日志写明「该 token 自己的上限」）。
  已在线的设备重连不占新名额、不会被踢下线。
- 关闭「启用在线设备数限制」= 不限制任何 token（两级判断都跳过）。

## 启用日期与到期日的口径（本次修正为「到期日 24 点才失效」）

- 到期日 = **启用日期 + 有效期天数**，表示**最后可用日**：**该日当天仍可注册**，到该日 24:00（即次日 0 点）才失效。
  例：1 天有效期、`12-23` 启用 → 到期 `12-24`，`12-23` 与 `12-24` 都能正常使用，`12-25` 起才失效；30 天有效期、`12-01` 启用 → 到期 `12-31`。
- 判定由「到达到期日即算过期」（`今天 >= 到期日`）改为「**过了到期日才过期**」（`今天 > 到期日`）。
  这样昨天启用 1 天卡，今天（到期日当天）不会显示成已过期，契合「有效期不足 1 天按 1 天算」的宽口径。
- 代价是宽出一日：有效期 N 天实际覆盖「启用日至到期日」共 N+1 个日历日（1 天卡跨 2 天、365 天卡跨 366 天）。
  若想回到严格 N 天（到期日 = 启用日 + N − 1），把 `expired()` 的比较改回 `>=` 即可。
- 启用日期（`activate_date`）由服务端在该 token **首次注册成功当天**自动写入，页面不提交该字段。
- **一旦生成即固定不变**：保存时只沿用、不覆盖。把有效期改成 `0`（永久）**不再清除启用日期**，
  再改回任意非 0 天数时，仍按原启用日期重新算出到期日（例如原启用 `2026-01-01`、改为 30 天后到期日为 `2026-01-31`）。
- 要更换启用日期，只有先**删除该 token 并保存**，再添加同名 token —— 新记录的启用日期为空，
  待其下次注册成功时重新生成。
- 修正前的行为：把有效期改为 `0` 会把启用日期一并清掉并落盘，此后无论怎么改有效期都再也补不回来。
- 导入与恢复携带的启用日期照旧保留（备份文件里的值优先，不被现场值替换）。

## 存储与判定

- 各 token 自己的上限随 token 记录写入 `white_tokens.yaml`，字段 `max_online`：
  缺省（`null`）表示未单独设置，按缺省值 `255` 执行。
- `token_limits.yaml` 只保留总开关与系统级上限（默认 255）：

```yaml
enabled: true
default: 255
```

- `white_tokens.yaml` 每条记录的结构：

```yaml
enabled: false
tokens:
  - token: mytoken1
    valid_days: 30
    activate_date: "2025-01-01"
    relay: true
    max_online: 10
```

- `token_limits.yaml` 里旧版的 `tokens:` 单条设置仍会被**兼容读取**
  （仅作兜底：token 记录里没有 `max_online` 时才采用）；网页保存一次后该字段被清空，即完成迁移。
- 判定收敛到 `AppCache` 的两个方法：`system_online_limit()`（系统级，取自 `token_limits.yaml`）、
  `token_online_limit(token)`（该 token 自己，来源为「记录里的 `max_online` → 旧版兜底 → 缺省 255」）。
  两者互不封顶。
- 文件不存在或解析失败时按默认处理（启用、系统级 255），不影响服务端启动。

## 新增/变更的接口

| 接口 | 方法 | 说明 |
| --- | --- | --- |
| `/api/white_token` | POST | 读取 token 管理设置；返回 `limit_enabled`、`limit_system`、`limit_min`、`limit_max`，每条 token 带 `max_online` |
| `/api/white_token_save` | POST | 保存 token 管理设置；请求体含 `limit_enabled`、`limit_system`，每条 token 带 `max_online`；越界即返回错误提示、不落盘 |
| `/api/white_token_export` | POST | 导出整份 `white_tokens.yaml`（含每条上限），可直接带到另一台服务端 |
| `/api/white_token_restore` | POST | 用备份整体覆盖 token 列表（白名单总开关不变），两级上限无需联动处理 |
| `/api/token_limit` | POST | 旧接口，保留兼容，仍读 `token_limits.yaml` |
| `/api/token_limit_save` | POST | 旧接口，保留兼容，仍可写旧字段（作为兜底；网页保存会清空该字段） |

`/api/white_token_save` 的请求体：

```json
{
  "enabled": false,
  "tokens": [
    {"token": "mytoken1", "valid_days": 30, "relay": true, "max_online": 10},
    {"token": "mytoken2", "valid_days": 0, "relay": false, "max_online": null}
  ],
  "limit_enabled": true,
  "limit_system": 255
}
```

`max_online` 为 `null` 或缺省表示按缺省值 255 执行。所有接口都需要登录（`Authorization: Bearer <auth>`）。

## 改动清单

| 文件 | 改动 |
| --- | --- |
| `src/core/store/token_store.rs` | `TokenRecord.max_online: Option<u16>`（该 token 自己的上限，缺省按 255）；`max_online_of()`；`expire_date()` = 启用日 + 有效期天数（最后可用日）、`expired()` 改为**过了到期日才过期**（到期日当天仍有效） |
| `src/core/store/token_limit_store.rs` | `LIMIT_DEFAULT` 由 100 改为 255；只保留「总开关 + 系统级上限」，`tokens` 降级为旧版兼容兜底 |
| `src/core/store/cache.rs` | 新增 `system_online_limit()` 与 `token_online_limit(token)`，两级互不封顶 |
| `src/core/service/server.rs` | 注册判定改为先判系统级、再判该 token 自己的上限，任一超限即拒 |
| `src/core/server/web/vo/req.rs` | `WhiteTokenSaveItem.max_online`；`WhiteTokenSaveReq.limit_enabled`、`limit_system` |
| `src/core/server/web/vo/res.rs` | `WhiteTokenItem.max_online`；`WhiteTokenInfo.limit_enabled`、`limit_system`、`limit_min`、`limit_max` |
| `src/core/server/web/service/mod.rs` | `token_item` 输出该 token 自己的上限；`white_token_save` 各自校验范围、不做跨级比较 |
| `src/core/server/web/mod.rs` | `white_token_save` 路由按 `Result` 返回成功/失败响应 |
| `static/index.html` | 删除顶栏「token 上限」按钮与独立弹窗；「总体设置」行改为「系统级单 token 设备上限」；列表「设备上限」默认 255；本轮：删除解释性说明段、按钮改名、备份/恢复/导入布局调整、新增 token 搜索框 |
| `static/js/vnts.js` | 总体设置与单条上限的渲染、保存；**去掉跨级校验与「跟随默认」联动**；启用日期与到期日一并显示；本轮：系统信息页移除 token 白名单一行；token 列表按关键字过滤 |
| `static/css/vnts.css` | 总体设置行相关样式；本轮：搜索行与列表条数统计样式 |

## 与 1.2.21 / 1.2.22 / 1.2.23 的关系

- 1.2.21 子网代理管理（`subnets.yaml`、`/api/subnet_switch`）、1.2.22 token 白名单记录、
  1.2.23 的 `--ip-start` 启动参数均不受影响。
- 白名单决定「哪些 token 能连」，在线设备数限制决定「每个 token 能连多少台」，
  `--ip-start` 决定「自动分配的地址从哪开始」，三者相互独立。

## 生效方式

- 在「token 管理」弹窗点保存即立即写盘（`white_tokens.yaml` 与 `token_limits.yaml`）、立即生效，
  重启服务端后设置依然生效。
- 前端对两级上限各自做范围校验（`1-255`），越界时提示且不提交；不再做「单条不得超过系统级」的校验。
- 备份文件（`white_tokens.yaml`）本身已带每条上限，恢复到另一台服务端后两级上限各自生效，无需人工对齐。

## 页面时间显示（北京时间）

- 设备列表的「最后注册时间」以及状态更新时间，原先按服务端本地时区（`DateTime<Local>`）直接格式化，
  当服务端系统时区不是 UTC+8 时，显示会与北京时间存在偏差。
- 现改为固定按北京时间（UTC+8）渲染：新增 `fmt_beijing()`，先把时间戳转换到 `+08:00` 偏移再格式化，
  页面显示不再受服务端系统时区设置影响。
- 存储侧保留原有本地时间戳不变，本次只调整页面呈现，改动集中在 `src/core/server/web/service/mod.rs`。
- token 白名单里的「启用日期 / 到期日」是日期型字段，按其生成时所在服务端的本地日期计算，
  未纳入本次调整；如需统一口径可另行处理。

## 界面精简与 token 搜索（本次）

- 「系统信息」弹窗**移除 token 白名单一行**：`white_token` 列表不再逐条显示（token 较多时会拉出很长一串），
  token 相关设置统一到「token 管理」弹窗查看；同页「在线设备数上限」一行保留。
- 「token 管理」弹窗**删除四段解释性说明**（白名单与有效期口径、两级上限说明、备份/恢复说明、导入说明），
  只保留控件与名称，界面更清爽。
- 按钮改名：`导出备份` → **备份Token数据**；`恢复` → **恢复Token数据**；`导入` → **批量导入Token**；`添加` → **手动增加Token**。
- 布局调整：**备份Token数据**与标题「备份与恢复」同一行、靠右；**恢复Token数据**、**批量导入Token**
  各自与其文件选择框同一行（两行分别对应「恢复」与「导入」两个功能）。
- 新增 **token 搜索框**，与「手动增加Token」同一行、位于左侧：输入即实时过滤列表，
  支持前缀与包含匹配并忽略大小写（输入 `YF` 显示全部 `YF` 开头的 token，输入完整 token 可定位该条查看或修改）。
- 搜索只影响**显示**：保存时仍提交全部 token（含未显示的），不会因搜索而漏写；清空搜索框即恢复显示全部。
- 列表上方显示条数统计：未搜索为「共 N 条」，搜索时为「匹配 M / 共 N 条」，无匹配时提示「没有匹配的 token」。
- 本轮只动前端三个静态文件（`static/index.html`、`static/js/vnts.js`、`static/css/vnts.css`），
  不涉及后端与协议，编译方式与此前一致。
