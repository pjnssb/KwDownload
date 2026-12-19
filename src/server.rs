//! HTTP 服务装配：CORS、路由表与静态目录托管。

use crate::constants::{BACKEND_VERSION, MIN_FRONTEND_VERSION};
use crate::prelude::*;
use axum::{
    http::{HeaderName, Method},
    routing::{get, post},
    Router,
};
use tower_http::{
    cors::{Any, CorsLayer},
    services::ServeDir,
};

pub async fn run_server(
    state: AppState,
    port: u16,
    no_browser: bool,
    auto_provision_frontend: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    // 启动自检：若缺失前端静态目录则按 BACKEND_VERSION / MIN_FRONTEND_VERSION 自动从 GitHub Releases 补全
    crate::update::release::ensure_frontend_assets(&state, auto_provision_frontend).await;

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static("x-frontend-version"),
        ]);

    let static_dir = state.paths.static_dir.clone();

    // 后端纯 API 路由（/api/*）与纯静态前端目录（ServeDir）彻底解耦：
    // 编译期不内嵌任何前端源码，前端可独立部署到 Nginx/CDN 或独立热替换 static/。
    let app = Router::new()
        .route("/api/version", get(crate::update::handlers::handle_version))
        .route(
            "/api/update/check",
            get(crate::update::handlers::handle_update_check),
        )
        .route(
            "/api/update/frontend",
            post(crate::update::handlers::handle_update_frontend),
        )
        .route(
            "/api/update/backend",
            post(crate::update::handlers::handle_update_backend),
        )
        .route(
            "/api/update/apply",
            post(crate::update::handlers::handle_update_apply),
        )
        .route(
            "/api/config",
            get(crate::api::config::handle_get_config)
                .post(crate::api::config::handle_save_gateway_config),
        )
        .route(
            "/api/config/save",
            post(crate::api::config::handle_save_gateway_config),
        )
        .route(
            "/api/auth/status",
            get(crate::api::config::handle_auth_status),
        )
        .route(
            "/api/auth/register-device",
            post(crate::auth::device::handle_register_device),
        )
        .route(
            "/api/auth/refresh-token",
            post(crate::auth::device::handle_refresh_token),
        )
        .route("/api/claim_vip", post(crate::auth::vip::handle_claim_vip))
        .route(
            "/api/login/qr_start",
            post(crate::auth::login::handle_qr_start),
        )
        .route(
            "/api/login/qr_check",
            post(crate::auth::login::handle_qr_check),
        )
        .route("/api/search", get(crate::api::music::handle_search))
        .route(
            "/api/download",
            post(crate::api::music::handle_kugou_download),
        )
        .route(
            "/api/download/status",
            get(crate::api::music::handle_download_status),
        )
        .route("/api/playlist", get(crate::playlist::handle_user_playlist))
        .route(
            "/api/playlist/tracks",
            get(crate::playlist::handle_playlist_tracks),
        )
        .route(
            "/api/forge_link",
            post(crate::api::config::handle_forge_link),
        )
        .route("/api/lyrics/get", get(crate::library::handle_lyrics_get))
        .route("/api/check_paths", get(crate::library::handle_check_paths))
        .route("/api/select_dir", get(crate::media::handle_select_dir))
        .route(
            "/api/paths/config",
            post(crate::library::handle_save_paths_config),
        )
        .route("/api/move_assets", post(crate::media::handle_move_assets))
        .route("/api/check_local", get(crate::media::handle_check_local))
        .route("/api/play_local", get(crate::media::handle_play_local))
        .route(
            "/api/local_lyrics_assets",
            get(crate::library::handle_local_lyrics_assets),
        )
        .route("/api/embed_lyrics", post(crate::media::handle_embed_lyrics))
        .route("/api/cover_proxy", get(crate::media::handle_cover_proxy))
        .route("/api/shutdown", post(crate::media::handle_shutdown))
        .route("/", get(crate::pages::handle_root_page))
        .route("/atelier", get(crate::pages::handle_atelier_page))
        .fallback_service(ServeDir::new(&static_dir))
        .layer(cors)
        .with_state(state);

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    println!("============================================================");
    println!(
        " 🦀 KwDownload Rust 后端 {}（最低兼容前端 {}）已就绪",
        BACKEND_VERSION, MIN_FRONTEND_VERSION
    );
    println!(" 本地 API / Web 服务: http://localhost:{}", port);
    println!(" 静态前端目录: {}", static_dir.display());
    println!(" 提示: 请不要关闭该终端窗口");
    println!("============================================================");

    if !no_browser {
        let _ = webbrowser::open(&format!("http://localhost:{}", port));
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
