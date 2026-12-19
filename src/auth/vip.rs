//! 概念版 VIP 自动续期（领取 VIP）API。

use crate::client::kugou_request;
use crate::config::{load_kugou_config, save_kugou_config};
use crate::model::AppState;
use crate::prelude::*;
use serde_json::{json, Value};
pub async fn handle_claim_vip(State(state): State<AppState>) -> Json<Value> {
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
        println!(
            "[VIP自动续期] 正在为账号 {} 执行听歌上报与模拟广告刷取...",
            userid
        );

        // 1. 听歌上报
        let mut listen_params = BTreeMap::new();
        listen_params.insert("clientver".to_string(), json!(10566));
        let listen_body = json!({ "mixsongid": 666075191 });
        let mut listen_headers = HashMap::new();
        listen_headers.insert(
            "user-agent",
            "Android13-1070-10566-201-0-ReportPlaySongToServerProtocol-wifi",
        );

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
        )
        .await;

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
            )
            .await
            {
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
        )
        .await;

        println!(
            "[VIP自动续期] 广告模拟完成 (成功 {}/8)，奖励领取结果: {:?}",
            success_count, reward_res
        );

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
        )
        .await
        {
            let mut latest_cfg = load_kugou_config(&paths_clone);
            if let Some(data) = body.get("data") {
                if let Some(vt) = data.get("vip_type").or_else(|| data.get("VipType")) {
                    latest_cfg.base_params.vip_type = Some(vt.clone());
                }
                if let Some(vtoken) = data
                    .get("vip_token")
                    .or_else(|| data.get("VipToken"))
                    .and_then(|v| v.as_str())
                {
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
