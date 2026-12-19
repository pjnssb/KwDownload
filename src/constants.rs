//! 常量定义：版本声明、酷狗协议常量、签名盐与密钥。

// ============================================================================
// 常量定义与语义化版本声明（前后端彻底解耦）
// ============================================================================

/// 当前后端语义化版本（来源于 Cargo.toml，形如 v1.0.0）
pub const BACKEND_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
/// 当前后端支持的最低前端版本（仅当后端引入破坏性接口变更或强依赖新前端功能时才调高）
pub const MIN_FRONTEND_VERSION: &str = "v1.0.0";
/// 默认 GitHub 仓库（支持环境变量 KW_GITHUB_REPO 覆盖）
pub const DEFAULT_GITHUB_REPO: &str = "pjnssb/KwDownload";
/// 默认 GitHub API 基地址（支持环境变量 KW_GITHUB_API_BASE 覆盖以便本地测试）
pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";

pub const APPID: u32 = 3116;
pub const CLIENTVER: u32 = 11440;
pub const SRCAPPID: u32 = 2919;
pub const SIGNATURE_SALT: &str = "LnT6xpN3khm36zse0QzvmgTZ3waWdRSA";
pub const SIGN_KEY_SALT: &str = "185672dd44712f60bb1736df5a377e82";
pub const WEB_SIGNATURE_SALT: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";
pub const USER_AGENT: &str = "Android15-1070-11083-46-0-DiscoveryDRADProtocol-wifi";
pub const DEFAULT_DEVICE_MAC: &str = "02:00:00:00:00:00";
pub const DEFAULT_GATEWAY_URL: &str = "https://gateway.kugou.com/v5/url";
pub const PAGE_ID: u64 = 967177915;
pub const PPAGE_ID: &str = "356753938,823673182,967485191";
pub const PID: u32 = 411;

pub const LITE_RSA_PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----\n\
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDECi0Np2UR87scwrvTr72L6oO0\n\
1rBbbBPriSDFPxr3Z5syug0O24QyQO8bg27+0+4kBzTBTBOZ/WWU0WryL1JSXRT\n\
XLgFVxtzIY41Pe7lPOgsfTCn5kZcvKhYKJesKnnJDNr5/abvTGf+rHG3YRwsCHc\n\
Q08/q6ifSioBszvb3QiwIDAQAB\n\
-----END PUBLIC KEY-----";

pub const LITE_LOGIN_AES_KEY: &str = "c24f74ca2820225badc01946dba4fdf7";
pub const LITE_LOGIN_AES_IV: &str = "adc01946dba4fdf7";
pub const LITE_T2_AES_KEY: &str = "fd14b35e3f81af3817a20ae7adae7020";
pub const LITE_T2_AES_IV: &str = "17a20ae7adae7020";
pub const LITE_T1_AES_KEY: &str = "5e4ef500e9597fe004bd09a46d8add98";
pub const LITE_T1_AES_IV: &str = "04bd09a46d8add98";
pub const LITE_T2_DEVICE_SALT: &str = "0f607264fc6318a92b9e13c65db7cd3c";

pub const KRC_ENCRYPT_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];
