//! 歌单 API 处理器（用户歌单与歌单曲目）。

use crate::client::kugou_request;
use crate::config::load_kugou_config;
use crate::model::AppState;
use crate::prelude::*;
use serde_json::{json, Value};
// ============================================================================
// 歌单 API 处理
// ============================================================================

pub async fn handle_user_playlist(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let pagesize: u32 = query
        .get("pagesize")
        .and_then(|p| p.parse().ok())
        .unwrap_or(30);

    let cfg = load_kugou_config(&state.paths);
    let userid_val = cfg.base_params.userid.clone().unwrap_or(json!(0));
    let token_val = cfg.base_params.token.clone().unwrap_or_default();

    let mut params = BTreeMap::new();
    params.insert("plat".to_string(), json!(1));
    params.insert("userid".to_string(), userid_val.clone());
    params.insert("token".to_string(), json!(token_val));

    let body = json!({
        "userid": userid_val,
        "token": token_val,
        "total_ver": 979,
        "type": 2,
        "page": page,
        "pagesize": pagesize
    });

    let mut headers = HashMap::new();
    headers.insert("x-router", "cloudlist.service.kugou.com");

    match kugou_request(
        &state.http_client,
        Method::POST,
        "https://gateway.kugou.com",
        "/v7/get_all_list",
        params,
        Some(body),
        false,
        false,
        &cfg.base_params,
        Some(headers),
    )
    .await
    {
        Ok(v) => Json(v),
        Err(e) => Json(json!({"status": 0, "message": e})),
    }
}

pub async fn handle_playlist_tracks(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let listid = query.get("listid").cloned().unwrap_or_default();
    let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let pagesize: u32 = query
        .get("pagesize")
        .and_then(|p| p.parse().ok())
        .unwrap_or(50);

    let cfg = load_kugou_config(&state.paths);
    let userid_val = cfg.base_params.userid.clone().unwrap_or(json!(0));
    let token_val = cfg.base_params.token.clone().unwrap_or_default();

    let mut params = BTreeMap::new();
    params.insert("plat".to_string(), json!(1));
    params.insert("userid".to_string(), userid_val.clone());
    params.insert("token".to_string(), json!(token_val));

    let body = json!({
        "listid": listid,
        "userid": userid_val,
        "token": token_val,
        "page": page,
        "pagesize": pagesize,
        "area_code": 1,
        "show_relate_goods": 0,
        "allplatform": 1,
        "show_cover": 1,
        "type": 0
    });

    let mut headers = HashMap::new();
    headers.insert("x-router", "cloudlist.service.kugou.com");

    match kugou_request(
        &state.http_client,
        Method::POST,
        "https://gateway.kugou.com",
        "/v4/get_list_all_file",
        params,
        Some(body),
        false,
        false,
        &cfg.base_params,
        Some(headers),
    )
    .await
    {
        Ok(v) => Json(v),
        Err(e) => Json(json!({"status": 0, "message": e})),
    }
}
