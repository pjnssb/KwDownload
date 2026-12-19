//! 设备注册与 Token 刷新。

use crate::client::kugou_request;
use crate::config::{ensure_device_identity, load_kugou_config, save_kugou_config};
use crate::constants::{
    APPID, CLIENTVER, DEFAULT_DEVICE_MAC, LITE_LOGIN_AES_IV, LITE_LOGIN_AES_KEY, LITE_T1_AES_IV,
    LITE_T1_AES_KEY, LITE_T2_AES_IV, LITE_T2_AES_KEY, LITE_T2_DEVICE_SALT, USER_AGENT,
};
use crate::crypto::{
    calculate_mid, crypto_aes_decrypt, crypto_aes_encrypt, crypto_aes_encrypt_with_key_iv,
    crypto_rsa_encrypt, current_timestamp, playlist_aes_decrypt, playlist_aes_encrypt,
    rsa_encrypt_pkcs1, sign_android_params,
};
use crate::model::{AppState, KuGouBaseParams};
use crate::prelude::*;
use serde_json::{json, Value};
pub async fn register_kugou_device(
    client: &reqwest::Client,
    base_params: &KuGouBaseParams,
) -> Result<String, String> {
    let guid = base_params.guid.as_deref().unwrap_or("").trim();
    let token = base_params.token.as_deref().unwrap_or("").trim();
    let userid = match &base_params.userid {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => "".to_string(),
    };

    if guid.is_empty() || token.is_empty() || userid.is_empty() || userid == "0" {
        return Err("设备注册缺少必要参数 (请先扫码登录获取 guid/token/userid)".to_string());
    }

    let device_payload = json!({
        "availableRamSize": 12884901888i64,
        "availableRomSize": 429496729600i64,
        "availableSDSize": 429496725504i64,
        "basebandVer": "",
        "batteryLevel": 87,
        "batteryStatus": 3,
        "brand": "OnePlus",
        "buildSerial": "unknown",
        "device": "PKX110",
        "imei": guid,
        "imsi": "",
        "manufacturer": "OnePlus",
        "uuid": guid,
        "accelerometer": true,
        "accelerometerValue": "",
        "gravity": true,
        "gravityValue": "",
        "gyroscope": true,
        "gyroscopeValue": "",
        "light": true,
        "lightValue": "",
        "magnetic": true,
        "magneticValue": "",
        "orientation": true,
        "orientationValue": "",
        "pressure": false,
        "pressureValue": "",
        "step_counter": true,
        "step_counterValue": "",
        "temperature": false,
        "temperatureValue": "",
    });

    let encrypted = playlist_aes_encrypt(&device_payload, None)?;
    let temp_key = encrypted["key"].as_str().unwrap_or_default();
    let data_str = encrypted["str"].as_str().unwrap_or_default();

    let rsa_payload = json!({
        "aes": temp_key,
        "uid": userid,
        "token": token,
    });
    let p = rsa_encrypt_pkcs1(&rsa_payload)?;

    let mut query_params = BTreeMap::new();
    query_params.insert("part".to_string(), json!(1));
    query_params.insert("platid".to_string(), json!(1));
    query_params.insert("p".to_string(), json!(p));

    let clienttime = current_timestamp();
    let dfid = base_params.dfid.clone().unwrap_or_else(|| "-".to_string());
    let mid = base_params
        .mid
        .clone()
        .unwrap_or_else(|| calculate_mid(guid));

    query_params
        .entry("dfid".to_string())
        .or_insert(json!(dfid));
    query_params.entry("mid".to_string()).or_insert(json!(mid));
    query_params.entry("uuid".to_string()).or_insert(json!("-"));
    query_params
        .entry("appid".to_string())
        .or_insert(json!(APPID));
    query_params
        .entry("clientver".to_string())
        .or_insert(json!(CLIENTVER));
    query_params
        .entry("clienttime".to_string())
        .or_insert(json!(clienttime));
    query_params
        .entry("token".to_string())
        .or_insert(json!(token));
    query_params
        .entry("userid".to_string())
        .or_insert(json!(userid));

    let signature = sign_android_params(&query_params, data_str);
    query_params.insert("signature".to_string(), json!(signature));

    let url = "https://userservice.kugou.com/risk/v2/r_register_dev";
    let req = client
        .post(url)
        .header("User-Agent", USER_AGENT)
        .header("dfid", &dfid)
        .header("clienttime", clienttime.to_string())
        .header("mid", &mid)
        .header("kg-rc", "1")
        .header("kg-thash", "5d816a0")
        .header("kg-rec", "1")
        .header("kg-rf", "B9EDA08A64250DEFFBCADDEE00F8F25F")
        .header("Content-Type", "application/json")
        .query(&query_params)
        .body(data_str.to_string());

    let resp = req
        .send()
        .await
        .map_err(|e| format!("设备注册网络请求失败: {}", e))?;
    let resp_bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取响应内容失败: {}", e))?;

    let body = if let Ok(b64_str) = String::from_utf8(resp_bytes.to_vec()) {
        if let Ok(decrypted) = playlist_aes_decrypt(&b64_str, temp_key) {
            decrypted
        } else if let Ok(j) = serde_json::from_str::<Value>(&b64_str) {
            j
        } else {
            let b64_encoded = base64::engine::general_purpose::STANDARD.encode(&resp_bytes);
            playlist_aes_decrypt(&b64_encoded, temp_key).unwrap_or(json!({}))
        }
    } else {
        let b64_encoded = base64::engine::general_purpose::STANDARD.encode(&resp_bytes);
        playlist_aes_decrypt(&b64_encoded, temp_key).unwrap_or(json!({}))
    };

    let status = body.get("status").and_then(|s| s.as_i64()).unwrap_or(0);
    if status != 1 {
        let msg = body
            .get("error_msg")
            .or_else(|| body.get("msg"))
            .or_else(|| body.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("酷狗服务器拒绝了设备注册请求");
        return Err(msg.to_string());
    }

    let dfid_val = body
        .get("data")
        .and_then(|d| d.get("dfid"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if dfid_val.is_empty() {
        return Err("酷狗服务器未下发有效 DFID".to_string());
    }

    Ok(dfid_val.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenRefreshResult {
    pub token: String,
    pub t1: String,
    pub userid: Value,
    pub vip_type: Value,
    pub vip_token: String,
}

pub async fn refresh_kugou_token(
    client: &reqwest::Client,
    base_params: &KuGouBaseParams,
) -> Result<TokenRefreshResult, String> {
    let guid = base_params.guid.as_deref().unwrap_or("").trim();
    let dev = base_params.dev.as_deref().unwrap_or("").trim();
    let mac = base_params
        .mac
        .as_deref()
        .unwrap_or(DEFAULT_DEVICE_MAC)
        .trim();
    let mid = base_params.mid.as_deref().unwrap_or("").trim();
    let dfid = base_params.dfid.as_deref().unwrap_or("-").trim();
    let token = base_params.token.as_deref().unwrap_or("").trim();
    let userid_val = base_params.userid.clone().unwrap_or(json!(0));

    if guid.is_empty() || token.is_empty() || dev.is_empty() || mac.is_empty() || mid.is_empty() {
        return Err("Token 刷新缺少必要设备或账号参数".to_string());
    }

    // 若 DFID 为空或为 "-"，先自动调用设备注册
    let actual_dfid = if dfid.is_empty() || dfid == "-" {
        register_kugou_device(client, base_params).await?
    } else {
        dfid.to_string()
    };

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let login_proof_val = crypto_aes_encrypt(
        &json!({
            "clienttime": now_ms / 1000,
            "token": token
        }),
        Some(LITE_LOGIN_AES_KEY),
        Some(LITE_LOGIN_AES_IV),
    )?;
    let login_proof = login_proof_val.as_str().unwrap_or_default();

    let encrypted_params_val = crypto_aes_encrypt(&json!({}), None, None)?;
    let enc_params_key = encrypted_params_val["key"].as_str().unwrap_or_default();
    let enc_params_str = encrypted_params_val["str"].as_str().unwrap_or_default();

    let public_key_proof = crypto_rsa_encrypt(&json!({
        "clienttime_ms": now_ms,
        "key": enc_params_key
    }))?;

    let t2_text = format!(
        "{}|{}|{}|{}|{}",
        guid, LITE_T2_DEVICE_SALT, mac, dev, now_ms
    );
    let t2 = crypto_aes_encrypt_with_key_iv(&t2_text, LITE_T2_AES_KEY, LITE_T2_AES_IV)?;

    let t1_raw = base_params.t1.as_deref().unwrap_or("");
    let t1_text = format!("{}|{}", t1_raw, now_ms);
    let t1 = crypto_aes_encrypt_with_key_iv(&t1_text, LITE_T1_AES_KEY, LITE_T1_AES_IV)?;

    let payload = json!({
        "dfid": actual_dfid,
        "p3": login_proof,
        "plat": 1,
        "t1": t1,
        "t2": t2,
        "t3": "MCwwLDAsMCwwLDAsMCwwLDA=",
        "pk": public_key_proof,
        "params": enc_params_str,
        "userid": userid_val,
        "clienttime_ms": now_ms,
        "dev": dev,
    });

    let clienttime = (now_ms / 1000) as u64;
    let mut query_params = BTreeMap::new();
    query_params.insert("dfid".to_string(), json!(actual_dfid));
    query_params.insert("mid".to_string(), json!(mid));
    query_params.insert("uuid".to_string(), json!("-"));
    query_params.insert("appid".to_string(), json!(APPID));
    query_params.insert("clientver".to_string(), json!(CLIENTVER));
    query_params.insert("clienttime".to_string(), json!(clienttime));
    query_params.insert("token".to_string(), json!(token));
    query_params.insert("userid".to_string(), userid_val.clone());

    let body_str = serde_json::to_string(&payload).unwrap_or_default();
    let signature = sign_android_params(&query_params, &body_str);
    query_params.insert("signature".to_string(), json!(signature));

    let url = "http://login.user.kugou.com/v5/login_by_token";
    let req = client
        .post(url)
        .header("User-Agent", USER_AGENT)
        .header("dfid", &actual_dfid)
        .header("clienttime", clienttime.to_string())
        .header("mid", mid)
        .header("kg-rc", "1")
        .header("kg-thash", "5d816a0")
        .header("kg-rec", "1")
        .header("kg-rf", "B9EDA08A64250DEFFBCADDEE00F8F25F")
        .header("Content-Type", "application/json")
        .query(&query_params)
        .json(&payload);

    let resp = req
        .send()
        .await
        .map_err(|e| format!("Token 刷新网络请求失败: {}", e))?;
    let body = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("解析 Token 刷新响应失败: {}", e))?;

    let status = body.get("status").and_then(|s| s.as_i64()).unwrap_or(0);
    if status != 1 {
        let msg = body
            .get("error_msg")
            .or_else(|| body.get("msg"))
            .or_else(|| body.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("酷狗服务器拒绝了 Token 刷新请求");
        return Err(msg.to_string());
    }

    let mut data = body.get("data").cloned().unwrap_or(json!({}));
    if let Some(secu_params) = data.get("secu_params").and_then(|s| s.as_str()) {
        if let Ok(decrypted) = crypto_aes_decrypt(secu_params, enc_params_key, None) {
            if let Some(obj) = decrypted.as_object() {
                if let Some(target) = data.as_object_mut() {
                    for (k, v) in obj {
                        target.insert(k.clone(), v.clone());
                    }
                }
            } else if let Some(t) = decrypted.as_str() {
                if let Some(target) = data.as_object_mut() {
                    target.insert("token".to_string(), json!(t));
                }
            }
        }
    }

    let new_token = data
        .get("token")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    if new_token.is_empty() {
        return Err("Token 刷新响应中未找到有效 Token".to_string());
    }

    let new_t1 = data
        .get("t1")
        .and_then(|s| s.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| t1_raw.to_string());
    let new_userid = data.get("userid").cloned().unwrap_or(userid_val);
    let new_vip_type = data
        .get("vip_type")
        .cloned()
        .unwrap_or_else(|| base_params.vip_type.clone().unwrap_or(json!(0)));
    let new_vip_token = data
        .get("vip_token")
        .and_then(|s| s.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| base_params.vip_token.clone().unwrap_or_default());

    Ok(TokenRefreshResult {
        token: new_token,
        t1: new_t1,
        userid: new_userid,
        vip_type: new_vip_type,
        vip_token: new_vip_token,
    })
}

pub async fn handle_register_device(State(state): State<AppState>) -> Json<Value> {
    let mut cfg = load_kugou_config(&state.paths);
    ensure_device_identity(&mut cfg.base_params);

    match register_kugou_device(&state.http_client, &cfg.base_params).await {
        Ok(dfid) => {
            cfg.base_params.dfid = Some(dfid.clone());
            cfg.base_params.dfid_source = Some("server".to_string());
            save_kugou_config(&state.paths, &cfg);
            Json(json!({
                "status": "success",
                "message": format!("酷狗设备注册成功，已取得服务端签发 DFID: {}...", &dfid[..8.min(dfid.len())]),
                "dfid": dfid
            }))
        }
        Err(e) => Json(json!({
            "status": "error",
            "message": format!("酷狗设备注册失败: {}", e)
        })),
    }
}

pub async fn handle_refresh_token(State(state): State<AppState>) -> Json<Value> {
    let mut cfg = load_kugou_config(&state.paths);
    let token = cfg
        .base_params
        .token
        .as_ref()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if token.is_empty() {
        return Json(json!({
            "status": "error",
            "message": "当前未配置有效登录 Token，请先点击“扫码登录”"
        }));
    }

    match refresh_kugou_token(&state.http_client, &cfg.base_params).await {
        Ok(refreshed) => {
            cfg.base_params.token = Some(refreshed.token.clone());
            cfg.base_params.t1 = Some(refreshed.t1);
            cfg.base_params.userid = Some(refreshed.userid);
            cfg.base_params.vip_type = Some(refreshed.vip_type);
            cfg.base_params.vip_token = Some(refreshed.vip_token);
            save_kugou_config(&state.paths, &cfg);
            Json(json!({
                "status": "success",
                "message": "酷狗概念版 Token 与登录态已成功续期刷新"
            }))
        }
        Err(e) => {
            // 如果刷新失败，回退尝试查询一次 VIP 状态
            let mut params = BTreeMap::new();
            params.insert("busi_type".to_string(), json!("concept"));
            if let Ok(body) = kugou_request(
                &state.http_client,
                Method::GET,
                "https://kugouvip.kugou.com",
                "/v1/get_union_vip",
                params,
                None,
                false,
                false,
                &cfg.base_params,
                None,
            )
            .await
            {
                if let Some(data) = body.get("data") {
                    if let Some(vt) = data.get("vip_type").or_else(|| data.get("VipType")) {
                        cfg.base_params.vip_type = Some(vt.clone());
                    }
                    if let Some(vtoken) = data
                        .get("vip_token")
                        .or_else(|| data.get("VipToken"))
                        .and_then(|v| v.as_str())
                    {
                        cfg.base_params.vip_token = Some(vtoken.to_string());
                    }
                    save_kugou_config(&state.paths, &cfg);
                }
            }
            Json(json!({
                "status": "error",
                "message": format!("Token 续期失败: {}", e)
            }))
        }
    }
}
