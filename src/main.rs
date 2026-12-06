//! KwDownload Rust - 酷狗音乐下载器、网关伪造、歌词内嵌与前后端分离纯 API 服务
//! 支持 Web 服务端 (Axum)、CLI 命令行工具、前端缺失自动补全与双向 SemVer 独立热更新。

#![forbid(unsafe_code)]

use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, HeaderName, Method, StatusCode},
    response::{Html, IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use base64::Engine as _;
use cipher::block_padding::Pkcs7;
use cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use clap::{Parser, Subcommand};
use flate2::read::{GzDecoder, ZlibDecoder};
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
use sha2::Sha256;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tower_http::{
    cors::{Any, CorsLayer},
    services::ServeDir,
};

// ============================================================================
// 常量定义与语义化版本声明（前后端彻底解耦）
// ============================================================================

/// 当前后端语义化版本（来源于 Cargo.toml，形如 v1.0.0）
pub const BACKEND_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
/// 当前后端支持的最低前端版本（仅当后端引入破坏性接口变更或强依赖新前端功能时才调高）
pub const MIN_FRONTEND_VERSION: &str = "v1.0.0";
/// 默认 GitHub 仓库（支持环境变量 KW_GITHUB_REPO 覆盖）
pub const DEFAULT_GITHUB_REPO: &str = "pjnssb/KwDownload";
/// 默认 GitHub API 基地址（支持环境变量 KW_GITHUB_API_BASE 覆盖以便本地测试）
pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";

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
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));

        if let Some(ref start_dir) = exe_dir {
            let mut dir = start_dir.as_path();
            candidates.push(dir.to_path_buf());
            for _ in 0..5 {
                if let Some(parent) = dir.parent() {
                    candidates.push(parent.to_path_buf());
                    dir = parent;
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

        let default_root = exe_dir
            .filter(|d| {
                let s = d.to_string_lossy();
                !s.contains("target/debug")
                    && !s.contains("target\\debug")
                    && !s.contains("target/release")
                    && !s.contains("target\\release")
                    && !s.contains("deps")
            })
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let mut root_dir = default_root;
        for cand in candidates {
            if cand.join("static").exists() || cand.join("config").exists() {
                root_dir = cand;
                break;
            }
        }

        let config_dir = root_dir.join("config");
        let data_dir = root_dir.join("data");
        let static_dir = std::env::var("KW_STATIC_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("static"));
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
    #[serde(default)]
    pub elrc_lyrics: bool,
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

/// 将毫秒格式化为标准 LRC / eLRC 时间戳 `mm:ss.xx`（两位百分秒）。
pub fn format_lrc_timestamp(ms: u64) -> String {
    let minutes = ms / 60000;
    let seconds = (ms % 60000) / 1000;
    let hundredths = (ms % 1000) / 10;
    format!("{:02}:{:02}.{:02}", minutes, seconds, hundredths)
}

/// 将解码后的 KRC 转换为逐字逐句增强歌词（Enhanced LRC / eLRC，A2 扩展格式）。
///
/// 示例输出：`[00:01.00]<00:01.00>Hello <00:01.50>World<00:02.00>`
/// 保留 `[ti:]`/`[ar:]`/`[al:]`/`[by:]`/`[offset:]` 元数据标签，兼容主流支持逐字高亮的播放器。
pub fn convert_krc_to_elrc(krc_text: &str) -> String {
    let line_pattern = Regex::new(r"^\[(\d+),(\d+)\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<(\d+),(\d+),\d+>").unwrap();
    let strip_tags = Regex::new(r"<[^>]+>").unwrap();

    let mut elrc_lines = Vec::new();
    for raw_line in krc_text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = line_pattern.captures(line) {
            let line_start: u64 = caps
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            let content = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let line_tag = format!("[{}]", format_lrc_timestamp(line_start));

            let tags: Vec<(usize, usize, u64, u64)> = word_pattern
                .captures_iter(content)
                .filter_map(|c| {
                    let whole = c.get(0)?;
                    Some((
                        whole.start(),
                        whole.end(),
                        c.get(1)?.as_str().parse().ok()?,
                        c.get(2)?.as_str().parse().ok()?,
                    ))
                })
                .collect();

            if tags.is_empty() {
                let clean = strip_tags.replace_all(content, "");
                elrc_lines.push(format!("{}{}", line_tag, clean));
                continue;
            }

            // 合并纯空格分词至前一个词，避免英文歌词出现冗余空格时间标签
            let mut merged: Vec<(String, u64, u64)> = Vec::new();
            for (idx, (_, end, offset, dur)) in tags.iter().enumerate() {
                let seg_end = tags.get(idx + 1).map(|n| n.0).unwrap_or(content.len());
                let segment = content.get(*end..seg_end).unwrap_or("");
                if segment.is_empty() {
                    continue;
                }
                if segment.trim().is_empty() {
                    if let Some(last) = merged.last_mut() {
                        last.0.push_str(segment);
                    }
                    continue;
                }
                let word_start = line_start.saturating_add(*offset);
                let word_end = word_start.saturating_add(*dur);
                merged.push((segment.to_string(), word_start, word_end));
            }

            if let Some(first) = tags.first() {
                let lead = content.get(..first.0).unwrap_or("");
                if !lead.trim().is_empty() {
                    merged.insert(0, (lead.to_string(), line_start, line_start));
                }
            }

            if let Some(last) = merged.last_mut() {
                let trimmed = last.0.trim_end().to_string();
                if !trimmed.is_empty() {
                    last.0 = trimmed;
                }
            }

            if merged.is_empty() {
                continue;
            }

            let mut rendered = String::from(&line_tag);
            let mut last_end = line_start;
            for (word, w_start, w_end) in &merged {
                rendered.push_str(&format!("<{}>{}", format_lrc_timestamp(*w_start), word));
                if *w_end > last_end {
                    last_end = *w_end;
                }
            }
            if let Some((_, last_start, _)) = merged.last() {
                if last_end > *last_start {
                    rendered.push_str(&format!("<{}>", format_lrc_timestamp(last_end)));
                }
            }
            elrc_lines.push(rendered);
        } else if line.starts_with('[') && line.ends_with(']') {
            if ["ti:", "ar:", "al:", "by:", "offset:"]
                .iter()
                .any(|tag| line.starts_with(&format!("[{}", tag)))
            {
                elrc_lines.push(line.to_string());
            }
        }
    }

    elrc_lines.join("\n")
}

/// 将增强型 eLRC 文本解析为与 `parse_krc_lines` 一致的逐字结构，方便本地试听时逐字点亮。
pub fn parse_elrc_lines(elrc_text: &str) -> Vec<Value> {
    let line_pattern = Regex::new(r"^\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?>").unwrap();

    let parse_ts_ms = |m: &str, s: &str, frac: Option<&str>| -> u64 {
        let min: u64 = m.parse().unwrap_or(0);
        let sec: u64 = s.parse().unwrap_or(0);
        let ms: u64 = match frac {
            Some(f) if f.len() == 1 => f.parse::<u64>().unwrap_or(0) * 100,
            Some(f) if f.len() == 2 => f.parse::<u64>().unwrap_or(0) * 10,
            Some(f) => f.parse::<u64>().unwrap_or(0),
            None => 0,
        };
        min * 60_000 + sec * 1_000 + ms
    };

    let mut lines = Vec::new();
    for raw_line in elrc_text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        let Some(caps) = line_pattern.captures(line) else {
            continue;
        };
        let line_start_ms = parse_ts_ms(
            caps.get(1).unwrap().as_str(),
            caps.get(2).unwrap().as_str(),
            caps.get(3).map(|x| x.as_str()),
        );
        let rest = caps.get(4).map(|x| x.as_str()).unwrap_or("");
        let tags: Vec<(usize, usize, u64)> = word_pattern
            .captures_iter(rest)
            .filter_map(|c| {
                let whole = c.get(0)?;
                let ms = parse_ts_ms(
                    c.get(1)?.as_str(),
                    c.get(2)?.as_str(),
                    c.get(3).map(|x| x.as_str()),
                );
                Some((whole.start(), whole.end(), ms))
            })
            .collect();

        if tags.is_empty() {
            continue;
        }

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut max_end_ms = line_start_ms;

        for (i, (_, end_pos, start_ms)) in tags.iter().enumerate() {
            let next_start_pos = tags.get(i + 1).map(|t| t.0).unwrap_or(rest.len());
            let seg = rest.get(*end_pos..next_start_pos).unwrap_or("");
            if seg.is_empty() {
                continue;
            }
            let end_ms = tags
                .get(i + 1)
                .map(|t| t.2)
                .unwrap_or(start_ms.saturating_add(450));
            let safe_end = end_ms.max(start_ms.saturating_add(40));
            if safe_end > max_end_ms {
                max_end_ms = safe_end;
            }
            full_text.push_str(seg);
            words.push(json!({
                "start": *start_ms as f64 / 1000.0,
                "end": safe_end as f64 / 1000.0,
                "text": seg,
            }));
        }

        let trimmed = full_text.trim().to_string();
        if trimmed.is_empty() || words.is_empty() {
            continue;
        }

        lines.push(json!({
            "time": line_start_ms as f64 / 1000.0,
            "duration": max_end_ms.saturating_sub(line_start_ms) as f64 / 1000.0,
            "text": trimmed,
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

// ============================================================================
// 版本管理、SemVer 双向兼容校验与前后端独立热更新引擎
// ============================================================================

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches(['v', 'V']);
        if trimmed.is_empty() {
            return None;
        }
        let (core, pre) = match trimmed.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string())),
            None => (trimmed, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater, // 正式版 > 预发布版
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn compare_semver_str(a: &str, b: &str) -> Option<Ordering> {
    Some(SemVer::parse(a)?.cmp(&SemVer::parse(b)?))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendManifest {
    pub frontend_version: String,
    pub min_backend_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseVersionMeta {
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub backend_version: String,
    #[serde(default)]
    pub min_frontend_version: String,
    #[serde(default)]
    pub frontend_version: String,
    #[serde(default)]
    pub min_backend_version: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<GithubReleaseAsset>,
}

pub fn github_repo() -> String {
    std::env::var("KW_GITHUB_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string())
}

pub fn github_api_base() -> String {
    std::env::var("KW_GITHUB_API_BASE")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_API_BASE.to_string())
}

pub fn current_platform_arch() -> (&'static str, &'static str) {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        _ => "linux",
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    };
    (os, arch)
}

pub fn expected_backend_asset_name(version: &str) -> String {
    let (os, arch) = current_platform_arch();
    let ext = if os == "windows" { "zip" } else { "tar.gz" };
    format!("backend-{}-{}-{}.{}", version, os, arch, ext)
}

pub fn expected_frontend_asset_name(version: &str) -> String {
    format!("frontend-{}.zip", version)
}

pub fn read_local_frontend_manifest(static_dir: &Path) -> Option<FrontendManifest> {
    let content = fs::read_to_string(static_dir.join("version.json")).ok()?;
    serde_json::from_str::<FrontendManifest>(&content).ok()
}

pub fn is_frontend_present(static_dir: &Path) -> bool {
    static_dir.join("index.html").is_file() && static_dir.join("version.json").is_file()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(hash), Some(name)) = (parts.next(), parts.next()) {
            let clean_name = name.trim_start_matches('*');
            map.insert(clean_name.to_string(), hash.to_lowercase());
        }
    }
    map
}

fn sanitize_archive_rel_path(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 安全解压 ZIP 归档（防止 Zip-Slip 路径穿越）
pub fn extract_zip_safely(zip_bytes: &[u8], dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建解压目录失败: {}", e))?;
    let reader = Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("ZIP 归档格式无效: {}", e))?;

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| format!("读取 ZIP 条目失败: {}", e))?;
        let Some(rel) = file
            .enclosed_name()
            .as_deref()
            .and_then(sanitize_archive_rel_path)
        else {
            continue;
        };
        let out_path = dest_dir.join(rel);
        if file.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("创建子目录失败: {}", e))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建父目录失败: {}", e))?;
            }
            let mut out_file = File::create(&out_path)
                .map_err(|e| format!("写入文件 {} 失败: {}", out_path.display(), e))?;
            std::io::copy(&mut file, &mut out_file)
                .map_err(|e| format!("解压文件 {} 失败: {}", out_path.display(), e))?;
        }
    }
    Ok(())
}

/// 安全解压 .tar.gz 归档（防止路径穿越）
pub fn extract_tar_gz_safely(tgz_bytes: &[u8], dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建解压目录失败: {}", e))?;
    let gz = GzDecoder::new(Cursor::new(tgz_bytes));
    let mut archive = tar::Archive::new(gz);

    let entries = archive
        .entries()
        .map_err(|e| format!("读取 tar.gz 条目失败: {}", e))?;
    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| format!("解析 tar 条目失败: {}", e))?;
        let raw_path = entry
            .path()
            .map_err(|e| format!("读取 tar 路径失败: {}", e))?
            .into_owned();
        let Some(rel) = sanitize_archive_rel_path(&raw_path) else {
            continue;
        };
        let out_path = dest_dir.join(rel);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("创建目录失败: {}", e))?;
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建父目录失败: {}", e))?;
            }
            let mut out_file = File::create(&out_path)
                .map_err(|e| format!("创建文件 {} 失败: {}", out_path.display(), e))?;
            std::io::copy(&mut entry, &mut out_file)
                .map_err(|e| format!("解压文件 {} 失败: {}", out_path.display(), e))?;
        }
    }
    Ok(())
}

/// 原子替换本地前端静态资源目录（先解压到临时目录并校验完整性，再切换并清理旧备份）
pub fn atomic_replace_frontend_dir(
    static_dir: &Path,
    zip_bytes: &[u8],
) -> Result<Option<FrontendManifest>, String> {
    let parent = static_dir
        .parent()
        .ok_or_else(|| "无效的前端静态目录路径".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("创建根目录失败: {}", e))?;

    let staging_dir = parent.join(format!(".static_staging_{}", uuid::Uuid::new_v4().simple()));
    if let Err(e) = extract_zip_safely(zip_bytes, &staging_dir) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(e);
    }

    // 兼容两种打包结构：根即 index.html，或根目录下包含 static/index.html
    let source_dir = if staging_dir.join("index.html").is_file() {
        staging_dir.clone()
    } else if staging_dir.join("static").join("index.html").is_file() {
        staging_dir.join("static")
    } else {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err("前端资源包缺少 index.html，已中止替换".to_string());
    };

    let backup_dir = parent.join(format!(".static_backup_{}", uuid::Uuid::new_v4().simple()));
    let had_existing = static_dir.exists();
    if had_existing {
        fs::rename(static_dir, &backup_dir)
            .map_err(|e| format!("备份现有前端目录失败: {}", e))?;
    }

    if let Err(e) = fs::rename(&source_dir, static_dir) {
        if had_existing {
            let _ = fs::rename(&backup_dir, static_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!("替换前端静态目录失败: {}", e));
    }

    let _ = fs::remove_dir_all(&backup_dir);
    let _ = fs::remove_dir_all(&staging_dir);
    Ok(read_local_frontend_manifest(static_dir))
}

async fn github_get_json(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    let mut req = client
        .get(url)
        .header("User-Agent", format!("KwDownload/{}", BACKEND_VERSION))
        .header("Accept", "application/vnd.github+json");
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        let t = token.trim();
        if !t.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", t));
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("请求 GitHub API 失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API 返回 HTTP {}", resp.status()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| format!("解析 GitHub API JSON 失败: {}", e))
}

async fn github_download_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut req = client
        .get(url)
        .header("User-Agent", format!("KwDownload/{}", BACKEND_VERSION));
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        let t = token.trim();
        if !t.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", t));
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("下载更新包失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("下载更新包返回 HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取更新包数据流失败: {}", e))?;
    Ok(bytes.to_vec())
}

pub async fn fetch_github_releases(client: &reqwest::Client) -> Result<Vec<GithubRelease>, String> {
    let url = format!(
        "{}/repos/{}/releases?per_page=30",
        github_api_base(),
        github_repo()
    );
    let val = github_get_json(client, &url).await?;
    serde_json::from_value::<Vec<GithubRelease>>(val)
        .map_err(|e| format!("解析 GitHub Releases 列表失败: {}", e))
}

pub async fn fetch_github_release_by_tag(
    client: &reqwest::Client,
    tag: &str,
) -> Result<GithubRelease, String> {
    let url = format!(
        "{}/repos/{}/releases/tags/{}",
        github_api_base(),
        github_repo(),
        urlencoding::encode(tag)
    );
    let val = github_get_json(client, &url).await?;
    serde_json::from_value::<GithubRelease>(val)
        .map_err(|e| format!("解析 Release {} 失败: {}", tag, e))
}

pub async fn fetch_github_latest_release(client: &reqwest::Client) -> Result<GithubRelease, String> {
    let url = format!(
        "{}/repos/{}/releases/latest",
        github_api_base(),
        github_repo()
    );
    if let Ok(val) = github_get_json(client, &url).await {
        if let Ok(rel) = serde_json::from_value::<GithubRelease>(val) {
            return Ok(rel);
        }
    }
    // 回退到扫描 releases 列表中最高 SemVer 稳定版
    let mut releases: Vec<GithubRelease> = fetch_github_releases(client)
        .await?
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .collect();
    releases.sort_by(|a, b| {
        SemVer::parse(&b.tag_name).cmp(&SemVer::parse(&a.tag_name))
    });
    releases
        .into_iter()
        .next()
        .ok_or_else(|| "仓库尚未发布任何稳定版 Release".to_string())
}

pub async fn fetch_release_version_meta(
    client: &reqwest::Client,
    release: &GithubRelease,
) -> ReleaseVersionMeta {
    if let Some(asset) = release.assets.iter().find(|a| a.name == "version.json") {
        if let Ok(bytes) = github_download_bytes(client, &asset.browser_download_url).await {
            if let Ok(mut meta) = serde_json::from_slice::<ReleaseVersionMeta>(&bytes) {
                if meta.tag.is_empty() {
                    meta.tag = release.tag_name.clone();
                }
                if meta.backend_version.is_empty() {
                    meta.backend_version = release.tag_name.clone();
                }
                if meta.frontend_version.is_empty() {
                    meta.frontend_version = release.tag_name.clone();
                }
                if meta.min_frontend_version.is_empty() {
                    meta.min_frontend_version = "v1.0.0".to_string();
                }
                if meta.min_backend_version.is_empty() {
                    meta.min_backend_version = "v1.0.0".to_string();
                }
                return meta;
            }
        }
    }
    ReleaseVersionMeta {
        tag: release.tag_name.clone(),
        backend_version: release.tag_name.clone(),
        min_frontend_version: "v1.0.0".to_string(),
        frontend_version: release.tag_name.clone(),
        min_backend_version: "v1.0.0".to_string(),
    }
}

async fn fetch_release_checksums(
    client: &reqwest::Client,
    release: &GithubRelease,
) -> HashMap<String, String> {
    if let Some(asset) = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
    {
        if let Ok(bytes) = github_download_bytes(client, &asset.browser_download_url).await {
            if let Ok(text) = String::from_utf8(bytes) {
                return parse_sha256sums(&text);
            }
        }
    }
    HashMap::new()
}

fn find_frontend_asset(release: &GithubRelease) -> Option<&GithubReleaseAsset> {
    let exact = expected_frontend_asset_name(&release.tag_name);
    release
        .assets
        .iter()
        .find(|a| a.name == exact)
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.starts_with("frontend-") && a.name.ends_with(".zip"))
        })
}

fn find_backend_asset(release: &GithubRelease) -> Option<&GithubReleaseAsset> {
    let exact = expected_backend_asset_name(&release.tag_name);
    let (os, arch) = current_platform_arch();
    let suffix_pattern = format!("-{}-{}.", os, arch);
    release
        .assets
        .iter()
        .find(|a| a.name == exact)
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.starts_with("backend-") && a.name.contains(&suffix_pattern))
        })
}

/// 查找最适合当前后端的前端 Release：
/// 1) 优先匹配与当前 BACKEND_VERSION 完全同名的 Release；
/// 2) 否则查找所有正式版中满足 >= MIN_FRONTEND_VERSION 的最新版本。
pub async fn select_release_for_frontend(
    client: &reqwest::Client,
    target_tag: Option<&str>,
) -> Result<GithubRelease, String> {
    if let Some(tag) = target_tag.filter(|t| !t.trim().is_empty()) {
        let rel = fetch_github_release_by_tag(client, tag.trim()).await?;
        if find_frontend_asset(&rel).is_some() {
            return Ok(rel);
        }
        return Err(format!("Release {} 中未包含 frontend-*.zip 资源包", tag));
    }

    if let Ok(exact_rel) = fetch_github_release_by_tag(client, BACKEND_VERSION).await {
        if find_frontend_asset(&exact_rel).is_some() {
            return Ok(exact_rel);
        }
    }

    let min_fe = SemVer::parse(MIN_FRONTEND_VERSION).unwrap_or(SemVer {
        major: 1,
        minor: 0,
        patch: 0,
        pre: None,
    });
    let mut candidates: Vec<(SemVer, GithubRelease)> = fetch_github_releases(client)
        .await?
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease && find_frontend_asset(r).is_some())
        .filter_map(|r| {
            let v = SemVer::parse(&r.tag_name)?;
            if v >= min_fe {
                Some((v, r))
            } else {
                None
            }
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, r)| r)
        .ok_or_else(|| {
            format!(
                "未找到满足 >= {} 的可用前端 Release 资源包",
                MIN_FRONTEND_VERSION
            )
        })
}

pub async fn download_and_install_frontend_from_release(
    client: &reqwest::Client,
    static_dir: &Path,
    release: &GithubRelease,
) -> Result<String, String> {
    let asset = find_frontend_asset(release)
        .ok_or_else(|| format!("Release {} 缺少 frontend-*.zip 资源", release.tag_name))?;
    let bytes = github_download_bytes(client, &asset.browser_download_url).await?;

    let checksums = fetch_release_checksums(client, release).await;
    if let Some(expected_hash) = checksums.get(&asset.name) {
        let actual = sha256_hex(&bytes);
        if actual != *expected_hash {
            return Err(format!(
                "前端包 {} SHA-256 校验失败（期望 {}，实际 {}）",
                asset.name, expected_hash, actual
            ));
        }
    }

    let manifest = atomic_replace_frontend_dir(static_dir, &bytes)?;
    Ok(manifest
        .map(|m| m.frontend_version)
        .unwrap_or_else(|| release.tag_name.clone()))
}

/// 后端启动自检：若本地缺少前端静态目录，自动从 GitHub Releases 下载匹配的前端包并解压。
pub async fn ensure_frontend_assets(state: &AppState, allow_auto_download: bool) {
    cleanup_update_artifacts();

    if is_frontend_present(&state.paths.static_dir) {
        if let Some(manifest) = read_local_frontend_manifest(&state.paths.static_dir) {
            println!(
                "[版本自检] 后端 {} (最低前端 {}) | 本地前端 {} (最低后端 {})",
                BACKEND_VERSION,
                MIN_FRONTEND_VERSION,
                manifest.frontend_version,
                manifest.min_backend_version
            );
        }
        return;
    }

    if !allow_auto_download {
        println!(
            "[前端自检] 未检测到本地前端目录 ({})，当前已启用纯 API 模式 (--no-auto-frontend)",
            state.paths.static_dir.display()
        );
        return;
    }

    println!(
        "[前端自检] 本地未检测到完整前端静态目录 ({})，正在从 GitHub ({}) 自动拉取匹配前端...",
        state.paths.static_dir.display(),
        github_repo()
    );

    match select_release_for_frontend(&state.http_client, None).await {
        Ok(release) => {
            match download_and_install_frontend_from_release(
                &state.http_client,
                &state.paths.static_dir,
                &release,
            )
            .await
            {
                Ok(ver) => {
                    println!(
                        "[前端自检] 已自动补全前端静态资源 {} -> {}",
                        ver,
                        state.paths.static_dir.display()
                    );
                }
                Err(e) => {
                    eprintln!("[前端自检] 自动安装前端失败（服务仍将以纯 API 模式运行）: {}", e);
                }
            }
        }
        Err(e) => {
            eprintln!("[前端自检] 未能从 GitHub 获取前端包（服务仍将以纯 API 模式运行）: {}", e);
        }
    }
}

/// 判断升级到新后端时是否需要顺带更新本地前端：
/// 当本地前端缺失，或 local_frontend < new_min_frontend，或用户强制同步更新时返回 true。
pub fn should_update_frontend_for_backend(
    local_frontend: Option<&str>,
    new_min_frontend: &str,
    force_frontend: bool,
) -> bool {
    if force_frontend {
        return true;
    }
    let Some(local) = local_frontend.filter(|s| !s.trim().is_empty()) else {
        return true;
    };
    matches!(compare_semver_str(local, new_min_frontend), Some(Ordering::Less))
}

fn find_extracted_binary(dir: &Path) -> Option<PathBuf> {
    let expected_name = if cfg!(windows) {
        "kwdownload-rust.exe"
    } else {
        "kwdownload-rust"
    };
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&cur) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        if name.eq_ignore_ascii_case(expected_name)
                            || (cfg!(windows) && name.to_lowercase().ends_with(".exe"))
                            || (!cfg!(windows) && name.starts_with("kwdownload"))
                        {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

/// 清理上次热更新留下的 .old 可执行文件或临时脚本
pub fn cleanup_update_artifacts() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old_exe = exe.with_extension(if cfg!(windows) { "exe.old" } else { "old" });
    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }
    if let Some(parent) = exe.parent() {
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with(".kw_update_helper_") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn collect_restart_args() -> Vec<String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == "--no-browser") {
        args.push("--no-browser".to_string());
    }
    args
}

/// 跨平台安全替换当前后端二进制并重启进程（兼容 Linux / macOS / Windows 文件占用）
pub fn schedule_self_replace_and_restart(new_binary_path: &Path) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("无法定位当前后端可执行文件路径: {}", e))?;
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法获取可执行文件目录".to_string())?;
    let restart_args = collect_restart_args();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let staged = exe_dir.join(format!(
            ".kwdownload_new_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::copy(new_binary_path, &staged)
            .map_err(|e| format!("复制新版本后端失败: {}", e))?;
        let mut perms = fs::metadata(&staged)
            .map_err(|e| format!("读取权限失败: {}", e))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&staged, perms)
            .map_err(|e| format!("设置可执行权限失败: {}", e))?;

        // Unix 允许原子 rename 覆盖正在运行的二进制（原 inode 继续运行至进程退出）
        fs::rename(&staged, &current_exe)
            .map_err(|e| format!("原子替换后端文件失败: {}", e))?;

        let exe_to_run = current_exe.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(450)).await;
            let _ = std::process::Command::new(&exe_to_run)
                .args(&restart_args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::inherit())
                .spawn();
            std::process::exit(0);
        });
        return Ok(());
    }

    #[cfg(windows)]
    {
        let staged = exe_dir.join(format!(
            ".kwdownload_new_{}.exe",
            uuid::Uuid::new_v4().simple()
        ));
        fs::copy(new_binary_path, &staged)
            .map_err(|e| format!("复制新版本 exe 失败: {}", e))?;

        // Windows 允许将正在运行的 exe 重命名为 .exe.old，再把新版移动到原路径
        let old_exe = current_exe.with_extension("exe.old");
        let _ = fs::remove_file(&old_exe);
        if fs::rename(&current_exe, &old_exe).is_ok() {
            if let Err(e) = fs::rename(&staged, &current_exe) {
                let _ = fs::rename(&old_exe, &current_exe);
                return Err(format!("替换 Windows 可执行文件失败: {}", e));
            }
            let exe_to_run = current_exe.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(450)).await;
                let _ = std::process::Command::new(&exe_to_run)
                    .args(&restart_args)
                    .spawn();
                std::process::exit(0);
            });
            return Ok(());
        }

        // 回退方案：借助后台 cmd 脚本在当前进程退出后完成替换与拉起
        let helper = exe_dir.join(format!(
            ".kw_update_helper_{}.cmd",
            uuid::Uuid::new_v4().simple()
        ));
        let args_joined = restart_args
            .iter()
            .map(|a| format!("\"{}\"", a.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "@echo off\r\nping 127.0.0.1 -n 3 > nul\r\nmove /Y \"{}\" \"{}\"\r\nstart \"\" \"{}\" {}\r\ndel \"%~f0\"\r\n",
            staged.display(),
            current_exe.display(),
            current_exe.display(),
            args_joined
        );
        fs::write(&helper, script).map_err(|e| format!("创建 Windows 更新脚本失败: {}", e))?;

        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", "/B", &helper.to_string_lossy()])
                .spawn();
            std::process::exit(0);
        });
        return Ok(());
    }
}

/// 纯静态入口（仅从磁盘读取 static/，零编译期前端耦合）
async fn handle_static_page(static_dir: &Path, filename: &str) -> Response {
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

async fn handle_root_page(State(state): State<AppState>) -> Response {
    handle_static_page(&state.paths.static_dir, "index.html").await
}

async fn handle_atelier_page(State(state): State<AppState>) -> Response {
    handle_static_page(&state.paths.static_dir, "atelier.html").await
}

async fn handle_version(State(state): State<AppState>) -> Json<Value> {
    let manifest = read_local_frontend_manifest(&state.paths.static_dir);
    let (os, arch) = current_platform_arch();
    Json(json!({
        "status": "success",
        "backend_version": BACKEND_VERSION,
        "min_frontend_version": MIN_FRONTEND_VERSION,
        "local_frontend_version": manifest.as_ref().map(|m| m.frontend_version.clone()),
        "local_min_backend_version": manifest.as_ref().map(|m| m.min_backend_version.clone()),
        "frontend_ready": is_frontend_present(&state.paths.static_dir),
        "repo": github_repo(),
        "platform": os,
        "arch": arch
    }))
}

async fn handle_update_check(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let release = match fetch_github_latest_release(&state.http_client).await {
        Ok(r) => r,
        Err(e) => return Json(json!({ "status": "error", "message": e })),
    };

    let meta = fetch_release_version_meta(&state.http_client, &release).await;
    let local_manifest = read_local_frontend_manifest(&state.paths.static_dir);
    let current_frontend = query
        .get("frontend_version")
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| local_manifest.as_ref().map(|m| m.frontend_version.clone()));

    let has_backend_update = matches!(
        compare_semver_str(BACKEND_VERSION, &meta.backend_version),
        Some(Ordering::Less)
    );
    let has_frontend_update = match &current_frontend {
        Some(cur_fe) => matches!(
            compare_semver_str(cur_fe, &meta.frontend_version),
            Some(Ordering::Less)
        ),
        None => true,
    };
    let frontend_required_for_latest = should_update_frontend_for_backend(
        current_frontend.as_deref(),
        &meta.min_frontend_version,
        false,
    );
    let (os, arch) = current_platform_arch();

    Json(json!({
        "status": "success",
        "repo": github_repo(),
        "platform": os,
        "arch": arch,
        "current_backend_version": BACKEND_VERSION,
        "current_min_frontend_version": MIN_FRONTEND_VERSION,
        "current_frontend_version": current_frontend,
        "latest_version": release.tag_name,
        "latest_backend_version": meta.backend_version,
        "latest_frontend_version": meta.frontend_version,
        "latest_min_frontend_version": meta.min_frontend_version,
        "latest_min_backend_version": meta.min_backend_version,
        "has_backend_update": has_backend_update,
        "has_frontend_update": has_frontend_update,
        "frontend_required_for_latest": frontend_required_for_latest,
        "has_backend_asset": find_backend_asset(&release).is_some(),
        "has_frontend_asset": find_frontend_asset(&release).is_some(),
        "release_notes": release.body.unwrap_or_default(),
        "release_url": release.html_url,
        "published_at": release.published_at.unwrap_or_default()
    }))
}

async fn handle_update_frontend(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let target_tag = payload
        .get("target_tag")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    let release = match select_release_for_frontend(&state.http_client, target_tag).await {
        Ok(r) => r,
        Err(e) => return Json(json!({ "status": "error", "message": e })),
    };

    match download_and_install_frontend_from_release(
        &state.http_client,
        &state.paths.static_dir,
        &release,
    )
    .await
    {
        Ok(updated_ver) => Json(json!({
            "status": "success",
            "updated_version": updated_ver,
            "release_tag": release.tag_name,
            "message": format!("前端资源已热更新至 {}，请刷新浏览器页面生效。", updated_ver)
        })),
        Err(e) => Json(json!({ "status": "error", "message": e })),
    }
}

async fn apply_backend_update_flow(
    state: AppState,
    target_tag: Option<String>,
    force_frontend: bool,
) -> Json<Value> {
    let release = if let Some(ref tag) = target_tag.as_deref().filter(|s| !s.trim().is_empty()) {
        match fetch_github_release_by_tag(&state.http_client, tag).await {
            Ok(r) => r,
            Err(e) => return Json(json!({ "status": "error", "message": e })),
        }
    } else {
        match fetch_github_latest_release(&state.http_client).await {
            Ok(r) => r,
            Err(e) => return Json(json!({ "status": "error", "message": e })),
        }
    };

    // 1. 定位并下载对应平台架构的后端包 + SHA-256 校验
    let Some(backend_asset) = find_backend_asset(&release) else {
        let (os, arch) = current_platform_arch();
        return Json(json!({
            "status": "error",
            "message": format!("Release {} 未包含适用于 {}/{} 的后端二进制包", release.tag_name, os, arch)
        }));
    };

    let backend_bytes =
        match github_download_bytes(&state.http_client, &backend_asset.browser_download_url).await {
            Ok(b) => b,
            Err(e) => return Json(json!({ "status": "error", "message": e })),
        };

    let checksums = fetch_release_checksums(&state.http_client, &release).await;
    if let Some(expected_hash) = checksums.get(&backend_asset.name) {
        let actual = sha256_hex(&backend_bytes);
        if actual != *expected_hash {
            return Json(json!({
                "status": "error",
                "message": format!("后端包 {} SHA-256 校验失败", backend_asset.name)
            }));
        }
    }

    let extract_dir = std::env::temp_dir().join(format!(
        "kwdownload_backend_update_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let extract_res = if backend_asset.name.ends_with(".zip") {
        extract_zip_safely(&backend_bytes, &extract_dir)
    } else {
        extract_tar_gz_safely(&backend_bytes, &extract_dir)
    };
    if let Err(e) = extract_res {
        let _ = fs::remove_dir_all(&extract_dir);
        return Json(json!({ "status": "error", "message": e }));
    }

    let Some(new_bin) = find_extracted_binary(&extract_dir) else {
        let _ = fs::remove_dir_all(&extract_dir);
        return Json(json!({
            "status": "error",
            "message": "解压后端压缩包后未找到可执行程序"
        }));
    };

    // 2. 读取新版 Release 附带的 version.json 中的 MIN_FRONTEND_VERSION
    let meta = fetch_release_version_meta(&state.http_client, &release).await;
    let local_fe = read_local_frontend_manifest(&state.paths.static_dir)
        .map(|m| m.frontend_version);

    // 3. 对比本地前端版本：不兼容（或用户主动勾选同步）时才下载替换前端，否则保留原前端不动
    let mut frontend_updated = false;
    let mut final_frontend_ver = local_fe.clone().unwrap_or_default();
    if should_update_frontend_for_backend(
        local_fe.as_deref(),
        &meta.min_frontend_version,
        force_frontend,
    ) {
        match download_and_install_frontend_from_release(
            &state.http_client,
            &state.paths.static_dir,
            &release,
        )
        .await
        {
            Ok(v) => {
                frontend_updated = true;
                final_frontend_ver = v;
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&extract_dir);
                return Json(json!({
                    "status": "error",
                    "message": format!("新版后端要求前端 >= {}，但联动更新前端失败：{}", meta.min_frontend_version, e)
                }));
            }
        }
    }

    // 4. 安全替换后端可执行文件并安排重启
    if let Err(e) = schedule_self_replace_and_restart(&new_bin) {
        let _ = fs::remove_dir_all(&extract_dir);
        return Json(json!({ "status": "error", "message": e }));
    }
    let _ = fs::remove_dir_all(&extract_dir);

    Json(json!({
        "status": "success",
        "restarting": true,
        "backend_version": meta.backend_version,
        "min_frontend_version": meta.min_frontend_version,
        "frontend_updated": frontend_updated,
        "frontend_version": final_frontend_ver,
        "message": format!("后端 {} 已下载校验完毕，正在替换进程并重启", meta.backend_version)
    }))
}

async fn handle_update_backend(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let target_tag = payload
        .get("target_tag")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let force_frontend = payload
        .get("force_frontend")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    apply_backend_update_flow(state, target_tag, force_frontend).await
}

async fn handle_update_apply(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let target_tag = payload
        .get("target_tag")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let force_frontend = payload
        .get("force_frontend")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    apply_backend_update_flow(state, target_tag, force_frontend).await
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
        "elrc_lyrics": elrc_lyrics,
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
#[command(version = BACKEND_VERSION)]
#[command(about = "酷狗音乐下载器、歌词内嵌与前后端分离纯 API 服务", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    #[arg(short, long, default_value_t = 8010)]
    port: u16,

    #[arg(long, default_value_t = false)]
    no_browser: bool,

    /// 禁用启动时自动拉取缺失前端（适合前端独立部署到 Nginx / CDN 的纯 API 模式）
    #[arg(long, default_value_t = false)]
    no_auto_frontend: bool,
}

#[derive(Subcommand)]
enum Commands {
    /// 启动 Web API 服务与静态前端托管（默认）
    Serve {
        #[arg(short, long, default_value_t = 8010)]
        port: u16,
        #[arg(long, default_value_t = false)]
        no_browser: bool,
        #[arg(long, default_value_t = false)]
        no_auto_frontend: bool,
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
    /// 输出当前后端版本与最低兼容前端版本（JSON）
    Version,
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
        Some(Commands::Version) => {
            let manifest = read_local_frontend_manifest(&state.paths.static_dir);
            let (os, arch) = current_platform_arch();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "backend_version": BACKEND_VERSION,
                    "min_frontend_version": MIN_FRONTEND_VERSION,
                    "local_frontend_version": manifest.as_ref().map(|m| m.frontend_version.clone()),
                    "local_min_backend_version": manifest.as_ref().map(|m| m.min_backend_version.clone()),
                    "platform": os,
                    "arch": arch,
                    "repo": github_repo(),
                }))?
            );
            return Ok(());
        }
        Some(Commands::Serve {
            port,
            no_browser,
            no_auto_frontend,
        }) => {
            run_server(state, port, no_browser, !no_auto_frontend).await?;
        }
        None => {
            run_server(state, cli.port, cli.no_browser, !cli.no_auto_frontend).await?;
        }
    }

    Ok(())
}

async fn run_server(
    state: AppState,
    port: u16,
    no_browser: bool,
    auto_provision_frontend: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    // 启动自检：若缺失前端静态目录则按 BACKEND_VERSION / MIN_FRONTEND_VERSION 自动从 GitHub Releases 补全
    ensure_frontend_assets(&state, auto_provision_frontend).await;

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static("x-frontend-version"),
        ]);

    let static_dir = state.paths.static_dir.clone();

    // 后端纯 API 路由（/api/*）与纯静态前端目录（ServeDir）彻底解耦：
    // 编译期不内嵌任何前端源码，前端可独立部署到 Nginx/CDN 或独立热替换 static/。
    let app = Router::new()
        .route("/api/version", get(handle_version))
        .route("/api/update/check", get(handle_update_check))
        .route("/api/update/frontend", post(handle_update_frontend))
        .route("/api/update/backend", post(handle_update_backend))
        .route("/api/update/apply", post(handle_update_apply))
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
        .route("/", get(handle_root_page))
        .route("/atelier", get(handle_atelier_page))
        .fallback_service(ServeDir::new(&static_dir))
        .layer(cors)
        .with_state(state);

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    println!("============================================================");
    println!(
        " 🦀 KwDownload Rust 后端 {}（最低兼容前端 {}）已就绪",
        BACKEND_VERSION, MIN_FRONTEND_VERSION
    );
    println!(" 本地 API / Web 服务: http://localhost:{}", port);
    println!(" 静态前端目录: {}", static_dir.display());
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
    async fn test_decoupled_static_page_live_read_and_missing_notice() {
        let static_dir = std::env::temp_dir().join(format!(
            "kwdownload_static_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&static_dir).unwrap();

        // 未放置前端文件时返回 503 提示页（彻底解除编译期内嵌耦合）
        let missing_resp = handle_static_page(&static_dir, "index.html").await;
        assert_eq!(missing_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

        // 放置独立前端静态文件后立即热生效，无需重启后端
        fs::write(static_dir.join("index.html"), "<h1>Decoupled UI</h1>").unwrap();
        let live_resp = handle_static_page(&static_dir, "index.html").await;
        assert_eq!(live_resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(live_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), b"<h1>Decoupled UI</h1>");

        let _ = fs::remove_dir_all(static_dir);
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

    #[test]
    fn test_convert_krc_to_elrc_and_roundtrip() {
        let sample_krc = "[ti:青花瓷]\n[ar:周杰伦]\n[12000,2000]<0,350,0>天<350,350,0>青<700,500,0>色\n[15000,3000]<0,200,0>I<200,100,0> <300,400,0>remember\n";
        let elrc = convert_krc_to_elrc(sample_krc);
        assert!(elrc.contains("[ti:青花瓷]"));
        assert!(elrc.contains("[ar:周杰伦]"));
        assert!(elrc.contains("[00:12.00]<00:12.00>天<00:12.35>青<00:12.70>色<00:13.20>"));
        assert!(elrc.contains("[00:15.00]<00:15.00>I <00:15.30>remember<00:15.70>"));
        assert_eq!(parse_song_name_from_lrc(&elrc), "周杰伦 - 青花瓷");

        let parsed = parse_elrc_lines(&elrc);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0]["text"], "天青色");
        let w0 = parsed[0]["words"].as_array().unwrap();
        assert_eq!(w0.len(), 3);
        assert_eq!(w0[0]["text"], "天");
        assert!((w0[0]["start"].as_f64().unwrap() - 12.0).abs() < 1e-6);
        assert!((w0[2]["end"].as_f64().unwrap() - 13.2).abs() < 1e-6);
        assert_eq!(parsed[1]["text"], "I remember");
    }

    #[test]
    fn test_semver_and_linked_update_decision() {
        assert_eq!(compare_semver_str("v1.0.0", "1.0.0"), Some(Ordering::Equal));
        assert_eq!(compare_semver_str("v1.0.1", "v1.0.0"), Some(Ordering::Greater));
        assert_eq!(compare_semver_str("v1.1.0", "v1.0.9"), Some(Ordering::Greater));
        assert_eq!(compare_semver_str("v2.0.0-rc.1", "v2.0.0"), Some(Ordering::Less));

        // 后端热修复 v1.0.1，MIN_FRONTEND_VERSION 仍为 v1.0.0 -> 本地 v1.0.0 前端无需替换
        assert!(!should_update_frontend_for_backend(
            Some("v1.0.0"),
            "v1.0.0",
            false
        ));
        // 后端破坏性升级 v1.1.0，MIN_FRONTEND_VERSION 提高到 v1.1.0 -> 本地 v1.0.0 必须联动更新
        assert!(should_update_frontend_for_backend(
            Some("v1.0.0"),
            "v1.1.0",
            false
        ));
        // 本地缺失前端 -> 必须补全
        assert!(should_update_frontend_for_backend(None, "v1.0.0", false));
        // 用户主动勾选强制同步前端 -> 更新
        assert!(should_update_frontend_for_backend(
            Some("v1.0.0"),
            "v1.0.0",
            true
        ));
    }

    #[test]
    fn test_sha256_and_atomic_frontend_zip_replacement() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("index.html", opts).unwrap();
            zw.write_all(b"<html>v1.2.0</html>").unwrap();
            zw.start_file("version.json", opts).unwrap();
            zw.write_all(
                br#"{"frontend_version":"v1.2.0","min_backend_version":"v1.0.0"}"#,
            )
            .unwrap();
            // 故意注入路径穿越条目，验证安全解压器会忽略它
            zw.start_file("../escaped.txt", opts).unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = buf.into_inner();
        let digest = sha256_hex(&zip_bytes);
        let parsed_sums = parse_sha256sums(&format!("{}  frontend-v1.2.0.zip\n", digest));
        assert_eq!(parsed_sums.get("frontend-v1.2.0.zip"), Some(&digest));

        let root = std::env::temp_dir().join(format!(
            "kwdownload_fe_replace_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let static_dir = root.join("static");
        fs::create_dir_all(&static_dir).unwrap();
        fs::write(static_dir.join("old.txt"), "legacy").unwrap();

        let manifest = atomic_replace_frontend_dir(&static_dir, &zip_bytes)
            .unwrap()
            .expect("should read version.json");
        assert_eq!(manifest.frontend_version, "v1.2.0");
        assert_eq!(manifest.min_backend_version, "v1.0.0");
        assert!(static_dir.join("index.html").is_file());
        assert!(!static_dir.join("old.txt").exists());
        assert!(!root.join("escaped.txt").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_handle_version_endpoint() {
        let root = std::env::temp_dir().join(format!(
            "kwdownload_ver_ep_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let static_dir = root.join("static");
        fs::create_dir_all(&static_dir).unwrap();
        fs::write(static_dir.join("index.html"), "<html>ok</html>").unwrap();
        fs::write(
            static_dir.join("version.json"),
            r#"{"frontend_version":"v1.0.0","min_backend_version":"v1.0.0"}"#,
        )
        .unwrap();

        let mut paths = AppPaths::init();
        paths.static_dir = static_dir.clone();
        let state = AppState {
            paths,
            http_client: reqwest::Client::new(),
            tasks: Arc::new(RwLock::new(HashMap::new())),
        };

        let resp = handle_version(State(state)).await.0;
        assert_eq!(resp["status"], "success");
        assert_eq!(resp["backend_version"], BACKEND_VERSION);
        assert_eq!(resp["min_frontend_version"], MIN_FRONTEND_VERSION);
        assert_eq!(resp["local_frontend_version"], "v1.0.0");
        assert_eq!(resp["frontend_ready"], true);

        let _ = fs::remove_dir_all(&root);
    }
}


