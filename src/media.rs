//! 本地媒体与文件管理 API：路径配置、播放、内嵌歌词、移动、封面代理、关机。

use crate::config::{load_kugou_config, save_kugou_config};
use crate::library::{
    check_file_embedded_lyrics, load_lyrics_cache_map, resolve_local_asset_path,
    save_lyrics_cache_map,
};
use crate::model::AppState;
use crate::prelude::*;
use crate::tags::embed_lyrics_to_audio_file;
use serde_json::{json, Value};
pub async fn handle_check_local(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let path_str = query.get("path").cloned().unwrap_or_default();
    let cfg = load_kugou_config(&state.paths);
    let p = resolve_local_asset_path(&state.paths, &cfg, &path_str);

    Json(json!({
        "status": "success",
        "exists": p.exists()
    }))
}

pub async fn handle_play_local(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let task_id = query.get("task_id").cloned().unwrap_or_default();
    let cfg = load_kugou_config(&state.paths);

    let file_path = if !task_id.is_empty() {
        let lock = state.tasks.read().unwrap();
        lock.get(&task_id).map(|t| PathBuf::from(&t.path))
    } else if let Some(p_str) = query.get("path") {
        Some(resolve_local_asset_path(&state.paths, &cfg, p_str))
    } else {
        None
    };

    if let Some(p) = file_path {
        if p.exists() {
            if let Ok(bytes) = fs::read(&p) {
                let mime = if p.extension().and_then(|s| s.to_str()) == Some("flac") {
                    "audio/flac"
                } else if p.extension().and_then(|s| s.to_str()) == Some("m4a") {
                    "audio/mp4"
                } else {
                    "audio/mpeg"
                };

                return Response::builder()
                    .header(header::CONTENT_TYPE, mime)
                    .body(Body::from(bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }
        }
    }

    StatusCode::NOT_FOUND.into_response()
}

pub async fn handle_embed_lyrics(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let audio_path_str = payload
        .get("audio_path")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let lrc_text = payload.get("lrc_text").and_then(|v| v.as_str());

    let cfg = load_kugou_config(&state.paths);
    let path = resolve_local_asset_path(&state.paths, &cfg, audio_path_str);

    let final_lrc = if let Some(t) = lrc_text {
        t.to_string()
    } else {
        let lrc_file = path.with_extension("lrc");
        fs::read_to_string(lrc_file).unwrap_or_default()
    };

    if final_lrc.is_empty() {
        return Json(json!({"ok": false, "message": "歌词内容为空"}));
    }

    match embed_lyrics_to_audio_file(&path, &final_lrc) {
        Ok(_) => {
            // Update lyrics_cache.json
            let mut cache = load_lyrics_cache_map(&state.paths);
            check_file_embedded_lyrics(&path, audio_path_str, &mut cache);
            save_lyrics_cache_map(&state.paths, &cache);
            Json(json!({"ok": true, "message": "歌词内嵌成功"}))
        }
        Err(e) => Json(json!({"ok": false, "message": e})),
    }
}

pub async fn handle_select_dir() -> Json<Value> {
    tokio::task::spawn_blocking(|| {
        let output = std::process::Command::new("powershell")
            .args(&[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.FolderBrowserDialog; $f.Description = '请选择下载保存文件夹'; $f.ShowNewFolderButton = $true; if ($f.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $f.SelectedPath }",
            ])
            .output();

        match output {
            Ok(out) => {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    Json(json!({"status": "success", "path": s}))
                } else {
                    Json(json!({"status": "cancelled", "message": "用户取消了选择"}))
                }
            }
            Err(e) => Json(json!({"status": "error", "message": format!("调用文件夹选择器失败: {}", e)})),
        }
    })
    .await
    .unwrap_or_else(|_| Json(json!({"status": "error", "message": "系统线程异常"})))
}

pub async fn handle_move_assets(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("normal");
    let dest_dir_str = payload
        .get("dest_dir")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if dest_dir_str.is_empty() {
        return Json(json!({"status": "error", "message": "目标路径不能为空"}));
    }

    let mut cfg = load_kugou_config(&state.paths);
    let src_dir = if kind == "split" {
        cfg.split_download_dir.clone().unwrap_or_else(|| {
            state
                .paths
                .downloads_dir
                .join("伴奏分离")
                .to_string_lossy()
                .to_string()
        })
    } else {
        cfg.download_dir
            .clone()
            .unwrap_or_else(|| state.paths.downloads_dir.to_string_lossy().to_string())
    };

    let src_path = PathBuf::from(&src_dir);
    let dest_path = PathBuf::from(dest_dir_str);

    if src_path == dest_path {
        return Json(json!({"status": "error", "message": "源路径与目标路径相同，无需移动"}));
    }

    let _ = fs::create_dir_all(&dest_path);

    let mut moved_count = 0;
    if src_path.exists() {
        if let Ok(entries) = fs::read_dir(&src_path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(file_name) = p.file_name() {
                    let target_p = dest_path.join(file_name);
                    if target_p.exists() {
                        let _ = fs::remove_file(&target_p);
                    }
                    if fs::rename(&p, &target_p).is_ok()
                        || (fs::copy(&p, &target_p).is_ok() && fs::remove_file(&p).is_ok())
                    {
                        moved_count += 1;
                    }
                }
            }
        }
    }

    if kind == "split" {
        cfg.split_download_dir = Some(dest_path.to_string_lossy().to_string());
    } else {
        cfg.download_dir = Some(dest_path.to_string_lossy().to_string());
    }
    save_kugou_config(&state.paths, &cfg);

    Json(json!({
        "status": "success",
        "message": format!("已成功迁移 {} 个文件，并更新为默认路径", moved_count),
        "moved_count": moved_count
    }))
}

pub async fn handle_cover_proxy(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let img_url = query.get("url").cloned().unwrap_or_default();
    if img_url.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    match state.http_client.get(&img_url).send().await {
        Ok(resp) => {
            let content_type = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("image/jpeg")
                .to_string();

            if let Ok(bytes) = resp.bytes().await {
                Response::builder()
                    .header(header::CONTENT_TYPE, content_type)
                    .body(Body::from(bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            } else {
                StatusCode::BAD_GATEWAY.into_response()
            }
        }
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

pub async fn handle_shutdown() -> Json<Value> {
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        std::process::exit(0);
    });
    Json(json!({"status": "success", "message": "正在关闭后台服务..."}))
}
