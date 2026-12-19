//! 单元测试：覆盖签名、KRC 转换、版本比较、更新决策与关键接口冒烟。

#[cfg(test)]
mod tests {
    use crate::auth::login::*;
    use crate::client::*;
    use crate::config::*;
    use crate::constants::*;
    use crate::crypto::*;
    use crate::gateway::*;
    use crate::krc::*;
    use crate::model::*;
    use crate::naming::*;
    use crate::pages::*;
    use crate::prelude::*;
    use crate::update::archive::*;
    use crate::update::handlers::*;
    use crate::update::release::*;
    use crate::version::*;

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
        let sample_krc =
            "[ti:Test Song]\n[ar:Test Artist]\n[1000,2000]<0,500,0>Hello <500,500,0>World\n";
        let lrc = convert_krc_to_lrc(sample_krc);
        assert!(lrc.contains("[ti:Test Song]"));
        assert!(lrc.contains("[00:01.00]Hello World"));
    }

    #[test]
    fn test_parse_krc_lines_word_timing() {
        let sample =
            "[ti:x]\n[1000,2000]<0,500,0>Hello <500,500,0>World\n[4000,1000]<0,1000,0>再见\n";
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
        let sample =
            "[0,3000]<0,200,0>I<200,100,0> <300,300,0>remember<600,100,0> <700,400,0>you\n";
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
        let url =
            "https://gateway.kugou.com/v5/url?dfid=testdfid&mid=123456&token=testtoken&userid=999";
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
        assert_eq!(
            split_artist_title("Beyond - 海阔天空"),
            ("Beyond".to_string(), "海阔天空".to_string())
        );
        assert_eq!(
            split_artist_title("Beyond-海阔天空.mp3"),
            ("Beyond".to_string(), "海阔天空".to_string())
        );
        assert_eq!(
            split_artist_title("单曲名"),
            ("".to_string(), "单曲名".to_string())
        );
        assert_eq!(
            split_artist_title("a - b - c"),
            ("a".to_string(), "b - c".to_string())
        );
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
        assert_eq!(
            json_val.get("status").and_then(|v| v.as_str()),
            Some("success")
        );
        assert!(json_val.get("qrcode_key").is_some());
        assert!(!json_val
            .get("qrcode_base64")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .is_empty());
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
        assert_eq!(
            obj.get("keep_me").and_then(|v| v.as_str()),
            Some("should-survive")
        );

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
        assert_eq!(
            compare_semver_str("v1.0.1", "v1.0.0"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver_str("v1.1.0", "v1.0.9"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver_str("v2.0.0-rc.1", "v2.0.0"),
            Some(Ordering::Less)
        );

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
    fn test_is_newer_version_for_rereleased_same_version() {
        // 同版本重建（如 v1.2.0 二次发布）不应提示更新
        assert!(!is_newer_version("v1.2.0", "v1.2.0"));
        // 旧版本用户应看到重建后的更高版本
        assert!(is_newer_version("v1.0.0", "v1.2.0"));
        assert!(is_newer_version("v1.2.0", "v1.2.1"));
        // 本地更新（预发布 -> 正式）不降级
        assert!(!is_newer_version("v1.3.0", "v1.2.0"));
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
            zw.write_all(br#"{"frontend_version":"v1.2.0","min_backend_version":"v1.0.0"}"#)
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
