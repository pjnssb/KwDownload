# 留声 · KwDownload

酷狗音乐下载、歌词内嵌与音乐整理工作台。Rust 单文件后端 + 内置 Web 前端，编译出一个可执行文件即可运行，无 Python / Node 运行时依赖。

> **本项目仅供个人学习与研究使用。** 请遵守所在地区的法律法规，尊重音乐版权，不要用于商业用途或大规模下载。

## 功能

- 酷狗搜索、试听、下载（多音质）
- 逐字歌词：KRC 解密转标准 LRC，支持在页面中逐字显示
- 歌词内嵌：写入 MP3（ID3v2 USLT）、FLAC（Vorbis Comment）、M4A 等音频标签
- 扫码登录、设备注册、Token 刷新与登录态维护
- 本地音乐库整理：路径扫描、文件移动、歌词资源读取
- 一体化 CLI：搜索、歌词内嵌、配置查看
- 内置 Web 服务（Axum），前端静态资源可内嵌进二进制

## 编译与运行

需要 Rust 工具链（stable 1.75 及以上，已在 1.97 上验证）。

```bash
# 编译
cargo build --release

# 启动 Web 服务（默认 8010 端口，自动打开浏览器）
cargo run --release -- serve --port 8010

# 不打开浏览器
cargo run --release -- serve --port 8010 --no-browser
```

编译产物位于 `target/release/kwdownload-rust.exe`，可直接复制到项目根目录后双击 `start.bat` 运行。

### 命令行

```bash
cargo run --release -- search "海阔天空"
cargo run --release -- lyrics-embed "downloads/歌曲名.mp3"
cargo run --release -- config
```

## 目录结构

```text
KwDownload/
├─ Cargo.toml / Cargo.lock     Rust 工程
├─ src/main.rs                 全部后端源码（单文件）
├─ static/
│  ├─ index.html               Web 前端
│  ├─ app.css                  样式
│  └─ fonts/                   HarmonyOS Sans SC 子集（WOFF2）
├─ config/                     本机配置与登录凭证（不入库）
├─ data/                       歌词缓存等运行时数据（不入库）
├─ downloads/                  默认下载目录
├─ start.bat                   启动脚本
└─ .github/workflows/          编译检查 CI
```

首次运行会在 `config/` 下生成 `kugou_config.json`，保存设备指纹与登录态；`data/lyrics_cache.json` 由程序自动维护。所有路径以可执行文件所在目录为基准，从其他工作目录启动也不会生成错位文件。

## 致谢

- **[MakcRe/KuGouMusicApi](https://github.com/MakcRe/KuGouMusicApi)** —— 酷狗音乐 Node.js API 服务（MIT）。本项目的酷狗签名算法、设备指纹与接口字段参考了该项目，其原作者承担的接口适配工作是本项目的起点。
- **HarmonyOS Sans SC** —— 华为 HarmonyOS 系统字体（Copyright © 2021 Huawei Device Co., Ltd.）。前端使用其**未修改**的子集（WOFF2），依据《HarmonyOS Sans Fonts License Agreement》允许随软件捆绑再分发；完整协议见 [LICENSE-HarmonyOS-Sans.txt](LICENSE-HarmonyOS-Sans.txt)。
- 前端界面字体子集由 [fontTools](https://github.com/fonttools/fonttools)（`pyftsubset`）生成。

## 许可

本项目以 **GNU General Public License v3.0** 开源，全文见 [LICENSE](LICENSE)。
HarmonyOS Sans 字体不属于本项目的 GPL 授权范围，其使用条件以 `LICENSE-HarmonyOS-Sans.txt` 为准。
