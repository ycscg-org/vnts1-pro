use std::collections::HashMap;
use std::net;
use std::sync::Arc;

use actix_web::dev::Service;
use actix_web::web::Data;
use actix_web::{get, middleware, post, web, App, HttpRequest, HttpResponse, HttpServer};

use actix_web_static_files::ResourceFiles;

use base64::engine::general_purpose;
use base64::Engine;

use crate::core::server::web::service::VntsWebService;
use crate::core::server::web::vo::req::{
    CreateWGData, LoginData, RemoveClientReq, SubnetSwitchReq, SubscriptionReq, TokenLimitSaveReq,
    WhiteTokenDeleteReq, WhiteTokenImportReq, WhiteTokenRestoreReq, WhiteTokenSaveReq,
};

use crate::core::server::web::vo::ResponseMessage;
use crate::core::store::cache::AppCache;
use crate::ConfigInfo;

mod service;
mod vo;

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

#[post("/api/login")]
async fn login(service: Data<VntsWebService>, data: web::Json<LoginData>) -> HttpResponse {
    match service.login(data.0).await {
        Ok(auth) => HttpResponse::Ok().json(ResponseMessage::success(auth)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e)),
    }
}

/// 服务端版本与运行参数：无需登录即可获取，供后台界面显示服务端版本号
#[get("/api/version")]
async fn version_get(service: Data<VntsWebService>) -> HttpResponse {
    HttpResponse::Ok().json(ResponseMessage::success(service.version()))
}

/// 同 version_get，兼容前端统一的 POST 调用
#[post("/api/version")]
async fn version(service: Data<VntsWebService>) -> HttpResponse {
    HttpResponse::Ok().json(ResponseMessage::success(service.version()))
}

#[post("/api/group_list")]
async fn group_list(_req: HttpRequest, service: Data<VntsWebService>) -> HttpResponse {
    let info = service.group_list();
    HttpResponse::Ok().json(ResponseMessage::success(info))
}
#[post("/api/remove_client")]
async fn remove_client(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<RemoveClientReq>,
) -> HttpResponse {
    service.remove_client(data.0);
    HttpResponse::Ok().json(ResponseMessage::success("success"))
}
#[post("/api/private_key")]
async fn private_key(_req: HttpRequest, service: Data<VntsWebService>) -> HttpResponse {
    let private_key = service.gen_wg_private_key();
    HttpResponse::Ok().json(ResponseMessage::success(private_key))
}
#[post("/api/create_wg_config")]
async fn create_wg_config(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<CreateWGData>,
) -> HttpResponse {
    match service.create_wg_config(data.0).await {
        Ok(wg_config) => HttpResponse::Ok().json(ResponseMessage::success(wg_config)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e.to_string())),
    }
}
#[post("/api/group_info")]
async fn group_info(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    group: web::Json<HashMap<String, String>>,
) -> HttpResponse {
    if let Some(group) = group.get("group") {
        let info = service.group_info(group.to_string());
        HttpResponse::Ok().json(ResponseMessage::success(info))
    } else {
        HttpResponse::Ok().json(ResponseMessage::fail("no group found".into()))
    }
}

/// 启用/停用某台设备上报的子网代理网段（需要登录）
#[post("/api/subnet_switch")]
async fn subnet_switch(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<SubnetSwitchReq>,
) -> HttpResponse {
    match service.subnet_switch(data.0) {
        Ok(()) => HttpResponse::Ok().json(ResponseMessage::success("success")),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e)),
    }
}

/// 读取 token 白名单（需要登录）
#[post("/api/white_token")]
async fn white_token(_req: HttpRequest, service: Data<VntsWebService>) -> HttpResponse {
    HttpResponse::Ok().json(ResponseMessage::success(service.white_token()))
}

/// 保存 token 管理设置（需要登录）：一次保存白名单、有效期、中继与设备数量限制，
/// 落盘保存并立即生效。系统级单 token 上限与各 token 自己的上限各自校验，互不联动
#[post("/api/white_token_save")]
async fn white_token_save(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<WhiteTokenSaveReq>,
) -> HttpResponse {
    match service.white_token_save(data.0) {
        Ok(info) => HttpResponse::Ok().json(ResponseMessage::success(info)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e)),
    }
}

/// 批量导入 token（YAML/CSV 文本内容，需要登录）：只追加新 token，
/// 内容里出现已存在的 token 时整份拒绝、不做任何改动
#[post("/api/white_token_import")]
async fn white_token_import(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<WhiteTokenImportReq>,
) -> HttpResponse {
    match service.white_token_import(data.0) {
        Ok(info) => HttpResponse::Ok().json(ResponseMessage::success(info)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e)),
    }
}

/// 导出 token 备份（需要登录）：返回整份白名单设置的 YAML 文本
#[post("/api/white_token_export")]
async fn white_token_export(_req: HttpRequest, service: Data<VntsWebService>) -> HttpResponse {
    HttpResponse::Ok().json(ResponseMessage::success(service.white_token_export()))
}

/// 从备份文件恢复 token 列表（需要登录）：整体覆盖列表，白名单总开关保持不变
#[post("/api/white_token_restore")]
async fn white_token_restore(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<WhiteTokenRestoreReq>,
) -> HttpResponse {
    match service.white_token_restore(data.0) {
        Ok(info) => HttpResponse::Ok().json(ResponseMessage::success(info)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e)),
    }
}

/// 删除一个组网 token（需要登录）：从白名单移除该 token（若在列表里），并把使用它的
/// 在线设备全部踢下线（设备收到断开包后重新握手注册）；白名单启用时列表中已无该 token，
/// 设备将无法再注册，等于停用并删除这个 token
#[post("/api/white_token_delete")]
async fn white_token_delete(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<WhiteTokenDeleteReq>,
) -> HttpResponse {
    match service.white_token_delete(data.0).await {
        Ok(info) => HttpResponse::Ok().json(ResponseMessage::success(info)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e)),
    }
}

/// 读取 token 在线设备数上限（需要登录）
#[post("/api/token_limit")]
async fn token_limit(_req: HttpRequest, service: Data<VntsWebService>) -> HttpResponse {
    HttpResponse::Ok().json(ResponseMessage::success(service.token_limit()))
}

/// 保存 token 在线设备数上限（需要登录，落盘保存并立即生效）
#[post("/api/token_limit_save")]
async fn token_limit_save(
    _req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<TokenLimitSaveReq>,
) -> HttpResponse {
    HttpResponse::Ok().json(ResponseMessage::success(service.token_limit_save(data.0)))
}

/// 生成订阅配置：返回完整客户端配置和可直接拉取的订阅链接（需要登录）
#[post("/api/subscription")]
async fn subscription(
    req: HttpRequest,
    service: Data<VntsWebService>,
    data: web::Json<SubscriptionReq>,
) -> HttpResponse {
    let conn = req.connection_info();
    let scheme = conn.scheme().to_string();
    let host = conn.host().to_string();
    match service.gen_subscription(data.0, &scheme, &host) {
        Ok(info) => HttpResponse::Ok().json(ResponseMessage::success(info)),
        Err(e) => HttpResponse::Ok().json(ResponseMessage::fail(e.to_string())),
    }
}

/// 订阅内容：无需登录，GET 该链接即返回配置内容（链接本身即访问凭据）
#[get("/sub/{payload}")]
async fn subscription_link(payload: web::Path<String>) -> HttpResponse {
    let payload = payload.into_inner();
    match general_purpose::URL_SAFE_NO_PAD.decode(payload.as_bytes()) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => HttpResponse::Ok()
                .content_type("text/plain; charset=utf-8")
                .body(text),
            Err(_) => HttpResponse::BadRequest().body("订阅内容不是有效的文本"),
        },
        Err(_) => HttpResponse::BadRequest().body("订阅链接无效"),
    }
}

pub async fn start(
    lst: net::TcpListener,
    cache: AppCache,
    config: ConfigInfo,
    udp: Arc<tokio::net::UdpSocket>,
) -> std::io::Result<()> {
    let web_port = lst.local_addr().map(|addr| addr.port()).unwrap_or(0);
    let web_service = VntsWebService::new(cache, config, web_port, udp);
    HttpServer::new(move || {
        let generated = generate();
        App::new()
            .app_data(Data::new(web_service.clone()))
            .wrap_fn(|request, srv| {
                let path = request.path();
                if path == "/api/login"
                    || path == "/api/version"
                    || !path.contains("/api/")
                {
                    return srv.call(request);
                }
                let service: &Data<VntsWebService> = request.app_data().unwrap();
                if let Some(authorization) = request.headers().get("Authorization") {
                    if let Ok(auth) = authorization.to_str() {
                        if auth.starts_with("Bearer ") {
                            let auth = &auth["Bearer ".len()..];
                            if service.check_auth(&auth.to_string()) {
                                return srv.call(request);
                            }
                        }
                    }
                }
                Box::pin(async move {
                    Ok(request
                        .into_response(HttpResponse::Ok().json(ResponseMessage::unauthorized())))
                })
            })
            .wrap(middleware::Compress::default())
            .service(login)
            .service(version)
            .service(version_get)
            .service(remove_client)
            .service(private_key)
            .service(create_wg_config)
            .service(group_list)
            .service(group_info)
            .service(subnet_switch)
            .service(white_token)
            .service(white_token_save)
            .service(white_token_import)
            .service(white_token_export)
            .service(white_token_restore)
            .service(white_token_delete)
            .service(token_limit)
            .service(token_limit_save)
            .service(subscription)
            .service(subscription_link)
            .service(ResourceFiles::new("/", generated))
    })
    .listen(lst)?
    .run()
    .await
}
