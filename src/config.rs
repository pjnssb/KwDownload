//! 配置文件读写与设备身份初始化。

use crate::crypto::calculate_mid;
use crate::model::{AppConfig, AppPaths, KuGouBaseParams};
use crate::prelude::*;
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
        let dev_str: String = (0..10)
            .map(|_| chars[rng.gen_range(0..chars.len())])
            .collect();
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
pub const RETIRED_PRINTER_CONFIG_KEYS: &[&str] = &[
    "printer_mac",
    "printer_target_height",
    "printer_bottom_padding",
    "printer_merge_lines",
];

/// 清理配置中已被移除的打印机相关键。
///
/// AppConfig 通过 flatten extra 原样保留未知字段，
/// 若不清洗，这些键会在每次 save_kugou_config 时被重新写回配置文件。
pub fn prune_retired_config_keys(cfg: &mut AppConfig) {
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
