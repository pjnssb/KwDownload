//! Release 归档工具：SHA-256、校验和解析、ZIP/TAR 安全解压与前端目录原子替换。

use crate::prelude::*;
use crate::constants::{DEFAULT_GITHUB_REPO, DEFAULT_GITHUB_API_BASE};
use crate::version::FrontendManifest;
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

pub fn sanitize_archive_rel_path(path: &Path) -> Option<PathBuf> {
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
