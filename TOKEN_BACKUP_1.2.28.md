# vnts 1.2.28 token 备份与恢复（导出 / 恢复 / 导入只增不改）

## 一句话说明

在 1.2.24 的 token 管理（有效期 / 启用日期 / 中继开关 / YAML-CSV 批量导入）之上，
给网页后台的「token 管理」加上**导出备份**与**从备份恢复**两个功能，并把原来的
**批量导入改成「只增不改」**。落盘仍是一个文件（`white_tokens.yaml`），旧格式照常读取。

本版基线为 1.2.26（不含 1.2.27 的「关闭中继回指纹错误」改动），版本号直接升到 **1.2.28**。

## 三条口径

| 项目 | 记法 / 做法 |
| --- | --- |
| 导出（备份） | 网页点「导出备份」，得到整份 `white_tokens.yaml`：`enabled` + 每条 token 的有效期、启用日期、中继开关；文件名形如 `white_tokens_20261223113000.yaml` |
| 恢复 | 上传备份文件，**用备份里的 token 整体覆盖现有列表**；**只恢复列表，白名单总开关保持不变**（备份文件里的 `enabled` 值被忽略） |
| 批量导入 | 改成**只增不改**：只把文件里的新 token 追加进列表，**不修改任何已有 token**；文件里只要出现已存在的 token，**整份导入被拒绝、不做任何改动** |

## 恢复为什么不动开关

- 开关是「这台服务端是否启用白名单限制」的现场设置，与某一批 token 数据不属于同一层。
- 异机恢复时，备份可能是从「未启用」的机器导出的，直接套用会把本机已经启用的限制悄悄关掉。
- 所以恢复只替换 token 列表（含有效期、启用日期、中继），是否启用限制仍按当前设置，
  要改开关请用页面的「启用白名单限制」勾选框配合「保存」。

## 导入为什么整份拒绝

- 语义要单一：导入 = 批量**增加**。若允许「存在就覆盖」，就与「不能修改现有 token」相冲突，
  也无法保证「已有 token 的有效期 / 中继不被导入文件悄悄改掉」。
- 冲突时整份拒绝（而不是跳过那几条），导入结果只有「全成功」或「全不变」两种，便于排查。
- 需要覆盖已有 token 时，用「恢复」，或直接在列表里改完点「保存」。

## 备份文件格式

导出的文件就是落盘结构，可直接用文本编辑器查看，也能被自己的「恢复」读回：

```yaml
enabled: true
tokens:
- token: token-a
  valid_days: 30
  activate_date: '2026-12-01'
  relay: true
- token: token-b
  valid_days: 0
  relay: false
```

- `valid_days` 0 表示永久有效；永久有效的记录不写 `activate_date`。
- 恢复同样接受旧格式：`tokens` 里直接写 token 字符串（等价于永久有效、允许中继）。
- 恢复也接受 CSV（每行 `token[,有效期天数[,是否中继]]`，可带表头），按文件名后缀自动识别，识别不出按 YAML 试。

## 新增 / 变更的接口

| 接口 | 方法 | 说明 |
| --- | --- | --- |
| `/api/white_token_import` | POST | 批量导入（**行为已改**）：请求体 `{content, format}`；只追加新 token，含已存在的 token 时返回失败且不改动 |
| `/api/white_token_export` | POST | 导出备份：返回 `{content, filename, enabled, total}`，`content` 即备份文件内容 |
| `/api/white_token_restore` | POST | 从备份恢复：请求体 `{content, format}`，整体覆盖列表、开关不变 |

- 三个接口都需要登录（与其它管理接口一致，走 `Authorization: Bearer <auth>`）。
- `/api/white_token_import` 的请求体去掉了原来的 `enabled` 字段：导入不再改变白名单开关。
- 返回结构复用 `WhiteTokenImportInfo`：`imported`(新增) / `updated`(覆盖) / `skipped`(跳过) / `total` / `tokens`。
  导入时 `updated` 恒为 0；恢复时 `updated` 为原本已在列表、被备份覆盖的条数，`imported` 为新增条数。

## 改动清单

| 文件 | 改动 |
| --- | --- |
| `Cargo.toml` / `Cargo.lock` | 版本号 1.2.26 → 1.2.28 |
| `src/core/store/token_store.rs` | 新增 `to_yaml()`（导出）、`restore_list()`（按列表恢复、开关不变）、`merge_add_only()`（只增不改的合并）；补单测 |
| `src/core/server/web/vo/req.rs` | `WhiteTokenImportReq` 去掉 `enabled`；新增 `WhiteTokenRestoreReq` |
| `src/core/server/web/vo/res.rs` | 新增 `WhiteTokenExportInfo`；`WhiteTokenImportInfo` 字段注释更新 |
| `src/core/server/web/service/mod.rs` | `white_token_import` 改为只增不改；新增 `white_token_export()`、`white_token_restore()` |
| `src/core/server/web/mod.rs` | 新增 `/api/white_token_export`、`/api/white_token_restore` 两条路由并注册 |
| `static/index.html` | 白名单弹窗新增「备份与恢复」区块；导入区块标注「只增不改」 |
| `static/js/vnts.js` | 新增 `exportWhite()`、`restoreWhite()`；`importWhite()` 去掉 `enabled`、更新提示文案 |
| `README.md` | 说明第 8 条补上备份/恢复与导入只增不改 |

## 兼容性

- 协议未做任何改动，新服务端与旧/新客户端互通不受影响。
- 落盘文件仍是 `white_tokens.yaml`，旧文件（含纯字符串列表）照常读取。
- 之前能用的 `--white-token` 初始化方式不变；`/api/subscription`、`/sub/{payload}` 保留。
