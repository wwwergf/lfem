//! 构建脚本（RUI5）：把 `assets/icon.ico` 编成 Windows 资源并链接进 `lfem-desktop.exe`，
//! 让资源管理器、任务栏与 Alt+Tab 显示用户提供的应用图标。
//!
//! GPUI 的 `WindowOptions.icon` 只在 X11 生效；Windows 下窗口/任务栏图标来自 exe 内嵌的
//! `RT_GROUP_ICON` 资源。仅在 Windows 目标执行（其他平台空操作），资源编译器由
//! `embed-resource` 选择：MSVC 走 `rc.exe`，GNU 工具链走 `windres`。

fn main() {
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("icon.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("嵌入 Windows 图标资源失败（需要 rc.exe 或 windres 在 PATH 中）");
    }
}
