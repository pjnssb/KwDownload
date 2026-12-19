# 乐笺 · KwDownload

酷狗音乐下载、逐字歌词（eLRC）内嵌、艺术歌词卡工坊与音乐整理工作台。采用**彻底的前后端分离架构**：Rust 后端仅提供纯 HTTP API（外加可选本地静态目录托管），前端为 100% 纯静态资源，两者完全解耦、独立打包，并支持基于「最低兼容版本（SemVer）」的前后端独立热更新。

> **本项目仅供个人学习与研究使用。** 请遵守所在地区的法律法规，尊重音乐版权，不要用于商业用途或大规模下载。

## 核心特性

- **酷狗全音质检索、试听与下载**：支持标准 128k、高品 320k、无损 FLAC、Hi-Res、臻品 SUPER 与伴奏/人声分离（MKV 双轨拆分）
- **逐字逐句歌词（eLRC）**：KRC 解密支持输出标准 LRC 或增强型逐字 **eLRC**（`<mm:ss.xx>`），下载时可按需选择或弹窗确认，支持内嵌到 MP3 / FLAC / M4A 标签
- **双风格纯静态前端（自动缓存记忆）**：
  - **乐笺新版（`/atelier`）**：暖调宣纸棉纹 · 黑胶刊物美学，内置遵循形式美法则的「艺境词笺工坊」（六大构图流派、封面动态取色、竖排乌丝栏、朱砂印章、2x/3x 高清 PNG 导出）
  - **经典版（`/`）**：留声工作台风格，支持一键来回切换并自动记忆上次使用的界面
- **彻底前后端分离 + 独立热更新**：编译期零前端内嵌；仅下载后端即可在首次启动时自动从 GitHub Releases 拉取匹配前端；支持运行时双向 SemVer 兼容性校验与界面一键「检查更新」

## 前后端分离架构与版本兼容机制

### 1. 彻底的前后端解耦

- **后端（`src/`，入口 `src/main.rs`）**：仅提供 `/api/*` 纯 JSON/流式接口（完整支持 CORS 与 `X-Frontend-Version` 头），编译期**不再**通过 `include_str!` 内嵌任何前端文件。本地部署时仅将 `static/` 目录挂载为 `ServeDir` 静态文件服务，前端随时热替换无需重启后端。
- **前端（`static/`）**：100% 纯静态 HTML/CSS/JS/WOFF2 资源，所有静态路径均使用相对路径（`./`），并支持通过「独立后端 API 地址」（`localStorage.kw_api_base` 或 `window.KW_API_BASE`）指向任意远端后端，可直接独立部署到 Nginx、Caddy 或 Cloudflare Pages。
- **纯 API 无头模式**：如前端已独立托管，启动后端时可传入 `--no-auto-frontend` 跳过本地前端拉取，或通过环境变量 `KW_STATIC_DIR` 指定自定义静态目录。

### 2. 版本号迭代与双向最低兼容声明规范

前后端统一采用 **SemVer 语义化版本号**（如 `v1.0.0`），分别独立维护当前版本与对端最低兼容版本：

| 声明位置 | 字段名 | 含义 |
| :--- | :--- | :--- |
| 后端 `Cargo.toml` (`version`) → `src/constants.rs` | `BACKEND_VERSION` | 当前后端版本号（自动拼接为 `vX.Y.Z`） |
| 后端 `src/constants.rs` | `MIN_FRONTEND_VERSION` | 当前后端支持的**最低**前端版本 |
| 前端 `static/version.json` | `frontend_version` | 当前前端版本号 |
| 前端 `static/version.json` | `min_backend_version` | 当前前端支持的**最低**后端版本 |

#### 何时修改版本号与最低兼容版本？

| 变更场景 | 版本号调整 | 最低兼容版本调整 | 热更新效果 |
| :--- | :--- | :--- | :--- |
| **后端 Bug 修复 / 签名算法更新 / 向后兼容优化** | 升级后端修订号（如 `v1.0.0 → v1.0.1`） | **保持 `MIN_FRONTEND_VERSION` 不变** | **仅替换后端二进制，前端完全无需更新** |
| **前端样式优化 / 歌词卡模板增强（不依赖新后端接口）** | 升级前端版本号（如 `v1.0.0 → v1.0.1`） | **保持 `min_backend_version` 不变** | **仅替换前端静态包，后端完全无需重启** |
| **后端接口破坏性变更，或必须配合新版前端才能使用的新功能** | 升级次版本/主版本（如 `v1.1.0` / `v2.0.0`） | **同步调高 `MIN_FRONTEND_VERSION`**（如 `v1.1.0`） | 升级后端或旧前端访问时自动触发联动更新前端 |
| **前端依赖了后端新增 API 或新返回字段** | 升级前端次版本/主版本（如 `v1.1.0`） | **同步调高 `min_backend_version`**（如 `v1.1.0`） | 旧后端被前端检测到不兼容时提示触发后端自我更新 |

### 3. 前后端独立热更新工作流

1. **启动自检与缺失自动补全**：
   - 后端启动时检查 `static/index.html` 与 `static/version.json`。
   - 若不存在（例如用户只下载了后端二进制包），后端自动查询 GitHub Releases：优先下载与 `BACKEND_VERSION` 同名的 `frontend-vX.Y.Z.zip`；若无完全同名则自动匹配满足 `≥ MIN_FRONTEND_VERSION` 的最新稳定版，校验 SHA-256 后原子解压至 `static/`，开箱即用。
2. **运行时双向兼容性校验（`static/version-guard.js`）**：
   - 前端每次加载时请求 `GET /api/version` 获取 `BACKEND_VERSION` 与 `MIN_FRONTEND_VERSION` 并执行 SemVer 语义化比对：
     - 若 `FRONTEND_VERSION < MIN_FRONTEND_VERSION`：弹窗提示前端过旧，用户确认后调用 `POST /api/update/frontend` 由后端自动下载解压匹配前端包，完成后刷新页面即可。
     - 若 `BACKEND_VERSION < MIN_BACKEND_VERSION`：弹窗提示后端过旧，用户确认后调用 `POST /api/update/backend` 触发后端自我下载替换与重启。
3. **主动「检查更新」与智能联动升级**：
   - 乐笺新版「账务」页与经典版「设置」页均提供 **「检查更新」** 按钮（`GET /api/update/check`），独立于最低兼容限制查询 GitHub 最新 Release 并展示 Release Notes。
   - 用户确认升级后（`POST /api/update/apply`），后端按以下顺序联动执行：
     1. 下载当前系统/架构对应的最新后端包并核验 `SHA256SUMS.txt`；
     2. 读取新版 Release 附带的 `version.json` 中的 `min_frontend_version`；
     3. 对比本地前端版本：若本地前端 `< 新版 min_frontend_version`（或用户主动勾选同步更新前端），顺带下载最新 `frontend-*.zip` 原子替换；若依然兼容，则**保留现有前端不动**；
     4. 安全替换当前后端进程并重启（Linux/macOS 使用原子 `rename`，Windows 使用 `.exe.old` 改名替换与脚本兜底），通知前端自动轮询就绪并刷新。

### 4. GitHub Actions 自动编译与独立资产规范

推送 SemVer 标签（如 `git tag v1.0.0 && git push origin v1.0.0`）或手动触发 `Release Cross-Compile & Separate Assets` 工作流时，GitHub Actions 会自动交叉编译并分开打包发布以下独立资产到 GitHub Releases：

- **后端二进制包**（按平台架构命名）：
  - `backend-vX.Y.Z-linux-amd64.tar.gz`
  - `backend-vX.Y.Z-windows-amd64.zip`
  - `backend-vX.Y.Z-macos-arm64.tar.gz`
  - `backend-vX.Y.Z-macos-amd64.tar.gz`
- **前端纯静态包**：`frontend-vX.Y.Z.zip`（每个 Release 均附带对应版本前端包，保证任意历史版本后端均可找回 100% 匹配的前端）
- **版本元数据与校验文件**：`version.json`、`SHA256SUMS.txt`

## 编译与运行

需要 Rust 工具链（stable 1.75 及以上）。

```bash
# 编译后端
cargo build --release

# 启动服务（默认 8010 端口，若本地缺少 static/ 会自动从 GitHub Releases 补全）
cargo run --release -- serve --port 8010

# 不自动打开浏览器
cargo run --release -- serve --port 8010 --no-browser

# 纯 API 无头模式（禁用启动时自动拉取前端，适合独立部署前端）
cargo run --release -- serve --port 8010 --no-browser --no-auto-frontend
```

### 命令行

```bash
cargo run --release -- version
cargo run --release -- search "海阔天空"
cargo run --release -- lyrics-embed "downloads/歌曲名.mp3"
cargo run --release -- config
```

## 目录结构

```text
KwDownload/
├─ Cargo.toml / Cargo.lock          Rust 后端工程（version 即 BACKEND_VERSION）
├─ src/                             纯 API 后端源码（按职责拆分的多个模块）
│  ├─ main.rs                       程序入口与模块声明
│  ├─ prelude.rs                    第三方 crate 的公共依赖导入
│  ├─ constants.rs                  版本声明、酷狗协议常量与密钥
│  ├─ model.rs                      路径、配置、下载任务与 AppState
│  ├─ crypto.rs / gateway.rs        签名/加解密工具与网关链接解析
│  ├─ krc.rs / naming.rs / tags.rs  KRC 歌词转换、歌名规范化、标签内嵌
│  ├─ config.rs / client.rs         配置读写与酷狗接口请求
│  ├─ download.rs                   下载执行引擎（含 MKV 双轨拆分）
│  ├─ version.rs                    流式版本比较
│  ├─ update/                       版本自检、安全解压、自替换重启与热更新 API
│  ├─ api/ auth/                    配置、音乐、登录、设备、VIP 等 API 处理器
│  ├─ playlist.rs / library.rs / media.rs / pages.rs
│  ├─ server.rs / cli.rs            路由装配与命令行分发
│  └─ tests.rs                      单元测试
├─ static/                          100% 纯静态前端（可独立部署或热替换）
│  ├─ version.json                  前端版本与最低后端版本声明
│  ├─ version-guard.js              运行时双向 SemVer 校验与检查更新弹窗模块
│  ├─ atelier.html / .css / .js     乐笺新版前端（含艺境词笺工坊）
│  ├─ index.html / app.css          经典版前端
│  └─ fonts/                        HarmonyOS Sans SC 子集（WOFF2）
├─ config/                          本机配置与登录凭证（不入库）
├─ data/                            歌词缓存等运行时数据（不入库）
├─ downloads/                       默认下载目录
└─ .github/workflows/
   ├─ build.yml                     CI 解耦校验、前端语法检查与多平台测试
   └─ release.yml                   Tag 触发跨平台交叉编译与前后端独立资产发布
```

## 致谢

- **[MakcRe/KuGouMusicApi](https://github.com/MakcRe/KuGouMusicApi)** —— 酷狗音乐 Node.js API 服务（MIT）。本项目的酷狗签名算法、设备指纹与接口字段参考了该项目。
- **HarmonyOS Sans SC** —— 华为 HarmonyOS 系统字体（Copyright © 2021 Huawei Device Co., Ltd.）。完整协议见 [LICENSE-HarmonyOS-Sans.txt](LICENSE-HarmonyOS-Sans.txt)。

## 许可

本项目以 **GNU General Public License v3.0** 开源，全文见 [LICENSE](LICENSE)。
HarmonyOS Sans 字体不属于本项目的 GPL 授权范围，其使用条件以 `LICENSE-HarmonyOS-Sans.txt` 为准。
