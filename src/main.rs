//! KwDownload Rust - 酷狗音乐下载器、网关伪造、歌词内嵌与前后端分离纯 API 服务
//! 支持 Web 服务端 (Axum)、CLI 命令行工具、前端缺失自动补全与双向 SemVer 独立热更新。

#![forbid(unsafe_code)]

mod api;
mod auth;
mod cli;
mod client;
mod config;
mod constants;
mod crypto;
mod download;
mod gateway;
mod krc;
mod library;
mod media;
mod model;
mod naming;
mod pages;
mod playlist;
mod prelude;
mod server;
mod tags;
mod update;
mod version;

#[cfg(test)]
mod tests;

/// 程序入口：解析命令行参数并委托给 [`cli::run`]。
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli::run().await
}
