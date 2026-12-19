//! 酷狗网络请求封装：搜索、播放直链、歌词获取。

use crate::constants::{APPID, CLIENTVER, PAGE_ID, PID, PPAGE_ID, USER_AGENT};
use crate::crypto::{
    calculate_mid, current_timestamp, sign_android_params, sign_key, sign_web_params,
};
use crate::krc::{convert_krc_to_lrc, decode_krc};
use crate::model::KuGouBaseParams;
use crate::prelude::*;
use serde_json::{json, Value};
// ============================================================================
// 酷狗网络请求封装
// ============================================================================

pub async fn kugou_request(
    client: &reqwest::Client,
    method: Method,
    base_url: &str,
    path: &str,
    mut params: BTreeMap<String, Value>,
    body: Option<Value>,
    is_web: bool,
    encrypt_key_flag: bool,
    base_params: &KuGouBaseParams,
    extra_headers: Option<HashMap<&str, &str>>,
) -> Result<Value, String> {
    let clienttime = current_timestamp();
    let dfid = base_params.dfid.clone().unwrap_or_else(|| "-".to_string());
    let mid = base_params
        .mid
        .clone()
        .unwrap_or_else(|| calculate_mid("default-guid"));
    let userid = match &base_params.userid {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => "0".to_string(),
    };
    let token = base_params.token.clone().unwrap_or_default();

    params.entry("dfid".to_string()).or_insert(json!(dfid));
    params.entry("mid".to_string()).or_insert(json!(mid));
    params.entry("uuid".to_string()).or_insert(json!("-"));
    params.entry("appid".to_string()).or_insert(json!(APPID));
    params
        .entry("clientver".to_string())
        .or_insert(json!(CLIENTVER));
    params
        .entry("clienttime".to_string())
        .or_insert(json!(clienttime));
    if !token.is_empty() {
        params.entry("token".to_string()).or_insert(json!(token));
    }
    if userid != "0" {
        params.entry("userid".to_string()).or_insert(json!(userid));
    }

    if encrypt_key_flag {
        let hash_str = params
            .get("hash")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let key_val = sign_key(hash_str, &mid, &userid);
        params.insert("key".to_string(), json!(key_val));
    }

    let body_str = if let Some(ref b) = body {
        serde_json::to_string(b).unwrap_or_default()
    } else {
        String::new()
    };

    let signature = if is_web {
        sign_web_params(&params)
    } else {
        sign_android_params(&params, &body_str)
    };
    params.insert("signature".to_string(), json!(signature));

    let full_url = format!("{}{}", base_url, path);
    let mut req = client.request(method, &full_url);

    req = req
        .header("User-Agent", USER_AGENT)
        .header("dfid", &dfid)
        .header("clienttime", clienttime.to_string())
        .header("mid", &mid)
        .header("kg-rc", "1")
        .header("kg-thash", "5d816a0")
        .header("kg-rec", "1")
        .header("kg-rf", "B9EDA08A64250DEFFBCADDEE00F8F25F");

    if let Some(headers) = extra_headers {
        for (k, v) in headers {
            req = req.header(k, v);
        }
    }

    let query_items: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| {
            let s = match v {
                Value::String(str_val) => str_val.clone(),
                Value::Number(num) => num.to_string(),
                Value::Bool(b) => b.to_string(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            (k.clone(), s)
        })
        .collect();

    req = req.query(&query_items);

    if let Some(b) = body {
        req = req.json(&b);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("网络请求失败: {}", e))?;
    let json_val = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("解析 JSON 失败: {}", e))?;
    Ok(json_val)
}

// ============================================================================
// 搜索、直链与歌词服务
// ============================================================================

pub async fn search_kugou(
    client: &reqwest::Client,
    keyword: &str,
    page: u32,
    pagesize: u32,
    base_params: &KuGouBaseParams,
) -> Result<Value, String> {
    let url = format!(
        "http://mobilecdn.kugou.com/api/v3/search/song?format=json&keyword={}&page={}&pagesize={}&showtype=1",
        urlencoding::encode(keyword),
        page,
        pagesize
    );

    if let Ok(resp) = client
        .get(&url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/115.0.0.0 Safari/537.36",
        )
        .send()
        .await
    {
        if let Ok(json_val) = resp.json::<Value>().await {
            if json_val.get("status").and_then(|s| s.as_i64()) == Some(1) {
                return Ok(json_val);
            }
        }
    }

    let mut params = BTreeMap::new();
    params.insert("platform".to_string(), json!("AndroidFilter"));
    params.insert("keyword".to_string(), json!(keyword));
    params.insert("page".to_string(), json!(page));
    params.insert("pagesize".to_string(), json!(pagesize));
    params.insert("cursor".to_string(), json!(0));

    kugou_request(
        client,
        Method::GET,
        "https://complexsearch.kugou.com",
        "/v6/search/complex",
        params,
        None,
        false,
        false,
        base_params,
        None,
    )
    .await
}

pub async fn get_kugou_song_url(
    client: &reqwest::Client,
    hash_str: &str,
    album_id: u64,
    album_audio_id: u64,
    quality: &str,
    base_params: &KuGouBaseParams,
) -> Result<Value, String> {
    let magic_qualities = ["piano", "acappella", "subwoofer", "ancient", "dj", "surnay"];
    let final_quality = if magic_qualities.contains(&quality) {
        format!("magic_{}", quality)
    } else {
        quality.to_string()
    };

    let mut params = BTreeMap::new();
    params.insert("album_id".to_string(), json!(album_id));
    params.insert("area_code".to_string(), json!(1));
    params.insert("hash".to_string(), json!(hash_str.to_lowercase()));
    params.insert("ssa_flag".to_string(), json!("is_fromtrack"));
    params.insert("version".to_string(), json!(11430));
    params.insert("page_id".to_string(), json!(PAGE_ID));
    params.insert("quality".to_string(), json!(final_quality));
    params.insert("album_audio_id".to_string(), json!(album_audio_id));
    params.insert("behavior".to_string(), json!("play"));
    params.insert("pid".to_string(), json!(PID));
    params.insert("cmd".to_string(), json!(26));
    params.insert("pidversion".to_string(), json!(3001));
    params.insert("IsFreePart".to_string(), json!(0));
    params.insert("ppage_id".to_string(), json!(PPAGE_ID));
    params.insert("cdnBackup".to_string(), json!(1));
    params.insert("module".to_string(), json!(""));
    params.insert("clientver".to_string(), json!(11430));
    params.insert("vipType".to_string(), json!(6));
    params.insert("ptype".to_string(), json!(0));
    params.insert("mtype".to_string(), json!(0));

    let mut extra = HashMap::new();
    extra.insert("x-router", "trackercdn.kugou.com");

    kugou_request(
        client,
        Method::GET,
        "https://gateway.kugou.com",
        "/v5/url",
        params,
        None,
        false,
        true,
        base_params,
        Some(extra),
    )
    .await
}

pub fn extract_gateway_download_url(info: &Value) -> String {
    let extract_from_val = |v: Option<&Value>| -> Option<String> {
        match v {
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    Some(trimmed.to_string())
                } else {
                    None
                }
            }
            Some(Value::Array(arr)) => {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
                None
            }
            _ => None,
        }
    };

    for field in &["url", "backupUrl", "backupurl", "backup_url", "url_list"] {
        if let Some(u) = extract_from_val(info.get(*field)) {
            return u;
        }
    }

    if let Some(data) = info.get("data") {
        if let Some(arr) = data.as_array() {
            for item in arr {
                for field in &["url", "backupUrl", "backupurl", "backup_url", "url_list"] {
                    if let Some(u) = extract_from_val(item.get(*field)) {
                        return u;
                    }
                }
            }
        } else if let Some(obj) = data.as_object() {
            for field in &["url", "backupUrl", "backupurl", "backup_url", "url_list"] {
                if let Some(u) = extract_from_val(obj.get(*field)) {
                    return u;
                }
            }
        }
    }

    String::new()
}

/// 拉取酷狗官方 KRC（逐字歌词）并解密。
/// 前几个候选里只要有一个能解出非空 KRC 就返回，避免首条候选为空导致整首歌没歌词。
pub async fn get_kugou_krc(client: &reqwest::Client, hash_str: &str) -> Option<String> {
    let search_url = format!(
        "https://krcs.kugou.com/search?ver=1&man=yes&client=mobi&hash={}",
        hash_str
    );
    let resp = client.get(&search_url).send().await.ok()?;
    let json_val = resp.json::<Value>().await.ok()?;
    let candidates = json_val
        .get("candidates")
        .or_else(|| json_val.get("data"))
        .and_then(|v| v.as_array())?;

    for candidate in candidates.iter().take(3) {
        let (Some(lyric_id), Some(accesskey)) = (
            candidate.get("id").and_then(|v| v.as_str()),
            candidate.get("accesskey").and_then(|v| v.as_str()),
        ) else {
            continue;
        };

        let dl_url = format!(
            "http://lyrics.kugou.com/download?ver=1&client=pc&id={}&accesskey={}&fmt=krc&charset=utf8",
            lyric_id, accesskey
        );
        let Ok(dl_resp) = client.get(&dl_url).send().await else {
            continue;
        };
        let Ok(dl_json) = dl_resp.json::<Value>().await else {
            continue;
        };
        let Some(content) = dl_json
            .get("content")
            .or_else(|| dl_json.get("data"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };

        if let Some(krc_raw) = decode_krc(content) {
            if !krc_raw.trim().is_empty() {
                return Some(krc_raw);
            }
        }
    }

    None
}

/// 返回逐句 LRC（下载内嵌、歌词预览等沿用该格式）。
pub async fn get_kugou_lyrics(client: &reqwest::Client, hash_str: &str) -> Option<String> {
    get_kugou_krc(client, hash_str)
        .await
        .map(|krc| convert_krc_to_lrc(&krc))
}
