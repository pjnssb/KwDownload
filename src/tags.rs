//! 音频标签内嵌（ID3 / FLAC / MP4，基于 lofty）。

use crate::prelude::*;
// ============================================================================
// 音频文件标签内嵌 (ID3 / FLAC / MP4)
// ============================================================================

pub fn embed_lyrics_to_audio_file(audio_path: &Path, lrc_text: &str) -> Result<bool, String> {
    if !audio_path.exists() {
        return Err("音频文件不存在".to_string());
    }

    let mut tagged_file = Probe::open(audio_path)
        .map_err(|e| format!("打开音频文件失败: {}", e))?
        .read()
        .map_err(|e| format!("读取音频文件标签失败: {}", e))?;

    let tag = match tagged_file.first_tag_mut() {
        Some(t) => t,
        None => {
            let new_tag_type = if audio_path.extension().and_then(|s| s.to_str()) == Some("flac") {
                TagType::VorbisComments
            } else if audio_path.extension().and_then(|s| s.to_str()) == Some("m4a") {
                TagType::Mp4Ilst
            } else {
                TagType::Id3v2
            };
            tagged_file.insert_tag(Tag::new(new_tag_type));
            tagged_file.first_tag_mut().unwrap()
        }
    };

    tag.insert(TagItem::new(
        ItemKey::Lyrics,
        ItemValue::Text(lrc_text.to_string()),
    ));

    tagged_file
        .save_to_path(audio_path, WriteOptions::default())
        .map_err(|e| format!("保存内嵌歌词失败: {}", e))?;

    // 删除同名 .lrc 文件
    let lrc_path = audio_path.with_extension("lrc");
    if lrc_path.exists() {
        let _ = fs::remove_file(lrc_path);
    }

    Ok(true)
}

pub fn extract_embedded_lyrics(audio_path: &Path) -> Option<String> {
    if !audio_path.exists() {
        return None;
    }
    let tagged_file = Probe::open(audio_path).ok()?.read().ok()?;
    for tag in tagged_file.tags() {
        if let Some(lyrics_item) = tag.get(&ItemKey::Lyrics) {
            if let ItemValue::Text(ref text) = lyrics_item.value() {
                if !text.trim().is_empty() {
                    return Some(text.clone());
                }
            }
        }
        for item in tag.items() {
            let key_str = format!("{:?}", item.key());
            if key_str.contains("Lyrics")
                || key_str.contains("USLT")
                || key_str.contains("LYRICS")
                || key_str.contains("©lyr")
            {
                if let ItemValue::Text(ref text) = item.value() {
                    if !text.trim().is_empty() {
                        return Some(text.clone());
                    }
                }
            }
        }
    }
    None
}

pub fn has_embedded_lyrics(audio_path: &Path) -> bool {
    extract_embedded_lyrics(audio_path).is_some()
}
