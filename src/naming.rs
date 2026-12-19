//! 歌名与文件名规范化工具。

// ============================================================================
// 歌名规范化工具（与 Python 版 normalize_artist_title / parse_song_name_from_krc 对齐）
// ============================================================================

pub const AUDIO_EXTENSIONS: [&str; 6] = [".mp3", ".flac", ".m4a", ".wav", ".ogg", ".aac"];

/// 去除音频文件扩展名（如 "海阔天空.mp3" -> "海阔天空"）
pub fn strip_audio_extension(name: &str) -> String {
    let name = name.trim();
    let lower = name.to_lowercase();
    for ext in AUDIO_EXTENSIONS {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

/// 尝试把 "歌手 - 歌名" 拆分为独立字段；拆不出则返回 ("", 原名)
pub fn split_artist_title(name: &str) -> (String, String) {
    let name = strip_audio_extension(name);
    for sep in [" - ", "-", "–", "—"] {
        if let Some(idx) = name.find(sep) {
            let artist = name[..idx].trim();
            let title = name[idx + sep.len()..].trim();
            if !artist.is_empty() && !title.is_empty() {
                return (artist.to_string(), title.to_string());
            }
        }
    }
    (String::new(), name)
}

/// 规范化歌手与歌名：歌名内嵌 "歌手 - 歌名" 时自动拆分补齐缺失字段
pub fn normalize_artist_title(singername: &str, songname: &str) -> (String, String) {
    let singername = strip_audio_extension(singername);
    let songname = strip_audio_extension(songname);
    let (embedded_singer, embedded_title) = split_artist_title(&songname);
    if !embedded_singer.is_empty() && !embedded_title.is_empty() {
        if singername.is_empty() || singername == "未知歌手" || singername == embedded_singer {
            return (embedded_singer, embedded_title);
        }
    }
    (
        if singername.is_empty() {
            "未知歌手".to_string()
        } else {
            singername
        },
        if songname.is_empty() {
            "未知歌曲".to_string()
        } else {
            songname
        },
    )
}

/// 从歌词文本解析 [ti:] / [ar:] 元数据标签，返回 "歌手 - 歌名"（解析不到则返回空串）
/// 注：convert_krc_to_lrc 会原样保留这两个标签，因此可直接解析转换后的 LRC 文本。
pub fn parse_song_name_from_lrc(lrc_text: &str) -> String {
    let mut title = String::new();
    let mut artist = String::new();
    for line in lrc_text.lines() {
        let line = line.trim();
        if line.starts_with("[ti:") {
            title = line[4..].trim_end_matches(']').trim().to_string();
        } else if line.starts_with("[ar:") {
            artist = line[4..].trim_end_matches(']').trim().to_string();
        }
    }
    if !title.is_empty() && !artist.is_empty() {
        format!("{} - {}", artist, title)
    } else if !title.is_empty() {
        title
    } else {
        String::new()
    }
}

/// 清洗文件名中的非法字符，空结果回退为 "unknown_song"
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.is_empty() {
        "unknown_song".to_string()
    } else {
        cleaned
    }
}
