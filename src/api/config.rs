//! 配置、网关链接与登录状态相关的 API 处理器。

use crate::client::{extract_gateway_download_url, get_kugou_song_url};
use crate::config::{load_kugou_config, save_kugou_config};
use crate::constants::{APPID, CLIENTVER, DEFAULT_GATEWAY_URL, PAGE_ID, PID, PPAGE_ID};
use crate::crypto::{calculate_mid, current_timestamp, sign_android_params, sign_key};
use crate::gateway::parse_gateway_link;
use crate::model::AppState;
use crate::prelude::*;
use serde_json::{json, Value};
pub async fn handle_get_config(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let has_token = cfg
        .base_params
        .token
        .as_ref()
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    let has_userid = match &cfg.base_params.userid {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s != "0" && !s.is_empty(),
        _ => false,
    };
    let config_ok = has_token && has_userid;

    Json(json!({
        "status": "success",
        "config": {
            "base_url": cfg.base_url.unwrap_or_else(|| DEFAULT_GATEWAY_URL.to_string()),
            "userid": cfg.base_params.userid,
            "dfid": cfg.base_params.dfid,
            "vip_type": cfg.base_params.vip_type,
            "has_token": has_token,
            "config_ok": config_ok,
            "download_dir": cfg.download_dir.unwrap_or_else(|| state.paths.downloads_dir.to_string_lossy().to_string()),
            "split_download_dir": cfg.split_download_dir.unwrap_or_else(|| state.paths.downloads_dir.join("伴奏分离").to_string_lossy().to_string())
        }
    }))
}

pub async fn handle_save_gateway_config(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let gateway_url = payload
        .get("gateway_url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim();

    if gateway_url.is_empty() {
        return Json(json!({"status": "error", "message": "网关 URL 不能为空"}));
    }

    match parse_gateway_link(gateway_url) {
        Ok((base_url, parsed_params)) => {
            let mut cfg = load_kugou_config(&state.paths);
            cfg.base_url = Some(base_url.clone());
            if parsed_params.dfid.is_some() {
                cfg.base_params.dfid = parsed_params.dfid;
            }
            if parsed_params.mid.is_some() {
                cfg.base_params.mid = parsed_params.mid;
            }
            if parsed_params.guid.is_some() {
                cfg.base_params.guid = parsed_params.guid;
            }
            if parsed_params.token.is_some() {
                cfg.base_params.token = parsed_params.token;
            }
            if parsed_params.userid.is_some() {
                cfg.base_params.userid = parsed_params.userid;
            }
            if parsed_params.dev.is_some() {
                cfg.base_params.dev = parsed_params.dev;
            }
            if parsed_params.mac.is_some() {
                cfg.base_params.mac = parsed_params.mac;
            }
            if parsed_params.appid.is_some() {
                cfg.base_params.appid = parsed_params.appid;
            }
            if parsed_params.clientver.is_some() {
                cfg.base_params.clientver = parsed_params.clientver;
            }

            if save_kugou_config(&state.paths, &cfg) {
                Json(json!({
                    "status": "success",
                    "message": "网关配置导入成功",
                    "config": {
                        "base_url": base_url,
                        "base_params": cfg.base_params
                    }
                }))
            } else {
                Json(json!({"status": "error", "message": "保存配置文件失败"}))
            }
        }
        Err(e) => Json(json!({"status": "error", "message": e})),
    }
}

pub async fn handle_forge_link(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let song_hash = payload
        .get("song_hash")
        .or_else(|| payload.get("hash"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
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
        .unwrap_or("128");
    let singername = payload
        .get("singername")
        .and_then(|v| v.as_str())
        .unwrap_or("未知歌手");
    let songname = payload
        .get("songname")
        .and_then(|v| v.as_str())
        .unwrap_or("未知歌曲");

    let cfg = load_kugou_config(&state.paths);
    let res = get_kugou_song_url(
        &state.http_client,
        song_hash,
        album_id,
        album_audio_id,
        quality,
        &cfg.base_params,
    )
    .await;

    match res {
        Ok(json_val) => {
            let download_url = extract_gateway_download_url(&json_val);

            let mid = cfg
                .base_params
                .mid
                .clone()
                .unwrap_or_else(|| calculate_mid("default-guid"));
            let userid = match &cfg.base_params.userid {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) => s.clone(),
                _ => "0".to_string(),
            };
            let dfid = cfg
                .base_params
                .dfid
                .clone()
                .unwrap_or_else(|| "-".to_string());
            let clienttime = current_timestamp();
            let key = sign_key(song_hash, &mid, &userid);

            let mut params = BTreeMap::new();
            params.insert("album_id".to_string(), json!(album_id));
            params.insert("area_code".to_string(), json!(1));
            params.insert("hash".to_string(), json!(song_hash.to_lowercase()));
            params.insert("ssa_flag".to_string(), json!("is_fromtrack"));
            params.insert("version".to_string(), json!(11430));
            params.insert("page_id".to_string(), json!(PAGE_ID));
            params.insert("quality".to_string(), json!(quality));
            params.insert("album_audio_id".to_string(), json!(album_audio_id));
            params.insert("behavior".to_string(), json!("play"));
            params.insert("pid".to_string(), json!(PID));
            params.insert("cmd".to_string(), json!(26));
            params.insert("pidversion".to_string(), json!(3001));
            params.insert("IsFreePart".to_string(), json!(0));
            params.insert("ppage_id".to_string(), json!(PPAGE_ID));
            params.insert("cdnBackup".to_string(), json!(1));
            params.insert("dfid".to_string(), json!(dfid));
            params.insert("mid".to_string(), json!(mid));
            params.insert("appid".to_string(), json!(APPID));
            params.insert("clientver".to_string(), json!(CLIENTVER));
            params.insert("clienttime".to_string(), json!(clienttime));
            params.insert("vipType".to_string(), json!(6));
            params.insert("ptype".to_string(), json!(0));
            params.insert("mtype".to_string(), json!(0));
            params.insert("key".to_string(), json!(key));
            if let Some(ref tok) = cfg.base_params.token {
                if !tok.is_empty() {
                    params.insert("token".to_string(), json!(tok));
                }
            }
            if userid != "0" {
                params.insert("userid".to_string(), json!(userid));
            }

            let signature = sign_android_params(&params, "");
            params.insert("signature".to_string(), json!(signature));

            let query_str: Vec<String> = params
                .iter()
                .map(|(k, v)| {
                    let s = match v {
                        Value::String(str_val) => str_val.clone(),
                        Value::Number(num) => num.to_string(),
                        Value::Bool(b) => b.to_string(),
                        other => serde_json::to_string(other).unwrap_or_default(),
                    };
                    format!("{}={}", k, s)
                })
                .collect();
            let gateway_url = format!(
                "{}?{}",
                cfg.base_url
                    .unwrap_or_else(|| DEFAULT_GATEWAY_URL.to_string()),
                query_str.join("&")
            );

            Json(json!({
                "status": "success",
                "gateway_url": gateway_url,
                "download_url": download_url,
                "gateway_response": json_val,
                "artist": singername,
                "title": songname,
                "quality": quality
            }))
        }
        Err(e) => Json(json!({"status": "error", "message": e})),
    }
}

pub async fn handle_auth_status(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let bp = &cfg.base_params;
    let has_guid = bp
        .guid
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_dev = bp
        .dev
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_mac = bp
        .mac
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_mid = bp
        .mid
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_identity = has_guid && has_dev && has_mac && has_mid;

    let dfid_str = bp.dfid.as_deref().unwrap_or("-");
    let has_dfid = !dfid_str.is_empty() && dfid_str != "-";
    let has_server_dfid = has_dfid && bp.dfid_source.as_deref() == Some("server");
    let has_token = bp
        .token
        .as_ref()
        .map(|t| !t.trim().is_empty())
        .unwrap_or(false);
    let has_user = match &bp.userid {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) > 0,
        Some(Value::String(s)) => !s.trim().is_empty() && s != "0",
        _ => false,
    };
    let has_t1 = bp
        .t1
        .as_ref()
        .map(|t| !t.trim().is_empty())
        .unwrap_or(false);

    Json(json!({
        "status": "success",
        "auth": {
            "is_logged_in": has_token,
            "userid": bp.userid.clone().unwrap_or(json!(0)),
            "dfid": dfid_str,
            "dfid_source": bp.dfid_source,
            "vip_type": bp.vip_type.clone().unwrap_or(json!(0)),
            "has_device_identity": has_identity,
            "has_server_dfid": has_server_dfid,
            "has_dfid": has_dfid,
            "has_token": has_token,
            "has_t1": has_t1,
            "can_register_device": has_token && has_user,
            "can_refresh_token": has_identity && has_dfid && has_token && has_user,
        }
    }))
}
