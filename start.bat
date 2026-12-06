@echo off
rem Launch KwDownload (Rust). Build first: cargo build --release
cd /d "%~dp0"
if exist "%~dp0kwdownload-rust.exe" (
    "%~dp0kwdownload-rust.exe"
) else if exist "%~dp0target\release\kwdownload-rust.exe" (
    "%~dp0target\release\kwdownload-rust.exe"
) else (
    echo Release build not found. Building with cargo...
    cargo build --release
    "%~dp0target\release\kwdownload-rust.exe"
)
