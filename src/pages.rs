//! 静态页面入口（仅从磁盘读取 static/，零编译期前端耦合）。

use crate::constants::BACKEND_VERSION;
use crate::model::AppState;
use crate::prelude::*;
/// 纯静态入口（仅从磁盘读取 static/，零编译期前端耦合）
pub async fn handle_static_page(static_dir: &Path, filename: &str) -> Response {
    let target = static_dir.join(filename);
    match fs::read_to_string(&target) {
        Ok(content) => Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from(content))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(_) => {
            let notice = format!(
                "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><title>KwDownload API Ready</title>\
                 <body style=\"font-family:system-ui,sans-serif;max-width:640px;margin:48px auto;padding:0 20px;line-height:1.7\">\
                 <h2>KwDownload 后端 API 服务运行中（{}）</h2>\
                 <p>当前未在 <code>{}</code> 检测到前端静态文件（<code>{}</code>）。</p>\
                 <p>你可以独立部署前端并指向本服务 API，或点击下方接口自动从 GitHub Releases 拉取匹配前端：</p>\
                 <button onclick=\"fetch('/api/update/frontend',{{method:'POST',headers:{{'Content-Type':'application/json'}},body:'{{}}'}}).then(r=>r.json()).then(d=>{{alert(d.message||JSON.stringify(d));if(d.status==='success')location.reload();}})\">立即拉取匹配前端包</button>\
                 </body></html>",
                BACKEND_VERSION,
                static_dir.display(),
                filename
            );
            (StatusCode::SERVICE_UNAVAILABLE, Html(notice)).into_response()
        }
    }
}

pub async fn handle_root_page(State(state): State<AppState>) -> Response {
    handle_static_page(&state.paths.static_dir, "index.html").await
}

pub async fn handle_atelier_page(State(state): State<AppState>) -> Response {
    handle_static_page(&state.paths.static_dir, "atelier.html").await
}
