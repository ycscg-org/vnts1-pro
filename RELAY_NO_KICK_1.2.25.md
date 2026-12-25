# vnts 1.2.25：关闭中继不再断开在线设备

## 一句话说明

修正 1.2.24 里「关闭中继」的口径：**关闭中继只表示服务端不再代为转发该 token 的客户端间数据流量**，
设备注册、拉取设备列表、心跳、p2p 打洞等组网信息照常提供，该 token 的在线设备**保持在线、不会被断开**。

## 改前 / 改后

| 项目 | 1.2.24 的行为 | 1.2.25 的行为 |
| --- | --- | --- |
| 关闭中继时的数据转发 | 丢弃该 token 的转发数据 | 不变，仍丢弃 |
| 关闭中继时的注册与组网 | 提供 | 不变，仍提供 |
| 关闭中继时的在线设备 | **断开**（标记离线、释放发送通道，设备被迫重连） | **不受影响**，保持在线 |
| 生效时机 | 保存 / 导入后立即生效 | 不变 |

## 为什么改

「中继」的含义是**服务端替客户端转发彼此的数据**（客户端之间点对点直连路径、经虚拟网关中转的
`IpTurn` 路径）。它不涉及设备注册、设备列表下发、心跳与打洞，这些属于组网控制信息，与中继无关。
因此关闭中继只应停止数据转发，不应把在线设备踢下线——踢下线还会让设备反复重连，反而增加无谓的注册压力。

## 代码改动

| 文件 | 改动 |
| --- | --- |
| `src/core/server/web/service/mod.rs` | 删除 `kick_relay_off_tokens`、`kick_group` 两个函数，以及 `white_token_save` / `white_token_import` 中对它们的调用；保存与导入不再断开任何设备 |
| `src/core/service/server.rs` | 不变。转发路径（`IpTurn`）判断中继开关的**丢弃**逻辑保留 |
| `src/core/service/client.rs` | 不变。客户端间点对点转发前的**丢弃**逻辑保留 |
| `src/core/store/token_store.rs` | 只改注释措辞 |
| `src/core/server/web/vo/req.rs`、`vo/res.rs` | 只改注释措辞 |
| `static/index.html` | 弹窗说明文案改为「不影响在线设备」 |
| `TOKEN_MANAGE_1.2.24.md`、`README.md` | 同步更新口径 |

协议字段、落盘文件 `white_tokens.yaml` 结构、其它接口与行为均未改动，客户端无需升级。

## 验证

- `cargo check --features web`：0 报错（warning 均为既有依赖告警）。
- `cargo build --release --features web`：编译通过。
- 行为验证：把某个 token 的中继由开启改为关闭并保存，该 token 下在线设备**仍处于在线状态**，
  但客户端之间经服务端转发的数据被丢弃；重新打开中继后转发恢复。

## 编译

```bash
cargo build --release --features web
```
