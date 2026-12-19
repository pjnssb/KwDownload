//! 后端自替换与进程重启。

use crate::prelude::*;
pub fn find_extracted_binary(dir: &Path) -> Option<PathBuf> {
    let expected_name = if cfg!(windows) {
        "kwdownload-rust.exe"
    } else {
        "kwdownload-rust"
    };
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&cur) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        if name.eq_ignore_ascii_case(expected_name)
                            || (cfg!(windows) && name.to_lowercase().ends_with(".exe"))
                            || (!cfg!(windows) && name.starts_with("kwdownload"))
                        {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

/// 清理上次热更新留下的 .old 可执行文件或临时脚本
pub fn cleanup_update_artifacts() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old_exe = exe.with_extension(if cfg!(windows) { "exe.old" } else { "old" });
    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }
    if let Some(parent) = exe.parent() {
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with(".kw_update_helper_") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

pub fn collect_restart_args() -> Vec<String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == "--no-browser") {
        args.push("--no-browser".to_string());
    }
    args
}

/// 跨平台安全替换当前后端二进制并重启进程（兼容 Linux / macOS / Windows 文件占用）
pub fn schedule_self_replace_and_restart(new_binary_path: &Path) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("无法定位当前后端可执行文件路径: {}", e))?;
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法获取可执行文件目录".to_string())?;
    let restart_args = collect_restart_args();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let staged = exe_dir.join(format!(
            ".kwdownload_new_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::copy(new_binary_path, &staged)
            .map_err(|e| format!("复制新版本后端失败: {}", e))?;
        let mut perms = fs::metadata(&staged)
            .map_err(|e| format!("读取权限失败: {}", e))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&staged, perms)
            .map_err(|e| format!("设置可执行权限失败: {}", e))?;

        // Unix 允许原子 rename 覆盖正在运行的二进制（原 inode 继续运行至进程退出）
        fs::rename(&staged, &current_exe)
            .map_err(|e| format!("原子替换后端文件失败: {}", e))?;

        let exe_to_run = current_exe.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(450)).await;
            let _ = std::process::Command::new(&exe_to_run)
                .args(&restart_args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::inherit())
                .spawn();
            std::process::exit(0);
        });
        return Ok(());
    }

    #[cfg(windows)]
    {
        let staged = exe_dir.join(format!(
            ".kwdownload_new_{}.exe",
            uuid::Uuid::new_v4().simple()
        ));
        fs::copy(new_binary_path, &staged)
            .map_err(|e| format!("复制新版本 exe 失败: {}", e))?;

        // Windows 允许将正在运行的 exe 重命名为 .exe.old，再把新版移动到原路径
        let old_exe = current_exe.with_extension("exe.old");
        let _ = fs::remove_file(&old_exe);
        if fs::rename(&current_exe, &old_exe).is_ok() {
            if let Err(e) = fs::rename(&staged, &current_exe) {
                let _ = fs::rename(&old_exe, &current_exe);
                return Err(format!("替换 Windows 可执行文件失败: {}", e));
            }
            let exe_to_run = current_exe.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(450)).await;
                let _ = std::process::Command::new(&exe_to_run)
                    .args(&restart_args)
                    .spawn();
                std::process::exit(0);
            });
            return Ok(());
        }

        // 回退方案：借助后台 cmd 脚本在当前进程退出后完成替换与拉起
        let helper = exe_dir.join(format!(
            ".kw_update_helper_{}.cmd",
            uuid::Uuid::new_v4().simple()
        ));
        let args_joined = restart_args
            .iter()
            .map(|a| format!("\"{}\"", a.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "@echo off\r\nping 127.0.0.1 -n 3 > nul\r\nmove /Y \"{}\" \"{}\"\r\nstart \"\" \"{}\" {}\r\ndel \"%~f0\"\r\n",
            staged.display(),
            current_exe.display(),
            current_exe.display(),
            args_joined
        );
        fs::write(&helper, script).map_err(|e| format!("创建 Windows 更新脚本失败: {}", e))?;

        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", "/B", &helper.to_string_lossy()])
                .spawn();
            std::process::exit(0);
        });
        return Ok(());
    }
}
