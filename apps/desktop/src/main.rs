//! LFEM 桌面端入口（GPUI 0.3 + DirectX 11 渲染器）。
//!
//! 发布 / 普通运行时不弹出黑色控制台窗口（`windows_subsystem = "windows"`；测试构建保留控制台便于看测试输出）。
//! panic 信息追加写入 `%TEMP%\lfem-desktop-panic.log`，便于无控制台时排查。
//!
//! 构建说明（本机没有 Windows SDK / fxc.exe）：
//!   1. `cargo run -p lfem-shader-precompile -- <gpui_renderer_d3d11>/src/shaders.hlsl E:/lfem-build/gpui-shaders`
//!      预编译 16 个 .cso（仓库根 .cargo/config.toml 已把 GPUI_SHADERS_DIR 指到该目录）
//!   2. `cargo build -p lfem-desktop --release`
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod dialog;
mod files;
mod guards;
mod help;
mod i18n;
mod icons;
mod jobs;
mod motion;
mod text_input;
mod theme;
mod views;
mod webauthn;
mod widgets;

use app::{Escape, GuideNextAction, GuidePrevAction, LfemApp, OpenFileMenu, OpenPicker, TabNext, TabPrev};
use gpui::{px, size, App, AppContext, Bounds, KeyBinding, TaskExt, TitlebarOptions, WindowBounds, WindowOptions};

fn main() {
    // 没有控制台窗口：panic 信息写到临时目录的日志里，避免「静默退出」无从排查
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let path = std::env::temp_dir().join("lfem-desktop-panic.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "[{}] {}", lfem_core::util::now_unix(), info);
        }
    }));

    gpui_platform::application().run(|cx: &mut App| {
        // 文本输入动作只在 TextInput 的 key_context 生效，避免抢占其它控件按键。
        // KeyBinding 解析器不接受 "secondary-*"：Windows/Linux 用 ctrl-*，macOS 用 cmd-*（两套都绑）。
        use text_input::{Backspace, Copy, Cut, Delete, End, Home, Left, Paste, Right, SelectAll, SelectLeft, SelectRight};
        cx.bind_keys([
            KeyBinding::new("backspace", Backspace, Some("TextInput")),
            KeyBinding::new("delete", Delete, Some("TextInput")),
            KeyBinding::new("left", Left, Some("TextInput")),
            KeyBinding::new("right", Right, Some("TextInput")),
            KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
            KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
            KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
            KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
            KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
            KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
            KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
            KeyBinding::new("cmd-v", Paste, Some("TextInput")),
            KeyBinding::new("cmd-c", Copy, Some("TextInput")),
            KeyBinding::new("cmd-x", Cut, Some("TextInput")),
            KeyBinding::new("home", Home, Some("TextInput")),
            KeyBinding::new("end", End, Some("TextInput")),
            // 全局快捷键：添加文件（文件菜单里的 Ctrl+O）→ 系统文件对话框
            KeyBinding::new("ctrl-o", OpenPicker, None),
            // §7-3：文件行右键菜单的键盘路径（Shift+F10，菜单或快捷键均可到达）
            KeyBinding::new("shift-f10", OpenFileMenu, None),
            // P1-8 键盘停靠：Tab / Shift+Tab 遍历控件；输入框聚焦时同样生效（否则焦点会卡在输入框里出不去）。
            // 单行输入框不消费 Tab（没有 tab 字符输入语义），所以这里用一个全局绑定统一走 `LfemApp::move_tab`。
            KeyBinding::new("tab", TabNext, None),
            KeyBinding::new("tab", TabNext, Some("TextInput")),
            KeyBinding::new("shift-tab", TabPrev, None),
            KeyBinding::new("shift-tab", TabPrev, Some("TextInput")),
            // 全局快捷键：Esc 逐层关闭（引导 / 名词解释 / 弹窗 / 菜单）；输入框聚焦时同样生效
            KeyBinding::new("escape", Escape, Some("TextInput")),
            KeyBinding::new("escape", Escape, None),
            // 首次引导的键盘操作：← / → 切换步骤。
            // P1-9：不再全局绑定 Enter —— gpui 0.3 对「持有焦点且有 on_click 的节点」内建了
            // Enter / Space 键盘激活（`Channel` 键抬起合成 `ClickEvent::Keyboard`），
            // 任何 `enter` 的 keymap 绑定都会抢先匹配并把事件吞掉，导致聚焦按钮按 Enter 无反应。
            // 引导里的聚焦按钮（下一步 / 上一步 / 跳过）自身就是 Tab 停靠点，Enter 直接触发其点击。
            KeyBinding::new("right", GuideNextAction, Some("Guide")),
            KeyBinding::new("left", GuidePrevAction, Some("Guide")),
        ]);

        let bounds = Bounds::centered(None, size(px(1060.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // `appears_transparent: true`：隐藏系统标题栏，客户区铺满整个窗口，
            // 由 GPUI 自绘标题栏与最小化 / 最大化·还原 / 关闭按钮（见 `views::render_titlebar`）。
            // `title` 仍作为任务栏 / Alt+Tab 的窗口名。
            titlebar: Some(TitlebarOptions {
                title: Some(lfem_i18n::ts(lfem_i18n::detect(Some(app::load_appearance().language.as_str())), "ui.window.title").into()),
                appears_transparent: true,
                ..Default::default()
            }),
            // 窗口可缩放但有下限：低于该尺寸时参数行 / 文件队列会被挤扁
            window_min_size: Some(size(px(920.), px(640.))),
            ..Default::default()
        };
        cx.open_window(options, |_window, cx| cx.new(|cx| LfemApp::new(cx))).detach_and_log_err(cx);
        cx.activate(true);
    });
}
