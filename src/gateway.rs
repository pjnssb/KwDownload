//! 网关 URL 解析工具。

use crate::constants::{APPID, CLIENTVER};
use crate::crypto::calculate_mid;
use crate::model::KuGouBaseParams;
use crate::prelude::*;
// ============================================================================
// 网关 URL 解析工具
// ============================================================================

pub fn parse_gateway_link(url_str: &str) -> Result<(String, KuGouBaseParams), String> {
    let parsed = url::Url::parse(url_str).map_err(|e| format!("URL 格式不合法: {}", e))?;
    let base_url = format!(
        "{}://{}{}",
        parsed.scheme(),
        parsed.host_str().unwrap_or(""),
        parsed.path()
    );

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
            "clientver" => {
                params.clientver = Some(json!(v.parse::<u64>().unwrap_or(CLIENTVER as u64)))
            }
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
