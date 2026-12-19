//! KRC 歌词解密与 LRC / eLRC 逐字歌词转换。

use crate::constants::KRC_ENCRYPT_KEY;
use crate::prelude::*;
use serde_json::{json, Value};
// ============================================================================
// KRC 歌词解密与 LRC 转换
// ============================================================================

pub fn decode_krc(input: &str) -> Option<String> {
    let raw_bytes =
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(input.trim()) {
            decoded
        } else {
            input.as_bytes().to_vec()
        };

    if raw_bytes.len() < 4 {
        return None;
    }

    let mut krc_bytes = raw_bytes[4..].to_vec();
    let key_len = KRC_ENCRYPT_KEY.len();
    for (i, b) in krc_bytes.iter_mut().enumerate() {
        *b ^= KRC_ENCRYPT_KEY[i % key_len];
    }

    let mut decoder = ZlibDecoder::new(&krc_bytes[..]);
    let mut decompressed = String::new();
    if decoder.read_to_string(&mut decompressed).is_ok() {
        Some(decompressed)
    } else {
        None
    }
}

pub fn convert_krc_to_lrc(krc_text: &str) -> String {
    let time_pattern = Regex::new(r"^\[(\d+),\d+\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<[^>]+>").unwrap();

    let mut lrc_lines = Vec::new();
    for line in krc_text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = time_pattern.captures(line) {
            let start_ms: u64 = caps.get(1).unwrap().as_str().parse().unwrap_or(0);
            let content = caps.get(2).unwrap().as_str();
            let minutes = start_ms / 60000;
            let seconds = (start_ms % 60000) / 1000;
            let hundredths = (start_ms % 1000) / 10;
            let time_tag = format!("[{:02}:{:02}.{:02}]", minutes, seconds, hundredths);
            let clean_lyrics = word_pattern.replace_all(content, "");
            lrc_lines.push(format!("{}{}", time_tag, clean_lyrics));
        } else if line.starts_with('[') && line.ends_with(']') {
            if ["ti:", "ar:", "al:", "by:", "offset:"]
                .iter()
                .any(|tag| line.starts_with(&format!("[{}", tag)))
            {
                lrc_lines.push(line.to_string());
            }
        } else {
            lrc_lines.push(line.to_string());
        }
    }
    lrc_lines.join("\n")
}

/// 把解码后的 KRC 文本解析为逐字歌词结构（前端「逐字点亮」使用）。
///
/// KRC 行格式：`[行起始毫秒,行时长毫秒]<字偏移,字时长,0>文字<...>文字`
/// 返回：`[{"time":秒,"duration":秒,"text":"整行","words":[{"start":秒,"end":秒,"text":"词"}]}]`
pub fn parse_krc_lines(krc_text: &str) -> Vec<Value> {
    let line_pattern = Regex::new(r"^\[(\d+),(\d+)\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<(\d+),(\d+),\d+>").unwrap();
    let mut lines = Vec::new();

    for raw_line in krc_text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        let captures = match line_pattern.captures(line) {
            Some(captures) => captures,
            None => continue,
        };
        let line_start: i64 = captures
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let line_duration: i64 = captures
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let content = captures.get(3).map(|m| m.as_str()).unwrap_or("");

        let tags: Vec<(usize, usize, i64, i64)> = word_pattern
            .captures_iter(content)
            .filter_map(|captures| {
                let whole = captures.get(0)?;
                Some((
                    whole.start(),
                    whole.end(),
                    captures.get(1)?.as_str().parse().ok()?,
                    captures.get(2)?.as_str().parse().ok()?,
                ))
            })
            .collect();

        let mut words: Vec<(String, i64, i64)> = Vec::new();
        let mut text = String::new();
        for (position, (_, end, offset, duration)) in tags.iter().enumerate() {
            let segment_end = tags
                .get(position + 1)
                .map(|next| next.0)
                .unwrap_or(content.len());
            let segment = content.get(*end..segment_end).unwrap_or("");
            if segment.is_empty() {
                continue;
            }
            text.push_str(segment);
            // 部分 KRC 把词间空格单独切成一个时间段（英文歌词尤其常见），
            // 直接丢弃会让英文歌词连成一片，这里并入前一个词。
            if segment.trim().is_empty() {
                if let Some(last) = words.last_mut() {
                    last.0.push_str(segment);
                }
                continue;
            }
            words.push((
                segment.to_string(),
                line_start + offset,
                line_start + offset + duration,
            ));
        }
        // 极少数 KRC 会在首个标签前带文字，合并进行文本避免丢字。
        if let Some(first) = tags.first() {
            let lead = content.get(..first.0).unwrap_or("");
            if !lead.trim().is_empty() {
                text.insert_str(0, lead);
            }
        } else if !content.trim().is_empty() {
            text.push_str(content);
        }

        // 行尾空格不参与逐字填充，避免居中时行宽被撑偏。
        if let Some(last) = words.last_mut() {
            let trimmed = last.0.trim_end().to_string();
            if !trimmed.is_empty() {
                last.0 = trimmed;
            }
        }

        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        let words: Vec<Value> = words
            .into_iter()
            .map(|(word, start, end)| {
                json!({
                    "start": start as f64 / 1000.0,
                    "end": end as f64 / 1000.0,
                    "text": word,
                })
            })
            .collect();
        lines.push(json!({
            "time": line_start as f64 / 1000.0,
            "duration": line_duration as f64 / 1000.0,
            "text": text,
            "words": words,
        }));
    }
    lines
}

/// 将毫秒格式化为标准 LRC / eLRC 时间戳 `mm:ss.xx`（两位百分秒）。
pub fn format_lrc_timestamp(ms: u64) -> String {
    let minutes = ms / 60000;
    let seconds = (ms % 60000) / 1000;
    let hundredths = (ms % 1000) / 10;
    format!("{:02}:{:02}.{:02}", minutes, seconds, hundredths)
}

/// 将解码后的 KRC 转换为逐字逐句增强歌词（Enhanced LRC / eLRC，A2 扩展格式）。
///
/// 示例输出：`[00:01.00]<00:01.00>Hello <00:01.50>World<00:02.00>`
/// 保留 `[ti:]`/`[ar:]`/`[al:]`/`[by:]`/`[offset:]` 元数据标签，兼容主流支持逐字高亮的播放器。
pub fn convert_krc_to_elrc(krc_text: &str) -> String {
    let line_pattern = Regex::new(r"^\[(\d+),(\d+)\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<(\d+),(\d+),\d+>").unwrap();
    let strip_tags = Regex::new(r"<[^>]+>").unwrap();

    let mut elrc_lines = Vec::new();
    for raw_line in krc_text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = line_pattern.captures(line) {
            let line_start: u64 = caps
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            let content = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let line_tag = format!("[{}]", format_lrc_timestamp(line_start));

            let tags: Vec<(usize, usize, u64, u64)> = word_pattern
                .captures_iter(content)
                .filter_map(|c| {
                    let whole = c.get(0)?;
                    Some((
                        whole.start(),
                        whole.end(),
                        c.get(1)?.as_str().parse().ok()?,
                        c.get(2)?.as_str().parse().ok()?,
                    ))
                })
                .collect();

            if tags.is_empty() {
                let clean = strip_tags.replace_all(content, "");
                elrc_lines.push(format!("{}{}", line_tag, clean));
                continue;
            }

            // 合并纯空格分词至前一个词，避免英文歌词出现冗余空格时间标签
            let mut merged: Vec<(String, u64, u64)> = Vec::new();
            for (idx, (_, end, offset, dur)) in tags.iter().enumerate() {
                let seg_end = tags.get(idx + 1).map(|n| n.0).unwrap_or(content.len());
                let segment = content.get(*end..seg_end).unwrap_or("");
                if segment.is_empty() {
                    continue;
                }
                if segment.trim().is_empty() {
                    if let Some(last) = merged.last_mut() {
                        last.0.push_str(segment);
                    }
                    continue;
                }
                let word_start = line_start.saturating_add(*offset);
                let word_end = word_start.saturating_add(*dur);
                merged.push((segment.to_string(), word_start, word_end));
            }

            if let Some(first) = tags.first() {
                let lead = content.get(..first.0).unwrap_or("");
                if !lead.trim().is_empty() {
                    merged.insert(0, (lead.to_string(), line_start, line_start));
                }
            }

            if let Some(last) = merged.last_mut() {
                let trimmed = last.0.trim_end().to_string();
                if !trimmed.is_empty() {
                    last.0 = trimmed;
                }
            }

            if merged.is_empty() {
                continue;
            }

            let mut rendered = String::from(&line_tag);
            let mut last_end = line_start;
            for (word, w_start, w_end) in &merged {
                rendered.push_str(&format!("<{}>{}", format_lrc_timestamp(*w_start), word));
                if *w_end > last_end {
                    last_end = *w_end;
                }
            }
            if let Some((_, last_start, _)) = merged.last() {
                if last_end > *last_start {
                    rendered.push_str(&format!("<{}>", format_lrc_timestamp(last_end)));
                }
            }
            elrc_lines.push(rendered);
        } else if line.starts_with('[') && line.ends_with(']') {
            if ["ti:", "ar:", "al:", "by:", "offset:"]
                .iter()
                .any(|tag| line.starts_with(&format!("[{}", tag)))
            {
                elrc_lines.push(line.to_string());
            }
        }
    }

    elrc_lines.join("\n")
}

/// 将增强型 eLRC 文本解析为与 `parse_krc_lines` 一致的逐字结构，方便本地试听时逐字点亮。
pub fn parse_elrc_lines(elrc_text: &str) -> Vec<Value> {
    let line_pattern = Regex::new(r"^\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\](.*)$").unwrap();
    let word_pattern = Regex::new(r"<(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?>").unwrap();

    let parse_ts_ms = |m: &str, s: &str, frac: Option<&str>| -> u64 {
        let min: u64 = m.parse().unwrap_or(0);
        let sec: u64 = s.parse().unwrap_or(0);
        let ms: u64 = match frac {
            Some(f) if f.len() == 1 => f.parse::<u64>().unwrap_or(0) * 100,
            Some(f) if f.len() == 2 => f.parse::<u64>().unwrap_or(0) * 10,
            Some(f) => f.parse::<u64>().unwrap_or(0),
            None => 0,
        };
        min * 60_000 + sec * 1_000 + ms
    };

    let mut lines = Vec::new();
    for raw_line in elrc_text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        let Some(caps) = line_pattern.captures(line) else {
            continue;
        };
        let line_start_ms = parse_ts_ms(
            caps.get(1).unwrap().as_str(),
            caps.get(2).unwrap().as_str(),
            caps.get(3).map(|x| x.as_str()),
        );
        let rest = caps.get(4).map(|x| x.as_str()).unwrap_or("");
        let tags: Vec<(usize, usize, u64)> = word_pattern
            .captures_iter(rest)
            .filter_map(|c| {
                let whole = c.get(0)?;
                let ms = parse_ts_ms(
                    c.get(1)?.as_str(),
                    c.get(2)?.as_str(),
                    c.get(3).map(|x| x.as_str()),
                );
                Some((whole.start(), whole.end(), ms))
            })
            .collect();

        if tags.is_empty() {
            continue;
        }

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut max_end_ms = line_start_ms;

        for (i, (_, end_pos, start_ms)) in tags.iter().enumerate() {
            let next_start_pos = tags.get(i + 1).map(|t| t.0).unwrap_or(rest.len());
            let seg = rest.get(*end_pos..next_start_pos).unwrap_or("");
            if seg.is_empty() {
                continue;
            }
            let end_ms = tags
                .get(i + 1)
                .map(|t| t.2)
                .unwrap_or(start_ms.saturating_add(450));
            let safe_end = end_ms.max(start_ms.saturating_add(40));
            if safe_end > max_end_ms {
                max_end_ms = safe_end;
            }
            full_text.push_str(seg);
            words.push(json!({
                "start": *start_ms as f64 / 1000.0,
                "end": safe_end as f64 / 1000.0,
                "text": seg,
            }));
        }

        let trimmed = full_text.trim().to_string();
        if trimmed.is_empty() || words.is_empty() {
            continue;
        }

        lines.push(json!({
            "time": line_start_ms as f64 / 1000.0,
            "duration": max_end_ms.saturating_sub(line_start_ms) as f64 / 1000.0,
            "text": trimmed,
            "words": words,
        }));
    }

    lines
}
