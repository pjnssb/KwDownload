//! 下载执行引擎：流式下载、进度追踪、MKV 双轨拆分。

use crate::model::AppState;
use crate::prelude::*;
use crate::tags::embed_lyrics_to_audio_file;
use serde_json::{json, Value};
// ============================================================================
// 下载执行引擎
// ============================================================================

/// 运行时定位 ffmpeg：环境变量 KW_FFMPEG → PATH → Python imageio_ffmpeg 内置二进制
pub async fn resolve_ffmpeg() -> Option<String> {
    if let Ok(p) = std::env::var("KW_FFMPEG") {
        let p = p.trim().to_string();
        if !p.is_empty() && Path::new(&p).is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(';') {
            let dir = dir.trim().trim_matches('"');
            if dir.is_empty() {
                continue;
            }
            for name in ["ffmpeg.exe", "ffmpeg"] {
                let full = Path::new(dir).join(name);
                if full.is_file() {
                    return Some(full.to_string_lossy().to_string());
                }
            }
        }
    }
    // Python imageio_ffmpeg 自带二进制（本机 Python 版随装随用）
    for py in ["python", "py"] {
        let out = tokio::process::Command::new(py)
            .args([
                "-c",
                "import imageio_ffmpeg,os;print(imageio_ffmpeg.get_ffmpeg_exe())",
            ])
            .output()
            .await
            .ok()?;
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() && Path::new(&path).is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// 使用 ffmpeg 将多音轨 MKV 拆分为伴奏(轨道1)与纯人声(轨道2)两个 320k MP3
pub async fn split_mkv_to_mp3(mkv_path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let ffmpeg = resolve_ffmpeg()
        .await
        .ok_or_else(|| "未找到 ffmpeg，无法分离伴奏/人声音轨（可安装 ffmpeg 或设置 KW_FFMPEG 环境变量指向 ffmpeg.exe）".to_string())?;

    let folder = mkv_path
        .parent()
        .ok_or_else(|| "无效的 MKV 路径".to_string())?
        .to_path_buf();
    let stem = mkv_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown_song");
    let track1 = folder.join(format!("{}_伴奏.mp3", stem));
    let track2 = folder.join(format!("{}_原唱(纯人声).mp3", stem));

    for (track_idx, out_path) in [(0u8, &track1), (1u8, &track2)] {
        let map_arg = format!("0:a:{}", track_idx);
        let status = tokio::process::Command::new(&ffmpeg)
            .arg("-y")
            .arg("-i")
            .arg(mkv_path)
            .args([
                "-map",
                map_arg.as_str(),
                "-c:a",
                "libmp3lame",
                "-b:a",
                "320k",
            ])
            .arg(out_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .map_err(|e| format!("无法启动 ffmpeg ({}): {}", ffmpeg, e))?;
        if !status.success() {
            let _ = fs::remove_file(out_path);
            return Err(format!("ffmpeg 分离音轨 {} 失败", track_idx + 1));
        }
    }
    Ok((track1, track2))
}

pub async fn execute_download(
    state: AppState,
    task_id: String,
    download_url: String,
    save_path: PathBuf,
    lrc_text: Option<String>,
    embed_lyrics: bool,
    embed_split_lyrics: bool,
    is_magic: bool,
) {
    let update_progress = |status: &str, progress: u32, downloaded: u64, total: u64, err: &str| {
        let mut lock = state.tasks.write().unwrap();
        if let Some(t) = lock.get_mut(&task_id) {
            t.status = status.to_string();
            t.progress = progress;
            t.downloaded = downloaded;
            t.total = total;
            t.error_msg = err.to_string();
            t.path = save_path.to_string_lossy().to_string();
        }
    };

    update_progress("downloading", 10, 0, 0, "");

    let resp = match state.http_client.get(&download_url).send().await {
        Ok(r) => r,
        Err(e) => {
            update_progress("failed", 0, 0, 0, &format!("发起下载请求失败: {}", e));
            return;
        }
    };

    let total_size = resp.content_length().unwrap_or(0);
    let tmp_path = save_path.with_extension("download.tmp");

    // 确保目标目录存在（普通下载目录 / 伴奏分离子目录）
    if let Some(parent) = save_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut file = match File::create(&tmp_path) {
        Ok(f) => f,
        Err(e) => {
            update_progress("failed", 0, 0, 0, &format!("创建本地文件失败: {}", e));
            return;
        }
    };

    let mut stream = resp.bytes_stream();
    let mut downloaded = 0u64;

    while let Some(chunk_res) = stream.next().await {
        match chunk_res {
            Ok(chunk) => {
                if file.write_all(&chunk).is_err() {
                    update_progress("failed", 0, downloaded, total_size, "写入磁盘失败");
                    let _ = fs::remove_file(&tmp_path);
                    return;
                }
                downloaded += chunk.len() as u64;
                let prog = if total_size > 0 {
                    10 + ((downloaded as f64 / total_size as f64) * 80.0) as u32
                } else {
                    50
                };
                update_progress("downloading", prog, downloaded, total_size, "");
            }
            Err(e) => {
                update_progress(
                    "failed",
                    0,
                    downloaded,
                    total_size,
                    &format!("下载传输中断: {}", e),
                );
                let _ = fs::remove_file(&tmp_path);
                return;
            }
        }
    }

    let _ = file.flush();
    drop(file);

    // 覆盖前清理已存在的同名文件（防止 Windows 锁定或冲突）
    if save_path.exists() {
        let _ = fs::remove_file(&save_path);
    }

    // 将 .download.tmp 重命名为最终音频文件名（如遇跨卷则降级使用 copy + remove）
    if fs::rename(&tmp_path, &save_path).is_err() {
        if fs::copy(&tmp_path, &save_path).is_ok() {
            let _ = fs::remove_file(&tmp_path);
        } else {
            update_progress(
                "failed",
                0,
                downloaded,
                total_size,
                "重命名最终音频文件失败",
            );
            return;
        }
    }

    let mut embedded_files = Vec::new();
    let mut embed_error = String::new();
    let mut lyrics_path = String::new();
    let mut split_files: Option<Value> = None;

    // 保存歌词或内嵌
    if let Some(ref lrc) = lrc_text {
        let lrc_file_path = save_path.with_extension("lrc");
        let _ = fs::write(&lrc_file_path, lrc);
        lyrics_path = lrc_file_path.to_string_lossy().to_string();

        if is_magic {
            // 伴奏分离：ffmpeg 拆分 MKV 双音轨 → 伴奏 + 原唱(纯人声) MP3
            update_progress("downloading", 95, downloaded, total_size, "");
            match split_mkv_to_mp3(&save_path).await {
                Ok((track1, track2)) => {
                    // 分离完成后删除原始 MKV，避免用户困惑
                    let _ = fs::remove_file(&save_path);
                    split_files = Some(json!({
                        "accompaniment": track1.to_string_lossy().to_string(),
                        "vocal": track2.to_string_lossy().to_string()
                    }));
                    if embed_lyrics || embed_split_lyrics {
                        for split_path in [&track1, &track2] {
                            match embed_lyrics_to_audio_file(split_path, lrc) {
                                Ok(_) => {
                                    embedded_files.push(split_path.to_string_lossy().to_string())
                                }
                                Err(e) => {
                                    embed_error = if embed_error.is_empty() {
                                        e
                                    } else {
                                        format!("{}；{}", embed_error, e)
                                    };
                                }
                            }
                        }
                        // 音轨内嵌有成功则统一清理外置 .lrc
                        if !embedded_files.is_empty() {
                            let _ = fs::remove_file(&lrc_file_path);
                            if embed_error.is_empty() {
                                lyrics_path = String::new();
                            }
                        }
                    }
                }
                Err(e) => {
                    // 分离失败保留 MKV 原文件（与 Python 版行为一致）
                    embed_error = format!("多音轨分离失败: {}", e);
                }
            }
        } else if embed_lyrics {
            match embed_lyrics_to_audio_file(&save_path, lrc) {
                Ok(_) => {
                    embedded_files.push(save_path.to_string_lossy().to_string());
                    lyrics_path = String::new(); // 内嵌成功后已自动移除外置 .lrc 文件
                }
                Err(e) => {
                    embed_error = e;
                }
            }
        }
    }

    {
        let mut lock = state.tasks.write().unwrap();
        if let Some(t) = lock.get_mut(&task_id) {
            t.status = "success".to_string();
            t.progress = 100;
            t.downloaded = downloaded;
            t.total = total_size;
            // 伴奏分离成功后最终路径指向歌曲文件夹
            t.path = if split_files.is_some() {
                save_path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| save_path.to_string_lossy().to_string())
            } else {
                save_path.to_string_lossy().to_string()
            };
            t.embedded_files = embedded_files;
            t.lyrics_path = lyrics_path;
            t.embed_error = embed_error;
            t.split_files = split_files;
        }
    }
}
