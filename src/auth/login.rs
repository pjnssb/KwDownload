//! 扫码登录 API：二维码生成与登录状态轮询。

use crate::config::{load_kugou_config, save_kugou_config};
use crate::constants::{APPID, CLIENTVER, SRCAPPID, USER_AGENT};
use crate::crypto::{calculate_mid, current_timestamp, sign_web_params};
use crate::model::AppState;
use crate::prelude::*;
use serde_json::{json, Value};
// ============================================================================
// 登录与设备管理 API
// ============================================================================

pub fn generate_qrcode_data_url(content: &str) -> Result<String, String> {
    let code = QrCode::new(content.as_bytes()).map_err(|e| e.to_string())?;
    let image = code
        .render::<svg::Color>()
        .min_dimensions(240, 240)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build();
    let b64 = base64::engine::general_purpose::STANDARD.encode(image.as_bytes());
    Ok(format!("data:image/svg+xml;base64,{}", b64))
}

pub async fn handle_qr_start(State(state): State<AppState>) -> Json<Value> {
    let clienttime = current_timestamp();
    let mut cfg = load_kugou_config(&state.paths);

    // 确保设备指纹存在
    if cfg.base_params.guid.is_none() {
        let guid = uuid::Uuid::new_v4().to_string();
        cfg.base_params.mid = Some(calculate_mid(&guid));
        cfg.base_params.guid = Some(guid);
        cfg.base_params.dfid = Some("-".to_string());
        let _ = save_kugou_config(&state.paths, &cfg);
    }

    let dfid = cfg.base_params.dfid.unwrap_or_else(|| "-".to_string());
    let mid = cfg
        .base_params
        .mid
        .unwrap_or_else(|| calculate_mid("default-guid"));

    let mut params = BTreeMap::new();
    params.insert("appid".to_string(), json!(1001));
    params.insert("clientver".to_string(), json!(CLIENTVER));
    params.insert("type".to_string(), json!(1));
    params.insert("plat".to_string(), json!(4));
    params.insert(
        "qrcode_txt".to_string(),
        json!(format!(
            "https://h5.kugou.com/apps/loginQRCode/html/index.html?appid={}&",
            APPID
        )),
    );
    params.insert("srcappid".to_string(), json!(SRCAPPID));
    params.insert("clienttime".to_string(), json!(clienttime));
    params.insert("mid".to_string(), json!(&mid));
    params.insert("dfid".to_string(), json!(&dfid));
    params.insert("uuid".to_string(), json!("-"));

    let signature = sign_web_params(&params);
    params.insert("signature".to_string(), json!(signature));

    let url = "https://login-user.kugou.com/v2/qrcode";
    let resp = match state
        .http_client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("dfid", &dfid)
        .header("clienttime", clienttime.to_string())
        .header("mid", &mid)
        .header("kg-rc", "1")
        .header("kg-thash", "5d816a0")
        .header("kg-rec", "1")
        .header("kg-rf", "B9EDA08A64250DEFFBCADDEE00F8F25F")
        .query(&params)
        .send()
        .await
    {
        Ok(r) => r.json::<Value>().await.unwrap_or(json!({})),
        Err(e) => {
            return Json(json!({"status": "error", "message": format!("网络请求失败: {}", e)}))
        }
    };

    let data = resp.get("data").cloned().unwrap_or(json!({}));
    let qrcode_key = data
        .get("qrcode")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    if qrcode_key.is_empty() {
        return Json(json!({
            "status": "error",
            "message": format!("酷狗登录授权接口未返回有效识别码: {}", resp)
        }));
    }

    let raw_img = data
        .get("qrcode_img")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let qrcode_base64 = if !raw_img.is_empty() {
        raw_img.to_string()
    } else {
        let qr_url = format!(
            "https://h5.kugou.com/apps/loginQRCode/html/index.html?qrcode={}",
            qrcode_key
        );
        generate_qrcode_data_url(&qr_url).unwrap_or_default()
    };

    Json(json!({
        "status": "success",
        "qrcode_key": qrcode_key,
        "qrcode_base64": qrcode_base64,
        "data": data
    }))
}

pub async fn handle_qr_check(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let qr_key = payload
        .get("qrcode_key")
        .or_else(|| payload.get("qrcode"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    let clienttime = current_timestamp();
    let mut cfg = load_kugou_config(&state.paths);
    let dfid = cfg
        .base_params
        .dfid
        .clone()
        .unwrap_or_else(|| "-".to_string());
    let mid = cfg
        .base_params
        .mid
        .clone()
        .unwrap_or_else(|| calculate_mid("default-guid"));

    let mut params = BTreeMap::new();
    params.insert("plat".to_string(), json!(4));
    params.insert("appid".to_string(), json!(APPID));
    params.insert("clientver".to_string(), json!(CLIENTVER));
    params.insert("srcappid".to_string(), json!(SRCAPPID));
    params.insert("qrcode".to_string(), json!(qr_key));
    params.insert("clienttime".to_string(), json!(clienttime));
    params.insert("dfid".to_string(), json!(&dfid));
    params.insert("mid".to_string(), json!(&mid));
    params.insert("uuid".to_string(), json!("-"));

    let signature = sign_web_params(&params);
    params.insert("signature".to_string(), json!(signature));

    let url = "https://login-user.kugou.com/v2/get_userinfo_qrcode";
    let resp = match state
        .http_client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("dfid", &dfid)
        .header("clienttime", clienttime.to_string())
        .header("mid", &mid)
        .header("kg-rc", "1")
        .header("kg-thash", "5d816a0")
        .header("kg-rec", "1")
        .header("kg-rf", "B9EDA08A64250DEFFBCADDEE00F8F25F")
        .query(&params)
        .send()
        .await
    {
        Ok(r) => r.json::<Value>().await.unwrap_or(json!({})),
        Err(e) => return Json(json!({"status": "error", "message": format!("{}", e)})),
    };

    let data = resp.get("data").cloned().unwrap_or(json!({}));
    let status = data.get("status").and_then(|s| s.as_i64()).unwrap_or(0);
    let mut token = String::new();
    let mut userid = json!(0);

    if status == 4 {
        if let Some(t) = data.get("token").and_then(|v| v.as_str()) {
            token = t.to_string();
            cfg.base_params.token = Some(t.to_string());
        }
        if let Some(u) = data.get("userid") {
            userid = u.clone();
            cfg.base_params.userid = Some(u.clone());
        }
        if let Some(v) = data.get("vip_type") {
            cfg.base_params.vip_type = Some(v.clone());
        }
        if let Some(vt) = data.get("vip_token").and_then(|v| v.as_str()) {
            cfg.base_params.vip_token = Some(vt.to_string());
        }
        save_kugou_config(&state.paths, &cfg);
    }

    Json(json!({
        "status": "success",
        "login_status": status,
        "token": token,
        "userid": userid,
        "data": data
    }))
}
