# vnts 1.2.26：关闭中继不再误伤 p2p 打洞协商

## 一句话说明

修正 1.2.25 的遗漏：客户端间转发通道的丢弃逻辑原先**不区分协议**，会把 p2p 打洞协商（`OtherTurn`）
一并丢掉，导致关闭中继的 token 连点对点直连都建不起来。1.2.26 起，关闭中继只丢弃**客户端之间的
IP 数据（`IpTurn`）**；打洞协商、注册、拉取设备列表、心跳、状态上报等组网信息一律照常提供。

## 改前 / 改后

| 项目 | 1.2.25 的行为 | 1.2.26 的行为 |
| --- | --- | --- |
| 关闭中继时经网关转发的 IP 数据（`IpTurn`） | 丢弃 | 不变，仍丢弃 |
| 关闭中继时经服务端转发的 p2p 打洞协商（`OtherTurn`） | **一并丢弃**，打洞因此失败 | **照常转发** |
| 注册 / 设备列表 / 心跳 / 状态上报 | 提供 | 不变，仍提供 |
| 在线设备 | 不受影响、不会被断开 | 不变，不受影响 |

## 为什么改

服务端收包分两条通道：

- 打网关标记的包走 `ServerPacketHandler`：注册、握手、设备列表、心跳，以及经虚拟网关转发的 IP 数据。
- 不带网关标记的包走 `ClientPacketHandler`：客户端之间经服务端转发的数据。

客户端的 p2p 打洞协商包（`vnt/src/handle/maintain/punch.rs` 里构造的 `PunchInfo`）用的是
`Protocol::OtherTurn` + `other_turn_packet::Protocol::Punch`，并且**不打网关标记**，所以走的是后一条通道。
1.2.25 只在 `ServerPacketHandler` 里按 `IpTurn` 精确丢弃，`ClientPacketHandler` 里却是"关了就全丢"，
于是打洞协商被误伤——关闭中继的 token 反而连 p2p 直连都建立不了。

## 代码改动

| 文件 | 改动 |
| --- | --- |
| `src/core/service/client.rs` | 关闭中继的丢弃判断收窄为 `protocol() == Protocol::IpTurn`；`OtherTurn`（打洞协商等）照常转发 |
| 其他文件 | 不变 |

协议字段、落盘文件 `white_tokens.yaml` 结构、其它接口与行为均未改动，客户端无需升级。

## 验证要点

- 把某个 token 的中继关闭并保存：该 token 下在线设备**仍在线**；客户端之间经服务端转发的 IP 数据被丢弃。
- 同一 token 下两台客户端仍能通过服务端交换打洞协商消息并建立 p2p 直连（日志可见 `PunchRequest`/`PunchInfo` 转发）。
- 重新打开中继后，经服务端转发的 IP 数据恢复正常。

## 编译

```bash
cargo build --release --features web
```
