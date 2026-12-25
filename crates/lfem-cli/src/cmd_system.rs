//! `lfem menu`：Windows 资源管理器右键菜单的安装/卸载/状态（全部写在 HKCU，无需管理员）。
//! 安装时可写 .lfem 文件关联图标，以及文件/文件夹的 LFEM 动词。

use crate::args::{usage, Args};
use lfem_core::{AppError, Code, Result};
use std::path::PathBuf;

pub fn dispatch(raw: &[String]) -> Result<()> {
    let (pre, sub, tail) = crate::args::split_sub(raw, &["exe", "root"]);
    let sub = sub.unwrap_or_else(|| "help".to_string());
    let rest: Vec<String> = tail.into_iter().chain(pre).collect();
    match sub.as_str() {
        "install" => install(&rest),
        "uninstall" => uninstall(&rest),
        "status" => status(&rest),
        "help" | "--help" | "-h" => {
            println!("{MENU_HELP}");
            Ok(())
        }
        other => Err(usage(format!("未知 menu 子命令 `{other}`（lfem menu help 查看用法）"))),
    }
}

const MENU_HELP: &str = "\
lfem menu <子命令>
  install [--exe <lfem.exe 路径>] [--root <注册表根>]    安装右键菜单（默认当前 exe，HKCU\\Software\\Classes）
  uninstall [--root <注册表根>]                          卸载右键菜单
  status [--root <注册表根>] [--json]                    查看各菜单项是否已安装
  --root 仅供测试/自定义前缀使用（如 --root Software\\LFEM-Test），写入位置始终是 HKCU 下";

fn target_exe(a: &Args) -> Result<PathBuf> {
    match a.get("exe") {
        Some(p) => {
            let pb = PathBuf::from(p);
            let abs = if pb.is_absolute() { pb } else { std::env::current_dir()?.join(pb) };
            if !abs.is_file() {
                return Err(AppError::new(Code::Usage, format!("--exe 指向的文件不存在：{}", abs.display())));
            }
            Ok(abs)
        }
        None => std::env::current_exe().map_err(|e| AppError::new(Code::Io, format!("无法定位当前 exe: {e}"))),
    }
}

fn root_of(a: &Args) -> String {
    a.get("root").unwrap_or(lfem_platform::DEFAULT_MENU_ROOT).to_string()
}

fn install(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["exe", "root"], &["json"])?;
    let exe = target_exe(&a)?;
    let root = root_of(&a);
    let keys = if root == lfem_platform::DEFAULT_MENU_ROOT {
        lfem_platform::install_context_menu(&exe)?
    } else {
        lfem_platform::install_context_menu_in(&root, &exe)?
    };
    if a.has("json") {
        let v = serde_json::json!({"ok": true, "exe": exe.display().to_string(), "root": format!("HKCU\\{root}"), "keys": keys});
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        println!("已安装右键菜单（HKCU\\{}，目标 {}）", root, exe.display());
        for k in &keys {
            println!("  - {k}");
        }
    }
    Ok(())
}

fn uninstall(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["root"], &["json"])?;
    let root = root_of(&a);
    if root == lfem_platform::DEFAULT_MENU_ROOT {
        lfem_platform::uninstall_context_menu()?;
    } else {
        lfem_platform::uninstall_context_menu_in(&root)?;
    }
    if a.has("json") {
        println!("{}", serde_json::json!({"ok": true, "root": format!("HKCU\\{root}"), "removed": true}));
    } else {
        println!("已卸载右键菜单（HKCU\\{}）", root);
    }
    Ok(())
}

fn status(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["root"], &["json"])?;
    let root = root_of(&a);
    let items = if root == lfem_platform::DEFAULT_MENU_ROOT {
        lfem_platform::context_menu_status()?
    } else {
        lfem_platform::context_menu_status_in(&root)?
    };
    if a.has("json") {
        let arr: Vec<serde_json::Value> =
            items.iter().map(|(k, ok)| serde_json::json!({"key": k, "installed": ok})).collect();
        println!("{}", serde_json::to_string_pretty(&arr).unwrap_or_default());
    } else {
        for (k, ok) in &items {
            println!("{} {k}", if *ok { "[已安装]" } else { "[未安装]" });
        }
    }
    Ok(())
}
