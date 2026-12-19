//! 命令行接口定义与分发。

use crate::prelude::*;
use crate::constants::{BACKEND_VERSION, MIN_FRONTEND_VERSION};
use crate::model::{AppPaths, AppState};
use crate::tags::embed_lyrics_to_audio_file;
use crate::config::load_kugou_config;
use crate::client::search_kugou;
use crate::update::archive::{github_repo, current_platform_arch, read_local_frontend_manifest};
// ============================================================================
// CLI 命令行定义
// ============================================================================

#[derive(Parser)]
#[command(name = "kwdownload-rust")]
#[command(version = BACKEND_VERSION)]
#[command(about = "酷狗音乐下载器、歌词内嵌与前后端分离纯 API 服务", long_about = None)]
pub struct Cli {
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
pub enum Commands {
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

/// 解析 CLI 子命令并分发执行（默认启动 Web 服务）。
pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let paths = AppPaths::init();
    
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
            crate::server::run_server(state, port, no_browser, !no_auto_frontend).await?;
        }
        None => {
            crate::server::run_server(state, cli.port, cli.no_browser, !cli.no_auto_frontend).await?;
        }
    }

    Ok(())
}
