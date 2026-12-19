//! 密码学、哈希与签名工具（MD5/AES/RSA/签名）。

use crate::constants::{APPID, SIGNATURE_SALT, SIGN_KEY_SALT, WEB_SIGNATURE_SALT};
use crate::prelude::*;
use serde_json::{json, Value};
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
    let to_hash = format!(
        "{}{}{}{}",
        SIGNATURE_SALT, sorted_str, body_str, SIGNATURE_SALT
    );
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
        let cipher = Aes128CbcEnc::new_from_slices(key, iv)
            .map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher
            .encrypt_padded_mut::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES 加密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else if key.len() == 32 {
        let cipher = Aes256CbcEnc::new_from_slices(key, iv)
            .map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher
            .encrypt_padded_mut::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES 加密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else {
        Err(format!("不支持的 AES 密钥长度: {}", key.len()))
    }
}

pub fn aes_cbc_decrypt(data: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>, String> {
    let mut buf = data.to_vec();
    if key.len() == 16 {
        let cipher = Aes128CbcDec::new_from_slices(key, iv)
            .map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher
            .decrypt_padded_mut::<Pkcs7>(&mut buf)
            .map_err(|e| format!("AES 解密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else if key.len() == 32 {
        let cipher = Aes256CbcDec::new_from_slices(key, iv)
            .map_err(|e| format!("AES key/iv 错误: {}", e))?;
        let res = cipher
            .decrypt_padded_mut::<Pkcs7>(&mut buf)
            .map_err(|e| format!("AES 解密填充失败: {:?}", e))?;
        Ok(res.to_vec())
    } else {
        Err(format!("不支持的 AES 密钥长度: {}", key.len()))
    }
}

pub fn crypto_aes_encrypt_with_key_iv(text: &str, key: &str, iv: &str) -> Result<String, String> {
    let encrypted = aes_cbc_encrypt(text.as_bytes(), key.as_bytes(), iv.as_bytes())?;
    Ok(hex::encode(encrypted))
}

pub fn crypto_aes_encrypt(
    value: &Value,
    key_opt: Option<&str>,
    iv_opt: Option<&str>,
) -> Result<Value, String> {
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
        let temp_key: String = (0..16)
            .map(|_| chars[rng.gen_range(0..chars.len())])
            .collect();
        let derived_key = md5_hex(temp_key.as_bytes());
        let derived_iv = derived_key[16..32].to_string();
        let encrypted = aes_cbc_encrypt(
            text.as_bytes(),
            derived_key.as_bytes(),
            derived_iv.as_bytes(),
        )?;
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
            (0..6)
                .map(|_| chars[rng.gen_range(0..chars.len())])
                .collect()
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
