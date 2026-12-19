//! 本地歌词缓存与本地音频资产扫描 API。

use crate::client::get_kugou_krc;
use crate::config::{load_kugou_config, save_kugou_config};
use crate::krc::{convert_krc_to_elrc, convert_krc_to_lrc, parse_elrc_lines, parse_krc_lines};
use crate::model::{AppConfig, AppPaths, AppState};
use crate::prelude::*;
use crate::tags::has_embedded_lyrics;
use serde_json::{json, Value};
// ============================================================================
// 路径与本地歌词/文件管理
// ============================================================================

pub async fn handle_check_paths(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let download_dir = cfg
        .download_dir
        .unwrap_or_else(|| state.paths.downloads_dir.to_string_lossy().to_string());
    let split_download_dir = cfg.split_download_dir.unwrap_or_else(|| {
        state
            .paths
            .downloads_dir
            .join("伴奏分离")
            .to_string_lossy()
            .to_string()
    });

    Json(json!({
        "status": "success",
        "download_dir": download_dir,
        "split_download_dir": split_download_dir,
        "download_dir_exists": Path::new(&download_dir).is_dir(),
        "split_download_dir_exists": Path::new(&split_download_dir).is_dir()
    }))
}

pub async fn handle_save_paths_config(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let mut cfg = load_kugou_config(&state.paths);
    if let Some(d) = payload.get("download_dir").and_then(|v| v.as_str()) {
        let _ = fs::create_dir_all(d);
        cfg.download_dir = Some(d.to_string());
    }
    if let Some(s) = payload.get("split_download_dir").and_then(|v| v.as_str()) {
        let _ = fs::create_dir_all(s);
        cfg.split_download_dir = Some(s.to_string());
    }

    if save_kugou_config(&state.paths, &cfg) {
        Json(json!({"status": "success", "message": "下载路径配置保存成功"}))
    } else {
        Json(json!({"status": "error", "message": "保存配置失败"}))
    }
}

pub fn load_lyrics_cache_map(paths: &AppPaths) -> HashMap<String, Value> {
    if let Ok(content) = fs::read_to_string(&paths.lyrics_cache_file) {
        if let Ok(val) = serde_json::from_str::<Value>(&content) {
            if let Some(files) = val.get("files").and_then(|f| f.as_object()) {
                return files.clone().into_iter().collect();
            } else if let Some(obj) = val.as_object() {
                return obj.clone().into_iter().collect();
            }
        }
    }
    HashMap::new()
}

pub fn save_lyrics_cache_map(paths: &AppPaths, cache: &HashMap<String, Value>) {
    let output = json!({ "files": cache });
    if let Ok(content) = serde_json::to_string_pretty(&output) {
        let tmp = paths.lyrics_cache_file.with_extension("tmp");
        if fs::write(&tmp, content).is_ok() {
            let _ = fs::rename(tmp, &paths.lyrics_cache_file);
        }
    }
}

pub fn resolve_local_asset_path(paths: &AppPaths, config: &AppConfig, p: &str) -> PathBuf {
    let download_dir = config
        .download_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.downloads_dir.clone());
    let split_dir = config
        .split_download_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.downloads_dir.join("伴奏分离"));

    if let Some(stripped) = p.strip_prefix("normal:") {
        download_dir.join(stripped.replace('/', "\\"))
    } else if let Some(stripped) = p.strip_prefix("split:") {
        split_dir.join(stripped.replace('/', "\\"))
    } else {
        let pb = PathBuf::from(p);
        if pb.is_absolute() && pb.exists() {
            pb
        } else if download_dir.join(p).exists() {
            download_dir.join(p)
        } else if split_dir.join(p).exists() {
            split_dir.join(p)
        } else {
            download_dir.join(p)
        }
    }
}

pub fn check_file_embedded_lyrics(
    audio_path: &Path,
    rel_key: &str,
    cache: &mut HashMap<String, Value>,
) -> bool {
    let Ok(meta) = audio_path.metadata() else {
        return false;
    };
    let Ok(mtime) = meta.modified() else {
        return false;
    };
    let mtime_secs = mtime
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();

    for key in &[
        rel_key,
        audio_path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or(""),
    ] {
        if !key.is_empty() {
            if let Some(item) = cache.get(*key) {
                if let Some(cached_mtime) = item.get("mtime").and_then(|m| m.as_f64()) {
                    if (cached_mtime - mtime_secs).abs() < 1.0 {
                        if let Some(embedded) = item.get("has_embedded").and_then(|e| e.as_bool()) {
                            return embedded;
                        }
                    }
                }
            }
        }
    }

    let embedded = has_embedded_lyrics(audio_path);

    cache.insert(
        rel_key.to_string(),
        json!({
            "mtime": mtime_secs,
            "has_embedded": embedded
        }),
    );

    embedded
}

pub async fn handle_local_lyrics_assets(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let scope = query
        .get("scope")
        .cloned()
        .unwrap_or_else(|| "all".to_string());
    let cfg = load_kugou_config(&state.paths);
    let download_dir = cfg
        .download_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| state.paths.downloads_dir.clone());
    let split_dir = cfg
        .split_download_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| state.paths.downloads_dir.join("伴奏分离"));

    let mut cache = load_lyrics_cache_map(&state.paths);
    let mut assets = Vec::new();
    let mut split_groups: HashMap<String, Value> = HashMap::new();

    let scan_targets = [(download_dir.clone(), false), (split_dir.clone(), true)];

    for (root_dir, is_split_root) in &scan_targets {
        if !root_dir.is_dir() {
            continue;
        }

        fn walk_dir(dir: &Path, cb: &mut impl FnMut(&Path)) {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        walk_dir(&p, cb);
                    } else if p.is_file() {
                        cb(&p);
                    }
                }
            }
        }

        walk_dir(root_dir, &mut |file_path| {
            let Some(ext) = file_path.extension().and_then(|s| s.to_str()) else {
                return;
            };
            let ext_lower = ext.to_lowercase();
            if !["mp3", "flac", "m4a", "wav", "mp4"].contains(&ext_lower.as_str()) {
                return;
            }

            let rel_path = file_path.strip_prefix(root_dir).unwrap_or(file_path);
            let rel_path_str = rel_path.to_string_lossy().replace('\\', "/");
            let in_split = *is_split_root || rel_path_str.starts_with("伴奏分离");
            let prefix = if in_split { "split:" } else { "normal:" };
            let audio_path_prefixed = format!("{}{}", prefix, rel_path_str);

            let lrc_path = file_path.with_extension("lrc");
            let has_lrc = lrc_path.exists();
            let lrc_path_prefixed = if has_lrc {
                let rel_lrc = lrc_path
                    .strip_prefix(root_dir)
                    .unwrap_or(&lrc_path)
                    .to_string_lossy()
                    .replace('\\', "/");
                format!("{}{}", prefix, rel_lrc)
            } else {
                String::new()
            };

            let file_stem = file_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("未知");
            let has_embedded =
                check_file_embedded_lyrics(file_path, &audio_path_prefixed, &mut cache);

            let is_supported = ["mp3", "flac", "m4a"].contains(&ext_lower.as_str());
            let item = json!({
                "audio_path": audio_path_prefixed,
                "name": file_stem,
                "format": ext_lower,
                "supported": is_supported,
                "has_lrc": has_lrc,
                "lrc_path": lrc_path_prefixed,
                "has_embedded": has_embedded,
                "kind": if in_split { "split" } else { "normal" }
            });

            if in_split {
                let group_name = if *is_split_root {
                    rel_path
                        .components()
                        .next()
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .unwrap_or_else(|| "伴奏分离".to_string())
                } else {
                    let mut comps = rel_path.components();
                    comps.next();
                    comps
                        .next()
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .unwrap_or_else(|| "伴奏分离".to_string())
                };

                let entry = split_groups.entry(group_name.clone()).or_insert_with(|| {
                    json!({
                        "kind": "split",
                        "group": group_name,
                        "audio_paths": [],
                        "lrc_path": "",
                        "supported": true,
                        "has_lrc": false,
                        "has_embedded": true
                    })
                });

                if let Some(paths_arr) = entry.get_mut("audio_paths").and_then(|a| a.as_array_mut())
                {
                    paths_arr.push(json!(audio_path_prefixed));
                }
                if has_lrc
                    && entry
                        .get("lrc_path")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .is_empty()
                {
                    entry["lrc_path"] = json!(lrc_path_prefixed);
                    entry["has_lrc"] = json!(true);
                }
                if !["mp3", "flac", "m4a"].contains(&ext_lower.as_str()) {
                    entry["supported"] = json!(false);
                }
                if !has_embedded {
                    entry["has_embedded"] = json!(false);
                }
                if has_embedded {
                    entry["has_lrc"] = json!(true);
                }
            } else {
                assets.push(item);
            }
        });
    }

    save_lyrics_cache_map(&state.paths, &cache);

    let split_assets: Vec<Value> = split_groups.into_values().collect();
    let final_assets = match scope.as_str() {
        "normal" => assets,
        "split" => split_assets,
        _ => {
            let mut combined = assets;
            combined.extend(split_assets);
            combined
        }
    };

    Json(json!({
        "status": "success",
        "assets": final_assets,
        "total": final_assets.len()
    }))
}

pub async fn handle_lyrics_get(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let hash = query.get("hash").cloned().unwrap_or_default();
    let lrc_path = query.get("lrc_path").cloned().unwrap_or_default();

    if !hash.is_empty() {
        // 一次请求同时给出逐句 LRC、逐字 eLRC 与逐字时间轴（krc_lines），前端按需选用。
        if let Some(krc_raw) = get_kugou_krc(&state.http_client, &hash).await {
            let lyrics = convert_krc_to_lrc(&krc_raw);
            let elrc = convert_krc_to_elrc(&krc_raw);
            let krc_lines = parse_krc_lines(&krc_raw);
            return Json(json!({
                "status": "success",
                "lyrics": lyrics,
                "elrc": elrc,
                "krc_lines": krc_lines,
                "source": "kugou"
            }));
        }
    }

    if !lrc_path.is_empty() {
        let cfg = load_kugou_config(&state.paths);
        let p = resolve_local_asset_path(&state.paths, &cfg, &lrc_path);
        if let Ok(content) = fs::read_to_string(p) {
            let elrc_lines = parse_elrc_lines(&content);
            if !elrc_lines.is_empty() {
                return Json(json!({
                    "status": "success",
                    "lyrics": content,
                    "krc_lines": elrc_lines,
                    "is_elrc": true
                }));
            }
            return Json(json!({"status": "success", "lyrics": content}));
        }
    }

    Json(json!({"status": "error", "message": "未找到歌词"}))
}
