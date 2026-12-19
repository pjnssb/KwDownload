//! 搜索、下载与下载状态相关的 API 处理器。

use crate::client::{
    extract_gateway_download_url, get_kugou_krc, get_kugou_song_url, search_kugou,
};
use crate::config::load_kugou_config;
use crate::download::execute_download;
use crate::krc::{convert_krc_to_elrc, convert_krc_to_lrc};
use crate::model::{AppState, DownloadTask};
use crate::naming::{normalize_artist_title, parse_song_name_from_lrc, sanitize_filename};
use crate::prelude::*;
use serde_json::{json, Value};
pub async fn handle_search(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let keyword = query.get("keyword").cloned().unwrap_or_default();
    let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let pagesize: u32 = query
        .get("pagesize")
        .and_then(|p| p.parse().ok())
        .unwrap_or(30);

    let cfg = load_kugou_config(&state.paths);
    match search_kugou(
        &state.http_client,
        &keyword,
        page,
        pagesize,
        &cfg.base_params,
    )
    .await
    {
        Ok(val) => Json(val),
        Err(err) => Json(json!({"status": 0, "message": err})),
    }
}

pub async fn handle_kugou_download(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let hash_str = payload
        .get("song_hash")
        .or_else(|| payload.get("hash"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let standard_hash = payload
        .get("standard_hash")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let album_id = payload
        .get("album_id")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            payload
                .get("album_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
        })
        .unwrap_or(0);
    let album_audio_id = payload
        .get("album_audio_id")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            payload
                .get("album_audio_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
        })
        .unwrap_or(0);
    let quality = payload
        .get("quality")
        .and_then(|v| v.as_str())
        .unwrap_or("128")
        .to_string();
    let mut singername = payload
        .get("singername")
        .and_then(|v| v.as_str())
        .unwrap_or("未知歌手")
        .to_string();
    let mut songname = payload
        .get("songname")
        .and_then(|v| v.as_str())
        .unwrap_or("未知歌曲")
        .to_string();
    let embed_lyrics = payload
        .get("embed_lyrics")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let embed_split_lyrics = payload
        .get("embed_split_lyrics")
        .and_then(|v| v.as_bool())
        .unwrap_or(embed_lyrics);
    let elrc_lyrics = payload
        .get("elrc_lyrics")
        .and_then(|v| v.as_bool())
        .or_else(|| {
            payload
                .get("lyrics_format")
                .and_then(|v| v.as_str())
                .map(|s| s.eq_ignore_ascii_case("elrc"))
        })
        .unwrap_or(false);

    // 歌名规范化：歌名内嵌 "歌手 - 歌名" 时自动拆分补齐字段
    let (norm_singer, norm_title) = normalize_artist_title(&singername, &songname);
    singername = norm_singer;
    songname = norm_title;

    let cfg = load_kugou_config(&state.paths);
    let url_res = match get_kugou_song_url(
        &state.http_client,
        &hash_str,
        album_id,
        album_audio_id,
        &quality,
        &cfg.base_params,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return Json(json!({"status": "error", "message": e})),
    };

    let download_url = extract_gateway_download_url(&url_res);

    if download_url.is_empty() {
        return Json(json!({"status": "error", "message": "未能解析到有效音频下载直链"}));
    }

    // 伴奏分离下载（magic_* 音质）走独立目录 + MKV 扩展名
    let is_magic = quality.starts_with("magic_");
    let ext = if quality == "flac" || download_url.contains(".flac") {
        "flac"
    } else if download_url.contains(".m4a") {
        "m4a"
    } else if is_magic || download_url.contains(".mkv") {
        "mkv"
    } else {
        "mp3"
    };

    // 先按规范化后的 "歌手 - 歌名" 计算初始路径（后台任务解析歌词后可能更新为更准确的歌名）
    let safe_stem = sanitize_filename(&format!("{} - {}", singername, songname));
    let initial_save_path = if is_magic {
        let split_dir = cfg
            .split_download_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| state.paths.downloads_dir.join("伴奏分离"));
        split_dir
            .join(&safe_stem)
            .join(format!("{}.{}", safe_stem, ext))
    } else {
        let download_dir = cfg
            .download_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| state.paths.downloads_dir.clone());
        download_dir.join(format!("{}.{}", safe_stem, ext))
    };

    let task_id = uuid::Uuid::new_v4().simple().to_string();

    let task = DownloadTask {
        id: task_id.clone(),
        status: "pending".to_string(),
        progress: 0,
        downloaded: 0,
        total: 0,
        path: initial_save_path.to_string_lossy().to_string(),
        error_msg: String::new(),
        singername: singername.clone(),
        songname: songname.clone(),
        quality: quality.clone(),
        embed_lyrics,
        elrc_lyrics,
        source: "kugou".to_string(),
        embed_split_lyrics,
        standard_hash: standard_hash.clone(),
        embedded_files: Vec::new(),
        lyrics_path: String::new(),
        embed_error: String::new(),
        split_files: None,
    };

    state.tasks.write().unwrap().insert(task_id.clone(), task);

    // 异步任务：拉取歌词 → 解析更准确的歌名 → 下载（必要时伴奏分离）
    let state_clone = state.clone();
    let hash_clone = hash_str.to_string();
    let std_hash_clone = standard_hash.clone();
    let download_url_clone = download_url.to_string();
    let task_id_clone = task_id.clone();
    let quality_clone = quality.clone();
    let initial_save_path_clone = initial_save_path.clone();
    let safe_stem_clone = safe_stem.clone();
    let songname_clone = songname.clone();
    let embed_lyrics_clone = embed_lyrics;
    let embed_split_clone = embed_split_lyrics;
    let elrc_lyrics_clone = elrc_lyrics;

    tokio::spawn(async move {
        // 歌词优先使用 standard_hash 匹配（与 Python 版 ly_hash 逻辑一致）
        let ly_hash = if std_hash_clone.is_empty() {
            hash_clone
        } else {
            std_hash_clone
        };
        let lrc_text = get_kugou_krc(&state_clone.http_client, &ly_hash)
            .await
            .map(|krc| {
                if elrc_lyrics_clone {
                    convert_krc_to_elrc(&krc)
                } else {
                    convert_krc_to_lrc(&krc)
                }
            });

        // 歌词元数据歌名规范化：优先用 KRC/LRC 解析出的 "歌手 - 歌名" 命名
        let mut final_stem = safe_stem_clone.clone();
        if let Some(ref lrc) = lrc_text {
            let detected = parse_song_name_from_lrc(lrc);
            if !detected.is_empty() {
                final_stem = sanitize_filename(&detected);
            }
            // 校验：解析出的文件名必须包含搜索接口返回的歌名，否则强制 "歌手 - 歌名"
            if !songname_clone.is_empty()
                && !final_stem
                    .to_lowercase()
                    .contains(&songname_clone.to_lowercase())
            {
                final_stem = safe_stem_clone.clone();
            }
        }

        let final_save_path = if quality_clone.starts_with("magic_") {
            // 伴奏分离目录：<split_dir>/<歌名>/<歌名>.mkv
            let folder = initial_save_path_clone
                .parent()
                .and_then(|p| p.parent())
                .unwrap_or(&state_clone.paths.downloads_dir)
                .join(&final_stem);
            folder.join(format!("{}.{}", final_stem, ext))
        } else {
            let folder = initial_save_path_clone
                .parent()
                .unwrap_or(&state_clone.paths.downloads_dir);
            folder.join(format!("{}.{}", final_stem, ext))
        };

        // 同步任务记录中的最终路径
        {
            let mut lock = state_clone.tasks.write().unwrap();
            if let Some(t) = lock.get_mut(&task_id_clone) {
                t.path = final_save_path.to_string_lossy().to_string();
            }
        }

        execute_download(
            state_clone,
            task_id_clone,
            download_url_clone,
            final_save_path,
            lrc_text,
            embed_lyrics_clone,
            embed_split_clone,
            quality_clone.starts_with("magic_"),
        )
        .await;
    });

    Json(json!({
        "status": "success",
        "task_id": task_id,
        "elrc_lyrics": elrc_lyrics,
        "message": "已添加至下载队列"
    }))
}

pub async fn handle_download_status(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let task_id = query.get("task_id").cloned().unwrap_or_default();
    let lock = state.tasks.read().unwrap();
    if let Some(t) = lock.get(&task_id) {
        Json(json!({
            "status": t.status,
            "progress": t.progress,
            "downloaded": t.downloaded,
            "total": t.total,
            "path": t.path,
            "error_msg": t.error_msg,
            "singername": t.singername,
            "songname": t.songname,
            "quality": t.quality,
            "embed_lyrics": t.embed_lyrics,
            "elrc_lyrics": t.elrc_lyrics,
            "embed_split_lyrics": t.embed_split_lyrics,
            "embedded_files": t.embedded_files,
            "lyrics_path": t.lyrics_path,
            "embed_error": t.embed_error,
            "split_files": t.split_files
        }))
    } else {
        Json(json!({"status": "not_found", "message": "任务不存在"}))
    }
}
