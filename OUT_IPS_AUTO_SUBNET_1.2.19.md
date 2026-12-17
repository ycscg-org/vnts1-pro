# vnts 服务端 1.2.19 —— 子网代理网段登记与下发（配合客户端 1.4.9）

## 这版解决什么

点对网（子网代理）原来只在客户端之间靠手工 `-i <网段>,<对端虚拟IP>` 配对。1.2.19 让服务端
成为网段归属的登记方：客户端上报自己代理的网段，服务端查重后登记，并把全部设备的网段随设备
列表下发给每个客户端，客户端据此自动生成路由。

**协议没有破坏性变更**：只新增 protobuf 可选字段，旧客户端连本版服务端、以及本版客户端连旧服务端
都能正常工作（功能仅在两端都是新版时生效）。

## 协议变更（`proto/message.proto`）

```proto
message Subnet {
    fixed32 network = 1;
    fixed32 mask = 2;
}

message RegistrationRequest {
    ...
    repeated Subnet out_ips = 10;          // 新增：本机代理网段（客户端 -o / out_ips）
}

message RegistrationResponse {
    ...
    repeated Subnet ignored_out_ips = 9;   // 新增：因与其它设备重复而被忽略的网段
}

message DeviceInfo {
    ...
    repeated Subnet out_ips = 7;           // 新增：该设备代理的网段
}
```

## 服务端逻辑

1. **规范化**：掩码为 `0` 的上报网段直接丢弃（避免默认路由被代理）；网络地址按掩码对齐；
   同一设备重复上报的相同网段只保留一条。
2. **查重（先到先得）**：遍历当前已注册设备，若某网段已被**其它设备**登记，则该网段计入
   `ignored_out_ips` 并回传，本设备不再登记；没有冲突的网段计入 `accepted`。
   - 同一网段只允许一台设备代理，避免路由二义性；
   - 后上报者被拒绝并收到提示，先上报者保持生效；
   - 设备离线后其网段仍保留到记录过期（与设备信息过期策略一致）。
3. **下发**：`clients_info()` 组装 `DeviceInfo` 时带上各设备的 `out_ips`，并**排除本机自己**，
   客户端因此只看到"别人代理的网段"。
4. **订阅配置生成**：`SubscriptionReq` / 生成出的客户端 YAML 新增 `auto_subnet`，
   服务端 web 后台"生成订阅配置"弹窗里新增对应勾选项。

## 改动文件

| 文件 | 改动 |
| --- | --- |
| `proto/message.proto` | `Subnet`、`RegistrationRequest.out_ips`、`RegistrationResponse.ignored_out_ips`、`DeviceInfo.out_ips` |
| `src/core/entity/mod.rs` | `ClientInfo` / `SimpleClientInfo` 增 `out_ips: Vec<(u32, u32)>` |
| `src/core/service/server.rs` | 注册流程写入 `out_ips`、查重（先到先得）、回传 `ignored_out_ips`、`DeviceInfo` 组装携带 `out_ips` |
| `src/core/server/web/service/mod.rs` | `RegisterClientRequest` 构造点补齐 `out_ips`；订阅配置结构新增 `auto_subnet` |
| `src/core/server/web/vo/req.rs` | 订阅请求新增 `auto_subnet` |
| `static/index.html`、`static/js/vnts.js` | 生成订阅弹窗新增"子网代理自动纳管"勾选项 |

## 行为举例

设备 A 上报 `192.168.1.0/24`（10.26.0.3），设备 B 也上报 `192.168.1.0/24`：

- A 先注册：`192.168.1.0/24` 登记给 A；
- B 后注册：该网段进入 B 的 `ignored_out_ips`，B 的客户端日志出现
  `网段 192.168.1.0/24 已被其它设备代理，本次未生效`；
- 其它设备收到 A 的 `DeviceInfo.out_ips`，自动生成 `192.168.1.0/24 → 10.26.0.3` 的路由。

## 编译

```bash
cd <服务端源码目录>
cargo build --release --features ring-cipher,web --target x86_64-unknown-linux-musl
```

`Cargo.lock` 已随本版同步根包版本号，`--locked` 可直接使用；若本地 lock 被旧版改动过，首次去掉 `--locked` 让 cargo 自动对齐一次即可。

## 与客户端版本的对应

| 组合 | 结果 |
| --- | --- |
| 服务端 1.2.19 + 客户端 1.4.9 | 自动上报与自动下发完整生效 |
| 服务端 1.2.19 + 旧客户端 | 旧客户端不上报网段，服务端登记表为空，行为与旧版一致 |
| 旧服务端 + 客户端 1.4.9 | 服务端不下发 `DeviceInfo.out_ips`，客户端"已自动纳管"列表为空，手工 `-i` 不受影响 |

## 修订记录（1.2.19 编译修正）

本版在上一次交付后修掉两处会让 `cargo build` 直接失败的错误：

1. `src/core/service/server.rs`：注册流程里对 `register_request.out_ips` 的遍历误按结构体字段
   （`subnet.network` / `subnet.mask`）访问，而该字段类型是 `Vec<(u32, u32)>`（元组），触发
   `E0609 no field`。调用方 `handle` 已用 `parse_out_ips()` 做过规范化，故这里直接改为
   `let reported: Vec<(u32, u32)> = register_request.out_ips.clone();`，并删掉重复的内联规范化循环。
2. `src/core/server/web/service/mod.rs`：`ClientFileConfig` 结构新增了 `auto_subnet: bool` 字段，
   但 `impl Default` 的 `Self { .. }` 漏填，触发 `E0063 missing field`。已在 `out_ips` 之后补
   `auto_subnet: false,`。

同时把 `Cargo.lock` 中根包 `vnts` 的版本号由 `1.2.12` 同步为 `1.2.19`，避免 `--locked` 报
"the lock file needs to be updated"。

**排查提醒**：给这类"客户端配置镜像结构体"加字段时，必须同步三处——结构体定义、`impl Default`、
以及所有 `Self { .. }` / 字面量构造点；本例的 `ClientFileConfig` 正是漏了 `Default` 那一处。
