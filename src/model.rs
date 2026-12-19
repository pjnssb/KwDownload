//! 核心数据结构：路径、配置、下载任务与全局状态。

use crate::prelude::*;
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
