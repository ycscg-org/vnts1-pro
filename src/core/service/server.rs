use anyhow::{anyhow, Context};
use chrono::Local;
use packet::icmp::{icmp, Kind};
use packet::ip::ipv4;
use packet::ip::ipv4::packet::IpV4Packet;
use protobuf::Message;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use std::{io, result};
use tokio::net::UdpSocket;
use tokio::sync::mpsc::Sender;

use crate::cipher::{Aes256GcmCipher, Finger, RsaCipher};
use crate::core::entity::{
    is_out_ip_stale, ClientInfo, ClientStatusInfo, NetworkInfo, OutIpEntry, SimpleClientInfo,
};
use crate::core::store::cache::{AppCache, LinkVntContext, VntContext};
use crate::core::store::token_store::{TokenRecord, DATE_FMT};
use crate::error::*;
use crate::proto::message;
use crate::proto::message::{DeviceList, RegistrationRequest, RegistrationResponse};
use crate::protocol::body::ENCRYPTION_RESERVED;
use crate::protocol::ip_turn_packet::BroadcastPacket;
use crate::protocol::{control_packet, error_packet, service_packet, NetPacket, Protocol, MAX_TTL};
use crate::{protocol, ConfigInfo};

/// 服务端以“在线设备”身份出现在客户端设备列表里时使用的名称前缀
const SERVER_NAME_PREFIX: &str = "服务器";

/// 由 token 管理记录拼出服务端的显示名，把该 token 的有效期嵌进名称，
/// 使客户端在设备列表里直接看到自己所用 token 的到期情况（纯函数，便于单测）。
///
/// - 不在管理列表里（例如白名单未启用）/ 永久有效(0 天)：`服务器-永久有效`
/// - 设了有效期但尚未首次注册（无启用日期）：`服务器-未激活`
/// - 到期日已过：`服务器-已过期YYYY-MM-DD`（到期日当天仍算有效）
/// - 启用日期无法解析：兜底 `服务器`
/// - 其余：`服务器-到期YYYY-MM-DD`
fn compose_server_name(record: Option<&TokenRecord>) -> String {
    let Some(rec) = record else {
        return format!("{}-永久有效", SERVER_NAME_PREFIX);
    };
    if rec.valid_days == 0 {
        return format!("{}-永久有效", SERVER_NAME_PREFIX);
    }
    if rec.activate_date.is_none() {
        return format!("{}-未激活", SERVER_NAME_PREFIX);
    }
    match rec.expire_date() {
        None => SERVER_NAME_PREFIX.to_string(),
        Some(expire) => {
            if rec.expired() {
                format!("{}-已过期{}", SERVER_NAME_PREFIX, expire.format(DATE_FMT))
            } else {
                format!("{}-到期{}", SERVER_NAME_PREFIX, expire.format(DATE_FMT))
            }
        }
    }
}

#[derive(Clone)]
pub struct ServerPacketHandler {
    cache: AppCache,
    config: ConfigInfo,
    rsa_cipher: Option<RsaCipher>,
    udp: Arc<UdpSocket>,
}

impl ServerPacketHandler {
    pub fn new(
        cache: AppCache,
        config: ConfigInfo,
        rsa_cipher: Option<RsaCipher>,
        udp: Arc<UdpSocket>,
    ) -> Self {
        Self {
            cache,
            config,
            rsa_cipher,
            udp,
        }
    }
}

impl ServerPacketHandler {
    pub async fn leave(&self, context: VntContext) {
        context.leave(&self.cache).await;
    }
    pub async fn handle<B: AsRef<[u8]> + AsMut<[u8]>>(
        &self,
        context: &mut VntContext,
        mut net_packet: NetPacket<B>,
        addr: SocketAddr,
        tcp_sender: &Option<Sender<Vec<u8>>>,
    ) -> Result<Option<NetPacket<Vec<u8>>>> {
        // 该来源所属的组网已被清理：丢弃连接上下文，使其后续请求走 Disconnect 分支。
        // 只清连接上下文、保留 server_cipher，断开包才能被客户端正常解密
        if self.cache.take_pending_disconnect(&addr) {
            context.link_context = None;
        }
        // 握手请求直接处理
        let source = net_packet.source();
        if net_packet.protocol() == Protocol::Service {
            match protocol::service_packet::Protocol::from(net_packet.transport_protocol()) {
                service_packet::Protocol::HandshakeRequest => {
                    // 回应握手
                    let mut rs = self.handshake(net_packet, addr)?;
                    self.common_param(&mut rs, source);
                    return Ok(Some(rs));
                }
                service_packet::Protocol::SecretHandshakeRequest => {
                    // 加密握手
                    let rs = self.secret_handshake(context, net_packet, addr).await?;
                    return Ok(Some(rs));
                }
                _ => {}
            }
        }
        // 解密
        let server_secret = net_packet.is_encrypt();
        if server_secret {
            if let Some(aes) = &context.server_cipher {
                aes.decrypt_ipv4(&mut net_packet)?;
            } else {
                log::info!("没有密钥:{},head={:?}", addr, net_packet.head());
                return Ok(Some(self.handle_err(addr, source, &Error::NoKey)?));
            }
        }
        let mut packet = match self
            .handle0(context, net_packet, addr, tcp_sender, server_secret)
            .await
        {
            Ok(rs) => {
                if let Some(rs) = rs {
                    rs
                } else {
                    return Ok(None);
                }
            }
            Err(e) => self.handle_anyhow_err(addr, source, e)?,
        };
        self.common_param(&mut packet, source);
        if server_secret {
            if let Some(aes) = &context.server_cipher {
                aes.encrypt_ipv4(&mut packet)?;
            }
        }
        Ok(Some(packet))
    }
    fn common_param<B: AsRef<[u8]> + AsMut<[u8]>>(
        &self,
        net_packet: &mut NetPacket<B>,
        source: Ipv4Addr,
    ) {
        //设置通用参数
        net_packet.set_default_version();
        net_packet.set_destination(source);
        net_packet.set_source(self.config.gateway);
        net_packet.first_set_ttl(MAX_TTL);
        net_packet.set_gateway_flag(true);
    }
    fn handle_anyhow_err(
        &self,
        addr: SocketAddr,
        source: Ipv4Addr,
        e: anyhow::Error,
    ) -> Result<NetPacket<Vec<u8>>> {
        if let Some(e) = e.downcast_ref() {
            self.handle_err(addr, source, e)
        } else {
            self.handle_err(addr, source, &Error::Other(format!("{}", e)))
        }
    }
    fn handle_err(
        &self,
        addr: SocketAddr,
        source: Ipv4Addr,
        e: &Error,
    ) -> Result<NetPacket<Vec<u8>>> {
        log::warn!("addr={},source={},{:?}", addr, source, e);
        let rs = vec![0u8; 12 + ENCRYPTION_RESERVED];
        let mut packet = NetPacket::new_encrypt(rs)?;
        match e {
            Error::AddressExhausted => {
                packet.set_transport_protocol(error_packet::Protocol::AddressExhausted.into());
            }
            Error::TokenError => {
                packet.set_transport_protocol(error_packet::Protocol::TokenError.into());
            }
            Error::IpAlreadyExists => {
                packet.set_transport_protocol(error_packet::Protocol::IpAlreadyExists.into());
            }
            Error::InvalidIp => {
                packet.set_transport_protocol(error_packet::Protocol::InvalidIp.into());
            }
            Error::Other(msg) => {
                //设置返回内容
                let bytes = msg.as_bytes();
                let rs = vec![0u8; 12 + bytes.len() + ENCRYPTION_RESERVED];
                packet = NetPacket::new_encrypt(rs)?;
                packet.set_payload(bytes)?;
            }
            Error::Disconnect => {
                packet.set_transport_protocol(error_packet::Protocol::Disconnect.into());
            }
            Error::NoKey => {
                packet.set_transport_protocol(error_packet::Protocol::NoKey.into());
            }
        }
        packet.set_protocol(Protocol::Error);
        self.common_param(&mut packet, source);
        Ok(packet)
    }
    async fn handle0<B: AsRef<[u8]> + AsMut<[u8]>>(
        &self,
        context: &mut VntContext,
        net_packet: NetPacket<B>,
        addr: SocketAddr,
        tcp_sender: &Option<Sender<Vec<u8>>>,
        server_secret: bool,
    ) -> Result<Option<NetPacket<Vec<u8>>>> {
        // 处理不需要连接上下文的请求
        let mut net_packet = match self
            .not_context(context, net_packet, addr, tcp_sender, server_secret)
            .await
        {
            Ok(rs) => {
                return rs;
            }
            Err(net_packet) => net_packet,
        };
        // 需要连接的上下文
        let link_context = if let Some(link_context) = &context.link_context {
            link_context
        } else {
            return Err(Error::Disconnect)?;
        };

        // 该 token 关闭中继时：服务端只做设备管理与 p2p 打洞，不再代为转发数据
        if net_packet.protocol() == Protocol::IpTurn
            && !self.cache.token_store.relay_enabled(&link_context.group)
        {
            log::info!("token已关闭中继，丢弃转发数据 group={}", link_context.group);
            return Ok(None);
        }

        match net_packet.protocol() {
            Protocol::Service => {
                match protocol::service_packet::Protocol::from(net_packet.transport_protocol()) {
                    service_packet::Protocol::PullDeviceList => {
                        //拉取网段设备信息
                        return self.poll_device_list(net_packet, addr, &link_context);
                    }
                    service_packet::Protocol::ClientStatusInfo => {
                        //客户端上报信息
                        let client_status_info =
                            message::ClientStatusInfo::parse_from_bytes(net_packet.payload())?;
                        self.up_client_status_info(client_status_info, &link_context);
                        return Ok(None);
                    }
                    _ => {}
                }
            }
            Protocol::Control => {
                // 控制数据
                if let control_packet::Protocol::Ping =
                    protocol::control_packet::Protocol::from(net_packet.transport_protocol())
                {
                    return self.control_ping(net_packet, &link_context);
                }
            }
            Protocol::IpTurn => {
                match protocol::ip_turn_packet::Protocol::from(net_packet.transport_protocol()) {
                    protocol::ip_turn_packet::Protocol::WGIpv4 => {
                        //wg数据转发
                        self.wg_ipv4(&link_context, net_packet).await?;
                        return Ok(None);
                    }
                    protocol::ip_turn_packet::Protocol::Ipv4Broadcast => {
                        //处理选择性广播,进过网关还原成原始广播
                        let broadcast_packet = BroadcastPacket::new(net_packet.payload())?;
                        let exclude = broadcast_packet.addresses();
                        let broadcast_net_packet = NetPacket::new(broadcast_packet.data()?)?;
                        self.broadcast(&link_context, broadcast_net_packet, &exclude)?;
                        return Ok(None);
                    }
                    protocol::ip_turn_packet::Protocol::Ipv4 => {
                        let destination = net_packet.destination();
                        let source = net_packet.source();
                        let mut ipv4 = IpV4Packet::new(net_packet.payload_mut())?;
                        if let ipv4::protocol::Protocol::Icmp = ipv4.protocol() {
                            let mut icmp_packet = icmp::IcmpPacket::new(ipv4.payload_mut())?;
                            if icmp_packet.kind() == Kind::EchoRequest {
                                //开启ping
                                icmp_packet.set_kind(Kind::EchoReply);
                                icmp_packet.update_checksum();
                                ipv4.set_source_ip(destination);
                                ipv4.set_destination_ip(source);
                                ipv4.update_checksum();
                                return Ok(Some(NetPacket::new0(
                                    net_packet.data_len(),
                                    net_packet.raw_buffer().to_vec(),
                                )?));
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        log::error!(
            "Unknown={:?},{:?},{:?},{:?}",
            net_packet.destination(),
            net_packet.source(),
            net_packet.protocol(),
            net_packet.transport_protocol()
        );
        // Err(Error::Other("Unknown".into()))
        Ok(None)
    }
}

impl ServerPacketHandler {
    async fn not_context<B: AsRef<[u8]>>(
        &self,
        context: &mut VntContext,
        net_packet: NetPacket<B>,
        addr: SocketAddr,
        tcp_sender: &Option<Sender<Vec<u8>>>,
        server_secret: bool,
    ) -> result::Result<Result<Option<NetPacket<Vec<u8>>>>, NetPacket<B>> {
        if net_packet.protocol() == Protocol::Service {
            if let service_packet::Protocol::RegistrationRequest =
                protocol::service_packet::Protocol::from(net_packet.transport_protocol())
            {
                //注册
                return Ok(self
                    .register(context, net_packet, addr, tcp_sender, server_secret)
                    .await);
            }
        } else if net_packet.protocol() == Protocol::Control {
            if let control_packet::Protocol::AddrRequest =
                protocol::control_packet::Protocol::from(net_packet.transport_protocol())
            {
                return Ok(self.control_addr_request(addr));
            }
        }
        Err(net_packet)
    }
}

impl ServerPacketHandler {
    fn control_ping<B: AsRef<[u8]>>(
        &self,
        net_packet: NetPacket<B>,
        context: &LinkVntContext,
    ) -> Result<Option<NetPacket<Vec<u8>>>> {
        let vec = vec![0u8; 12 + 4 + ENCRYPTION_RESERVED];
        let mut packet = NetPacket::new_encrypt(vec)?;
        packet.set_protocol(Protocol::Control);
        packet.set_transport_protocol(control_packet::Protocol::Pong.into());
        packet.set_payload(net_packet.payload())?;
        let mut pong_packet = control_packet::PongPacket::new(packet.payload_mut())?;
        let epoch = context.network_info.read().epoch;
        // 这里给客户端的是丢失精度的，可能导致客户端无法感知变更
        pong_packet.set_epoch(epoch as u16);
        Ok(Some(packet))
    }
    fn control_addr_request(&self, addr: SocketAddr) -> Result<Option<NetPacket<Vec<u8>>>> {
        let ipv4 = match addr.ip() {
            IpAddr::V4(ipv4) => ipv4,
            IpAddr::V6(ip) => {
                if let Some(ipv4) = ip.to_ipv4_mapped() {
                    ipv4
                } else {
                    Ipv4Addr::UNSPECIFIED
                }
            }
        };
        let mut packet = NetPacket::new_encrypt(vec![0u8; 12 + 6 + ENCRYPTION_RESERVED])?;
        packet.set_protocol(Protocol::Control);
        packet.set_transport_protocol(control_packet::Protocol::AddrResponse.into());
        let mut addr_packet = control_packet::AddrPacket::new(packet.payload_mut())?;
        addr_packet.set_ipv4(ipv4);
        addr_packet.set_port(addr.port());
        Ok(Some(packet))
    }
}

impl ServerPacketHandler {
    async fn register<B: AsRef<[u8]>>(
        &self,
        context: &mut VntContext,
        net_packet: NetPacket<B>,
        addr: SocketAddr,
        tcp_sender: &Option<Sender<Vec<u8>>>,
        server_secret: bool,
    ) -> Result<Option<NetPacket<Vec<u8>>>> {
        let config = &self.config;
        let request = RegistrationRequest::parse_from_bytes(net_packet.payload())?;
        check_reg(&request)?;
        log::info!(
            "register,{},id={:?},name={:?},version={:?},virtual_ip={},client_secret={},allow_ip_change={},is_fast={},tcp={}",
            addr,
            request.device_id,
            request.name,
            request.version,
            Ipv4Addr::from(request.virtual_ip),
            request.client_secret,
            request.allow_ip_change,
            request.is_fast,
            tcp_sender.is_some()
        );
        let group_id = request.token.clone();
        let gateway = config.gateway;
        let netmask = config.netmask;
        // token 白名单以运行时设置为准：管理员在网页上增删后立即生效
        if !self.cache.token_store.allowed(&group_id) {
            log::info!(
                "token不在白名单，white_token={:?}，group_id={:?}",
                self.cache.token_store.active(),
                group_id
            );
            Err(Error::TokenError)?
        }
        // token 有效期：从首次注册当天起算，超过有效期的不再允许注册
        if let Err(reason) = self.cache.token_store.check_expiry(&group_id) {
            log::info!("token已过期，group_id={:?}，{}", group_id, reason);
            Err(Error::TokenError)?
        }
        let mut response = RegistrationResponse::new();
        //公网地址
        response.public_port = addr.port() as u32;
        match addr.ip() {
            IpAddr::V4(ipv4) => {
                response.public_ip = ipv4.into();
            }
            IpAddr::V6(ipv6) => {
                if let Some(ipv4) = ipv6.to_ipv4_mapped() {
                    response.public_ip = ipv4.into();
                } else {
                    response.public_ipv6 = ipv6.octets().to_vec();
                }
            }
        }
        let out_ips = parse_out_ips(&request.out_ips);
        let register_client_request = RegisterClientRequest {
            group_id: group_id.clone(),
            virtual_ip: request.virtual_ip.into(),
            gateway,
            netmask,
            ip_start: config.ip_start,
            allow_ip_change: request.allow_ip_change,
            device_id: request.device_id,
            version: request.version,
            name: request.name,
            client_secret: request.client_secret,
            client_secret_hash: request.client_secret_hash,
            server_secret,
            address: addr,
            tcp_sender: tcp_sender.clone(),
            online: true,
            wireguard: None,
            out_ips,
        };
        let register_response = generate_ip(&self.cache, register_client_request).await?;
        // 注册成功即视为首次使用：为该 token 写入启用日期（有效期自此起算，立即落盘）
        if self.cache.token_store.activate(&group_id) {
            log::info!("token首次注册，写入启用日期，group_id={:?}", group_id);
        }
        let virtual_ip = register_response.virtual_ip.into();
        response.virtual_gateway = gateway.into();
        response.virtual_netmask = netmask.into();
        response.virtual_ip = virtual_ip;
        response.epoch = register_response.epoch as u32;
        let mut device_info_list: Vec<message::DeviceInfo> = register_response
            .client_list
            .into_iter()
            .map(|v| v.into())
            .collect();
        // 追加“服务端自身”条目，使客户端注册成功后立即能在设备列表看到服务器与有效期
        device_info_list.push(self.server_device_info(&group_id, gateway.into()).into());
        response.device_info_list = device_info_list;
        response.ignored_out_ips = register_response
            .ignored_out_ips
            .into_iter()
            .map(|(network, mask)| subnet_of(network, mask))
            .collect();
        context.link_context.replace(LinkVntContext {
            network_info: self
                .cache
                .virtual_network
                .get(&group_id)
                .context("virtual_network is none")?,
            group: group_id.clone(),
            virtual_ip,
            broadcast: config.broadcast,
            timestamp: register_response.timestamp,
        });

        let bytes = response.write_to_bytes()?;
        let rs = vec![0u8; 12 + bytes.len() + ENCRYPTION_RESERVED];
        let mut packet = NetPacket::new_encrypt(rs)?;
        packet.set_protocol(Protocol::Service);
        packet.set_transport_protocol(service_packet::Protocol::RegistrationResponse.into());
        packet.set_payload(&bytes)?;
        Ok(Some(packet))
    }
}

fn check_reg(request: &RegistrationRequest) -> Result<()> {
    if request.token.is_empty() || request.token.len() > 128 {
        Err(anyhow!("group length error"))?
    }
    if request.device_id.is_empty() || request.device_id.len() > 128 {
        Err(anyhow!("device_id length error"))?
    }
    if request.name.is_empty() || request.name.len() > 128 {
        Err(anyhow!("name length error"))?
    }
    if request.client_secret_hash.len() > 128 {
        Err(anyhow!("client_secret_hash length error"))?
    }
    Ok(())
}

impl ServerPacketHandler {
    fn handshake<B: AsRef<[u8]>>(
        &self,
        net_packet: NetPacket<B>,
        addr: SocketAddr,
    ) -> Result<NetPacket<Vec<u8>>> {
        let req = message::HandshakeRequest::parse_from_bytes(net_packet.payload())?;
        log::info!("handshake:{},{}", addr, req);
        let mut res = message::HandshakeResponse::new();
        res.version = env!("CARGO_PKG_VERSION").to_string();
        if let Some(rsp_cipher) = &self.rsa_cipher {
            res.key_finger = rsp_cipher.finger();
            if res.key_finger != req.key_finger {
                //指纹不相同则回应公钥，这有助于重连减少数据传输
                res.public_key.extend_from_slice(rsp_cipher.public_key());
            }
            res.secret = true;
        }
        let bytes = res.write_to_bytes()?;
        let vec = vec![0u8; 12 + bytes.len() + ENCRYPTION_RESERVED];
        let mut packet = NetPacket::new_encrypt(vec)?;
        packet.set_protocol(Protocol::Service);
        packet.set_transport_protocol(service_packet::Protocol::HandshakeResponse.into());
        packet.set_payload(&bytes)?;
        Ok(packet)
    }
    async fn secret_handshake<B: AsRef<[u8]>>(
        &self,
        context: &mut VntContext,
        net_packet: NetPacket<B>,
        addr: SocketAddr,
    ) -> Result<NetPacket<Vec<u8>>> {
        log::info!("secret_handshake:{}", addr);
        if let Some(rsp_cipher) = &self.rsa_cipher {
            let source = net_packet.source();
            let rsa_secret_body = rsp_cipher.decrypt(&net_packet)?;
            let sync_secret =
                message::SecretHandshakeRequest::parse_from_bytes(rsa_secret_body.data())?;
            let c = Aes256GcmCipher::new(
                sync_secret.key.try_into().map_err(|_| anyhow!("key err"))?,
                Finger::new(&sync_secret.token),
            );
            let rs = vec![0u8; 12 + ENCRYPTION_RESERVED];
            let mut packet = NetPacket::new_encrypt(rs)?;
            packet.set_protocol(Protocol::Service);
            packet.set_transport_protocol(service_packet::Protocol::SecretHandshakeResponse.into());
            self.common_param(&mut packet, source);
            c.encrypt_ipv4(&mut packet)?;
            context.server_cipher.replace(c.clone());
            self.cache.insert_cipher_session(addr, c).await;
            return Ok(packet);
        }
        Err(anyhow!("no encryption"))
    }
}

impl ServerPacketHandler {
    /// 服务端自身的显示名：按请求方所持 token 现算有效期，改完有效期只要重新拉取列表即生效
    fn server_display_name(&self, group: &str) -> String {
        let record = self
            .cache
            .token_store
            .records()
            .into_iter()
            .find(|r| r.token == group);
        compose_server_name(record.as_ref())
    }

    /// 构造“服务端自身”的在线设备条目
    ///
    /// - 地址取该网络的网关：网关是服务端保留地址，注册时自带该地址会被判非法、自动分配也会跳过，
    ///   因此永远不会与真实设备冲突；同时默认网关是网段内最小可用地址，而客户端只会对“虚拟 IP 比自己大”
    ///   的对端发起打洞协商，故客户端不会把它当作打洞目标，也不会因此产生额外打洞流量。
    /// - 名称里嵌入该 token 的有效期，客户端设备列表据此显示。
    /// - 不设 client_secret、不报子网，避免影响客户端之间的加密协商与子网路由。
    fn server_device_info(&self, group: &str, gateway: u32) -> SimpleClientInfo {
        SimpleClientInfo {
            virtual_ip: gateway,
            version: env!("CARGO_PKG_VERSION").to_string(),
            name: self.server_display_name(group),
            client_secret: false,
            client_secret_hash: vec![],
            server_secret: false,
            online: true,
            wireguard: false,
            out_ips: vec![],
        }
    }

    fn poll_device_list<B: AsRef<[u8]>>(
        &self,
        _net_packet: NetPacket<B>,
        _addr: SocketAddr,
        context: &LinkVntContext,
    ) -> Result<Option<NetPacket<Vec<u8>>>> {
        let (ips, epoch, gateway) = {
            let guard = context.network_info.read();
            (
                clients_info(&guard.clients, context.virtual_ip),
                guard.epoch,
                guard.gateway_ip,
            )
        };
        let mut device_list = DeviceList::new();
        device_list.epoch = epoch as u32;
        let mut list: Vec<message::DeviceInfo> = ips.into_iter().map(|v| v.into()).collect();
        // 追加一条“服务端自身”的在线设备：客户端设备列表据此显示服务器状态与该 token 的有效期。
        // 该条目只用于展示，不参与打洞（原因见 server_device_info 注释）。
        list.push(self.server_device_info(&context.group, gateway).into());
        device_list.device_info_list = list;
        let bytes = device_list.write_to_bytes()?;
        let vec = vec![0u8; 12 + bytes.len() + ENCRYPTION_RESERVED];
        let mut device_list_packet = NetPacket::new_encrypt(vec)?;
        device_list_packet.set_protocol(Protocol::Service);
        device_list_packet.set_transport_protocol(service_packet::Protocol::PushDeviceList.into());
        device_list_packet.set_payload(&bytes)?;
        Ok(Some(device_list_packet))
    }
    fn up_client_status_info(
        &self,
        client_status_info: message::ClientStatusInfo,
        context: &LinkVntContext,
    ) {
        let mut status_info = ClientStatusInfo::default();
        let iplist = &mut status_info.p2p_list;
        *iplist = client_status_info
            .p2p_list
            .iter()
            .map(|v| v.next_ip.into())
            .collect();
        status_info.up_stream = client_status_info.up_stream;
        status_info.down_stream = client_status_info.down_stream;
        status_info.is_cone =
            client_status_info.nat_type.enum_value_or_default() == message::PunchNatType::Cone;
        status_info.update_time = Local::now();
        if let Some(v) = context
            .network_info
            .write()
            .clients
            .get_mut(&client_status_info.source)
        {
            v.client_status = Some(status_info);
        }
    }
    async fn wg_ipv4<B: AsRef<[u8]>>(
        &self,
        context: &LinkVntContext,
        net_packet: NetPacket<B>,
    ) -> anyhow::Result<()> {
        let source = net_packet.source();
        let dest = net_packet.destination();
        let destination = u32::from(dest);
        if destination == context.virtual_ip {
            return Ok(());
        }
        if dest.is_broadcast() || dest == context.broadcast {
            // 广播
            for peer in context.network_info.read().clients.values() {
                if !peer.online || destination == peer.virtual_ip {
                    continue;
                }
                if let Some(sender) = &peer.wg_sender {
                    if let Err(e) = sender.try_send((net_packet.payload().to_vec(), source)) {
                        log::info!("广播到对端wg失败 {}->{},{}", source, dest, e);
                    }
                }
            }
        } else if let Some(peer) = context.network_info.read().clients.get(&destination) {
            // 点对点
            if peer.online {
                if let Some(sender) = &peer.wg_sender {
                    if let Err(e) = sender.try_send((net_packet.payload().to_vec(), source)) {
                        log::info!("发送到对端wg失败 {}->{},{}", source, dest, e);
                    }
                }
            }
        }
        Ok(())
    }
    fn broadcast<B: AsRef<[u8]>>(
        &self,
        context: &LinkVntContext,
        net_packet: NetPacket<B>,
        exclude: &[Ipv4Addr],
    ) -> io::Result<()> {
        let client_secret = net_packet.is_encrypt();
        let destination = u32::from(net_packet.destination());
        for (ip, client_info) in &context.network_info.read().clients {
            if client_info.online
                && destination != *ip
                && client_info.client_secret == client_secret
                && client_info.wireguard.is_none()
                && !exclude.contains(&(*ip).into())
            {
                if let Some(sender) = &client_info.tcp_sender {
                    let _ = sender.try_send(net_packet.buffer().to_vec());
                } else {
                    let _ = self
                        .udp
                        .try_send_to(net_packet.buffer(), client_info.address);
                }
            }
        }
        Ok(())
    }
}

pub struct RegisterClientRequest {
    pub group_id: String,
    // ip 0表示自动分配
    pub virtual_ip: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub netmask: Ipv4Addr,
    // 自动分配虚拟IP的起始偏移(网段内第几个地址)，0 或 1 表示从网段最小可用地址开始
    pub ip_start: u8,

    // 允许分配不一样的ip
    pub allow_ip_change: bool,
    // 设备ID
    pub device_id: String,
    // 版本
    pub version: String,
    // 名称
    pub name: String,
    // 客户端间是否加密
    pub client_secret: bool,
    // 加密hash
    pub client_secret_hash: Vec<u8>,
    // 和服务端是否加密
    pub server_secret: bool,
    // 链接服务器的来源地址
    pub address: SocketAddr,
    pub tcp_sender: Option<Sender<Vec<u8>>>,
    // 是否在线
    pub online: bool,
    // wireguard客户端公钥
    pub wireguard: Option<[u8; 32]>,
    // 客户端上报的子网代理网段 (network, mask)
    pub out_ips: Vec<(u32, u32)>,
}

pub struct RegisterClientResponse {
    timestamp: i64,
    pub virtual_ip: Ipv4Addr,
    // 纪元号
    pub epoch: u64,
    pub client_list: Vec<SimpleClientInfo>,
    // 因与其他设备重复而被忽略的网段 (network, mask)
    pub ignored_out_ips: Vec<(u32, u32)>,
}

pub async fn generate_ip(
    cache: &AppCache,
    register_request: RegisterClientRequest,
) -> anyhow::Result<RegisterClientResponse> {
    let gateway: u32 = register_request.gateway.into();
    let netmask: u32 = register_request.netmask.into();
    let network: u32 = gateway & netmask;
    let mut virtual_ip: u32 = register_request.virtual_ip.into();
    let device_id = register_request.device_id;
    let allow_ip_change = register_request.allow_ip_change;
    let group_id = register_request.group_id;
    let ip_start = register_request.ip_start;
    let v = cache
        .virtual_network
        .optionally_get_with(group_id.clone(), || {
            (
                Duration::from_secs(7 * 24 * 3600),
                Arc::new(parking_lot::const_rwlock(NetworkInfo::new(
                    network, netmask, gateway,
                ))),
            )
        })
        .await;
    // 网段内可用地址范围(不含网关与广播)：用于校验自带虚拟IP是否落在网段内
    let all_range = network.saturating_add(1)..gateway | (!netmask);
    // 自动分配的地址范围：从 ip_start 指定的偏移开始，默认从网段内第 100 个地址起，
    // 低位地址(如 1-99)留给注册时自带虚拟IP的设备；偏移非法时回退为网段最小可用地址
    let auto_begin = network.saturating_add(ip_start as u32);
    let auto_range_begin = if auto_begin > network && auto_begin < (gateway | (!netmask)) {
        auto_begin
    } else {
        network.saturating_add(1)
    };
    let ip_range = auto_range_begin..gateway | (!netmask);
    let timestamp = Local::now().timestamp();
    let mut lock = v.write();
    // token 在线设备数上限：两级相互独立，先判系统级、再判该 token 自己的上限，
    // 任一超限即拒绝注册；已在线的设备重连时不占新名额。两级上限互不联动，
    // 因此备份、恢复或把 token 数据换到另一台服务端时无需处理两者之间的关系。
    let online_others = lock
        .clients
        .values()
        .filter(|c| c.online && c.device_id != device_id)
        .count();
    let system_limit = cache.system_online_limit();
    if system_limit > 0 && online_others >= system_limit as usize {
        log::warn!(
            "token在线设备数已达系统级上限({}),拒绝注册: group_id={:?}, device_id={:?}",
            system_limit,
            group_id,
            device_id
        );
        Err(Error::AddressExhausted)?
    }
    let token_limit = cache.token_online_limit(&group_id);
    if token_limit > 0 && online_others >= token_limit as usize {
        log::warn!(
            "token在线设备数已达该token自己的上限({}),拒绝注册: group_id={:?}, device_id={:?}",
            token_limit,
            group_id,
            device_id
        );
        Err(Error::AddressExhausted)?
    }
    let mut insert = true;
    if virtual_ip != 0 {
        if gateway == virtual_ip || !all_range.contains(&virtual_ip) {
            Err(Error::InvalidIp)?
        }
        //指定了ip
        if let Some(info) = lock.clients.get_mut(&virtual_ip) {
            if info.device_id != device_id {
                //ip被占用了,并且不能更改ip
                if !allow_ip_change {
                    Err(Error::IpAlreadyExists)?
                }
                // 重新挑选ip
                virtual_ip = 0;
            } else {
                insert = false;
            }
        }
    }
    let mut old_ip = 0;
    if insert {
        // 找到上一次用的ip
        for (ip, x) in &lock.clients {
            if x.device_id == device_id {
                if virtual_ip == 0 {
                    virtual_ip = *ip;
                } else {
                    old_ip = *ip;
                }
                break;
            }
        }
    }

    if virtual_ip == 0 {
        // 从小到大找一个未使用的ip
        for ip in ip_range {
            if ip == lock.gateway_ip {
                continue;
            }
            if !lock.clients.contains_key(&ip) {
                virtual_ip = ip;
                break;
            }
        }
    }
    if virtual_ip == 0 {
        log::error!("地址使用完:{:?}", lock);
        Err(Error::AddressExhausted)?
    }
    // 子网代理网段：调用方已按掩码规范化（见 parse_out_ips），这里登记并决定是否下发
    // 每条网段带两个状态：enabled(是否下发) 与 manual(是否人工设置过)
    //   人工设置过的(manual=true)沿用落盘状态，不按规则重算；
    //   未人工设置的，本设备上报时若同组已有其它设备启用同一网段，则本条停用
    let reported: Vec<(u32, u32)> = register_request.out_ips.clone();
    let mut entries: Vec<OutIpEntry> = Vec::new();
    let mut ignored: Vec<(u32, u32)> = Vec::new();
    for (network, mask) in reported.iter().copied() {
        // 1) 人工设置优先：启用/停用都由管理员决定
        if let Some(enabled) = cache.subnet_store.get(&group_id, virtual_ip, network, mask) {
            entries.push(OutIpEntry::new(network, mask, enabled, true));
            if !enabled {
                ignored.push((network, mask));
            }
            continue;
        }
        // 2) 自动判定：同组其它设备已启用同一网段视为冲突，后报者停用
        let mut conflict = false;
        for (ip, other) in lock.clients.iter() {
            if *ip == virtual_ip || other.device_id.as_str() == device_id.as_str() {
                continue;
            }
            // 长期离线设备的上报网段视同已释放，不再占用网段
            if is_out_ip_stale(other) {
                continue;
            }
            if other
                .out_ips
                .iter()
                .any(|e| e.enabled && e.mask == mask && (e.network & mask) == network)
            {
                conflict = true;
                break;
            }
        }
        if conflict {
            log::warn!(
                "子网代理网段与其它设备重复,已停用不下发:{} device_id={:?}",
                Ipv4Addr::from(network),
                device_id
            );
            entries.push(OutIpEntry::new(network, mask, false, false));
            ignored.push((network, mask));
        } else {
            entries.push(OutIpEntry::new(network, mask, true, false));
        }
    }
    // 该设备此前人工设置过、但本次未再上报的网段，记录一并清理
    for rec in cache.subnet_store.list_device(&group_id, virtual_ip) {
        if !reported.iter().any(|&(n, m)| n == rec.network && m == rec.mask) {
            cache
                .subnet_store
                .remove(&group_id, virtual_ip, rec.network, rec.mask);
        }
    }
    // 便于排查子网代理：把本次登记结果打到日志里，一眼看出服务端是否收到了设备上报的网段
    if !entries.is_empty() {
        let enabled_list: Vec<(u32, u32)> = entries
            .iter()
            .filter(|e| e.enabled)
            .map(|e| (e.network, e.mask))
            .collect();
        fn fmt_list(list: &[(u32, u32)]) -> String {
            list.iter()
                .map(|&(n, m)| format!("{}/{}", Ipv4Addr::from(n), m.count_ones()))
                .collect::<Vec<String>>()
                .join(",")
        }
        log::info!(
            "子网代理网段登记 device_id={:?} 下发=[{}] 停用=[{}]",
            device_id,
            fmt_list(&enabled_list),
            fmt_list(&ignored)
        );
    }
    let info = if old_ip == 0 {
        lock.clients
            .entry(virtual_ip)
            .or_insert_with(ClientInfo::default)
    } else {
        let client_info = lock.clients.remove(&old_ip).unwrap();
        lock.clients
            .entry(virtual_ip)
            .or_insert_with(|| client_info)
    };
    info.name = register_request.name;
    info.device_id = device_id;
    info.version = register_request.version;
    info.client_secret = register_request.client_secret;
    info.client_secret_hash = register_request.client_secret_hash;
    info.server_secret = register_request.server_secret;
    info.address = register_request.address;
    info.online = register_request.online;
    info.wireguard = register_request.wireguard;
    info.virtual_ip = virtual_ip;
    info.tcp_sender = register_request.tcp_sender;
    info.last_join_time = Local::now();
    info.timestamp = timestamp;
    info.out_ips = entries;
    lock.epoch += 1;
    let response = RegisterClientResponse {
        timestamp,
        virtual_ip: virtual_ip.into(),
        epoch: lock.epoch,
        client_list: clients_info(&lock.clients, virtual_ip),
        ignored_out_ips: ignored,
    };
    Ok(response)
}

/// 上报网段规范化：掩码为 0 的丢弃，网络地址按掩码对齐
fn parse_out_ips(subnets: &[message::Subnet]) -> Vec<(u32, u32)> {
    let mut list: Vec<(u32, u32)> = Vec::new();
    for subnet in subnets.iter() {
        let mask = subnet.mask;
        if mask == 0 {
            continue;
        }
        let network = subnet.network & mask;
        if !list.iter().any(|&(n, m)| n == network && m == mask) {
            list.push((network, mask));
        }
    }
    list
}

fn subnet_of(network: u32, mask: u32) -> message::Subnet {
    let mut subnet = message::Subnet::new();
    subnet.network = network;
    subnet.mask = mask;
    subnet
}
fn clients_info(clients: &HashMap<u32, ClientInfo>, current_ip: u32) -> Vec<SimpleClientInfo> {
    clients
        .iter()
        .filter(|&(_, dev)| dev.virtual_ip != current_ip)
        .map(|(_, device_info)| device_info.into())
        .collect()
}
impl From<SimpleClientInfo> for message::DeviceInfo {
    fn from(value: SimpleClientInfo) -> Self {
        let mut dev = message::DeviceInfo::new();
        dev.virtual_ip = value.virtual_ip;
        dev.name = value.name;
        dev.device_status = if value.online { 0 } else { 1 };
        dev.client_secret = value.client_secret;
        if value.online {
            dev.client_secret_hash = value.client_secret_hash;
        }
        dev.wireguard = value.wireguard;
        // 只下发处于启用状态的网段，被停用的不下发
        dev.out_ips = value
            .out_ips
            .into_iter()
            .filter(|e| e.enabled)
            .map(|e| subnet_of(e.network, e.mask))
            .collect();
        dev
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_display_name_embeds_token_expiry() {
        // 不在管理列表里（白名单未启用）：按永久有效展示
        assert_eq!(compose_server_name(None), "服务器-永久有效");

        // 有效期 0 天：永久有效
        let mut permanent = TokenRecord::new("t");
        permanent.valid_days = 0;
        permanent.activate_date = Some("2026-01-01".to_string());
        assert_eq!(compose_server_name(Some(&permanent)), "服务器-永久有效");

        // 设了有效期但尚未首次注册：未激活
        let mut inactive = TokenRecord::new("t");
        inactive.valid_days = 30;
        assert_eq!(compose_server_name(Some(&inactive)), "服务器-未激活");

        let today = chrono::Local::now().date_naive();

        // 已过期：启用日 = 今天 - 10 天，有效期 3 天 → 到期日为 7 天前
        let mut expired = TokenRecord::new("t");
        expired.valid_days = 3;
        expired.activate_date = Some(
            (today - chrono::Duration::days(10))
                .format(DATE_FMT)
                .to_string(),
        );
        let expired_on = (today - chrono::Duration::days(10))
            .checked_add_signed(chrono::Duration::days(3))
            .unwrap();
        assert_eq!(
            compose_server_name(Some(&expired)),
            format!("服务器-已过期{}", expired_on.format(DATE_FMT))
        );

        // 未到期：启用日 = 今天，有效期 7 天
        let mut valid = TokenRecord::new("t");
        valid.valid_days = 7;
        valid.activate_date = Some(today.format(DATE_FMT).to_string());
        let expire_on = today.checked_add_signed(chrono::Duration::days(7)).unwrap();
        assert_eq!(
            compose_server_name(Some(&valid)),
            format!("服务器-到期{}", expire_on.format(DATE_FMT))
        );
    }
}
