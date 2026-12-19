//! 版本与热更新相关的 HTTP API 处理器。

use crate::constants::{BACKEND_VERSION, MIN_FRONTEND_VERSION};
use crate::model::AppState;
use crate::prelude::*;
use crate::update::archive::{
    current_platform_arch, extract_tar_gz_safely, extract_zip_safely, github_repo,
    is_frontend_present, read_local_frontend_manifest, sha256_hex,
};
use crate::update::release::{
    download_and_install_frontend_from_release, fetch_github_latest_release,
    fetch_github_release_by_tag, fetch_release_checksums, fetch_release_version_meta,
    find_backend_asset, find_frontend_asset, github_download_bytes, select_release_for_frontend,
    should_update_frontend_for_backend,
};
use crate::update::restart::{find_extracted_binary, schedule_self_replace_and_restart};
use crate::version::compare_semver_str;
use serde_json::{json, Value};
pub async fn handle_version(State(state): State<AppState>) -> Json<Value> {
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

pub async fn handle_update_check(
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

pub async fn handle_update_frontend(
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

pub async fn apply_backend_update_flow(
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

    let backend_bytes = match github_download_bytes(
        &state.http_client,
        &backend_asset.browser_download_url,
    )
    .await
    {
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
    let local_fe =
        read_local_frontend_manifest(&state.paths.static_dir).map(|m| m.frontend_version);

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

pub async fn handle_update_backend(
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

pub async fn handle_update_apply(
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
