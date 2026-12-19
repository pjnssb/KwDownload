//! GitHub Releases 查询、资源选择、前端安装与启动自检。

use crate::constants::{BACKEND_VERSION, MIN_FRONTEND_VERSION};
use crate::model::AppState;
use crate::prelude::*;
use crate::update::archive::{
    atomic_replace_frontend_dir, current_platform_arch, expected_backend_asset_name,
    expected_frontend_asset_name, github_api_base, github_repo, is_frontend_present,
    parse_sha256sums, read_local_frontend_manifest, sha256_hex, GithubRelease, GithubReleaseAsset,
};
use crate::update::restart::cleanup_update_artifacts;
use crate::version::{compare_semver_str, ReleaseVersionMeta, SemVer};
pub async fn github_get_json(client: &reqwest::Client, url: &str) -> Result<Value, String> {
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

pub async fn github_download_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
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

pub async fn fetch_github_latest_release(
    client: &reqwest::Client,
) -> Result<GithubRelease, String> {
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
    releases.sort_by(|a, b| SemVer::parse(&b.tag_name).cmp(&SemVer::parse(&a.tag_name)));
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

pub async fn fetch_release_checksums(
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

pub fn find_frontend_asset(release: &GithubRelease) -> Option<&GithubReleaseAsset> {
    let exact = expected_frontend_asset_name(&release.tag_name);
    release.assets.iter().find(|a| a.name == exact).or_else(|| {
        release
            .assets
            .iter()
            .find(|a| a.name.starts_with("frontend-") && a.name.ends_with(".zip"))
    })
}

pub fn find_backend_asset(release: &GithubRelease) -> Option<&GithubReleaseAsset> {
    let exact = expected_backend_asset_name(&release.tag_name);
    let (os, arch) = current_platform_arch();
    let suffix_pattern = format!("-{}-{}.", os, arch);
    release.assets.iter().find(|a| a.name == exact).or_else(|| {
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
                    eprintln!(
                        "[前端自检] 自动安装前端失败（服务仍将以纯 API 模式运行）: {}",
                        e
                    );
                }
            }
        }
        Err(e) => {
            eprintln!(
                "[前端自检] 未能从 GitHub 获取前端包（服务仍将以纯 API 模式运行）: {}",
                e
            );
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
    matches!(
        compare_semver_str(local, new_min_frontend),
        Some(Ordering::Less)
    )
}
