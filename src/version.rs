//! SemVer 语义化版本比较与前后端版本清单结构。

use crate::prelude::*;
// ============================================================================
// 版本管理、SemVer 双向兼容校验与前后端独立热更新引擎
// ============================================================================

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches(['v', 'V']);
        if trimmed.is_empty() {
            return None;
        }
        let (core, pre) = match trimmed.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string())),
            None => (trimmed, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let patch = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater, // 正式版 > 预发布版
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn compare_semver_str(a: &str, b: &str) -> Option<Ordering> {
    Some(SemVer::parse(a)?.cmp(&SemVer::parse(b)?))
}

/// 更新提示判定：仅当目标版本严格高于本地版本时才提示更新。
/// 重新发布同一版本号（同版本重建）不会打扰已在该版本上的用户，
/// 但 1.0.0 用户仍会看到 1.0.1 等更高的重建版本。
pub fn is_newer_version(local: &str, target: &str) -> bool {
    matches!(compare_semver_str(local, target), Some(Ordering::Less))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendManifest {
    pub frontend_version: String,
    pub min_backend_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseVersionMeta {
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub backend_version: String,
    #[serde(default)]
    pub min_frontend_version: String,
    #[serde(default)]
    pub frontend_version: String,
    #[serde(default)]
    pub min_backend_version: String,
}
