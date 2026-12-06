//! KwDownload Rust - 酷狗音乐下载器、网关伪造、歌词内嵌与服务一体化单文件实现
//! 支持 Web 服务端 (Axum) 与 CLI 命令行工具，全量实现所有前端接口。

#![forbid(unsafe_code)]

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, Method, StatusCode},
    response::{Html, IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use base64::Engine as _;
use cipher::block_padding::Pkcs7;
use cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use clap::{Parser, Subcommand};
use flate2::read::ZlibDecoder;
use futures_util::StreamExt;
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use qrcode::render::svg;
use qrcode::QrCode;
use rand::Rng;
use regex::Regex;
use rsa::pkcs8::DecodePublicKey;
use rsa::traits::PublicKeyParts;
use rsa::{Pkcs1v15Encrypt, RsaPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tower_http::cors::{Any, CorsLayer};

// ============================================================================
// 常量定义
// ============================================================================

pub const APPID: u32 = 3116;
pub const CLIENTVER: u32 = 11440;
pub const SRCAPPID: u32 = 2919;
pub const SIGNATURE_SALT: &str = "LnT6xpN3khm36zse0QzvmgTZ3waWdRSA";
pub const SIGN_KEY_SALT: &str = "185672dd44712f60bb1736df5a377e82";
pub const WEB_SIGNATURE_SALT: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";
pub const USER_AGENT: &str = "Android15-1070-11083-46-0-DiscoveryDRADProtocol-wifi";
pub const DEFAULT_DEVICE_MAC: &str = "02:00:00:00:00:00";
pub const DEFAULT_GATEWAY_URL: &str = "https://gateway.kugou.com/v5/url";
pub const PAGE_ID: u64 = 967177915;
pub const PPAGE_ID: &str = "356753938,823673182,967485191";
pub const PID: u32 = 411;

pub const LITE_RSA_PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----\n\
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDECi0Np2UR87scwrvTr72L6oO0\n\
1rBbbBPriSDFPxr3Z5syug0O24QyQO8bg27+0+4kBzTBTBOZ/WWU0WryL1JSXRT\n\
XLgFVxtzIY41Pe7lPOgsfTCn5kZcvKhYKJesKnnJDNr5/abvTGf+rHG3YRwsCHc\n\
Q08/q6ifSioBszvb3QiwIDAQAB\n\
-----END PUBLIC KEY-----";

pub const LITE_LOGIN_AES_KEY: &str = "c24f74ca2820225badc01946dba4fdf7";
pub const LITE_LOGIN_AES_IV: &str = "adc01946dba4fdf7";
pub const LITE_T2_AES_KEY: &str = "fd14b35e3f81af3817a20ae7adae7020";
pub const LITE_T2_AES_IV: &str = "17a20ae7adae7020";
pub const LITE_T1_AES_KEY: &str = "5e4ef500e9597fe004bd09a46d8add98";
pub const LITE_T1_AES_IV: &str = "04bd09a46d8add98";
pub const LITE_T2_DEVICE_SALT: &str = "0f607264fc6318a92b9e13c65db7cd3c";

pub const KRC_ENCRYPT_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

pub const EMBEDDED_INDEX_HTML: &str = include_str!("../static/index.html");
pub const EMBEDDED_APP_CSS: &str = include_str!("../static/app.css");

// ============================================================================
// 路径与运行时配置
// ============================================================================

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub static_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub kugou_config_file: PathBuf,
    pub lyrics_cache_file: PathBuf,
}

impl AppPaths {
    pub fn init() -> Self {
        let mut candidates = Vec::new();
        if let Ok(p) = std::env::current_exe() {
            if let Some(mut dir) = p.parent() {
                candidates.push(dir.to_path_buf());
                for _ in 0..5 {
                    if let Some(parent) = dir.parent() {
                        candidates.push(parent.to_path_buf());
                        dir = parent;
                    }
                }
            }
        }
        if let Ok(mut cwd) = std::env::current_dir() {
            candidates.push(cwd.clone());
            for _ in 0..3 {
                if let Some(parent) = cwd.parent() {
                    candidates.push(parent.to_path_buf());
                    cwd = parent.to_path_buf();
                }
            }
        }

        let mut root_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        for cand in candidates {
            if cand.join("static").exists() || cand.join("config").exists() {
                root_dir = cand;
                break;
            }
        }

        let config_dir = root_dir.join("config");
        let data_dir = root_dir.join("data");
        let static_dir = root_dir.join("static");
        let downloads_dir = root_dir.join("downloads");

        let _ = fs::create_dir_all(&config_dir);
        let _ = fs::create_dir_all(&data_dir);
        let _ = fs::create_dir_all(&downloads_dir);

        Self {
            kugou_config_file: config_dir.join("kugou_config.json"),
            lyrics_cache_file: data_dir.join("lyrics_cache.json"),
            config_dir,
            data_dir,
            static_dir,
            downloads_dir,
            root_dir,
        }
    }
}

// ============================================================================
// 数据结构定义
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct KuGouBaseParams {
    #[serde(default)]
    pub appid: Option<Value>,
    #[serde(default)]
    pub clientver: Option<Value>,
    #[serde(default)]
    pub dfid: Option<String>,
    #[serde(default)]
    pub guid: Option<String>,
    #[serde(default)]
    pub mid: Option<String>,
    #[serde(default)]
    pub dev: Option<String>,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub userid: Option<Value>,
    #[serde(default)]
    pub vip_type: Option<Value>,
    #[serde(default)]
    pub vip_token: Option<String>,
    #[serde(default)]
    pub dfid_source: Option<String>,
    #[serde(default)]
    pub t1: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub base_params: KuGouBaseParams,
    #[serde(default)]
    pub download_dir: Option<String>,
    #[serde(default)]
    pub split_download_dir: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: String,
    pub status: String, // pending, downloading, success, failed
    pub progress: u32,
    pub downloaded: u64,
    pub total: u64,
    pub path: String,
    pub error_msg: String,
    pub singername: String,
    pub songname: String,
    pub quality: String,
    pub embed_lyrics: bool,
    pub source: String,
    #[serde(default)]
    pub embed_split_lyrics: bool,
    #[serde(default)]
    pub standard_hash: String,
    #[serde(default)]
    pub embedded_files: Vec<String>,
    #[serde(default)]
    pub lyrics_path: String,
    #[serde(default)]
    pub embed_error: String,
    #[serde(default)]
    pub split_files: Option<Value>,
}

#[derive(Clone)]
pub struct AppState {
    pub paths: AppPaths,
    pub http_client: reqwest::Client,
    pub tasks: Arc<RwLock<HashMap<String, DownloadTask>>>,
}

// ============================================================================
// 密码学、哈希与签名工具
// ============================================================================

pub fn current_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn md5_hex<T: AsRef<[u8]>>(data: T) -> String {
    let mut hasher = Md5::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

pub fn calculate_mid(guid: &str) -> String {
    let hash = md5_hex(guid.as_bytes());
    u128::from_str_radix(&hash, 16)
        .map(|n| n.to_string())
        .unwrap_or_default()
}

pub fn random_string(len: usize) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| {
            let idx = rng.gen_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect()
}

pub fn sign_android_params(params: &BTreeMap<String, Value>, body_str: &str) -> String {
    let mut sorted_str = String::new();
    for (k, v) in params {
        if k == "signature" {
            continue;
        }
        let val_str = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        sorted_str.push_str(&format!("{}={}", k, val_str));
    }
    let to_hash = format!("{}{}{}{}", SIGNATURE_SALT, sorted_str, body_str, SIGNATURE_SALT);
    md5_hex(to_hash.as_bytes())
}

pub fn sign_web_params(params: &BTreeMap<String, Value>) -> String {
    let mut sorted_str = String::new();
    for (k, v) in params {
        if k == "signature" {
            continue;
        }
        let val_str = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        sorted_str.push_str(&format!("{}={}", k, val_str));
    }
    let to_hash = format!("{}{}{}", WEB_SIGNATURE_SALT, sorted_str, WEB_SIGNATURE_SALT);
    md5_hex(to_hash.as_bytes())
}

pub fn sign_key(hash: &str, mid: &str, userid: &str) -> String {
    let to_hash = format!("{}{}{}{}{}", hash, SIGN_KEY_SALT, APPID, mid, userid);
    md5_hex(to_hash.as_bytes())
}

pub type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
pub type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;
pub type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;
pub type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

pub fn aes_cbc_encrypt(data: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>, String> {
    let bs = 16;
    let pad_len = bs - (data.len() % bs);
    let mut buf = vec![0u8; data.len() + pad_len];
    buf[..data.len()].copy_from_slice(data);
    if key.len() == 16 {
        let cipher = Aes128CbcEnc::new_from_slices(key, iv).map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher.encrypt_padded_mut::<Pkcs7>(&mut buf, data.len()).map_err(|e| format!("AES 加密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else if key.len() == 32 {
        let cipher = Aes256CbcEnc::new_from_slices(key, iv).map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher.encrypt_padded_mut::<Pkcs7>(&mut buf, data.len()).map_err(|e| format!("AES 加密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else {
        Err(format!("不支持的 AES 密钥长度: {}", key.len()))
    }
}

pub fn aes_cbc_decrypt(data: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>, String> {
    let mut buf = data.to_vec();
    if key.len() == 16 {
        let cipher = Aes128CbcDec::new_from_slices(key, iv).map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher.decrypt_padded_mut::<Pkcs7>(&mut buf).map_err(|e| format!("AES 解密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else if key.len() == 32 {
        let cipher = Aes256CbcDec::new_from_slices(key, iv).map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher.decrypt_padded_mut::<Pkcs7>(&mut buf).map_err(|e| format!("AES 解密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else {
        Err(format!("不支持的 AES 密钥长度: {}", key.len()))
    }
}

pub fn crypto_aes_encrypt_with_key_iv(text: &str, key: &str, iv: &str) -> Result<String, String> {
    let encrypted = aes_cbc_encrypt(text.as_bytes(), key.as_bytes(), iv.as_bytes())?;
    Ok(hex::encode(encrypted))
}

pub fn crypto_aes_encrypt(value: &Value, key_opt: Option<&str>, iv_opt: Option<&str>) -> Result<Value, String> {
    let text = if value.is_object() || value.is_array() {
        serde_json::to_string(value).unwrap_or_default()
    } else if let Some(s) = value.as_str() {
        s.to_string()
    } else {
        value.to_string()
    };

    if let (Some(k), Some(iv)) = (key_opt, iv_opt) {
        let hex_str = crypto_aes_encrypt_with_key_iv(&text, k, iv)?;
        Ok(Value::String(hex_str))
    } else {
        let mut rng = rand::thread_rng();
        let chars: Vec<char> = "0123456789abcdefghijklmnopqrstuvwxyz".chars().collect();
        let temp_key: String = (0..16).map(|_| chars[rng.gen_range(0..chars.len())]).collect();
        let derived_key = md5_hex(temp_key.as_bytes());
        let derived_iv = derived_key[16..32].to_string();
        let encrypted = aes_cbc_encrypt(text.as_bytes(), derived_key.as_bytes(), derived_iv.as_bytes())?;
        Ok(json!({
            "str": hex::encode(encrypted),
            "key": temp_key
        }))
    }
}

pub fn crypto_aes_decrypt(hex_val: &str, key: &str, iv_opt: Option<&str>) -> Result<Value, String> {
    let (derived_key, derived_iv) = if let Some(iv) = iv_opt {
        (key.to_string(), iv.to_string())
    } else {
        let k = md5_hex(key.as_bytes());
        let iv = k[16..32].to_string();
        (k, iv)
    };
    let raw_bytes = hex::decode(hex_val.trim()).map_err(|e| format!("Hex 解码失败: {}", e))?;
    let decrypted = aes_cbc_decrypt(&raw_bytes, derived_key.as_bytes(), derived_iv.as_bytes())?;
    let text = String::from_utf8(decrypted).map_err(|e| format!("UTF-8 转换失败: {}", e))?;
    if let Ok(v) = serde_json::from_str::<Value>(&text) {
        Ok(v)
    } else {
        Ok(Value::String(text))
    }
}

pub fn playlist_aes_encrypt(value: &Value, temp_key_opt: Option<&str>) -> Result<Value, String> {
    let text = if value.is_object() || value.is_array() {
        serde_json::to_string(value).unwrap_or_default()
    } else if let Some(s) = value.as_str() {
        s.to_string()
    } else {
        value.to_string()
    };
    let temp_key = match temp_key_opt {
        Some(k) => k.to_string(),
        None => {
            let mut rng = rand::thread_rng();
            let chars: Vec<char> = "0123456789abcdefghijklmnopqrstuvwxyz".chars().collect();
            (0..6).map(|_| chars[rng.gen_range(0..chars.len())]).collect()
        }
    };
    let digest = md5_hex(temp_key.as_bytes());
    let key = digest[0..16].as_bytes();
    let iv = digest[16..32].as_bytes();
    let encrypted = aes_cbc_encrypt(text.as_bytes(), key, iv)?;
    let b64_str = base64::engine::general_purpose::STANDARD.encode(encrypted);
    Ok(json!({
        "key": temp_key,
        "str": b64_str
    }))
}

pub fn playlist_aes_decrypt(b64_val: &str, temp_key: &str) -> Result<Value, String> {
    let digest = md5_hex(temp_key.as_bytes());
    let key = digest[0..16].as_bytes();
    let iv = digest[16..32].as_bytes();
    let raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(b64_val.trim())
        .map_err(|e| format!("Base64 解码失败: {}", e))?;
    let decrypted = aes_cbc_decrypt(&raw_bytes, key, iv)?;
    let text = String::from_utf8(decrypted).map_err(|e| format!("UTF-8 转换失败: {}", e))?;
    if let Ok(v) = serde_json::from_str::<Value>(&text) {
        Ok(v)
    } else {
        Ok(Value::String(text))
    }
}

pub fn get_lite_rsa_public_key() -> Result<RsaPublicKey, String> {
    const SPKI_B64: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDECi0Np2UR87scwrvTr72L6oO0\
1rBbbBPriSDFPxr3Z5syug0O24QyQO8bg27+0+4kBzTBTBOZ/WWU0WryL1JSXRT\
XLgFVxtzIY41Pe7lPOgsfTCn5kZcvKhYKJesKnnJDNr5/abvTGf+rHG3YRwsCHc\
Q08/q6ifSioBszvb3QiwIDAQAB";
    let der = base64::engine::general_purpose::STANDARD
        .decode(SPKI_B64)
        .map_err(|e| format!("Base64 解码失败: {}", e))?;
    RsaPublicKey::from_public_key_der(&der).map_err(|e| format!("解析 RSA DER 失败: {}", e))
}

pub fn rsa_encrypt_pkcs1(value: &Value) -> Result<String, String> {
    let raw = if value.is_object() || value.is_array() {
        serde_json::to_string(value).unwrap_or_default()
    } else if let Some(s) = value.as_str() {
        s.to_string()
    } else {
        value.to_string()
    };
    let pubkey = get_lite_rsa_public_key()?;
    let mut rng = rand::thread_rng();
    let encrypted = pubkey
        .encrypt(&mut rng, Pkcs1v15Encrypt, raw.as_bytes())
        .map_err(|e| format!("RSA PKCS#1 加密失败: {}", e))?;
    Ok(hex::encode(encrypted))
}

pub fn crypto_rsa_encrypt(value: &Value) -> Result<String, String> {
    let raw = if value.is_object() || value.is_array() {
        serde_json::to_string(value).unwrap_or_default()
    } else if let Some(s) = value.as_str() {
        s.to_string()
    } else {
        value.to_string()
    };
    let raw_bytes = raw.as_bytes();
    let pubkey = get_lite_rsa_public_key()?;
    let key_length = pubkey.size(); // 128 bytes
    if raw_bytes.len() > key_length {
        return Err("RSA 输入长度超过密钥长度".to_string());
    }
    let mut padded = vec![0u8; key_length];
    padded[..raw_bytes.len()].copy_from_slice(raw_bytes);

    let n = BigUint::from_bytes_be(&pubkey.n().to_bytes_be());
    let e = BigUint::from_bytes_be(&pubkey.e().to_bytes_be());
    let m = BigUint::from_bytes_be(&padded);
    let c = m.modpow(&e, &n);

    let mut c_bytes = c.to_bytes_be();
    if c_bytes.len() < key_length {
        let mut full = vec![0u8; key_length - c_bytes.len()];
        full.extend(c_bytes);
        c_bytes = full;
    }
    Ok(hex::encode(c_bytes))
}

// ============================================================================
// 网关 URL 解析工具
// ============================================================================

pub fn parse_gateway_link(url_str: &str) -> Result<(String, KuGouBaseParams), String> {
    let parsed = url::Url::parse(url_str).map_err(|e| format!("URL 格式不合法: {}", e))?;
    let base_url = format!("{}://{}{}", parsed.scheme(), parsed.host_str().unwrap_or(""), parsed.path());

    let mut params = KuGouBaseParams::default();
    let mut guid = String::new();

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "dfid" => params.dfid = Some(v.to_string()),
            "guid" => guid = v.to_string(),
            "mid" => params.mid = Some(v.to_string()),
            "dev" => params.dev = Some(v.to_string()),
            "mac" => params.mac = Some(v.to_string()),
            "token" => params.token = Some(v.to_string()),
            "userid" => params.userid = Some(json!(v.parse::<u64>().unwrap_or(0))),
            "appid" => params.appid = Some(json!(v.parse::<u64>().unwrap_or(APPID as u64))),
            "clientver" => params.clientver = Some(json!(v.parse::<u64>().unwrap_or(CLIENTVER as u64))),
            "vip_type" | "vipType" => params.vip_type = Some(json!(v.parse::<i64>().unwrap_or(0))),
            "vip_token" | "viptoken" => params.vip_token = Some(v.to_string()),
            _ => {}
        }
    }

    if !guid.is_empty() {
        params.mid = Some(calculate_mid(&guid));
        params.guid = Some(guid);
    } else if params.guid.is_none() {
        let new_guid = uuid::Uuid::new_v4().to_string();
        if params.mid.is_none() {
            params.mid = Some(calculate_mid(&new_guid));
        }
        params.guid = Some(new_guid);
    }

    Ok((base_url, params))
}

// ============================================================================
// KRC 歌词解密与 LRC 转换
// ============================================================================

pub fn decode_krc(input: &str) -> Option<String> {
    let raw_bytes = if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(input.trim()) {
        decoded
    } else {
        input.as_bytes().to_vec()
    };

    if raw_bytes.len() < 4 {
        return None;
    }

    let mut krc_bytes = raw_bytes[4..].to_vec();
    let key_len = KRC_ENCRYPT_KEY.len();
    for (i, b) in krc_bytes.iter_mut().enumerate() {
        *b ^= KRC_ENCRYPT_KEY[i % key_len];
    }

    let mut decoder = ZlibDecoder::new(&krc_bytes[..]);
    let mut decompressed = String::new();
    if decoder.read_to_string(&mut decompressed).is_ok() {
        Some(decompressed)
    } else {
        None
    }
}

pub fn convert_krc_to_lrc(krc_text: &str) -> String {
    let time_pattern = Regex::new(r"^\[(\d+),\d+\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<[^>]+>").unwrap();

    let mut lrc_lines = Vec::new();
    for line in krc_text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = time_pattern.captures(line) {
            let start_ms: u64 = caps.get(1).unwrap().as_str().parse().unwrap_or(0);
            let content = caps.get(2).unwrap().as_str();
            let minutes = start_ms / 60000;
            let seconds = (start_ms % 60000) / 1000;
            let hundredths = (start_ms % 1000) / 10;
            let time_tag = format!("[{:02}:{:02}.{:02}]", minutes, seconds, hundredths);
            let clean_lyrics = word_pattern.replace_all(content, "");
            lrc_lines.push(format!("{}{}", time_tag, clean_lyrics));
        } else if line.starts_with('[') && line.ends_with(']') {
            if ["ti:", "ar:", "al:", "by:", "offset:"]
                .iter()
                .any(|tag| line.starts_with(&format!("[{}", tag)))
            {
                lrc_lines.push(line.to_string());
            }
        } else {
            lrc_lines.push(line.to_string());
        }
    }
    lrc_lines.join("\n")
}

/// 把解码后的 KRC 文本解析为逐字歌词结构（前端「逐字点亮」使用）。
///
/// KRC 行格式：`[行起始毫秒,行时长毫秒]<字偏移,字时长,0>文字<...>文字`
/// 返回：`[{"time":秒,"duration":秒,"text":"整行","words":[{"start":秒,"end":秒,"text":"词"}]}]`
pub fn parse_krc_lines(krc_text: &str) -> Vec<Value> {
    let line_pattern = Regex::new(r"^\[(\d+),(\d+)\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<(\d+),(\d+),\d+>").unwrap();
    let mut lines = Vec::new();

    for raw_line in krc_text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        let captures = match line_pattern.captures(line) {
            Some(captures) => captures,
            None => continue,
        };
        let line_start: i64 = captures
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let line_duration: i64 = captures
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let content = captures.get(3).map(|m| m.as_str()).unwrap_or("");

        let tags: Vec<(usize, usize, i64, i64)> = word_pattern
            .captures_iter(content)
            .filter_map(|captures| {
                let whole = captures.get(0)?;
                Some((
                    whole.start(),
                    whole.end(),
                    captures.get(1)?.as_str().parse().ok()?,
                    captures.get(2)?.as_str().parse().ok()?,
                ))
            })
            .collect();

        let mut words: Vec<(String, i64, i64)> = Vec::new();
        let mut text = String::new();
        for (position, (_, end, offset, duration)) in tags.iter().enumerate() {
            let segment_end = tags
                .get(position + 1)
                .map(|next| next.0)
                .unwrap_or(content.len());
            let segment = content.get(*end..segment_end).unwrap_or("");
            if segment.is_empty() {
                continue;
            }
            text.push_str(segment);
            // 部分 KRC 把词间空格单独切成一个时间段（英文歌词尤其常见），
            // 直接丢弃会让英文歌词连成一片，这里并入前一个词。
            if segment.trim().is_empty() {
                if let Some(last) = words.last_mut() {
                    last.0.push_str(segment);
                }
                continue;
            }
            words.push((
                segment.to_string(),
                line_start + offset,
                line_start + offset + duration,
            ));
        }
        // 极少数 KRC 会在首个标签前带文字，合并进行文本避免丢字。
        if let Some(first) = tags.first() {
            let lead = content.get(..first.0).unwrap_or("");
            if !lead.trim().is_empty() {
                text.insert_str(0, lead);
            }
        } else if !content.trim().is_empty() {
            text.push_str(content);
        }

        // 行尾空格不参与逐字填充，避免居中时行宽被撑偏。
        if let Some(last) = words.last_mut() {
            let trimmed = last.0.trim_end().to_string();
            if !trimmed.is_empty() {
                last.0 = trimmed;
            }
        }

        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        let words: Vec<Value> = words
            .into_iter()
            .map(|(word, start, end)| {
                json!({
                    "start": start as f64 / 1000.0,
                    "end": end as f64 / 1000.0,
                    "text": word,
                })
            })
            .collect();
        lines.push(json!({
            "time": line_start as f64 / 1000.0,
            "duration": line_duration as f64 / 1000.0,
            "text": text,
            "words": words,
        }));
    }
    lines
}

// ============================================================================
// 歌名规范化工具（与 Python 版 normalize_artist_title / parse_song_name_from_krc 对齐）
// ============================================================================

pub const AUDIO_EXTENSIONS: [&str; 6] = [".mp3", ".flac", ".m4a", ".wav", ".ogg", ".aac"];

/// 去除音频文件扩展名（如 "海阔天空.mp3" -> "海阔天空"）
pub fn strip_audio_extension(name: &str) -> String {
    let name = name.trim();
    let lower = name.to_lowercase();
    for ext in AUDIO_EXTENSIONS {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

/// 尝试把 "歌手 - 歌名" 拆分为独立字段；拆不出则返回 ("", 原名)
pub fn split_artist_title(name: &str) -> (String, String) {
    let name = strip_audio_extension(name);
    for sep in [" - ", "-", "–", "—"] {
        if let Some(idx) = name.find(sep) {
            let artist = name[..idx].trim();
            let title = name[idx + sep.len()..].trim();
            if !artist.is_empty() && !title.is_empty() {
                return (artist.to_string(), title.to_string());
            }
        }
    }
    (String::new(), name)
}

/// 规范化歌手与歌名：歌名内嵌 "歌手 - 歌名" 时自动拆分补齐缺失字段
pub fn normalize_artist_title(singername: &str, songname: &str) -> (String, String) {
    let singername = strip_audio_extension(singername);
    let songname = strip_audio_extension(songname);
    let (embedded_singer, embedded_title) = split_artist_title(&songname);
    if !embedded_singer.is_empty() && !embedded_title.is_empty() {
        if singername.is_empty() || singername == "未知歌手" || singername == embedded_singer {
            return (embedded_singer, embedded_title);
        }
    }
    (
        if singername.is_empty() {
            "未知歌手".to_string()
        } else {
            singername
        },
        if songname.is_empty() {
            "未知歌曲".to_string()
        } else {
            songname
        },
    )
}

/// 从歌词文本解析 [ti:] / [ar:] 元数据标签，返回 "歌手 - 歌名"（解析不到则返回空串）
/// 注：convert_krc_to_lrc 会原样保留这两个标签，因此可直接解析转换后的 LRC 文本。
pub fn parse_song_name_from_lrc(lrc_text: &str) -> String {
    let mut title = String::new();
    let mut artist = String::new();
    for line in lrc_text.lines() {
        let line = line.trim();
        if line.starts_with("[ti:") {
            title = line[4..].trim_end_matches(']').trim().to_string();
        } else if line.starts_with("[ar:") {
            artist = line[4..].trim_end_matches(']').trim().to_string();
        }
    }
    if !title.is_empty() && !artist.is_empty() {
        format!("{} - {}", artist, title)
    } else if !title.is_empty() {
        title
    } else {
        String::new()
    }
}

/// 清洗文件名中的非法字符，空结果回退为 "unknown_song"
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.is_empty() {
        "unknown_song".to_string()
    } else {
        cleaned
    }
}

// ============================================================================
// 音频文件标签内嵌 (ID3 / FLAC / MP4)
// ============================================================================

pub fn embed_lyrics_to_audio_file(audio_path: &Path, lrc_text: &str) -> Result<bool, String> {
    if !audio_path.exists() {
        return Err("音频文件不存在".to_string());
    }

    let mut tagged_file = Probe::open(audio_path)
        .map_err(|e| format!("打开音频文件失败: {}", e))?
        .read()
        .map_err(|e| format!("读取音频文件标签失败: {}", e))?;

    let tag = match tagged_file.first_tag_mut() {
        Some(t) => t,
        None => {
            let new_tag_type = if audio_path.extension().and_then(|s| s.to_str()) == Some("flac") {
                TagType::VorbisComments
            } else if audio_path.extension().and_then(|s| s.to_str()) == Some("m4a") {
                TagType::Mp4Ilst
            } else {
                TagType::Id3v2
            };
            tagged_file.insert_tag(Tag::new(new_tag_type));
            tagged_file.first_tag_mut().unwrap()
        }
    };

    tag.insert(TagItem::new(
        ItemKey::Lyrics,
        ItemValue::Text(lrc_text.to_string()),
    ));

    tagged_file
        .save_to_path(audio_path, WriteOptions::default())
        .map_err(|e| format!("保存内嵌歌词失败: {}", e))?;

    // 删除同名 .lrc 文件
    let lrc_path = audio_path.with_extension("lrc");
    if lrc_path.exists() {
        let _ = fs::remove_file(lrc_path);
    }

    Ok(true)
}

pub fn extract_embedded_lyrics(audio_path: &Path) -> Option<String> {
    if !audio_path.exists() {
        return None;
    }
    let tagged_file = Probe::open(audio_path).ok()?.read().ok()?;
    for tag in tagged_file.tags() {
        if let Some(lyrics_item) = tag.get(&ItemKey::Lyrics) {
            if let ItemValue::Text(ref text) = lyrics_item.value() {
                if !text.trim().is_empty() {
                    return Some(text.clone());
                }
            }
        }
        for item in tag.items() {
            let key_str = format!("{:?}", item.key());
            if key_str.contains("Lyrics") || key_str.contains("USLT") || key_str.contains("LYRICS") || key_str.contains("©lyr") {
                if let ItemValue::Text(ref text) = item.value() {
                    if !text.trim().is_empty() {
                        return Some(text.clone());
                    }
                }
            }
        }
    }
    None
}

pub fn has_embedded_lyrics(audio_path: &Path) -> bool {
    extract_embedded_lyrics(audio_path).is_some()
}

// ============================================================================
// 配置文件读写
// ============================================================================

pub fn ensure_device_identity(params: &mut KuGouBaseParams) {
    if params.guid.is_none() || params.guid.as_deref() == Some("") {
        params.guid = Some(uuid::Uuid::new_v4().to_string());
    }
    let guid = params.guid.clone().unwrap_or_default();
    if params.mid.is_none() || params.mid.as_deref() == Some("") {
        params.mid = Some(calculate_mid(&guid));
    }
    if params.dev.is_none() || params.dev.as_deref() == Some("") {
        let mut rng = rand::thread_rng();
        let chars: Vec<char> = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
        let dev_str: String = (0..10).map(|_| chars[rng.gen_range(0..chars.len())]).collect();
        params.dev = Some(dev_str);
    }
    if params.mac.is_none() || params.mac.as_deref() == Some("") {
        params.mac = Some("02:00:00:00:00:00".to_string());
    }
    if params.appid.is_none() {
        params.appid = Some(json!("3116"));
    }
    if params.clientver.is_none() {
        params.clientver = Some(json!("11440"));
    }
    if params.dfid.is_none() || params.dfid.as_deref() == Some("") {
        params.dfid = Some("-".to_string());
    }
    if params.uuid.is_none() || params.uuid.as_deref() == Some("") {
        params.uuid = Some("-".to_string());
    }
}

/// 已移除的蓝牙口袋打印机遗留配置键：加载时剔除以避免被写回磁盘
const RETIRED_PRINTER_CONFIG_KEYS: &[&str] = &[
    "printer_mac",
    "printer_target_height",
    "printer_bottom_padding",
    "printer_merge_lines",
];

/// 清理配置中已被移除的打印机相关键。
///
/// AppConfig 通过 flatten extra 原样保留未知字段，
/// 若不清洗，这些键会在每次 save_kugou_config 时被重新写回配置文件。
fn prune_retired_config_keys(cfg: &mut AppConfig) {
    let mut removed: Vec<String> = Vec::new();
    for key in RETIRED_PRINTER_CONFIG_KEYS {
        if cfg.extra.remove(*key).is_some() {
            removed.push((*key).to_string());
        }
    }
    let legacy: Vec<String> = cfg
        .extra
        .keys()
        .filter(|k| k.starts_with("printer_") || k.starts_with("print_lyrics"))
        .cloned()
        .collect();
    for key in legacy {
        if cfg.extra.remove(&key).is_some() {
            removed.push(key);
        }
    }
    for key in removed {
        println!("[配置] 已移除遗留的打印机配置项: {}", key);
    }
}

pub fn load_kugou_config(paths: &AppPaths) -> AppConfig {
    if let Ok(content) = fs::read_to_string(&paths.kugou_config_file) {
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
            ensure_device_identity(&mut cfg.base_params);
            prune_retired_config_keys(&mut cfg);
            return cfg;
        }
    }
    let mut cfg = AppConfig::default();
    ensure_device_identity(&mut cfg.base_params);
    cfg
}

pub fn save_kugou_config(paths: &AppPaths, config: &AppConfig) -> bool {
    if let Ok(content) = serde_json::to_string_pretty(config) {
        let temp_path = paths.kugou_config_file.with_extension("tmp");
        if fs::write(&temp_path, content).is_ok() {
            return fs::rename(temp_path, &paths.kugou_config_file).is_ok();
        }
    }
    false
}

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
    let mid = base_params.mid.clone().unwrap_or_else(|| calculate_mid("default-guid"));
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
    params.entry("clientver".to_string()).or_insert(json!(CLIENTVER));
    params.entry("clienttime".to_string()).or_insert(json!(clienttime));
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

    req = req.header("User-Agent", USER_AGENT)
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

    let resp = req.send().await.map_err(|e| format!("网络请求失败: {}", e))?;
    let json_val = resp.json::<Value>().await.map_err(|e| format!("解析 JSON 失败: {}", e))?;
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

// ============================================================================
// 下载执行引擎
// ============================================================================

/// 运行时定位 ffmpeg：环境变量 KW_FFMPEG → PATH → Python imageio_ffmpeg 内置二进制
pub async fn resolve_ffmpeg() -> Option<String> {
    if let Ok(p) = std::env::var("KW_FFMPEG") {
        let p = p.trim().to_string();
        if !p.is_empty() && Path::new(&p).is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(';') {
            let dir = dir.trim().trim_matches('"');
            if dir.is_empty() {
                continue;
            }
            for name in ["ffmpeg.exe", "ffmpeg"] {
                let full = Path::new(dir).join(name);
                if full.is_file() {
                    return Some(full.to_string_lossy().to_string());
                }
            }
        }
    }
    // Python imageio_ffmpeg 自带二进制（本机 Python 版随装随用）
    for py in ["python", "py"] {
        let out = tokio::process::Command::new(py)
            .args(["-c", "import imageio_ffmpeg,os;print(imageio_ffmpeg.get_ffmpeg_exe())"])
            .output()
            .await
            .ok()?;
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() && Path::new(&path).is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// 使用 ffmpeg 将多音轨 MKV 拆分为伴奏(轨道1)与纯人声(轨道2)两个 320k MP3
pub async fn split_mkv_to_mp3(mkv_path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let ffmpeg = resolve_ffmpeg()
        .await
        .ok_or_else(|| "未找到 ffmpeg，无法分离伴奏/人声音轨（可安装 ffmpeg 或设置 KW_FFMPEG 环境变量指向 ffmpeg.exe）".to_string())?;

    let folder = mkv_path
        .parent()
        .ok_or_else(|| "无效的 MKV 路径".to_string())?
        .to_path_buf();
    let stem = mkv_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown_song");
    let track1 = folder.join(format!("{}_伴奏.mp3", stem));
    let track2 = folder.join(format!("{}_原唱(纯人声).mp3", stem));

    for (track_idx, out_path) in [(0u8, &track1), (1u8, &track2)] {
        let map_arg = format!("0:a:{}", track_idx);
        let status = tokio::process::Command::new(&ffmpeg)
            .arg("-y")
            .arg("-i")
            .arg(mkv_path)
            .args(["-map", map_arg.as_str(), "-c:a", "libmp3lame", "-b:a", "320k"])
            .arg(out_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .map_err(|e| format!("无法启动 ffmpeg ({}): {}", ffmpeg, e))?;
        if !status.success() {
            let _ = fs::remove_file(out_path);
            return Err(format!("ffmpeg 分离音轨 {} 失败", track_idx + 1));
        }
    }
    Ok((track1, track2))
}

pub async fn execute_download(
    state: AppState,
    task_id: String,
    download_url: String,
    save_path: PathBuf,
    lrc_text: Option<String>,
    embed_lyrics: bool,
    embed_split_lyrics: bool,
    is_magic: bool,
) {
    let update_progress = |status: &str, progress: u32, downloaded: u64, total: u64, err: &str| {
        let mut lock = state.tasks.write().unwrap();
        if let Some(t) = lock.get_mut(&task_id) {
            t.status = status.to_string();
            t.progress = progress;
            t.downloaded = downloaded;
            t.total = total;
            t.error_msg = err.to_string();
            t.path = save_path.to_string_lossy().to_string();
        }
    };

    update_progress("downloading", 10, 0, 0, "");

    let resp = match state.http_client.get(&download_url).send().await {
        Ok(r) => r,
        Err(e) => {
            update_progress("failed", 0, 0, 0, &format!("发起下载请求失败: {}", e));
            return;
        }
    };

    let total_size = resp.content_length().unwrap_or(0);
    let tmp_path = save_path.with_extension("download.tmp");

    // 确保目标目录存在（普通下载目录 / 伴奏分离子目录）
    if let Some(parent) = save_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut file = match File::create(&tmp_path) {
        Ok(f) => f,
        Err(e) => {
            update_progress("failed", 0, 0, 0, &format!("创建本地文件失败: {}", e));
            return;
        }
    };

    let mut stream = resp.bytes_stream();
    let mut downloaded = 0u64;

    while let Some(chunk_res) = stream.next().await {
        match chunk_res {
            Ok(chunk) => {
                if file.write_all(&chunk).is_err() {
                    update_progress("failed", 0, downloaded, total_size, "写入磁盘失败");
                    let _ = fs::remove_file(&tmp_path);
                    return;
                }
                downloaded += chunk.len() as u64;
                let prog = if total_size > 0 {
                    10 + ((downloaded as f64 / total_size as f64) * 80.0) as u32
                } else {
                    50
                };
                update_progress("downloading", prog, downloaded, total_size, "");
            }
            Err(e) => {
                update_progress("failed", 0, downloaded, total_size, &format!("下载传输中断: {}", e));
                let _ = fs::remove_file(&tmp_path);
                return;
            }
        }
    }

    let _ = file.flush();
    drop(file);

    // 覆盖前清理已存在的同名文件（防止 Windows 锁定或冲突）
    if save_path.exists() {
        let _ = fs::remove_file(&save_path);
    }

    // 将 .download.tmp 重命名为最终音频文件名（如遇跨卷则降级使用 copy + remove）
    if fs::rename(&tmp_path, &save_path).is_err() {
        if fs::copy(&tmp_path, &save_path).is_ok() {
            let _ = fs::remove_file(&tmp_path);
        } else {
            update_progress("failed", 0, downloaded, total_size, "重命名最终音频文件失败");
            return;
        }
    }

    let mut embedded_files = Vec::new();
    let mut embed_error = String::new();
    let mut lyrics_path = String::new();
    let mut split_files: Option<Value> = None;

    // 保存歌词或内嵌
    if let Some(ref lrc) = lrc_text {
        let lrc_file_path = save_path.with_extension("lrc");
        let _ = fs::write(&lrc_file_path, lrc);
        lyrics_path = lrc_file_path.to_string_lossy().to_string();

        if is_magic {
            // 伴奏分离：ffmpeg 拆分 MKV 双音轨 → 伴奏 + 原唱(纯人声) MP3
            update_progress("downloading", 95, downloaded, total_size, "");
            match split_mkv_to_mp3(&save_path).await {
                Ok((track1, track2)) => {
                    // 分离完成后删除原始 MKV，避免用户困惑
                    let _ = fs::remove_file(&save_path);
                    split_files = Some(json!({
                        "accompaniment": track1.to_string_lossy().to_string(),
                        "vocal": track2.to_string_lossy().to_string()
                    }));
                    if embed_lyrics || embed_split_lyrics {
                        for split_path in [&track1, &track2] {
                            match embed_lyrics_to_audio_file(split_path, lrc) {
                                Ok(_) => embedded_files.push(split_path.to_string_lossy().to_string()),
                                Err(e) => {
                                    embed_error = if embed_error.is_empty() {
                                        e
                                    } else {
                                        format!("{}；{}", embed_error, e)
                                    };
                                }
                            }
                        }
                        // 音轨内嵌有成功则统一清理外置 .lrc
                        if !embedded_files.is_empty() {
                            let _ = fs::remove_file(&lrc_file_path);
                            if embed_error.is_empty() {
                                lyrics_path = String::new();
                            }
                        }
                    }
                }
                Err(e) => {
                    // 分离失败保留 MKV 原文件（与 Python 版行为一致）
                    embed_error = format!("多音轨分离失败: {}", e);
                }
            }
        } else if embed_lyrics {
            match embed_lyrics_to_audio_file(&save_path, lrc) {
                Ok(_) => {
                    embedded_files.push(save_path.to_string_lossy().to_string());
                    lyrics_path = String::new(); // 内嵌成功后已自动移除外置 .lrc 文件
                }
                Err(e) => {
                    embed_error = e;
                }
            }
        }
    }

    {
        let mut lock = state.tasks.write().unwrap();
        if let Some(t) = lock.get_mut(&task_id) {
            t.status = "success".to_string();
            t.progress = 100;
            t.downloaded = downloaded;
            t.total = total_size;
            // 伴奏分离成功后最终路径指向歌曲文件夹
            t.path = if split_files.is_some() {
                save_path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| save_path.to_string_lossy().to_string())
            } else {
                save_path.to_string_lossy().to_string()
            };
            t.embedded_files = embedded_files;
            t.lyrics_path = lyrics_path;
            t.embed_error = embed_error;
            t.split_files = split_files;
        }
    }

}

// ============================================================================
// Web API 路由处理器
// ============================================================================

async fn handle_index(State(state): State<AppState>) -> impl IntoResponse {
    let index_file = state.paths.static_dir.join("index.html");
    if let Ok(content) = fs::read_to_string(index_file) {
        Html(content)
    } else {
        Html(EMBEDDED_INDEX_HTML.to_string())
    }
}

/// 仅提供 `/app.css`，开发时读取当前样式，单独运行 exe 时回退到编译内置样式。
async fn handle_app_css(State(state): State<AppState>) -> Response {
    let css_file = state.paths.static_dir.join("app.css");
    let css = fs::read_to_string(css_file).unwrap_or_else(|_| EMBEDDED_APP_CSS.to_string());
    Response::builder()
        .header(header::CONTENT_TYPE, "text/css; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from(css))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// 提供 `static/fonts/` 下的字体文件（HarmonyOS Sans SC，WOFF2 子集）。
///
/// 只允许访问白名单内的文件名，防止 `..` 路径穿越。
async fn handle_font(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    // 白名单：仅这三个子集字体
    const ALLOWED: [&str; 3] = [
        "HarmonyOS_Sans_SC_Regular.woff2",
        "HarmonyOS_Sans_SC_Medium.woff2",
        "HarmonyOS_Sans_SC_Bold.woff2",
    ];
    if !ALLOWED.contains(&name.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let path = state.paths.static_dir.join("fonts").join(&name);
    match fs::read(&path) {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, "font/woff2")
            // 字体文件名带哈希式版本号变更语义，这里用 max-age 长缓存
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn handle_get_config(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let has_token = cfg.base_params.token.as_ref().map(|t| !t.is_empty()).unwrap_or(false);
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

async fn handle_save_gateway_config(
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

async fn handle_forge_link(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let song_hash = payload.get("song_hash").or_else(|| payload.get("hash")).and_then(|v| v.as_str()).unwrap_or_default();
    let album_id = payload.get("album_id").and_then(|v| v.as_u64()).or_else(|| payload.get("album_id").and_then(|v| v.as_str()).and_then(|s| s.parse().ok())).unwrap_or(0);
    let album_audio_id = payload.get("album_audio_id").and_then(|v| v.as_u64()).or_else(|| payload.get("album_audio_id").and_then(|v| v.as_str()).and_then(|s| s.parse().ok())).unwrap_or(0);
    let quality = payload.get("quality").and_then(|v| v.as_str()).unwrap_or("128");
    let singername = payload.get("singername").and_then(|v| v.as_str()).unwrap_or("未知歌手");
    let songname = payload.get("songname").and_then(|v| v.as_str()).unwrap_or("未知歌曲");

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

            let mid = cfg.base_params.mid.clone().unwrap_or_else(|| calculate_mid("default-guid"));
            let userid = match &cfg.base_params.userid {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) => s.clone(),
                _ => "0".to_string(),
            };
            let dfid = cfg.base_params.dfid.clone().unwrap_or_else(|| "-".to_string());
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

            let query_str: Vec<String> = params.iter().map(|(k, v)| {
                let s = match v {
                    Value::String(str_val) => str_val.clone(),
                    Value::Number(num) => num.to_string(),
                    Value::Bool(b) => b.to_string(),
                    other => serde_json::to_string(other).unwrap_or_default(),
                };
                format!("{}={}", k, s)
            }).collect();
            let gateway_url = format!("{}?{}", cfg.base_url.unwrap_or_else(|| DEFAULT_GATEWAY_URL.to_string()), query_str.join("&"));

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

async fn handle_auth_status(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let bp = &cfg.base_params;
    let has_guid = bp.guid.as_ref().map(|s| !s.trim().is_empty()).unwrap_or(false);
    let has_dev = bp.dev.as_ref().map(|s| !s.trim().is_empty()).unwrap_or(false);
    let has_mac = bp.mac.as_ref().map(|s| !s.trim().is_empty()).unwrap_or(false);
    let has_mid = bp.mid.as_ref().map(|s| !s.trim().is_empty()).unwrap_or(false);
    let has_identity = has_guid && has_dev && has_mac && has_mid;

    let dfid_str = bp.dfid.as_deref().unwrap_or("-");
    let has_dfid = !dfid_str.is_empty() && dfid_str != "-";
    let has_server_dfid = has_dfid && bp.dfid_source.as_deref() == Some("server");
    let has_token = bp.token.as_ref().map(|t| !t.trim().is_empty()).unwrap_or(false);
    let has_user = match &bp.userid {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) > 0,
        Some(Value::String(s)) => !s.trim().is_empty() && s != "0",
        _ => false,
    };
    let has_t1 = bp.t1.as_ref().map(|t| !t.trim().is_empty()).unwrap_or(false);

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

async fn handle_search(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let keyword = query.get("keyword").cloned().unwrap_or_default();
    let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let pagesize: u32 = query.get("pagesize").and_then(|p| p.parse().ok()).unwrap_or(30);

    let cfg = load_kugou_config(&state.paths);
    match search_kugou(&state.http_client, &keyword, page, pagesize, &cfg.base_params).await {
        Ok(val) => Json(val),
        Err(err) => Json(json!({"status": 0, "message": err})),
    }
}

async fn handle_kugou_download(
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
        .or_else(|| payload.get("album_id").and_then(|v| v.as_str()).and_then(|s| s.parse().ok()))
        .unwrap_or(0);
    let album_audio_id = payload
        .get("album_audio_id")
        .and_then(|v| v.as_u64())
        .or_else(|| payload.get("album_audio_id").and_then(|v| v.as_str()).and_then(|s| s.parse().ok()))
        .unwrap_or(0);
    let quality = payload.get("quality").and_then(|v| v.as_str()).unwrap_or("128").to_string();
    let mut singername = payload.get("singername").and_then(|v| v.as_str()).unwrap_or("未知歌手").to_string();
    let mut songname = payload.get("songname").and_then(|v| v.as_str()).unwrap_or("未知歌曲").to_string();
    let embed_lyrics = payload.get("embed_lyrics").and_then(|v| v.as_bool()).unwrap_or(false);
    let embed_split_lyrics = payload
        .get("embed_split_lyrics")
        .and_then(|v| v.as_bool())
        .unwrap_or(embed_lyrics);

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
        split_dir.join(&safe_stem).join(format!("{}.{}", safe_stem, ext))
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

    tokio::spawn(async move {
        // 歌词优先使用 standard_hash 匹配（与 Python 版 ly_hash 逻辑一致）
        let ly_hash = if std_hash_clone.is_empty() {
            hash_clone
        } else {
            std_hash_clone
        };
        let lrc_text = get_kugou_lyrics(&state_clone.http_client, &ly_hash).await;

        // 歌词元数据歌名规范化：优先用 KRC/LRC 解析出的 "歌手 - 歌名" 命名
        let mut final_stem = safe_stem_clone.clone();
        if let Some(ref lrc) = lrc_text {
            let detected = parse_song_name_from_lrc(lrc);
            if !detected.is_empty() {
                final_stem = sanitize_filename(&detected);
            }
            // 校验：解析出的文件名必须包含搜索接口返回的歌名，否则强制 "歌手 - 歌名"
            if !songname_clone.is_empty() && !final_stem.to_lowercase().contains(&songname_clone.to_lowercase()) {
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
        "message": "已添加至下载队列"
    }))
}

async fn handle_download_status(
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

async fn handle_qr_start(State(state): State<AppState>) -> Json<Value> {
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
    let mid = cfg.base_params.mid.unwrap_or_else(|| calculate_mid("default-guid"));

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
        Err(e) => return Json(json!({"status": "error", "message": format!("网络请求失败: {}", e)})),
    };

    let data = resp.get("data").cloned().unwrap_or(json!({}));
    let qrcode_key = data.get("qrcode").and_then(|v| v.as_str()).unwrap_or_default().to_string();

    if qrcode_key.is_empty() {
        return Json(json!({
            "status": "error",
            "message": format!("酷狗登录授权接口未返回有效识别码: {}", resp)
        }));
    }

    let raw_img = data.get("qrcode_img").and_then(|v| v.as_str()).unwrap_or_default();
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

async fn handle_qr_check(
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
    let dfid = cfg.base_params.dfid.clone().unwrap_or_else(|| "-".to_string());
    let mid = cfg.base_params.mid.clone().unwrap_or_else(|| calculate_mid("default-guid"));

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
    let mid = base_params.mid.clone().unwrap_or_else(|| calculate_mid(guid));

    query_params.entry("dfid".to_string()).or_insert(json!(dfid));
    query_params.entry("mid".to_string()).or_insert(json!(mid));
    query_params.entry("uuid".to_string()).or_insert(json!("-"));
    query_params.entry("appid".to_string()).or_insert(json!(APPID));
    query_params.entry("clientver".to_string()).or_insert(json!(CLIENTVER));
    query_params.entry("clienttime".to_string()).or_insert(json!(clienttime));
    query_params.entry("token".to_string()).or_insert(json!(token));
    query_params.entry("userid".to_string()).or_insert(json!(userid));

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

    let resp = req.send().await.map_err(|e| format!("设备注册网络请求失败: {}", e))?;
    let resp_bytes = resp.bytes().await.map_err(|e| format!("读取响应内容失败: {}", e))?;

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
        let msg = body.get("error_msg")
            .or_else(|| body.get("msg"))
            .or_else(|| body.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("酷狗服务器拒绝了设备注册请求");
        return Err(msg.to_string());
    }

    let dfid_val = body.get("data")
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
    let mac = base_params.mac.as_deref().unwrap_or(DEFAULT_DEVICE_MAC).trim();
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

    let t2_text = format!("{}|{}|{}|{}|{}", guid, LITE_T2_DEVICE_SALT, mac, dev, now_ms);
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

    let resp = req.send().await.map_err(|e| format!("Token 刷新网络请求失败: {}", e))?;
    let body = resp.json::<Value>().await.map_err(|e| format!("解析 Token 刷新响应失败: {}", e))?;

    let status = body.get("status").and_then(|s| s.as_i64()).unwrap_or(0);
    if status != 1 {
        let msg = body.get("error_msg")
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

    let new_token = data.get("token").and_then(|t| t.as_str()).unwrap_or("").to_string();
    if new_token.is_empty() {
        return Err("Token 刷新响应中未找到有效 Token".to_string());
    }

    let new_t1 = data.get("t1").and_then(|s| s.as_str()).map(|s| s.to_string()).unwrap_or_else(|| t1_raw.to_string());
    let new_userid = data.get("userid").cloned().unwrap_or(userid_val);
    let new_vip_type = data.get("vip_type").cloned().unwrap_or_else(|| base_params.vip_type.clone().unwrap_or(json!(0)));
    let new_vip_token = data.get("vip_token").and_then(|s| s.as_str()).map(|s| s.to_string()).unwrap_or_else(|| base_params.vip_token.clone().unwrap_or_default());

    Ok(TokenRefreshResult {
        token: new_token,
        t1: new_t1,
        userid: new_userid,
        vip_type: new_vip_type,
        vip_token: new_vip_token,
    })
}

async fn handle_register_device(State(state): State<AppState>) -> Json<Value> {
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
        Err(e) => {
            Json(json!({
                "status": "error",
                "message": format!("酷狗设备注册失败: {}", e)
            }))
        }
    }
}

async fn handle_refresh_token(State(state): State<AppState>) -> Json<Value> {
    let mut cfg = load_kugou_config(&state.paths);
    let token = cfg.base_params.token.as_ref().map(|s| s.trim().to_string()).unwrap_or_default();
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
            ).await {
                if let Some(data) = body.get("data") {
                    if let Some(vt) = data.get("vip_type").or_else(|| data.get("VipType")) {
                        cfg.base_params.vip_type = Some(vt.clone());
                    }
                    if let Some(vtoken) = data.get("vip_token").or_else(|| data.get("VipToken")).and_then(|v| v.as_str()) {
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

async fn handle_claim_vip(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let token = cfg.base_params.token.clone().unwrap_or_default();
    let userid_val = cfg.base_params.userid.clone().unwrap_or(json!(0));
    let userid = match &userid_val {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => "0".to_string(),
    };

    if token.is_empty() || userid == "0" || userid.is_empty() {
        return Json(json!({
            "status": "error",
            "message": "本地当前未配置有效的下载账号，请先扫码登录"
        }));
    }

    let client = state.http_client.clone();
    let base_params = cfg.base_params.clone();
    let paths_clone = state.paths.clone();

    tokio::spawn(async move {
        println!("[VIP自动续期] 正在为账号 {} 执行听歌上报与模拟广告刷取...", userid);

        // 1. 听歌上报
        let mut listen_params = BTreeMap::new();
        listen_params.insert("clientver".to_string(), json!(10566));
        let listen_body = json!({ "mixsongid": 666075191 });
        let mut listen_headers = HashMap::new();
        listen_headers.insert("user-agent", "Android13-1070-10566-201-0-ReportPlaySongToServerProtocol-wifi");

        let _ = kugou_request(
            &client,
            Method::POST,
            "https://gateway.kugou.com",
            "/youth/v2/report/listen_song",
            listen_params,
            Some(listen_body),
            false,
            false,
            &base_params,
            Some(listen_headers),
        ).await;

        // 2. 模拟播放广告 8 次，每次间隔 16 秒防风控
        let mut success_count = 0;
        for i in 0..8 {
            let time_now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let ad_data = json!({
                "ad_id": 12307537187i64,
                "play_end": time_now,
                "play_start": time_now.saturating_sub(30000),
            });

            match kugou_request(
                &client,
                Method::POST,
                "https://gateway.kugou.com",
                "/youth/v1/ad/play_report",
                BTreeMap::new(),
                Some(ad_data),
                false,
                false,
                &base_params,
                None,
            ).await {
                Ok(body) => {
                    if body.get("status").and_then(|s| s.as_i64()) == Some(1) {
                        success_count += 1;
                    }
                }
                Err(e) => {
                    eprintln!("[VIP自动续期] 广告上报第 {} 次异常: {}", i + 1, e);
                }
            }

            if i < 7 {
                tokio::time::sleep(Duration::from_secs(16)).await;
            }
        }

        // 3. 领取时长
        let reward_res = kugou_request(
            &client,
            Method::POST,
            "https://gateway.kugou.com",
            "/youth/v1/ad/get_reward",
            BTreeMap::new(),
            Some(json!({ "ad_id": 12307537187i64 })),
            false,
            false,
            &base_params,
            None,
        ).await;

        println!("[VIP自动续期] 广告模拟完成 (成功 {}/8)，奖励领取结果: {:?}", success_count, reward_res);

        // 4. 刷新一次 VIP 状态
        let mut vip_query = BTreeMap::new();
        vip_query.insert("busi_type".to_string(), json!("concept"));
        if let Ok(body) = kugou_request(
            &client,
            Method::GET,
            "https://kugouvip.kugou.com",
            "/v1/get_union_vip",
            vip_query,
            None,
            false,
            false,
            &base_params,
            None,
        ).await {
            let mut latest_cfg = load_kugou_config(&paths_clone);
            if let Some(data) = body.get("data") {
                if let Some(vt) = data.get("vip_type").or_else(|| data.get("VipType")) {
                    latest_cfg.base_params.vip_type = Some(vt.clone());
                }
                if let Some(vtoken) = data.get("vip_token").or_else(|| data.get("VipToken")).and_then(|v| v.as_str()) {
                    latest_cfg.base_params.vip_token = Some(vtoken.to_string());
                }
                save_kugou_config(&paths_clone, &latest_cfg);
            }
        }
    });

    Json(json!({
        "status": "success",
        "message": "已在后台启动概念版 VIP 自动续期任务（约需 2 分钟完成模拟上报）"
    }))
}

// ============================================================================
// 歌单 API 处理
// ============================================================================

async fn handle_user_playlist(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let pagesize: u32 = query.get("pagesize").and_then(|p| p.parse().ok()).unwrap_or(30);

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

async fn handle_playlist_tracks(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let listid = query.get("listid").cloned().unwrap_or_default();
    let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let pagesize: u32 = query.get("pagesize").and_then(|p| p.parse().ok()).unwrap_or(50);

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

// ============================================================================
// 路径与本地歌词/文件管理
// ============================================================================

async fn handle_check_paths(State(state): State<AppState>) -> Json<Value> {
    let cfg = load_kugou_config(&state.paths);
    let download_dir = cfg.download_dir.unwrap_or_else(|| state.paths.downloads_dir.to_string_lossy().to_string());
    let split_download_dir = cfg.split_download_dir.unwrap_or_else(|| state.paths.downloads_dir.join("伴奏分离").to_string_lossy().to_string());

    Json(json!({
        "status": "success",
        "download_dir": download_dir,
        "split_download_dir": split_download_dir,
        "download_dir_exists": Path::new(&download_dir).is_dir(),
        "split_download_dir_exists": Path::new(&split_download_dir).is_dir()
    }))
}

async fn handle_save_paths_config(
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

fn load_lyrics_cache_map(paths: &AppPaths) -> HashMap<String, Value> {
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

fn save_lyrics_cache_map(paths: &AppPaths, cache: &HashMap<String, Value>) {
    let output = json!({ "files": cache });
    if let Ok(content) = serde_json::to_string_pretty(&output) {
        let tmp = paths.lyrics_cache_file.with_extension("tmp");
        if fs::write(&tmp, content).is_ok() {
            let _ = fs::rename(tmp, &paths.lyrics_cache_file);
        }
    }
}

pub fn resolve_local_asset_path(paths: &AppPaths, config: &AppConfig, p: &str) -> PathBuf {
    let download_dir = config.download_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| paths.downloads_dir.clone());
    let split_dir = config.split_download_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| paths.downloads_dir.join("伴奏分离"));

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

fn check_file_embedded_lyrics(audio_path: &Path, rel_key: &str, cache: &mut HashMap<String, Value>) -> bool {
    let Ok(meta) = audio_path.metadata() else { return false };
    let Ok(mtime) = meta.modified() else { return false };
    let mtime_secs = mtime.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();

    for key in &[rel_key, audio_path.file_name().and_then(|f| f.to_str()).unwrap_or("")] {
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

    cache.insert(rel_key.to_string(), json!({
        "mtime": mtime_secs,
        "has_embedded": embedded
    }));

    embedded
}

async fn handle_local_lyrics_assets(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let scope = query.get("scope").cloned().unwrap_or_else(|| "all".to_string());
    let cfg = load_kugou_config(&state.paths);
    let download_dir = cfg.download_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| state.paths.downloads_dir.clone());
    let split_dir = cfg.split_download_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| state.paths.downloads_dir.join("伴奏分离"));

    let mut cache = load_lyrics_cache_map(&state.paths);
    let mut assets = Vec::new();
    let mut split_groups: HashMap<String, Value> = HashMap::new();

    let scan_targets = [
        (download_dir.clone(), false),
        (split_dir.clone(), true),
    ];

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
            let Some(ext) = file_path.extension().and_then(|s| s.to_str()) else { return };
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
                let rel_lrc = lrc_path.strip_prefix(root_dir).unwrap_or(&lrc_path).to_string_lossy().replace('\\', "/");
                format!("{}{}", prefix, rel_lrc)
            } else {
                String::new()
            };

            let file_stem = file_path.file_stem().and_then(|s| s.to_str()).unwrap_or("未知");
            let has_embedded = check_file_embedded_lyrics(file_path, &audio_path_prefixed, &mut cache);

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
                    rel_path.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_else(|| "伴奏分离".to_string())
                } else {
                    let mut comps = rel_path.components();
                    comps.next();
                    comps.next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_else(|| "伴奏分离".to_string())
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

                if let Some(paths_arr) = entry.get_mut("audio_paths").and_then(|a| a.as_array_mut()) {
                    paths_arr.push(json!(audio_path_prefixed));
                }
                if has_lrc && entry.get("lrc_path").and_then(|s| s.as_str()).unwrap_or("").is_empty() {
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

async fn handle_lyrics_get(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let hash = query.get("hash").cloned().unwrap_or_default();
    let lrc_path = query.get("lrc_path").cloned().unwrap_or_default();

    if !hash.is_empty() {
        // 一次请求同时给出逐句 LRC 与逐字时间轴（krc_lines），前端按需选用。
        if let Some(krc_raw) = get_kugou_krc(&state.http_client, &hash).await {
            let lyrics = convert_krc_to_lrc(&krc_raw);
            let krc_lines = parse_krc_lines(&krc_raw);
            return Json(json!({
                "status": "success",
                "lyrics": lyrics,
                "krc_lines": krc_lines,
                "source": "kugou"
            }));
        }
    }

    if !lrc_path.is_empty() {
        let cfg = load_kugou_config(&state.paths);
        let p = resolve_local_asset_path(&state.paths, &cfg, &lrc_path);
        if let Ok(content) = fs::read_to_string(p) {
            return Json(json!({"status": "success", "lyrics": content}));
        }
    }

    Json(json!({"status": "error", "message": "未找到歌词"}))
}

async fn handle_check_local(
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

async fn handle_play_local(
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

async fn handle_embed_lyrics(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let audio_path_str = payload.get("audio_path").and_then(|v| v.as_str()).unwrap_or_default();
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

async fn handle_select_dir() -> Json<Value> {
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

async fn handle_move_assets(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let kind = payload.get("kind").and_then(|v| v.as_str()).unwrap_or("normal");
    let dest_dir_str = payload.get("dest_dir").and_then(|v| v.as_str()).unwrap_or("").trim();
    if dest_dir_str.is_empty() {
        return Json(json!({"status": "error", "message": "目标路径不能为空"}));
    }

    let mut cfg = load_kugou_config(&state.paths);
    let src_dir = if kind == "split" {
        cfg.split_download_dir
            .clone()
            .unwrap_or_else(|| state.paths.downloads_dir.join("伴奏分离").to_string_lossy().to_string())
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
                    if fs::rename(&p, &target_p).is_ok() || (fs::copy(&p, &target_p).is_ok() && fs::remove_file(&p).is_ok()) {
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

async fn handle_cover_proxy(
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

async fn handle_shutdown() -> Json<Value> {
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        std::process::exit(0);
    });
    Json(json!({"status": "success", "message": "正在关闭后台服务..."}))
}

// ============================================================================
// CLI 命令行定义
// ============================================================================

#[derive(Parser)]
#[command(name = "kwdownload-rust")]
#[command(about = "酷狗音乐下载器、歌词内嵌与服务一体化 Rust 实现", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    #[arg(short, long, default_value_t = 8010)]
    port: u16,

    #[arg(long, default_value_t = false)]
    no_browser: bool,
}

#[derive(Subcommand)]
enum Commands {
    /// 启动 Web 服务端与前端控制台（默认）
    Serve {
        #[arg(short, long, default_value_t = 8010)]
        port: u16,
        #[arg(long, default_value_t = false)]
        no_browser: bool,
    },
    /// 命令行歌曲搜索
    Search {
        keyword: String,
    },
    /// 嵌入指定音频文件的歌词
    LyricsEmbed {
        path: String,
    },
    /// 打印当前配置与设备指纹状态
    Config,
}

// ============================================================================
// 主入口与路由组装
// ============================================================================

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = AppPaths::init();
    let cli = Cli::parse();

    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()?;

    let state = AppState {
        paths: paths.clone(),
        http_client: client,
        tasks: Arc::new(RwLock::new(HashMap::new())),
    };

    match cli.command {
        Some(Commands::Search { keyword }) => {
            let cfg = load_kugou_config(&state.paths);
            match search_kugou(&state.http_client, &keyword, 1, 10, &cfg.base_params).await {
                Ok(val) => println!("{}", serde_json::to_string_pretty(&val)?),
                Err(e) => eprintln!("搜索失败: {}", e),
            }
            return Ok(());
        }
        Some(Commands::LyricsEmbed { path }) => {
            println!("🎵 正在内嵌歌词: {}...", path);
            let p = PathBuf::from(path);
            let lrc_file = p.with_extension("lrc");
            if let Ok(lrc) = fs::read_to_string(&lrc_file) {
                match embed_lyrics_to_audio_file(&p, &lrc) {
                    Ok(_) => println!("✅ 歌词内嵌成功，已自动清除外置 .lrc 文件！"),
                    Err(e) => eprintln!("❌ 内嵌失败: {}", e),
                }
            } else {
                eprintln!("❌ 未找到对应的同名 .lrc 歌词文件: {:?}", lrc_file);
            }
            return Ok(());
        }
        Some(Commands::Config) => {
            let cfg = load_kugou_config(&state.paths);
            println!("{}", serde_json::to_string_pretty(&cfg)?);
            return Ok(());
        }
        Some(Commands::Serve { port, no_browser }) => {
            run_server(state, port, no_browser).await?;
        }
        None => {
            run_server(state, cli.port, cli.no_browser).await?;
        }
    }

    Ok(())
}

async fn run_server(state: AppState, port: u16, no_browser: bool) -> Result<(), Box<dyn std::error::Error>> {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE]);

    // 字体子集（HarmonyOS Sans SC WOFF2）。注意：axum 0.7 路径参数语法是 `:name`，
    // `{name}` 是 0.8 写法，在 0.7 下会被当字面量导致永远404。
    let app = Router::new()
        .route("/", get(handle_index))
        .route("/app.css", get(handle_app_css))
        .route("/fonts/:name", get(handle_font))
        .route("/api/config", get(handle_get_config).post(handle_save_gateway_config))
        .route("/api/config/save", post(handle_save_gateway_config))
        .route("/api/auth/status", get(handle_auth_status))
        .route("/api/auth/register-device", post(handle_register_device))
        .route("/api/auth/refresh-token", post(handle_refresh_token))
        .route("/api/claim_vip", post(handle_claim_vip))
        .route("/api/login/qr_start", post(handle_qr_start))
        .route("/api/login/qr_check", post(handle_qr_check))
        .route("/api/search", get(handle_search))
        .route("/api/download", post(handle_kugou_download))
        .route("/api/download/status", get(handle_download_status))
        .route("/api/playlist", get(handle_user_playlist))
        .route("/api/playlist/tracks", get(handle_playlist_tracks))
        .route("/api/forge_link", post(handle_forge_link))
        .route("/api/lyrics/get", get(handle_lyrics_get))
        .route("/api/check_paths", get(handle_check_paths))
        .route("/api/select_dir", get(handle_select_dir))
        .route("/api/paths/config", post(handle_save_paths_config))
        .route("/api/move_assets", post(handle_move_assets))
        .route("/api/check_local", get(handle_check_local))
        .route("/api/play_local", get(handle_play_local))
        .route("/api/local_lyrics_assets", get(handle_local_lyrics_assets))
        .route("/api/embed_lyrics", post(handle_embed_lyrics))
        .route("/api/cover_proxy", get(handle_cover_proxy))
        .route("/api/shutdown", post(handle_shutdown))
        .layer(cors)
        .with_state(state);

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    println!("============================================================");
    println!(" 🦀 KwDownload Rust 高性能服务单文件版本已就绪");
    println!(" 本地 Web 服务已启动: http://localhost:{}", port);
    println!(" 提示: 请不要关闭该终端窗口");
    println!("============================================================");

    if !no_browser {
        let _ = webbrowser::open(&format!("http://localhost:{}", port));
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

// ============================================================================
// 单元测试
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_app_css_live_file_and_embedded_fallback() {
        let static_dir = std::env::temp_dir().join(format!(
            "kwdownload_css_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&static_dir).unwrap();
        let mut paths = AppPaths::init();
        paths.static_dir = static_dir.clone();
        let state = AppState {
            paths,
            http_client: reqwest::Client::new(),
            tasks: Arc::new(RwLock::new(HashMap::new())),
        };

        for (on_disk, expected) in [
            (None, EMBEDDED_APP_CSS),
            (Some("body { color: red; }"), "body { color: red; }"),
            (Some("body { color: blue; }"), "body { color: blue; }"),
        ] {
            if let Some(css) = on_disk {
                fs::write(static_dir.join("app.css"), css).unwrap();
            }
            let response = handle_app_css(State(state.clone())).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "text/css; charset=utf-8"
            );
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(body.as_ref(), expected.as_bytes());
        }

        fs::remove_dir_all(static_dir).unwrap();
    }

    #[test]
    fn test_calculate_mid() {
        assert_eq!(
            calculate_mid("test-guid-12345"),
            "36050524093169821218583505960805220229"
        );
    }

    #[test]
    fn test_sign_key() {
        assert_eq!(
            sign_key("HASH123", "MID456", "USER789"),
            "dd8a82ca03d8d171b048914ca3c6781b"
        );
    }

    #[test]
    fn test_krc_convert() {
        let sample_krc = "[ti:Test Song]\n[ar:Test Artist]\n[1000,2000]<0,500,0>Hello <500,500,0>World\n";
        let lrc = convert_krc_to_lrc(sample_krc);
        assert!(lrc.contains("[ti:Test Song]"));
        assert!(lrc.contains("[00:01.00]Hello World"));
    }

    #[test]
    fn test_parse_krc_lines_word_timing() {
        let sample = "[ti:x]\n[1000,2000]<0,500,0>Hello <500,500,0>World\n[4000,1000]<0,1000,0>再见\n";
        let lines = parse_krc_lines(sample);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["text"], "Hello World");
        let words = lines[0]["words"].as_array().unwrap();
        assert_eq!(words.len(), 2);
        assert!((words[0]["start"].as_f64().unwrap() - 1.0).abs() < 1e-6);
        assert!((words[0]["end"].as_f64().unwrap() - 1.5).abs() < 1e-6);
        assert!((words[1]["start"].as_f64().unwrap() - 1.5).abs() < 1e-6);
        assert_eq!(words[1]["text"], "World");
        assert!((lines[1]["time"].as_f64().unwrap() - 4.0).abs() < 1e-6);
        assert_eq!(lines[1]["text"], "再见");
    }

    #[test]
    fn test_parse_krc_lines_keeps_word_spacing() {
        // 英文 KRC 常把词间空格单独切成一个时间段，必须保留空格，
        // 否则逐字歌词会渲染成 "Irememberyou"。
        let sample = "[0,3000]<0,200,0>I<200,100,0> <300,300,0>remember<600,100,0> <700,400,0>you\n";
        let lines = parse_krc_lines(sample);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["text"], "I remember you");
        let words = lines[0]["words"].as_array().unwrap();
        assert_eq!(words.len(), 3);
        assert_eq!(words[0]["text"], "I ");
        assert_eq!(words[1]["text"], "remember ");
        assert_eq!(words[2]["text"], "you");
        assert!((words[0]["start"].as_f64().unwrap() - 0.0).abs() < 1e-6);
        assert!((words[1]["start"].as_f64().unwrap() - 0.3).abs() < 1e-6);
    }

    #[test]
    fn test_generate_qrcode_data_url() {
        let url = "https://h5.kugou.com/apps/loginQRCode/html/index.html?qrcode=test123456";
        let res = generate_qrcode_data_url(url);
        assert!(res.is_ok());
        let data_url = res.unwrap();
        assert!(data_url.starts_with("data:image/svg+xml;base64,"));
    }

    #[test]
    fn test_parse_gateway_link() {
        let url = "https://gateway.kugou.com/v5/url?dfid=testdfid&mid=123456&token=testtoken&userid=999";
        let (base, params) = parse_gateway_link(url).unwrap();
        assert_eq!(base, "https://gateway.kugou.com/v5/url");
        assert_eq!(params.dfid.unwrap(), "testdfid");
        assert_eq!(params.token.unwrap(), "testtoken");
    }

    #[test]
    fn test_extract_gateway_download_url() {
        // Case 1: backupUrl array (exact screenshot scenario)
        let json1 = json!({
            "auth_through": [],
            "backupUrl": [
                "http://fs.youthandroid.kugou.com/202608141426/test.flac"
            ]
        });
        assert_eq!(
            extract_gateway_download_url(&json1),
            "http://fs.youthandroid.kugou.com/202608141426/test.flac"
        );

        // Case 2: url array
        let json2 = json!({
            "url": ["http://fs.kugou.com/test.mp3"]
        });
        assert_eq!(
            extract_gateway_download_url(&json2),
            "http://fs.kugou.com/test.mp3"
        );

        // Case 3: data array with url
        let json3 = json!({
            "data": [{ "url": ["http://fs.kugou.com/nested.mp3"] }]
        });
        assert_eq!(
            extract_gateway_download_url(&json3),
            "http://fs.kugou.com/nested.mp3"
        );
    }

    #[test]
    fn test_strip_audio_extension() {
        assert_eq!(strip_audio_extension("海阔天空.mp3"), "海阔天空");
        assert_eq!(strip_audio_extension("song.FLAC"), "song");
        assert_eq!(strip_audio_extension("no-ext-name"), "no-ext-name");
        assert_eq!(strip_audio_extension("  padded.mp3  "), "padded");
    }

    #[test]
    fn test_split_artist_title() {
        assert_eq!(split_artist_title("Beyond - 海阔天空"), ("Beyond".to_string(), "海阔天空".to_string()));
        assert_eq!(split_artist_title("Beyond-海阔天空.mp3"), ("Beyond".to_string(), "海阔天空".to_string()));
        assert_eq!(split_artist_title("单曲名"), ("".to_string(), "单曲名".to_string()));
        assert_eq!(split_artist_title("a - b - c"), ("a".to_string(), "b - c".to_string()));
    }

    #[test]
    fn test_normalize_artist_title() {
        // 歌名内嵌 "歌手 - 歌名" 且歌手缺失/一致时拆分补齐
        assert_eq!(
            normalize_artist_title("", "Beyond - 海阔天空"),
            ("Beyond".to_string(), "海阔天空".to_string())
        );
        assert_eq!(
            normalize_artist_title("未知歌手", "Beyond - 海阔天空"),
            ("Beyond".to_string(), "海阔天空".to_string())
        );
        // 歌手与内嵌歌手一致时使用内嵌标题
        assert_eq!(
            normalize_artist_title("Beyond", "Beyond - 海阔天空"),
            ("Beyond".to_string(), "海阔天空".to_string())
        );
        // 歌手不一致时保留原始字段
        assert_eq!(
            normalize_artist_title("Beyond", "陈奕迅 - 十年"),
            ("Beyond".to_string(), "陈奕迅 - 十年".to_string())
        );
        // 空值回退
        assert_eq!(
            normalize_artist_title("", ""),
            ("未知歌手".to_string(), "未知歌曲".to_string())
        );
    }

    #[test]
    fn test_parse_song_name_from_lrc() {
        let lrc = "[ti:海阔天空]\n[ar:Beyond]\n[00:01.00]今天我\n";
        assert_eq!(parse_song_name_from_lrc(lrc), "Beyond - 海阔天空");
        let lrc2 = "[ti:孤勇者]\n[00:01.00]都 是勇敢的\n";
        assert_eq!(parse_song_name_from_lrc(lrc2), "孤勇者");
        assert_eq!(parse_song_name_from_lrc("[00:01.00]无标签歌词\n"), "");
    }

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("a/b\\c:d*e?f\"g<h>i|j"), "abcdefghij");
        assert_eq!(sanitize_filename("///"), "unknown_song");
        assert_eq!(sanitize_filename("正常 歌名"), "正常 歌名");
    }

    #[test]
    fn test_crypto_aes_roundtrip() {
        let original = json!({
            "clienttime": 1723700000,
            "token": "test_token_abcdef_123456",
            "device": "PKX110"
        });
        let enc = crypto_aes_encrypt(&original, None, None).unwrap();
        let key = enc["key"].as_str().unwrap();
        let hex_str = enc["str"].as_str().unwrap();

        let dec = crypto_aes_decrypt(hex_str, key, None).unwrap();
        assert_eq!(dec["token"], "test_token_abcdef_123456");
        assert_eq!(dec["device"], "PKX110");
    }

    #[test]
    fn test_playlist_aes_roundtrip() {
        let original = json!({
            "availableRamSize": 12884901888i64,
            "brand": "OnePlus",
            "device": "PKX110"
        });
        let enc = playlist_aes_encrypt(&original, None).unwrap();
        let key = enc["key"].as_str().unwrap();
        let b64_str = enc["str"].as_str().unwrap();

        let dec = playlist_aes_decrypt(b64_str, key).unwrap();
        assert_eq!(dec["brand"], "OnePlus");
        assert_eq!(dec["device"], "PKX110");
        assert_eq!(dec["availableRamSize"], 12884901888i64);
    }

    #[test]
    fn test_rsa_encrypt_pkcs1() {
        let payload = json!({
            "aes": "123456",
            "uid": 12345678,
            "token": "sample_token"
        });
        match rsa_encrypt_pkcs1(&payload) {
            Ok(hex_str) => {
                assert_eq!(hex_str.len(), 256);
            }
            Err(e) => panic!("rsa_encrypt_pkcs1 error: {}", e),
        }
    }

    #[test]
    fn test_crypto_rsa_encrypt() {
        let payload = json!({
            "clienttime_ms": 1723700000000u64,
            "key": "abcdef1234567890"
        });
        match crypto_rsa_encrypt(&payload) {
            Ok(hex_str) => {
                assert_eq!(hex_str.len(), 256);
            }
            Err(e) => panic!("crypto_rsa_encrypt error: {}", e),
        }
    }

    #[tokio::test]
    async fn test_live_kugou_qr_api() {
        let paths = AppPaths::init();
        let state = AppState {
            paths,
            http_client: reqwest::Client::new(),
            tasks: Arc::new(RwLock::new(HashMap::new())),
        };
        let res = handle_qr_start(State(state)).await;
        let json_val = res.0;
        println!("Live QR API result: {}", json_val);
        assert_eq!(json_val.get("status").and_then(|v| v.as_str()), Some("success"));
        assert!(json_val.get("qrcode_key").is_some());
        assert!(!json_val.get("qrcode_base64").and_then(|v| v.as_str()).unwrap_or("").is_empty());
    }

    /// 回归测试：遗留 printer 配置键既要在加载时剔除，也不得在保存时被 flatten extra 写回。
    #[test]
    fn test_prune_retired_printer_config_keys_not_written_back() {
        let dir = std::env::temp_dir().join(format!(
            "kwdownload_prune_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config_dir = dir.join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let kugou_config_file = config_dir.join("kugou_config.json");

        let legacy = json!({
            "base_url": "https://gateway.kugou.com/v5/url",
            "base_params": { "dfid": "testdfid" },
            "download_dir": null,
            "split_download_dir": null,
            "printer_mac": "AA:BB:CC:DD:EE:FF",
            "printer_target_height": 480,
            "printer_bottom_padding": 12,
            "printer_merge_lines": true,
            "printer_custom_future_key": "x",
            "print_lyrics_enabled": true,
            "keep_me": "should-survive"
        });
        fs::write(
            &kugou_config_file,
            serde_json::to_string_pretty(&legacy).unwrap(),
        )
        .unwrap();

        let paths = AppPaths {
            root_dir: dir.clone(),
            config_dir: config_dir.clone(),
            data_dir: dir.join("data"),
            static_dir: dir.join("static"),
            downloads_dir: dir.join("downloads"),
            kugou_config_file: kugou_config_file.clone(),
            lyrics_cache_file: dir.join("data").join("lyrics_cache.json"),
        };

        // 1) 加载时必须剔除（精确键名 + 前缀通配）
        let cfg = load_kugou_config(&paths);
        for key in RETIRED_PRINTER_CONFIG_KEYS {
            assert!(!cfg.extra.contains_key(*key), "加载后仍存在 {}", key);
        }
        assert!(!cfg.extra.contains_key("printer_custom_future_key"));
        assert!(!cfg.extra.contains_key("print_lyrics_enabled"));
        assert_eq!(
            cfg.extra.get("keep_me").and_then(|v| v.as_str()),
            Some("should-survive")
        );

        // 2) 保存后不得写回（flatten extra 的真正风险点）
        assert!(save_kugou_config(&paths, &cfg));
        let saved: Value =
            serde_json::from_str(&fs::read_to_string(&kugou_config_file).unwrap()).unwrap();
        let obj = saved.as_object().unwrap();
        for key in obj.keys() {
            assert!(
                !key.starts_with("printer_") && !key.starts_with("print_lyrics"),
                "保存后被写回遗留键: {}",
                key
            );
        }
        assert_eq!(obj.get("keep_me").and_then(|v| v.as_str()), Some("should-survive"));

        let _ = fs::remove_dir_all(&dir);
    }
}
