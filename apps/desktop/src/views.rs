//! 界面渲染（GPUI）：两栏主窗口（顶栏 / 左侧窄侧栏 / 主任务区：页签 + 参数 + 文件队列 + 结果抽屉 / 状态栏）+ 弹窗。
//!
//! P1 骨架：主任务区只保留完成任务必需的元素（默认只见「方式 + 格式」两项参数，其余收进「高级」折叠区）；
//! 批处理 / 容器检查 / 工具结果落在工作区底部的可关闭结果抽屉（`render_drawer`），不再盖住队列；
//! 生成密钥、查看密钥、密钥库、审计日志、日志、工具、关于、名词解释仍以浮层承载，带 `?` 的名词点开后以独立浮层显示解释。

use crate::app::{
    mmss, short_time, passphrase_strength, weak_kdf_pass_combo, DragHover, EncFormat, EncMode, Field, FileFilter,
    KeygenKind, Level, LfemApp, MenuId, MenuRow, Modal, Nav, ResultDrawer, ToolKind, View, KDF_NAMES, KEY_BITS,
};
use crate::files::{fmt_eta, fmt_rate, FileItem, ItemStatus};
use crate::help;
use crate::motion;
use crate::text_input::TextInput;
use crate::webauthn as ws;
use crate::theme::*;
use crate::widgets::*;
use gpui::{
    canvas, div, img, point, prelude::*, px, rgba, rgb, size, AnyElement, Bounds, ClickEvent, ClipboardItem,
    Context, DispatchPhase, Div, Entity, ExternalPaths, FontWeight, Image, ImageFormat, MouseButton,
    MouseDownEvent, ObjectFit, Role, ScrollEvent, SharedString, Stateful, Window, WindowControlArea,
};
use lfem_core::util::human_bytes;
use crate::i18n::{t, ts, Locale};

// ---------------------------------------------------------------------------
// 通用小部件
// ---------------------------------------------------------------------------

/// 合并顶栏高度（逻辑像素；标题栏 + 菜单栏合为一条 32px 白栏，下拉菜单的纵向偏移按它计算）
pub(crate) const TOPBAR_H: f32 = 32.;

/// 弹窗所属层：决定右上角关闭按钮派发到哪个关闭动作（弹窗 / 名词解释）
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    Modal,
    Help,
}

/// 多行文本逐行拆成 div（GPUI 文本节点对换行支持有限）
fn lines(text: &str) -> Div {
    let mut col = div().flex().flex_col().w_full();
    for l in text.split('\n') {
        let line = l.trim_end_matches('\r');
        col = col.child(div().whitespace_normal().child(if line.is_empty() { " ".to_string() } else { line.to_string() }));
    }
    col
}

/// 弹窗头部（居中版式）：顶部居中大图标块 → 居中标题 → 居中说明。
///
/// 对齐 Arke 式「大图标 + 居中标题」的头图结构；无底色、无分隔线，整块浮在面板白底上。
fn dialog_head(glyph: &'static str, title: &str, sub: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .w_full()
        .px(px(dialog_pad()))
        .pt(px(26.))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(dialog_icon_tile()))
                .h(px(dialog_icon_tile()))
                .rounded(px(r_lg()))
                .bg(rgb(primary_soft()))
                .child(icon(glyph, dialog_icon_glyph(), primary())),
        )
        .child(
            div()
                .flex_none()
                .w_full()
                .text_center()
                .text_size(px(type_dialog_title()))
                .line_height(px(24.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(text()))
                .child(title.to_string()),
        )
        .child(
            div()
                .flex_none()
                .w_full()
                .text_center()
                .text_size(px(fs_xs()))
                .line_height(px(18.))
                .text_color(rgb(muted()))
                .child(sub.to_string()),
        )
}

/// 弹窗右上角唯一关闭入口（悬在面板右上角，不占布局；`layer` 决定派发到弹窗关闭还是名词解释关闭）。
fn modal_close(layer: Layer, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let handler: fn(&mut LfemApp, &ClickEvent, &mut Window, &mut Context<LfemApp>) = match layer {
        Layer::Modal => LfemApp::close_modal,
        Layer::Help => LfemApp::close_help,
    };
    div()
        .absolute()
        .top(px(10.))
        .right(px(10.))
        .id("modal-x")
        .role(gpui::Role::Button)
        .aria_label(ts("ui.modal_close"))
        .tab_index(0)
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.))
        .h(px(28.))
        .rounded(px(r_sm()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(hover())))
        .active(|s| s.opacity(0.7))
        .focus_visible(|s| s.bg(rgb(hover())).shadow(ring()))
        .child(icon(ic::CANCEL, 14., muted()))
        .on_click(cx.listener(handler))
}

/// 弹窗面板：居中头部（大图标 + 标题 + 说明）+ 可滚动主体 + 底部操作栏（白底，仅 1px 上边线）。
///
/// 面板本身带 `role(Dialog)` + `aria_label(标题)`，读屏可识别为独立对话框。
/// **不挂 `overflow_hidden`**：GPUI 的 `ContentMask` 只有矩形、没有圆角，子节点背景会在四角直角溢出圆角外
/// （即「倒角破损 / 白角」的根因）；改为不给子节点铺满圆角处的异色底，由主体自己滚动裁剪。
fn panel_sized(
    width: f32,
    height: Option<f32>,
    glyph: &'static str,
    title: &str,
    sub: &str,
    body: Div,
    footer: Option<Div>,
    layer: Layer,
    cx: &mut Context<LfemApp>,
) -> Stateful<Div> {
    let mut p = div()
        .relative()
        .occlude()
        .flex()
        .flex_col()
        .w(px(width))
        .rounded(px(r_xl()))
        .border_1()
        .border_color(rgb(line()))
        .bg(rgb(surface()))
        .shadow(elev_3());
    if let Some(h) = height {
        p = p.h(px(h));
    }
    // 高度封顶：无固定高度的弹窗（关于、选项、查看密钥…）内容再多也不会超出窗口被截断，
    // 超出部分落到主体滚动区（`modal-body.overflow_y_scroll`）里。
    let p = p.max_h(gpui::relative(0.9));
    let p = p
        .id(SharedString::from(format!("dialog-{title}-{sub}")))
        .role(Role::Dialog)
        .aria_label(title.to_string())
        .aria_description(sub.to_string());
    let mut p = p
        .child(dialog_head(glyph, title, sub))
        .child(modal_close(layer, cx))
        .child(
            div()
                .id("modal-body")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(dialog_pad()))
                .pt(px(dialog_gap() + 6.))
                .pb(px(dialog_gap() + 4.))
                .child(body),
        );
    if let Some(f) = footer {
        p = p.child(
            div()
                .flex()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .px(px(dialog_pad()))
                .pt(px(dialog_gap()))
                .pb(px(dialog_pad()))
                .border_t_1()
                .border_color(rgb(line_soft()))
                .child(f),
        );
    }
    p
}

/// 弹窗底部：左侧提示 + 右侧按钮组
fn foot(left: Div, right: Vec<AnyElement>) -> Div {
    let mut r = div().flex().flex_row().items_center().gap(px(8.));
    for c in right {
        r = r.child(c);
    }
    div().flex().flex_row().items_center().justify_between().gap(px(12.)).w_full().child(div().flex_1().min_w_0().child(left)).child(r)
}

fn foot_hint(text: &str) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .child(icon(ic::INFO, 11., faint()))
        .child(div().flex_1().min_w(px(0.)).text_size(px(fs_xs())).text_color(rgb(muted())).child(text.to_string()))
}

/// 无底栏弹窗的「脚注」：一行浅色提示挂在主体末尾（替代原来的底栏左侧提示）。
fn foot_note(text: &str) -> Div {
    div().flex().flex_none().w_full().pt(px(2.)).child(foot_hint(text))
}

fn about_row(label: &str, text: &str) -> Div {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.))
        .w_full()
        .py(px(5.))
        .border_b_1()
        .border_color(rgb(line_soft()))
        .child(
            div()
                .flex_none()
                .w(px(84.))
                .text_size(px(fs_xs()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(primary()))
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().text_size(px(fs_xs())).text_color(rgb(neutral())).line_height(px(20.)).child(text.to_string()))
}

fn kdf_desc(i: usize) -> &'static str {
    [
        ts("ui.kdf.desc.0"),
        ts("ui.kdf.desc.1"),
        ts("ui.kdf.desc.2"),
        ts("ui.kdf.desc.3"),
    ][i.min(3)]
}

// ---------------------------------------------------------------------------
// 顶栏（标题栏 + 菜单栏合并为一条 32px（`TOPBAR_H`）白色横栏：左侧品牌 + 菜单，右侧图标 + 窗口按钮）
// ---------------------------------------------------------------------------

/// 五个菜单触发器的固定宽度（必须与 `render_topbar` 中 `.w(px(MENU_W[i]))` 一致，用于计算下拉锚点）
/// 菜单字号降到 fs_sm(13) 后按字宽收窄（中文菜单 2 字 + 括注字母）
const MENU_W: [f32; 5] = [68., 72., 72., 72., 72.];
/// 菜单触发器间距
const MENU_GAP: f32 = 2.;
/// 菜单触发器（id + 词条 key；label 按当前语言实时取值，不能做成 const）
const MENU_ITEMS: [(MenuId, &str); 5] = [
    (MenuId::File, "ui.menu.file"),
    (MenuId::Key, "ui.menu.key"),
    (MenuId::Tools, "ui.menu.tools"),
    (MenuId::View, "ui.menu.view"),
    (MenuId::Help, "ui.menu.help"),
];

/// 菜单触发器栏的左侧起点 = 触发器左缘（逻辑像素）。
/// 由品牌块（pl14 + Logo 图片 20 + gap8 + "LFEM"@fs_sm + gap5 + LOCAL 徽标 + 分隔线 17）的字体度量决定。
/// 顶栏降高（40→32）与字号减小（15→13）后按新品牌块推算为 138；**待实机截图复核**，
/// 若下拉左缘与触发器错位需按实测修正此值。
const MENU_X0: f32 = 138.;

/// 第 i 个菜单触发器的左侧起点（用于对齐下拉菜单浮层左缘）
fn menu_x(i: usize) -> f32 {
    let mut x = MENU_X0;
    for w in MENU_W.iter().take(i) {
        x += w + MENU_GAP;
    }
    x
}

/// 下拉菜单浮层的水平锚点（与触发器左缘对齐）
fn menu_anchor(id: MenuId) -> f32 {
    let mut idx = 0;
    for (i, (m, _)) in MENU_ITEMS.iter().enumerate() {
        if *m == id {
            idx = i;
        }
    }
    menu_x(idx)
}

/// 顶栏右侧的纯图标按钮（帮助 / 日志 / 窗口控制通用）：透明按钮，hover 浅灰底
fn top_icon(glyph: &'static str, size: f32, w: f32, h: f32, close: bool) -> Div {
    div()
        .occlude()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(w))
        .h(px(h))
        .rounded(px(r_tight()))
        .text_color(rgb(topbar_fg()))
        .cursor_pointer()
        .hover(move |s| {
            if close {
                s.bg(rgb(topbar_close()))
            } else {
                s.bg(rgb(topbar_hover()))
            }
        })
        .child(icon(glyph, size, topbar_fg()))
}

/// 应用内 Logo 源图（RUI5）：用户提供的透明底图标（文件 + 挂锁），去掉原图白底残留并重算覆盖度 alpha，
/// 裁去留白后居中放入 256×256 RGBA 画布。`assets/logo.png` 为原色深蓝（亮色主题）；
/// `assets/logo_dark.png` 为同形状提亮到信号蓝的暗色主题变体（深蓝在 `#17191d` 顶栏上几乎不可读）。
static LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");
static LOGO_DARK_PNG: &[u8] = include_bytes!("../assets/logo_dark.png");

/// 品牌 Logo 图片元素：顶栏品牌块 20×20 / 首次引导头部 40×40；按主题取对应透明底变体。
/// 按 `Contain` 等比铺满方块；解码结果由 GPUI 按图片字节 id 缓存，句柄用 `OnceLock` 复用。
fn logo(size: f32) -> gpui::Img {
    static LIGHT: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    let (cell, bytes) = match mode() {
        Mode::Light => (&LIGHT, LOGO_PNG),
        Mode::Dark => (&DARK, LOGO_DARK_PNG),
    };
    let src = cell
        .get_or_init(|| std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
        .clone();
    img(src).flex_none().w(px(size)).h(px(size)).object_fit(ObjectFit::Contain)
}

/// 合并顶栏：纯白 32px 横栏。左侧品牌 Logo + LFEM 标题（拖拽热区）+ 分隔线 + 五个纯黑文字菜单；
/// 中间空白为拖拽热区；右侧「名词解释（书本）」「操作日志（卷轴）」两个 Lucide 线形图标
/// + 最小化 / 最大化·还原 / 关闭三个窗口按钮（窗口按钮区统一走 Lucide，见 `widgets::win_button`）。
pub fn render_topbar(app: &LfemApp, window: &Window, cx: &mut Context<LfemApp>) -> Div {
    let maximized = window.is_maximized();

    // 品牌 + 标题：整块标为 Drag 热区（可拖动窗口；双击由系统最大化/还原）
    let brand = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .h_full()
        .pl(px(14.))
        .window_control_area(WindowControlArea::Drag)
        // 品牌 Logo：用户提供的图片徽标（20×20，占位与原「LF」方块一致，菜单锚点不变）
        .child(logo(20.))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(5.))
                .text_size(px(fs_sm()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(topbar_fg()))
                .whitespace_nowrap()
                .child("LFEM")
                .child(
                    div()
                        .flex_none()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(r_tight()))
                        .bg(rgb(accent_soft()))
                        .border_1()
                        .border_color(rgb(accent_border()))
                        .text_size(px(fs_2xs()))
                        .line_height(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(accent()))
                        .child("LOCAL"),
                ),
        );

    // 菜单：五个纯黑文字触发器（平铺，无底色；hover / 打开时浅灰圆角底）
    let mut menus = div().flex().flex_none().flex_row().items_center().gap(px(MENU_GAP)).h_full();
    for (i, (id, key)) in MENU_ITEMS.iter().enumerate() {
        let label = ts(key);
        let open = app.open_menu == Some(*id);
        let trigger = div()
            .id(SharedString::from(format!("menu-{label}")))
            .role(gpui::Role::Menu)
            .aria_label(label)
            .aria_expanded(open)
            .tab_index(0)
            .occlude()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .w(px(MENU_W[i]))
            .h(px(24.))
            .rounded(px(r_tight()))
            .text_size(px(fs_sm()))
            .line_height(px(18.))
            .font_weight(if open { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(rgb(topbar_fg()))
            .bg(rgb(if open { topbar_open() } else { topbar() }))
            .cursor_pointer()
            .whitespace_nowrap()
            // 打开态：hover 不回退到更浅的 hover 底（§7-1 拥有下拉菜单的按钮保持打开外观，不依赖 hover）
            .hover(move |s| s.bg(rgb(if open { topbar_open() } else { topbar_hover() })))
            .active(|s| s.bg(rgb(topbar_open())))
            .focus_visible(|s| s.bg(rgb(if open { topbar_open() } else { topbar_hover() })).shadow(ring()))
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                this.toggle_menu(*id, w, cx);
            }))
            .child(label);
        menus = menus.child(trigger);
    }

    // 右侧：名词解释目录（日志入口已迁到左侧栏）+ 窗口按钮
    let right = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(2.))
        .pr(px(6.))
        .child(
            top_icon(ic::BOOK_OPEN, icon_sm(), 32., 24., false)
                .id("top-help")
                .role(Role::Button)
                .aria_label(ts("ui.top.help"))
                .aria_description(ts("ui.top.help_desc"))
                .tab_index(0)
                .focus_visible(|s| s.bg(rgb(topbar_hover())).shadow(ring()))
                .on_click(cx.listener(LfemApp::m_help)),
        )
        .child(div().flex_none().w(px(1.)).h(px(16.)).mx(px(4.)).bg(rgb(line())))
        .child(
            win_button("win-min", WinBtn::Min).on_click(cx.listener(|_, _: &ClickEvent, w, _cx| {
                w.minimize_window();
            })),
        )
        .child(
            win_button("win-max", if maximized { WinBtn::Restore } else { WinBtn::Max }).on_click(cx.listener(
                |_, _: &ClickEvent, w, _cx| {
                    w.zoom_window();
                },
            )),
        )
        .child(win_button("win-close", WinBtn::Close).on_click(cx.listener(|_, _: &ClickEvent, w, _cx| {
            w.remove_window();
        })));

    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .h(px(TOPBAR_H))
        .bg(rgb(topbar()))
        .border_b_1()
        .border_color(rgb(topbar_border()))
        .child(brand)
        .child(div().flex_none().w(px(1.)).h(px(16.)).mx(px(8.)).bg(rgb(line())))
        .child(menus)
        // 中间空白拖拽区（不含右侧图标与窗口按钮，避免遮挡点击命中）
        .child(div().flex_1().min_w(px(0.)).h_full().window_control_area(WindowControlArea::Drag))
        .child(right)
}

// ---------------------------------------------------------------------------
// 左侧窄侧栏（220–260px，首选 `sidebar_w()`；可收起为纯图标窄栏 `sidebar_collapsed_w()`）
// 结构（RUI2）：加密 / 解密作为一级入口（无「加解密」组标题）+ 密钥库 / 审计 / 日志常驻视图入口；
// 底部右下角放设置图标与收起 / 展开开关。
// ---------------------------------------------------------------------------

/// 侧栏入口点击：与下拉菜单共用同一套加载 / 刷新逻辑（`LfemApp::nav_to`）。
/// `active` 由调用方决定；
/// 收起态只画图标（居中，`aria_label` 保留完整名称供读屏与悬停提示）。
fn nav_item(app: &LfemApp, n: Nav, glyph: &'static str, key: &'static str, active: bool, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let collapsed = app.sidebar_collapsed;
    let label = ts(key);
    let fg = if active { text() } else { neutral() };
    div()
        .id(SharedString::from(format!("nav-{key}")))
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .occlude()
        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| this.nav_to(n, w, cx)))
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(s_1()))
        .h(px(h_ctl()))
        .when(collapsed, |s| s.justify_center().px(px(0.)))
        .when(!collapsed, |s| s.px(px(s_3())))
        .rounded(px(r_md()))
        .text_size(px(fs_sm()))
        .line_height(px(lh_sm()))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(rgb(fg))
        .cursor_pointer()
        .whitespace_nowrap()
        .when(active, |s| s.bg(rgb(primary_soft())))
        .when(!active, |s| s.hover(|s| s.bg(rgb(hover())).text_color(rgb(text()))))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.bg(rgb(hover())).shadow(ring()))
        // 选中态常显：浅靛底 + 2px 左侧指示条 + 主色图标（不依赖 hover，不铺主色实底）
        .when(active, |s| {
            s.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(7.))
                    .bottom(px(7.))
                    .w(px(2.))
                    .rounded_full()
                    .bg(rgb(primary())),
            )
        })
        .child(icon(glyph, icon_sm(), if active { primary() } else { muted() }))
        .when(!collapsed, |s| s.child(label))
}

/// 侧栏一级入口（加密 / 解密，RUI2）：不再有「加解密」组标题与缩进子项，与密钥库 / 审计 / 日志同款一级导航
/// （等高 `h_ctl()`、同字号、同左内边距，无分组导轨）；点击直接 `switch_view`（与菜单同源），并回到工作区。
fn nav_view_item(app: &LfemApp, v: View, glyph: &'static str, key: &'static str, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let collapsed = app.sidebar_collapsed;
    let active = app.nav.is_work() && app.view == v;
    let label = ts(key);
    let fg = if active { text() } else { neutral() };
    div()
        .id(SharedString::from(format!("nav-view-{key}")))
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(active)
        .tab_index(0)
        .occlude()
        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| this.switch_view(v, cx)))
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(s_1()))
        .h(px(h_ctl()))
        .when(collapsed, |s| s.justify_center().px(px(0.)))
        .when(!collapsed, |s| s.px(px(s_3())))
        .rounded(px(r_md()))
        .text_size(px(fs_sm()))
        .line_height(px(lh_sm()))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(rgb(fg))
        .cursor_pointer()
        .whitespace_nowrap()
        .when(active, |s| s.bg(rgb(primary_soft())))
        .when(!active, |s| s.hover(|s| s.bg(rgb(hover())).text_color(rgb(text()))))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.bg(rgb(hover())).shadow(ring()))
        // 选中态常显：浅靛底 + 2px 左侧指示条 + 主色图标（不依赖 hover，不铺主色实底）
        .when(active, |s| {
            s.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(7.))
                    .bottom(px(7.))
                    .w(px(2.))
                    .rounded_full()
                    .bg(rgb(primary())),
            )
        })
        .child(icon(glyph, icon_sm(), if active { primary() } else { muted() }))
        .when(!collapsed, |s| s.child(label))
}

/// 侧栏底部图标按钮（设置 / 收起开关）：透明底，hover 浅灰；收起态居中。
fn side_icon_btn(id: &'static str, glyph: &'static str, label_key: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(ts(label_key))
        .tab_index(0)
        .occlude()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(h_ctl()))
        .h(px(h_ctl()))
        .rounded(px(r_md()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(hover())))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.bg(rgb(hover())).shadow(ring()))
        .child(icon(glyph, icon_sm(), muted()))
}

/// 左侧栏：展开态 `sidebar_w()`（220–260），收起态 `sidebar_collapsed_w()` 纯图标窄栏。
/// 加密 / 解密一级入口（RUI2：去掉「加解密」组标题与缩进导轨）+ 密钥库 / 审计 / 日志常驻视图入口；
/// 底部右下角设置图标 + 收起 / 展开开关；以 1px `line_soft` 右边界与主内容面板分隔。
pub fn render_sidebar(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let collapsed = app.sidebar_collapsed;
    let mut col = div()
        .flex()
        .flex_none()
        .flex_col()
        .w(px(if collapsed { sidebar_collapsed_w() } else { sidebar_w() }))
        .h_full()
        .min_h_0()
        .gap(px(2.))
        .pt(px(s_3()))
        .px(px(s_2()))
        .bg(rgb(sidebar()))
        .border_r_1()
        .border_color(rgb(line_soft()));
    // 加密 / 解密为一级选项（与密钥库 / 审计 / 日志同款入口；不再有分组标题、缩进子项与导轨）；
    // 收起态同样只留两枚图标。
    col = col
        .child(nav_view_item(app, View::Encrypt, ic::LOCK, "ui.tab.encrypt", cx))
        .child(nav_view_item(app, View::Decrypt, ic::UNLOCK, "ui.tab.decrypt", cx));
    col = col.child(div().flex_none().h(px(1.)).my(px(s_1())).mx(px(s_2())).bg(rgb(line_soft())));
    let items: [(Nav, &'static str, &'static str); 3] = [
        (Nav::Vault, ic::KEY, "ui.vault.title"),
        (Nav::Audit, ic::CHECK_SHIELD, "ui.audit.title"),
        (Nav::Log, ic::SCROLL_TEXT, "ui.log.title"),
    ];
    for (n, glyph, key) in items {
        col = col.child(nav_item(app, n, glyph, key, app.nav == n, cx));
    }
    // 底部：右下角设置入口 + 收起 / 展开开关（弹性空白把按钮压到底部）
    let mut bottom = div().flex().flex_none().flex_row().items_center().gap(px(2.)).pb(px(s_2())).pt(px(s_2()));
    if collapsed {
        bottom = bottom.flex_col().justify_center();
    } else {
        bottom = bottom.child(div().flex_1());
    }
    bottom = bottom.child(
        side_icon_btn("side-settings", ic::SETTINGS, "ui.settings.title")
            .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.open_modal(Modal::Settings, w, cx))),
    );
    bottom = bottom.child(
        side_icon_btn(
            "side-collapse",
            if collapsed { ic::CHEV_RIGHT } else { ic::CHEV_LEFT },
            if collapsed { "ui.sidebar.expand" } else { "ui.sidebar.collapse" },
        )
        .on_click(cx.listener(LfemApp::toggle_sidebar)),
    );
    col.child(div().flex_1().min_h(px(0.))).child(bottom)
}

// ---------------------------------------------------------------------------
// 结果抽屉（P1 结果就地呈现：工作区底部可关闭抽屉，不再用弹窗盖住队列）
// ---------------------------------------------------------------------------

/// 底部结果抽屉：`Some(ResultDrawer)` 展开（入场淡入 + 轻微上浮），`None` 时若还在 120ms 离场窗口里画一份淡出幽灵。
pub fn render_drawer(app: &LfemApp, cx: &mut Context<LfemApp>) -> Option<Div> {
    // 外层只负责留白与水平居中；面板宽度 `w_full` 跟随主任务区、上限 `drawer_w()`（随缩放走，
    // 窗口变窄时自动收窄，不溢出；`drawer_panel` 根节点挂 `max_w(px(drawer_w()))`）。
    if let Some(d) = app.drawer.as_ref() {
        let panel = drawer_panel(d, cx);
        return Some(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .mx(px(s_6()))
                .mb(px(s_5()))
                .child(motion::Slot::new("drawer-panel", app.drawer_seq).enter_rise(panel, motion_rise())),
        );
    }
    let ghost = app.leaving_drawer.as_ref()?;
    let d = ghost.inner();
    let panel = drawer_panel(d, cx);
    Some(
        div()
            .flex()
            .flex_none()
            .justify_center()
            .mx(px(s_6()))
            .mb(px(s_5()))
            .child(ghost.wrap_still("drawer-ghost", panel)),
    )
}

/// 抽屉面板本体（入场与离场幽灵共用）：popover surface 令牌（描边 / 投影 / 圆角）+ 深色输出面板 + 复制 / 关闭。
fn drawer_panel(d: &ResultDrawer, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let t = d.text.clone();
    let output = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(r_md()))
        .border_1()
        .border_color(rgb(log_border()))
        .bg(rgb(log_bg()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(s_1()))
                .px(px(s_3()))
                .py(px(6.))
                .rounded_t(px(r_md()))
                .border_b_1()
                .border_color(rgb(log_border()))
                .bg(rgb(log_head()))
                .child(icon(ic::PAGE_LIST, 11., log_title()))
                .child(div().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(log_title())).child(ts("ui.result.output"))),
        )
        .child(
            div()
                .id("drawer-output")
                .flex()
                .flex_col()
                .p(px(s_3()))
                .max_h(px(168.))
                .overflow_y_scroll()
                .font_family(MONO_FONT)
                .text_size(px(fs_xs()))
                .text_color(rgb(log_text()))
                .line_height(px(20.))
                .child(lines(&d.text)),
        );
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(s_3()))
        .w_full()
        .child(div().flex_1().min_w(px(0.)).child(foot_hint(ts("ui.result.foot"))))
        .child(
            btn_icon("res-copy", ic::COPY, ts("ui.common.copy"), BtnKind::Normal).on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(t.clone()));
                this.push_log(Level::Info, ts("ui.result.copied"));
                cx.notify();
            })),
        );
    div()
        .id("result-drawer")
        .occlude()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(drawer_w()))
        .gap(px(s_3()))
        .p(px(s_4()))
        .rounded(px(popover_radius()))
        .border_1()
        .border_color(rgb(popover_border()))
        .bg(rgb(popover_bg()))
        .shadow(elev_surface())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(s_2()))
                .child(icon(ic::PAGE_LIST, icon_sm(), primary()))
                .child(
                    div()
                        .id("drawer-title")
                        .role(Role::Heading)
                        .aria_label(d.title.clone())
                        .aria_level(2)
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(type_card_heading()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(text()))
                        .whitespace_nowrap()
                        .child(d.title.clone()),
                )
                .child(
                    div()
                        .id("drawer-x")
                        .role(Role::Button)
                        .aria_label(ts("ui.common.close"))
                        .tab_index(0)
                        .occlude()
                        .on_click(cx.listener(LfemApp::close_drawer))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.))
                        .h(px(28.))
                        .rounded(px(r_sm()))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(hover())))
                        .active(|s| s.opacity(0.7))
                        .focus_visible(|s| s.bg(rgb(hover())).shadow(ring()))
                        .child(icon(ic::CANCEL, 14., muted())),
                ),
        )
        .child(output)
        .child(footer)
}

/// 下拉菜单 / 右键菜单的透明遮罩（RUI3）：覆盖顶栏以下的整窗，左 / 右键按下即收起菜单。
/// 必须画在菜单面板之前（根节点里 `render_open_menu` / `render_open_context_menu` 之前），
/// 这样面板仍在最上层可点；顶栏不被覆盖 → 菜单触发器（切换 / 收起）、帮助与窗口按钮照常响应。
pub fn render_menu_backdrop(cx: &mut Context<LfemApp>) -> Stateful<Div> {
    div()
        .id("menu-backdrop")
        .absolute()
        .top(px(TOPBAR_H))
        .left_0()
        .right_0()
        .bottom_0()
        .occlude()
        .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, w, cx| this.dismiss_menu_backdrop(e, w, cx)))
        .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, w, cx| this.dismiss_menu_backdrop(e, w, cx)))
}

/// 打开中的下拉菜单：作为根节点最后一层子元素渲染，避免被后续兄弟节点（页签/卡片）遮挡。
/// 菜单已收起但还在离场幽灵里时，渲染一份不可命中的淡出副本（`Leaving<MenuId>`）。
pub fn render_open_menu(app: &LfemApp, cx: &mut Context<LfemApp>) -> Option<Div> {
    if app.modal.is_some() || app.help.is_some() || app.guide.is_some() {
        return None;
    }
    if let Some(id) = app.open_menu {
        return Some(render_menu(id, cx));
    }
    // 离场幽灵：用 `wrap_still`（只淡出），`render_menu` 自己已 `occlude()` 挡住命中
    let ghost = app.leaving_menu.as_ref()?;
    let id = *ghost.inner();
    let el = render_menu_body(id, cx);
    Some(
        div()
            .absolute()
            .top(px(TOPBAR_H + 4.))
            .left(px(menu_anchor(id)))
            .occlude()
            .child(ghost.wrap_still(SharedString::from(format!("menu-ghost-{}", menu_anchor(id) as u32)), el)),
    )
}

/// 菜单面板本体（不带绝对定位）：入场与离场幽灵共用。
/// P1：下拉菜单与其它浮层统一用 popover surface 令牌（`popover_bg/popover_border/popover_radius` + `elev_surface`）。
fn render_menu_body(id: MenuId, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let mut dd = div()
        .id(SharedString::from(format!("menu-panel-{}", menu_anchor(id) as u32)))
        .role(Role::Menu)
        .aria_label(ts("ui.menu.panel"))
        .min_w(px(menu_w()))
        .flex()
        .flex_col()
        .p(px(5.))
        .rounded(px(popover_radius()))
        .border_1()
        .border_color(rgb(popover_border()))
        .bg(rgb(popover_bg()))
        .shadow(elev_surface());
    for row in crate::app::menu_rows(id) {
        match row {
            MenuRow::Sep => dd = dd.child(menu_sep()),
            MenuRow::Item(label, sc, h) => {
                let item = menu_row(SharedString::from(format!("mi-{label}")), label, sc).on_click(cx.listener(h));
                dd = dd.child(item);
            }
        }
    }
    dd
}

fn render_menu(id: MenuId, cx: &mut Context<LfemApp>) -> Div {
    let dd = render_menu_body(id, cx);
    // 下拉菜单入场：外层绝对定位到触发器下方，内层 80ms 只淡入（不位移）
    div()
        .absolute()
        .top(px(TOPBAR_H + 4.))
        .left(px(menu_anchor(id)))
        .occlude()
        .child(motion::menu_in(SharedString::from(format!("menu-{}", menu_anchor(id) as u32)), dd, motion_slide()))
}

/// 文件行右键菜单（§7-2/§7-3）：锚定点击位置并夹取到窗口内，popover 四令牌与顶栏菜单一致；
/// 与顶栏菜单互斥，可打断（换目标换键重播入场，旧幽灵立即让位）。
pub fn render_open_context_menu(app: &LfemApp, cx: &mut Context<LfemApp>) -> Option<Div> {
    if app.modal.is_some() || app.help.is_some() || app.guide.is_some() {
        return None;
    }
    let (anchor, ghost) = match app.file_menu {
        Some(a) => (a, None),
        None => (*app.leaving_file_menu.as_ref()?.inner(), app.leaving_file_menu.as_ref()),
    };
    let it = app.files.iter().find(|f| f.id == anchor.id)?;
    let mut body = div()
        .id(SharedString::from("file-context-menu"))
        .role(Role::Menu)
        .aria_label(ts("ui.menu.file_context"))
        .min_w(px(196.))
        .flex()
        .flex_col()
        .p(px(5.))
        .rounded(px(popover_radius()))
        .border_1()
        .border_color(rgb(popover_border()))
        .bg(rgb(popover_bg()))
        .shadow(elev_surface());
    for row in crate::app::file_menu_rows(it) {
        match row {
            crate::app::FileMenuRow::Sep => body = body.child(menu_sep()),
            crate::app::FileMenuRow::Item(label, handler) => {
                let id = anchor.id;
                body = body.child(
                    menu_row(SharedString::from(format!("fmi-{label}")), label, "")
                        .on_click(cx.listener(move |this, e, w, cx| handler(this, id, e, w, cx))),
                );
            }
        }
    }
    let el: AnyElement = if let Some(g) = ghost {
        g.wrap_still(SharedString::from("file-menu-ghost"), body).into_any_element()
    } else {
        motion::menu_in(SharedString::from(format!("file-menu-{}", anchor.id)), body, motion_slide()).into_any_element()
    };
    Some(div().absolute().left(px(anchor.x)).top(px(anchor.y)).occlude().child(el))
}

// ---------------------------------------------------------------------------
// 页签条 + 主按钮
// ---------------------------------------------------------------------------

pub fn render_header(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let total = app.files.len();
    let selected = app.files.iter().filter(|f| f.selected).count();
    let running = app.running.is_some();
    let n_action = app.actionable_ids().len();
    let label = app.view.action_label();
    let start_text = if n_action > 0 { format!("{label} ({n_action})") } else { label.to_string() };

    let action: AnyElement = if running {
        btn_icon("btn-cancel-task", ic::CANCEL, ts("ui.cancel_task"), BtnKind::Danger)
            .px(px(20.))
            .on_click(cx.listener(|this, e: &ClickEvent, w, cx| this.cancel_running(e, w, cx)))
            .into_any_element()
    } else {
        let can_start = n_action > 0;
        let base = btn_icon("btn-start", ic::PLAY, start_text, BtnKind::Action)
            .px(px(20.))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.start_batch(cx)));
        if can_start {
            base.into_any_element()
        } else {
            base.opacity(0.55).cursor_not_allowed().into_any_element()
        }
    };

    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(20.))
        .pt(px(14.))
        .pb(px(12.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                // 方向切换在左侧栏一级入口（加密 / 解密），这里只留当前方向标题 + 队列胶囊
                .child(
                    div()
                        .flex_none()
                        .text_size(px(type_card_heading()))
                        .line_height(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(text()))
                        .child(ts(if app.view == View::Encrypt { "ui.tab.encrypt" } else { "ui.tab.decrypt" })),
                )
                // 队列胶囊：恒中性（不再因「已选 > 0」切蓝色），选中时只加一个前置墨点提示
                .child(
                    div().ml(px(8.)).flex().flex_row().items_center().gap(px(5.)).child(
                        div()
                            .flex_none()
                            .w(px(6.))
                            .h(px(6.))
                            .rounded(px(r_pill()))
                            .bg(rgb(if selected > 0 { text() } else { line() })),
                    )
                    .child(chip(
                        t("ui.queue_chip", &[("total", &(total).to_string()), ("selected", &(selected).to_string())]),
                        Tone::Neutral,
                    )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .when(total > 0, |s| {
                    s.child(
                        btn_icon("btn-add-files", ic::OPEN_FILE, ts("ui.add_files"), BtnKind::Normal)
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.pick_add_files(cx))),
                    )
                })
                .child(action),
        )
}

// ---------------------------------------------------------------------------
// 参数行（只放当前方式必需的字段）
// ---------------------------------------------------------------------------

/// 参数行：标签（可带 `?`）+ 输入框。
/// `cue_seq` = 该字段错误轻闪的世代号（0 从未出错；每次提交失败递增 → `motion::Slot::cue` 播放一次轻闪，整改项 D）。
fn param_field(
    label: &str,
    input: Entity<TextInput>,
    width: f32,
    dot: Option<(&'static str, usize)>,
    cue_seq: u64,
    cx: &mut Context<LfemApp>,
) -> Div {
    let mut head = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .child(div().flex_none().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(neutral())).child(label.to_string()));
    if let Some((id, term)) = dot {
        head = head.child(help_dot(id, term, cx));
    }
    let mut field = div().flex().flex_row().items_center().gap(px(6.)).child(head);
    let boxed = div().w(px(width)).child(input);
    if cue_seq == 0 {
        field = field.child(boxed);
    } else {
        field = field.child(motion::Slot::new("cue-field", cue_seq).cue(boxed));
    }
    field
}

/// 靠左的字段标签（文字 + `?`）
fn label_with_dot(label: &str, term: usize, cx: &mut Context<LfemApp>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .flex_none()
        .child(div().flex_none().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(neutral())).child(label.to_string()))
        .child(help_dot(format!("q-{label}"), term, cx))
}

/// 表单卡（参数区）最大高度：展开高级加密参数后超出上限即在卡内滚动，
/// 与 `render_file_pane` 的最小高度配合，保证下方拖拽区始终留在可视范围内、不被挤出视口。
const PARAMS_MAX_H: f32 = 320.;
/// 表单卡上下内边距（滚动条拇指定位基准，与卡片 `py(px(PARAMS_PAD_Y))` 同值）
const PARAMS_PAD_Y: f32 = 14.;

/// 表单卡的滚轮中继：卡内控件（分段 / 开关 / 输入框 / 按钮）都 `occlude()` 拦截命中，
/// 指针停在控件上时 GPUI 原生滚动容器收不到滚轮事件（`should_handle_scroll` 为假）。
/// 这里在 paint 时注册窗口级捕获监听，指针落在表单卡范围内时直接把滚轮增量写入
/// `params_scroll` 并重绘（截断传播，避免与原生滚动叠加成双倍速度）。
fn params_wheel_relay(app: &LfemApp, cx: &Context<LfemApp>) -> impl gpui::IntoElement {
    let handle = app.params_scroll.clone();
    let view_id = cx.entity().entity_id();
    canvas(|_, _, _| {}, move |_, _, window, _cx| {
        let handle = handle.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            // 命中范围 = 滚动视口 + 卡片上下内边距（与卡片 `px(18) py(PARAMS_PAD_Y)` 对应）
            let b = handle.bounds();
            let area = Bounds {
                origin: b.origin - point(px(18.), px(PARAMS_PAD_Y)),
                size: size(b.size.width + px(36.), b.size.height + px(2. * PARAMS_PAD_Y)),
            };
            if !area.contains(&window.mouse_position()) {
                return;
            }
            let max = handle.max_offset();
            if max.y <= px(0.5) {
                return;
            }
            let delta = event.delta.pixel_delta(window.line_height());
            if delta.y == px(0.) {
                return;
            }
            let mut off = handle.offset();
            let old_y = off.y;
            off.y = (old_y + delta.y).clamp(-max.y, px(0.));
            // 到顶 / 到底也吞掉事件，避免滚轮继续穿透到外层
            cx.stop_propagation();
            if off.y != old_y {
                handle.set_offset(off);
                cx.notify(view_id);
            }
        });
    })
    .absolute()
    .top_0()
    .left_0()
    .w(px(1.))
    .h(px(1.))
}

pub fn render_params(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let body = match app.view {
        View::Encrypt => params_encrypt(app, cx),
        View::Decrypt => params_decrypt(app, cx),
    };
    // 侧栏内容切换（加密 ↔ 解密）：槽位键随视图名变 → 切换时参数卡重新上浮入场（dur_normal + motion_rise）
    let view_key = match app.view {
        View::Encrypt => "encrypt",
        View::Decrypt => "decrypt",
    };
    // 卡内滚动条：内容高度超出上限（max_offset > 0）时才出现，4px 细条贴在卡片右缘；
    // 拇指高度 / 位置由 `params_scroll` 的视口高度、最大偏移与当前偏移按比例算出。
    let viewport_h = app.params_scroll.bounds().size.height.as_f32();
    let max_y = app.params_scroll.max_offset().y.as_f32().max(0.);
    let scrolled = (-app.params_scroll.offset().y.as_f32()).clamp(0., max_y);
    let show_bar = max_y > 1. && viewport_h > 1.;
    let thumb_h = if show_bar { (viewport_h * viewport_h / (viewport_h + max_y)).max(24.) } else { 0. };
    let thumb_top = if show_bar && max_y > 0. { (viewport_h - thumb_h) * (scrolled / max_y) } else { 0. };

    let mut card = div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .mx(px(20.))
        .mb(px(20.))
        .px(px(18.))
        .py(px(PARAMS_PAD_Y))
        .rounded(px(r_md()))
        .border_2()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface()))
        .max_h(px(PARAMS_MAX_H))
        .child(
            div()
                .id("params-scroll")
                .flex()
                .flex_col()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&app.params_scroll)
                .child(motion::Slot::new("params-enter", view_key).enter_rise(body, motion_rise())),
        )
        .child(params_wheel_relay(app, cx));
    if show_bar {
        card = card.child(
            div()
                .absolute()
                .top(px(1. + PARAMS_PAD_Y + thumb_top))
                .right(px(4.))
                .w(px(4.))
                .h(px(thumb_h))
                .rounded_full()
                .bg(rgb(line_strong())),
        );
    }
    card
}

/// 高级折叠区的分组标签（微标签：10px、SEMIBOLD、muted）
fn adv_label(text: &str) -> Div {
    div().text_size(px(fs_2xs())).line_height(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(muted())).child(text.to_string())
}

/// R03：口令强度条（弱 / 中 / 强三档 + 具体原因），颜色与文字同时表达，不依赖单一颜色
fn pass_strength_row(pass: &str) -> Div {
    let (strength, reason) = passphrase_strength(pass);
    let color = match strength {
        crate::app::PassStrength::Weak => error(),
        crate::app::PassStrength::Medium => warn(),
        crate::app::PassStrength::Strong => success(),
    };
    let mut segs = div().flex().flex_row().items_center().gap(px(3.));
    for i in 0..3 {
        segs = segs.child(
            div()
                .flex_none()
                .w(px(24.))
                .h(px(4.))
                .rounded(px(r_tight()))
                .bg(rgb(if i <= strength.level() { color } else { line() })),
        );
    }
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(segs)
        .child(div().text_size(px(fs_xs())).text_color(rgb(color)).font_weight(FontWeight::SEMIBOLD).child(ts(strength.key())));
    if let Some(key) = reason {
        row = row.child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts(key)));
    }
    row
}

fn params_encrypt(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    // P1 参数渐进披露：默认只露「加密方式」与「加密格式」两项；
    // 对称算法 / KDF / 分块 / 压缩 / Armor / ZIP 收进「高级」折叠区，且仅按当前格式显示相关项。
    let mut mode_items = Vec::new();
    let mode_choices = [EncMode::Passphrase, EncMode::PublicKey, EncMode::Hybrid];
    for (i, m) in mode_choices.iter().copied().enumerate() {
        mode_items.push(seg_item_at(format!("seg-mode-{i}"), m.label(), app.enc_mode == m, i + 1, mode_choices.len()).on_click(cx.listener(
            move |this, _: &ClickEvent, _w, cx| {
                this.enc_mode = m;
                // OpenPGP 没有混合加密：选「混合」时自动切回 LFEM 容器
                if m == EncMode::Hybrid && this.enc_format == EncFormat::OpenPgp {
                    this.enc_format = EncFormat::Container;
                }
                cx.notify();
            },
        )));
    }
    let mode_group = seg_track(mode_items);
    let mode_term = match app.enc_mode {
        EncMode::Passphrase => help::T_MODE_SYM,
        EncMode::PublicKey => help::T_MODE_ASYM,
        EncMode::Hybrid => help::T_MODE_HYBRID,
    };
    // 格式分段：LFEM 容器 / OpenPGP（与设置弹窗共用 `set_format`：OpenPGP 无混合，自动退回口令）
    let mut fmt_items = Vec::new();
    let fmt_choices = [EncFormat::Container, EncFormat::OpenPgp];
    for (i, f) in fmt_choices.iter().copied().enumerate() {
        fmt_items.push(seg_item_at(format!("seg-main-fmt-{i}"), f.label(), app.enc_format == f, i + 1, fmt_choices.len()).on_click(
            cx.listener(move |this, _: &ClickEvent, _w, cx| this.set_format(f, cx)),
        ));
    }
    let fmt_group = seg_track(fmt_items);
    // R02：「高级加密参数」是带状态箭头的分组按钮（不再用蓝色文字链接），原位展开 / 收起
    let adv_link = btn_icon(
        "btn-adv",
        if app.adv_open { ic::CHEV_UP } else { ic::CHEV_DOWN },
        if app.adv_open { ts("ui.adv.close") } else { ts("ui.adv.open") },
        BtnKind::Ghost,
    )
    .on_click(cx.listener(LfemApp::toggle_adv));
    let row1 = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(s_3()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(s_1()))
                .child(label_with_dot(ts("ui.label.enc_mode"), mode_term, cx))
                .child(mode_group),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(s_1()))
                .child(label_with_dot(ts("ui.settings.format"), help::T_FORMAT, cx))
                .child(fmt_group),
        )
        .child(div().flex_1())
        .child(adv_link);

    // 行 2：按方式显示口令 / 收件人公钥
    let mut row2 = div().flex().flex_row().items_center().flex_wrap().gap(px(s_3()));
    let mut recips_own_row: Option<Div> = None;
    if app.enc_mode.uses_pass() {
        row2 = row2
            .child(param_field(ts("ui.label.passphrase"), app.pass.clone(), 200., Some(("q-pass", help::T_PASSPHRASE)), app.pass_cue, cx))
            .child(param_field(ts("ui.label.passphrase2"), app.pass2.clone(), 180., None, app.pass2_cue, cx));
    }
    if app.enc_mode.uses_keys() {
        let hint = if app.enc_format == EncFormat::Container {
            ts("ui.hint.recipients_container")
        } else {
            ts("ui.hint.recipients_pgp")
        };
        let recips_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(s_1()))
            .flex_1()
            .min_w(px(320.))
            .child(label_with_dot(ts("ui.label.recipients"), help::T_RECIPIENT_KEY, cx))
            .child(div().flex_1().min_w(px(220.)).child(app.recips.clone()))
            .child(
                btn_sm("btn-pick-recips", ts("ui.pick"), BtnKind::Ghost)
                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.browse(Field::Recips, w, cx))),
            )
            .child(div().flex_none().text_size(px(fs_xs())).text_color(rgb(muted())).child(hint));
        // 混合方式下同一行放不下口令 + 收件人：收件人单独占一行，避免输入框被挤窄、提示被截断
        if app.enc_mode.uses_pass() {
            recips_own_row = Some(recips_row);
        } else {
            row2 = row2.child(recips_row);
        }
    }
    let hint_text = match (app.enc_format, app.enc_mode) {
        (EncFormat::Container, EncMode::Passphrase) => ts("ui.hint.enc.container.pass"),
        (EncFormat::Container, EncMode::PublicKey) => ts("ui.hint.enc.container.pubkey"),
        (EncFormat::Container, EncMode::Hybrid) => ts("ui.hint.enc.container.hybrid"),
        (EncFormat::OpenPgp, EncMode::Passphrase) => ts("ui.hint.enc.pgp.pass"),
        (EncFormat::OpenPgp, _) => ts("ui.hint.enc.pgp.pub"),
    };
    let hint_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(s_1()))
        .pt(px(2.))
        .child(icon(ic::INFO, 11., faint()))
        .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(hint_text));
    let mut stack = div().flex().flex_col().gap(px(s_2())).child(row1).child(row2);
    if let Some(r) = recips_own_row {
        stack = stack.child(r);
    }
    // R03：口令强度实时反馈 + 固定辅助说明 + 二次确认不一致就近报错（不只靠边框颜色）
    if app.enc_mode.uses_pass() {
        let pass = app.pass.read(cx).value();
        let pass2 = app.pass2.read(cx).value();
        let mut fb = div().flex().flex_col().gap(px(2.));
        if !pass.is_empty() {
            fb = fb.child(pass_strength_row(&pass));
        }
        fb = fb.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .child(icon(ic::INFO, 11., faint()))
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.pass.no_disk"))),
        );
        if !pass2.is_empty() && pass != pass2 {
            fb = fb.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(ic::WARN, 11., error()))
                    .child(div().text_size(px(fs_xs())).text_color(rgb(error_dark())).child(ts("app.err.pass_mismatch"))),
            );
        }
        stack = stack.child(fb);
    }
    if app.adv_open {
        // 高级折叠区：仅展示与当前格式相关的项（选 OpenPGP 时隐藏 KDF / 分块 / deflate 压缩等 LFEM 专有参数）
        let mut algo_items = Vec::new();
        let algo_choices = ["AES-256", "AES-192", "AES-128"];
        for (i, lab) in algo_choices.into_iter().enumerate() {
            algo_items.push(seg_item_at(format!("seg-alg-{i}"), lab, app.sym_idx == i, i + 1, algo_choices.len()).on_click(cx.listener(
                move |this, _: &ClickEvent, _w, cx| {
                    this.sym_idx = i;
                    cx.notify();
                },
            )));
        }
        let algo_group = seg_track(algo_items);
        let alg_term = if app.enc_format == EncFormat::Container { help::T_AES_GCM } else { help::T_PGP_SYM };
        let mut adv = div()
            .flex()
            .flex_col()
            .gap(px(s_3()))
            .pt(px(s_2()))
            .border_t_1()
            .border_color(rgb(line_soft()))
            .child(adv_label(ts("ui.adv.advanced")));
        // R04：弱组合提示（fast KDF + 短口令）只告知、不拦截
        if app.enc_format == EncFormat::Container && weak_kdf_pass_combo(app.kdf_idx, &app.pass.read(cx).value()) {
            adv = adv.child(tip_warn(ts("ui.adv.weak_combo")));
        }
        adv = adv.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap(px(s_3()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(s_1()))
                            .child(label_with_dot(ts("ui.label.sym_algo"), alg_term, cx))
                            .child(algo_group),
                    ),
            );
        if app.enc_format == EncFormat::Container {
            let mut kdf_items = Vec::new();
            for (i, name) in KDF_NAMES.iter().enumerate() {
                kdf_items.push(seg_item_at(format!("seg-kdf-{i}"), *name, app.kdf_idx == i, i + 1, KDF_NAMES.len()).on_click(cx.listener(
                    move |this, _: &ClickEvent, _w, cx| {
                        this.kdf_idx = i;
                        cx.notify();
                    },
                )));
            }
            let mut chunk_items = Vec::new();
            let chunk_choices = ["64 KB", "256 KB", "1 MB", "4 MB"];
            for (i, lab) in chunk_choices.into_iter().enumerate() {
                chunk_items.push(seg_item_at(format!("seg-chunk-{i}"), lab, app.chunk_idx == i, i + 1, chunk_choices.len()).on_click(
                    cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.chunk_idx = i;
                        cx.notify();
                    }),
                ));
            }
            adv = adv
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap(px(s_3()))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(s_1()))
                                .child(label_with_dot(ts("ui.settings.kdf"), help::T_KDF, cx))
                                .child(seg_track(kdf_items)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(s_1()))
                                .child(label_with_dot(ts("ui.settings.chunk"), help::T_CHUNK, cx))
                                .child(seg_track(chunk_items)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(
                            switch_row("adv-compress", "adv-compress", ts("ui.settings.compress"), app.compress).on_click(cx.listener(
                                |this, _: &ClickEvent, _w, cx| {
                                    this.compress = !this.compress;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(help_dot("q-compress", help::T_COMPRESS, cx)),
                )
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(kdf_desc(app.kdf_idx)))
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.adv.chunk_desc")))
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.adv.compress_desc")))
                .child(tip(ts("ui.settings.container_tip")));
        } else {
            adv = adv
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(
                            switch_row("adv-armor", "adv-armor", ts("ui.settings.armor"), app.armor).on_click(cx.listener(
                                |this, _: &ClickEvent, _w, cx| {
                                    this.armor = !this.armor;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(help_dot("q-armor", help::T_ARMOR, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(
                            switch_row("adv-pgpzip", "adv-pgpzip", ts("ui.settings.pgpzip"), app.pgp_compress).on_click(cx.listener(
                                |this, _: &ClickEvent, _w, cx| {
                                    this.pgp_compress = !this.pgp_compress;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(help_dot("q-pgpzip", help::T_COMPRESS, cx)),
                )
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.adv.pgp_note")))
                .child(tip(ts("ui.settings.pgp_tip")));
        }
        // R02/R09：高级区收尾动作——恢复加密默认值（二次确认）+ 完成（就地收起）
        adv = adv.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(s_2()))
                .child(btn_sm("btn-adv-reset", ts("ui.adv.reset"), BtnKind::Ghost).on_click(cx.listener(LfemApp::request_reset_params)))
                .child(btn_sm("btn-adv-done", ts("ui.adv.done"), BtnKind::Normal).on_click(cx.listener(LfemApp::toggle_adv))),
        );
        stack = stack.child(adv);
    }
    stack.child(hint_row)
}

fn params_decrypt(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(12.))
                .child(param_field(ts("ui.label.dec_pass"), app.dec_pass.clone(), 220., Some(("q-decpass", help::T_PRIVATE_KEY_PASS)), app.dec_cue, cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_1()
                        .min_w(px(340.))
                        .child(label_with_dot(ts("ui.label.privkey"), help::T_PRIVATE_KEY, cx))
                        .child(div().flex_1().min_w(px(200.)).child(app.dec_key.clone()))
                        .child(
                            btn_sm("btn-pick-deckey", ts("ui.pick"), BtnKind::Ghost)
                                .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.browse(Field::DecKey, w, cx))),
                        )
                        .child(help_dot("q-dec-auto", help::T_FORMAT, cx))
                        .child(div().flex_none().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.hint.dec_auto"))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .pt(px(2.))
                .child(icon(ic::INFO, 11., faint()))
                .child(
                    div()
                        .text_size(px(fs_xs()))
                        .text_color(rgb(muted()))
                        .child(ts("ui.hint.decrypt")),
                ),
        )
}

// ---------------------------------------------------------------------------
// 文件队列
// ---------------------------------------------------------------------------

fn status_colors(s: ItemStatus) -> (u32, u32) {
    match s {
        ItemStatus::Pending => (surface2(), muted()),
        ItemStatus::Running => (primary_soft(), primary()),
        ItemStatus::Done => (success_soft(), success()),
        ItemStatus::Failed => (error_soft(), error()),
        ItemStatus::Canceled => (warn_soft(), warn()),
    }
}

fn file_row(it: &FileItem, row_focus: &gpui::FocusHandle, ix: usize, total: usize, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let id = it.id;
    let selected = it.selected;
    let (sbg, sfg) = status_colors(it.status);
    let frac = it.progress.clamp(0.0, 1.0);
    let bar_color = match it.status {
        ItemStatus::Running => primary(),
        ItemStatus::Done => success(),
        ItemStatus::Failed => error(),
        _ => line_strong(),
    };
    let detail = it.detail();
    let detail_color = match it.status {
        ItemStatus::Failed => error(),
        ItemStatus::Canceled => warn(),
        _ => muted(),
    };
    let pct_txt = match it.status {
        ItemStatus::Pending => "—".to_string(),
        _ => format!("{:.0}%", frac * 100.0),
    };
    let right_txt = match it.status {
        ItemStatus::Running => fmt_rate(it.rate_bps),
        ItemStatus::Done => ts("ui.file.done").to_string(),
        ItemStatus::Failed => ts("ui.file.failed").to_string(),
        ItemStatus::Canceled => ts("ui.file.canceled").to_string(),
        ItemStatus::Pending => "—".to_string(),
    };
    let eta_txt = if it.status == ItemStatus::Running { fmt_eta(it.eta_secs) } else { "—".to_string() };

    // §7-2：行内常显主操作 + 可逆的「移除」，次要命令（复制 / 定位 / 源文件定位）走右键菜单
    let mut actions = div().flex().flex_row().items_center().justify_end().gap(px(2.)).w(px(166.)).flex_none();
    match it.status {
        ItemStatus::Running => {
            actions = actions.child(
                btn_sm(format!("act-cancel-{id}"), ts("ui.common.cancel"), BtnKind::Ghost).on_click(cx.listener(|this, e: &ClickEvent, w, cx| this.cancel_running(e, w, cx))),
            );
        }
        ItemStatus::Failed | ItemStatus::Canceled => {
            actions = actions.child(
                btn_sm(format!("act-retry-{id}"), ts("ui.file.retry"), BtnKind::Ghost).on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| this.retry_item(id, cx))),
            );
        }
        ItemStatus::Done => {
            if it.result_text.is_some() {
                actions = actions.child(
                    btn_sm(format!("act-view-{id}"), ts("ui.file.view"), BtnKind::Ghost).on_click(cx.listener(move |this, _: &ClickEvent, w, cx| this.view_result(id, w, cx))),
                );
            } else {
                actions = actions.child(
                    btn_sm(format!("act-reveal-{id}"), ts("ui.file.reveal"), BtnKind::Ghost).on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| this.reveal_item(id, cx))),
                );
            }
        }
        ItemStatus::Pending => {}
    }
    if it.status != ItemStatus::Running {
        actions = actions.child(
            btn_sm(format!("act-remove-{id}"), ts("ui.file.remove"), BtnKind::Ghost).on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| this.remove_item(id, cx))),
        );
    }

    // 文件类型图标（按识别类型给不同色块底）
    // kind 是词条 key（files.kind.*），按 key 分派图标，语言无关
    let kind = it.kind;
    let (kbg, kfg, kic) = if kind.contains("lfem") {
        (primary_soft(), primary(), ic::SHIELD)
    } else if kind.contains("pgp") || kind.contains("armor") || kind.contains("pem") {
        (accent_soft(), accent(), ic::KEY)
    } else {
        (surface3(), neutral(), ic::DOC)
    };

    // 状态药丸 + 运行中进度条（实时流光；减少动态时静止）
    let progress_label = t("ui.file.progress", &[("name", &it.name)]);
    let progress_el: AnyElement = if it.status == ItemStatus::Running {
        bar_live_a11y(SharedString::from(format!("live-{id}")), frac, 6., track(), bar_color, progress_label).into_any_element()
    } else {
        bar_a11y(SharedString::from(format!("bar-{id}")), frac, 6., track(), bar_color, progress_label).into_any_element()
    };
    let row_bg = if selected { selected_row() } else { surface() };

    div()
        .id(SharedString::from(format!("row-{id}")))
        .role(gpui::Role::Row)
        .aria_label(format!("{}，{}，{}", it.name, it.status.label(), pct_txt))
        .aria_description(detail.clone())
        .aria_selected(selected)
        .aria_position_in_set(ix + 1)
        .aria_size_of_set(total)
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(7.))
        .border_b_1()
        .border_color(rgb(line_soft()))
        .bg(rgb(row_bg))
        .hover(move |s| if selected { s } else { s.bg(rgb(hover())) })
        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, w, cx| {
            if let Some(h) = this.row_focus.borrow().get(ix).cloned() {
                w.focus(&h, cx);
            }
            this.open_file_menu(id, e.position.x.as_f32(), e.position.y.as_f32(), w, cx);
        }))
        .child(
            div()
                .id(SharedString::from(format!("chk-{id}")))
                .role(gpui::Role::CheckBox)
                .aria_label(if selected { t("ui.file.deselect", &[("name", &it.name)]) } else { t("ui.file.select", &[("name", &it.name)]) })
                .aria_toggled(if selected { gpui::Toggled::True } else { gpui::Toggled::False })
                // P1-8：每行勾选框挂稳定焦点句柄（`LfemApp::row_focus` 按下标复用，已设 `tab_stop(true)`），
                // Tab 停靠到该行时 `move_tab` 用下标把行滚进可视区（`scroll_to_item`）
                .track_focus(row_focus)
                .occlude()
                .rounded(px(r_tight()))
                .focus_visible(|s| s.shadow(ring()))
                .flex_none()
                .w(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if let Some(item) = this.files.iter_mut().find(|f| f.id == id) {
                        item.selected = !item.selected;
                    }
                    cx.notify();
                }))
                .child(checkbox(selected)),
        )
        .child(icon_tile(kic, 14., 30., r_sm(), kbg, kfg))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_size(px(fs_sm())).line_height(px(lh_sm())).font_weight(FontWeight::MEDIUM).text_color(rgb(text())).text_ellipsis().child(it.name.clone()))
                .child(div().text_size(px(fs_xs())).line_height(px(lh_xs())).text_color(rgb(detail_color)).text_ellipsis().child(detail)),
        )
        .child(div().w(px(70.)).flex_none().text_size(px(fs_xs())).text_color(rgb(muted())).child(human_bytes(it.size)))
        .child(div().w(px(70.)).flex_none().child(pill(it.status.label(), sbg, sfg)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(170.))
                .gap(px(4.))
                .child(progress_el)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_size(px(fs_xs()))
                        .text_color(rgb(muted()))
                        .child(pct_txt)
                        .child(right_txt),
                ),
        )
        .child(div().w(px(50.)).flex_none().text_size(px(fs_xs())).text_color(rgb(muted())).child(eta_txt))
        .child(actions)
}

/// 文件队列 / 拖拽区的最小高度：表单区展开到上限后，本区仍保底留在视口内（拖拽区不被挤出）；
/// 232 可完整容纳空态卡片 + 上下留白 + 悬停/无效状态提示行，不再被裁切。
const FILE_PANE_MIN_H: f32 = 232.;

pub fn render_file_pane(app: &LfemApp, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let total = app.files.len();
    let all_selected = total > 0 && app.files.iter().all(|f| f.selected);

    // 不挂 overflow_hidden：GPUI 的 ContentMask 无圆角，子节点背景会直角溢出圆角外；
    // 表头自己用 rounded_t 贴合顶部圆角，列表在 `rows` 内滚动裁剪。
    //
    // 拖放三态反馈（§3.1 + RUI2）：拖拽区不画框，底色与主面板一致（`surface()`）；
    // 悬停 / 无效拖入由状态提示行（空态卡片内 / 非空窄条）与主面板描边变色提示。
    // 队列区是唯一有效落点：`drag_over::<ExternalPaths>` 在系统文件拖拽悬停且命中本区时切描边颜色；
    // `app.drag_hover`（本容器挂 on_drag_move，Capture 阶段整窗收事件、按本区 bounds 判定）驱动提示。
    // 非空态提示浮在列表上方，不挤占行。
    let hovering = app.drag_hover.is_some();
    let invalid_hover = app.drag_hover.is_some_and(|h| !h.valid());
    let mut pane = div()
        .id("file-pane")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(FILE_PANE_MIN_H))
        .mx(px(20.))
        .mb(px(12.))
        .rounded(px(r_lg()))
        .border_2()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface()))
        .drag_over::<ExternalPaths>(move |s, _, _, _| {
            // RUI2：拖拽区不再画虚线框；悬停 / 无效只把主面板描边换成主色 / 警示色作为落点提示
            s.border_color(rgb(if invalid_hover { warn() } else { primary() }))
        })
        .on_drag_move::<ExternalPaths>(cx.listener(LfemApp::on_file_drag_move));

    // §7-4 撤销条：清空到空态时同样可见，不能因队列为空而消失
    let undo_bar: AnyElement = match app.undo_queue.as_ref() {
        Some(undo) => {
            let label = undo.label();
            div()
                .flex()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(s_2()))
                .px(px(12.))
                .py(px(4.))
                .bg(rgb(paper_warm()))
                .border_b_1()
                .border_color(rgb(line_soft()))
                .child(div().flex_1().min_w(px(0.)).text_size(px(fs_xs())).text_color(rgb(text())).child(label))
                .child(btn_sm("lnk-undo", ts("app.undo.action"), BtnKind::Ghost).on_click(cx.listener(LfemApp::undo_queue_action)))
                .into_any_element()
        }
        None => div().into_any_element(),
    };

    if total == 0 {
        // 空态（§7-5 精简 + §3.1 拖放三态 + RUI2）：底色继承主面板 `surface()`，去掉拖拽框（无虚线、无独立底色），
        // 文案与控件在主内容面板中左右居中；原有标题 / 说明（含 Ctrl+V）/ 添加按钮在所有状态下不变，
        // 悬停与无效拖入以额外一行居中状态提示（主色「松开以添加 N」/ 警示色「不支持该内容 · 原因」）呈现。
        // 按钮恒为 Normal（同屏主按钮只留「开始加密」）。
        let drop_feedback: Option<Div> = match app.drag_hover {
            Some(DragHover { reason: Some(k), .. }) => Some(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(ic::WARN, 12., warn()))
                    .child(
                        div()
                            .text_size(px(fs_xs()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(warn_dark()))
                            .child(format!("{} · {}", ts("ui.drop.invalid"), ts(k))),
                    ),
            ),
            Some(DragHover { count, reason: None }) => Some(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(ic::ADD, 12., primary()))
                    .child(
                        div()
                            .text_size(px(fs_xs()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(primary_dark()))
                            .child(t("ui.drop.hint", &[("n", &count.to_string())])),
                    ),
            ),
            None => None,
        };
        // RUI2：拖放区域在主内容面板中左右居中（文字与控件都居中），不再画拖拽框——
        // 无虚线边框、无独立底色；悬停 / 无效拖入仅由提示行（图标 + 文案，主色 / 警示色）表达。
        let mut card = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(s_2()))
            .w_full()
            .max_w(px(560.))
            .px(px(s_6()))
            .py(px(s_6()))
            .child(
                div()
                    .mt(px(2.))
                    .text_center()
                    .text_size(px(type_page_title()))
                    .line_height(px(type_page_title() + 4.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(text()))
                    .child(ts("ui.empty.title")),
            )
            .child(
                div()
                    .text_center()
                    .text_size(px(fs_sm()))
                    .line_height(px(lh_sm()))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(muted()))
                    .child(ts("ui.empty.desc")),
            );
        if let Some(fb) = drop_feedback {
            card = card.child(fb);
        }
        let card = card.child(
            btn_icon("btn-empty-add", ic::ADD, ts("ui.add_files"), BtnKind::Normal)
                .px(px(16.))
                .mt(px(s_1()))
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.pick_add_files(cx))),
        );
        let empty = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .px(px(24.))
            .py(px(24.))
            .child(card);
        return pane.child(undo_bar).child(empty);
    }

    // R05「队列非空」状态：保留虚线投放入口（窄条），随时可继续追加文件；
    // 默认文案不变，悬停 / 无效拖入时在同一行切换为主色「松开以添加 N」/ 警示色「不支持该内容 · 原因」。
    // RUI2：非空态拖放入口同样不画框（无虚线边框 / 无独立底色），只保留居中的一行图标 + 文案，
    // 悬停 / 无效拖入时在同行切换为主色「松开以添加 N」/ 警示色「不支持该内容 · 原因」。
    let compact_text: String = match app.drag_hover {
        Some(DragHover { reason: Some(k), .. }) => format!("{} · {}", ts("ui.drop.invalid"), ts(k)),
        Some(DragHover { count, reason: None }) => t("ui.drop.hint", &[("n", &count.to_string())]),
        None => ts("ui.drop.compact").to_string(),
    };
    let compact_drop = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(s_2()))
        .mx(px(12.))
        .mt(px(6.))
        .py(px(3.))
        .text_size(px(fs_xs()))
        .text_color(rgb(if invalid_hover { warn_dark() } else if hovering { primary_dark() } else { muted() }))
        .child(icon(if invalid_hover { ic::WARN } else { ic::ADD }, icon_sm(), if invalid_hover { warn() } else if hovering { primary() } else { muted() }))
        .child(compact_text);

    let head = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .rounded_t(px(r_lg()))
        .bg(rgb(surface2()))
        .border_b_1()
        .border_color(rgb(line_soft()))
        .text_size(px(fs_xs()))
        .line_height(px(lh_xs()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(muted()))
        .child(
            div()
                .id("chk-all")
                .role(gpui::Role::CheckBox)
                .aria_label(if all_selected { ts("ui.deselect_all") } else { ts("ui.select_all") })
                .aria_toggled(if all_selected { gpui::Toggled::True } else { gpui::Toggled::False })
                .tab_index(0)
                .occlude()
                .rounded(px(r_tight()))
                .focus_visible(|s| s.shadow(ring()))
                .flex_none()
                .w(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    let all = this.files.iter().all(|f| f.selected);
                    for f in this.files.iter_mut() {
                        f.selected = !all;
                    }
                    cx.notify();
                }))
                .child(checkbox(all_selected)),
        )
        .child(div().w(px(30.)).flex_none())
        .child(div().flex_1().min_w_0().child(ts("ui.col.name")))
        .child(div().w(px(70.)).flex_none().child(ts("ui.col.size")))
        .child(div().w(px(70.)).flex_none().child(ts("ui.col.status")))
        .child(div().w(px(170.)).flex_none().child(ts("ui.col.progress")))
        .child(div().w(px(50.)).flex_none().child("ETA"))
        .child(div().w(px(166.)).flex_none().child(ts("ui.col.actions")));

    // P1-8：每行勾选框的焦点句柄按下标复用（稳定跨帧）；首次按需创建并标为 Tab 停靠点
    let row_handles: Vec<gpui::FocusHandle> = {
        let mut hs = app.row_focus.borrow_mut();
        while hs.len() < total {
            hs.push(cx.focus_handle().tab_stop(true));
        }
        hs[..total].to_vec()
    };
    // R06：按状态筛选（实时更新，不改变实际文件队列）
    let visible: Vec<(usize, &FileItem)> = app
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| app.file_filter.matches(f.status))
        .collect();
    let visible_total = visible.len();
    let filter_items: Vec<Stateful<Div>> = (0..5)
        .map(|i| {
            let f = FileFilter::from_idx(i);
            seg_item_at(format!("seg-filter-{i}"), ts(f.key()), app.file_filter == f, i + 1, 5)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.file_filter = f;
                    cx.notify();
                }))
        })
        .collect();
    // P1-8：队列滚动容器挂 `file_scroll`，Tab 落到某行时 `move_tab` 用下标 `scroll_to_item` 滚入视口
    let mut rows = div()
        .id("file-rows")
        .role(Role::List)
        .aria_label(t("ui.queue.aria", &[("total", &(visible_total).to_string())]))
        .track_scroll(&app.file_scroll)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pb(px(6.));
    for (ix, (_, it)) in visible.iter().take(300).enumerate() {
        rows = rows.child(file_row(it, &row_handles[ix], ix, visible_total, cx));
    }
    if visible.len() > 300 {
        rows = rows.child(
            div()
                .px(px(16.))
                .py(px(8.))
                .text_size(px(fs_xs()))
                .text_color(rgb(muted()))
                .child(t("ui.queue.truncated", &[("rest", &(visible.len() - 300).to_string())])),
        );
    }

    // R11：本地命令统一用按钮形态（不再用蓝色文字链接），链接只留给外部跳转
    let quick = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(5.))
        .bg(rgb(surface()))
        .border_b_1()
        .border_color(rgb(line_soft()))
        .child(btn_sm("btn-select-all", ts("ui.select_all"), BtnKind::Ghost).on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.select_all(cx))))
        .child(btn_sm("btn-invert", ts("ui.invert"), BtnKind::Ghost).on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.invert_select(cx))))
        .child(btn_sm("btn-rm-done", ts("ui.remove_done"), BtnKind::Ghost).on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.remove_done(cx))))
        .child(seg_track(filter_items))
        .child(div().flex_1())
        .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.queue.hint")))
        .child(btn_sm("btn-clear", ts("ui.clear_list"), BtnKind::Ghost).on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.clear_files(cx))));

    pane = pane.child(compact_drop).child(head).child(quick).child(undo_bar).child(rows);
    // 非空态拖拽悬停：居中浮一枚提示胶囊（不挤占列表行；pointer 事件仍落在队列区，
    // 胶囊自身不 occlude、不挂监听，drop 照常派发到根节点）。
    if let Some(h) = app.drag_hover {
        let (label, fg, border) = match h.reason {
            Some(k) => (format!("{} · {}", ts("ui.drop.invalid"), ts(k)), warn_dark(), warn()),
            None => (t("ui.drop.hint", &[("n", &h.count.to_string())]), text(), primary_border()),
        };
        pane = pane.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_2()))
                        .px(px(s_6()))
                        .py(px(s_3()))
                        .rounded(px(r_lg()))
                        .bg(rgb(surface()))
                        .border_1()
                        .border_color(rgb(border))
                        .shadow(elev_surface())
                        .child(icon(if h.valid() { ic::ADD } else { ic::WARN }, icon_md(), border))
                        .child(semi(label, fs_md(), fg)),
                ),
        );
    }
    pane
}

// ---------------------------------------------------------------------------
// 状态栏
// ---------------------------------------------------------------------------

pub fn render_statusbar(app: &LfemApp, _cx: &mut Context<LfemApp>) -> Div {
    let (dot, text, busy) = if let Some(r) = &app.running {
        let extra = match r.total {
            Some(t) => format!("{}/{}", r.done.min(t), t),
            None => ts("ui.sb.running").to_string(),
        };
        (primary(), format!("{} · {extra}", r.title), true)
    } else {
        (success(), ts("ui.sb.ready").to_string(), false)
    };
    let selected = app.files.iter().filter(|f| f.selected).count();
    let ok = app.files.iter().filter(|f| f.status == ItemStatus::Done).count();
    let fail = app.files.iter().filter(|f| f.status == ItemStatus::Failed).count();
    let dot_el = div().flex_none().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(dot));
    // 循环动画只在确有长任务时挂载（busy）；空闲态是静态就绪点
    let dot_el = if busy {
        motion::breath_dot("sb-dot", dot_el).into_any_element()
    } else {
        dot_el.into_any_element()
    };
    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(14.))
        .h(px(26.))
        .px(px(14.))
        .bg(rgb(statusbar()))
        .border_t_1()
        .border_color(rgb(line()))
        .text_size(px(fs_xs()))
        .line_height(px(lh_xs()))
        .text_color(rgb(muted()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.))
                .child(dot_el)
                .child(text),
        )
        .child(div().flex_1())
        // R07：三段固定位置——左状态与进度 / 中过程信息 / 右本机运行信任说明（持续显示、颜色区分）
        .child(div().child(t("ui.sb.counts", &[("total", &app.files.len().to_string()), ("selected", &selected.to_string()), ("ok", &ok.to_string()), ("fail", &fail.to_string())])))
        .child(div().h(px(11.)).w(px(1.)).bg(rgb(line())))
        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(primary_dark())).child(ts("ui.sb.offline")))
}

// ---------------------------------------------------------------------------
// 弹窗：加密选项 / 生成密钥 / 查看密钥 / 密钥库 / 审计 / 操作日志 / 工具 / 结果 / 关于
// ---------------------------------------------------------------------------

pub fn render_modal(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    if let Some(m) = app.modal.as_ref() {
        return modal_layer(m, app, cx);
    }
    // 弹窗已关闭但还在 120ms 离场窗口里：画一份只淡出的幽灵（不再叠遮罩，避免遮罩闪一下）
    if let Some(ghost) = app.leaving_modal.as_ref() {
        let m = ghost.inner();
        let panel = modal_panel_for(m, app, cx);
        return div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(ghost.wrap_still("modal-ghost", panel));
    }
    div()
}

/// 弹窗整层：遮罩（180ms 淡入）+ 面板（180ms 只淡入、不位移）
fn modal_layer(m: &Modal, app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let panel = modal_panel_for(m, app, cx);
    // 每个模态独立动画键：切换弹窗时重新播放入场（只淡入）
    let key = match m {
        Modal::Settings => "modal-settings",
        Modal::Keygen => "modal-keygen",
        Modal::KeyInspect => "modal-keyinspect",
        Modal::Tool(_) => "modal-tool",
        Modal::About => "modal-about",
        Modal::License => "modal-license",
        Modal::Confirm(_) => "modal-confirm",
    };
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(motion::fade_in(
            "modal-scrim",
            div().absolute().top_0().left_0().size_full().bg(rgba(scrim())),
            dur_normal(),
        ))
        .child(motion::dialog_in(SharedString::from(format!("panel-{key}")), panel))
}

/// 按 `Modal` 取对应的面板元素（不带定位与遮罩；入场层与离场幽灵共用）
fn modal_panel_for(m: &Modal, app: &LfemApp, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let panel = match m {
        Modal::Settings => modal_settings(app, cx),
        Modal::Keygen => modal_keygen(app, cx),
        Modal::KeyInspect => modal_keyinspect(app, cx),
        Modal::Tool(k) => modal_tool(app, *k, cx),
        Modal::About => modal_about(app, cx),
        Modal::License => modal_license(cx),
        Modal::Confirm(c) => modal_confirm(&c.kind, cx),
    };
    // P1-8：弹窗层面板容器挂 `modal_focus`，`LfemApp::move_tab` 用它把 Tab / Shift+Tab 困在弹窗内
    // （`track_focus` 只注册焦点句柄，默认 `tab_stop=false`，不会给 Tab 序列多加一个停靠点）
    panel.track_focus(&app.modal_focus)
}

/// 带 ? 的标签字段（竖向：标签行 + 输入框）
fn term_field(label: &str, hint: &str, term: usize, input: Entity<TextInput>, cx: &mut Context<LfemApp>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .child(div().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(neutral())).child(label.to_string())).child(help_dot(format!("q-{label}"), term, cx))
                .child(div().flex_1().min_w_0().text_size(px(fs_xs())).text_color(rgb(muted())).text_ellipsis().child(hint.to_string())),
        )
        .child(input)
}

/// 带「浏览…」/「选择…」的路径字段
fn path_field(label: &str, hint: &str, input: Entity<TextInput>, f: Field, id: &'static str, cx: &mut Context<LfemApp>) -> Div {
    let control = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .w_full()
        .child(div().flex_1().min_w_0().child(input))
        .child(
            btn_sm(format!("browse-{id}"), ts("ui.pick"), BtnKind::Ghost)
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| this.browse(f, w, cx))),
        );
    field_el(label, hint, control)
}

/// 一行：左侧固定宽度标签（带 ?） + 右侧控件
fn labelled(label: &str, term: usize, control: Div, cx: &mut Context<LfemApp>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(div().w(px(100.)).flex_none().child(label_with_dot(label, term, cx)))
        .child(div().flex().flex_row().items_center().gap(px(8.)).flex_1().min_w_0().child(control))
}

/// R08/R09：设置弹窗只承载全局外观与语言偏好（重启沿用），
/// 加密任务参数已迁到加密页「高级加密参数」折叠区，两类生命周期在容器上彻底分开。
fn modal_settings(app: &LfemApp, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let body = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .w_full()
        .child(section_heading("sec-appearance", ic::SETTINGS, ts("ui.settings.appearance"), muted(), 2))
        .child(div().flex().flex_row().items_center().gap(px(6.)).child(
            switch_row("opt-reduce-motion", "opt-reduce-motion", ts("ui.settings.reduce_motion"), app.reduce_motion)
                .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                    this.reduce_motion = !this.reduce_motion;
                    this.preview_appearance(w, cx);
                })),
        ).child(help_dot("q-reduce-motion", help::T_FORMAT, cx)))
        .child(labelled(ts("ui.settings.theme"), help::T_FORMAT, appearance_theme_block(app, cx), cx))
        .child(labelled(ts("ui.settings.density"), help::T_FORMAT, appearance_density_block(app, cx), cx))
        .child(labelled(ts("ui.settings.language"), help::T_FORMAT, appearance_language_block(app, cx), cx))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.settings.scale")))
                .child(
                    seg_track(vec![
                        seg_item_at("seg-scale-90", "90%", app.scale_idx == 0, 1, 4).on_click(cx.listener(
                            |this, _: &ClickEvent, w, cx| {
                                this.scale_idx = 0;
                                this.preview_appearance(w, cx);
                            },
                        )),
                        seg_item_at("seg-scale-100", "100%", app.scale_idx == 1, 2, 4).on_click(cx.listener(
                            |this, _: &ClickEvent, w, cx| {
                                this.scale_idx = 1;
                                this.preview_appearance(w, cx);
                            },
                        )),
                        seg_item_at("seg-scale-110", "110%", app.scale_idx == 2, 3, 4).on_click(cx.listener(
                            |this, _: &ClickEvent, w, cx| {
                                this.scale_idx = 2;
                                this.preview_appearance(w, cx);
                            },
                        )),
                        seg_item_at("seg-scale-125", "125%", app.scale_idx == 3, 4, 4).on_click(cx.listener(
                            |this, _: &ClickEvent, w, cx| {
                                this.scale_idx = 3;
                                this.preview_appearance(w, cx);
                            },
                        )),
                    ]),
                ),
        )
        .child(foot_note(ts("ui.settings.scale_hint")))
        .child(foot_note(ts("ui.settings.foot")));
    let footer = foot(
        div(),
        vec![
            btn_sm("btn-settings-reset", ts("ui.settings.reset"), BtnKind::Ghost)
                .on_click(cx.listener(LfemApp::request_reset_appearance))
                .into_any_element(),
            btn_sm("btn-settings-cancel", ts("ui.common.cancel"), BtnKind::Normal)
                .on_click(cx.listener(LfemApp::settings_cancel))
                .into_any_element(),
            btn_sm("btn-settings-apply", ts("ui.settings.apply"), BtnKind::Action)
                .on_click(cx.listener(LfemApp::settings_apply))
                .into_any_element(),
        ],
    );
    panel_sized(dialog_w(), None, ic::SETTINGS, ts("ui.settings.title"), ts("ui.settings.sub"), body, Some(footer), Layer::Modal, cx)
}

/// 外观：亮色 / 暗色两档
fn appearance_theme_block(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    seg_track(vec![
        seg_item_at("seg-mode-0", ts("ui.theme.light"), app.dark_mode == 0, 1, 2).on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
            this.dark_mode = 0;
            this.preview_appearance(w, cx);
        })),
        seg_item_at("seg-mode-1", ts("ui.theme.dark"), app.dark_mode == 1, 2, 2).on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
            this.dark_mode = 1;
            this.preview_appearance(w, cx);
        })),
    ])
}

fn appearance_density_block(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    seg_track(vec![
        seg_item_at("seg-density-0", ts("ui.density.compact"), app.density_idx == 0, 1, 3).on_click(cx.listener(
            |this, _: &ClickEvent, w, cx| {
                this.density_idx = 0;
                this.preview_appearance(w, cx);
            },
        )),
        seg_item_at("seg-density-1", ts("ui.density.standard"), app.density_idx == 1, 2, 3).on_click(cx.listener(
            |this, _: &ClickEvent, w, cx| {
                this.density_idx = 1;
                this.preview_appearance(w, cx);
            },
        )),
        seg_item_at("seg-density-2", ts("ui.density.comfortable"), app.density_idx == 2, 3, 3).on_click(cx.listener(
            |this, _: &ClickEvent, w, cx| {
                this.density_idx = 2;
                this.preview_appearance(w, cx);
            },
        )),
    ])
}

/// 外观：界面语言三档（跟随系统 / 简体中文 / English；语言自称固定不随界面语言变化）
fn appearance_language_block(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    seg_track(vec![
        seg_item_at("seg-lang-0", ts("ui.settings.lang.system"), app.lang_idx == 0, 1, 3).on_click(cx.listener(
            |this, _: &ClickEvent, w, cx| {
                this.lang_idx = 0;
                this.preview_appearance(w, cx);
            },
        )),
        seg_item_at("seg-lang-1", Locale::ZhCn.native_name(), app.lang_idx == 1, 2, 3).on_click(cx.listener(
            |this, _: &ClickEvent, w, cx| {
                this.lang_idx = 1;
                this.preview_appearance(w, cx);
            },
        )),
        seg_item_at("seg-lang-2", Locale::EnUs.native_name(), app.lang_idx == 2, 3, 3).on_click(cx.listener(
            |this, _: &ClickEvent, w, cx| {
                this.lang_idx = 2;
                this.preview_appearance(w, cx);
            },
        )),
    ])
}

fn modal_keygen(app: &LfemApp, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let mut kind_items = Vec::new();
    let kind_choices = [(KeygenKind::OpenPgpRsa, ts("ui.kg.type_rsa")), (KeygenKind::EcdhP256, ts("ui.kg.type_ecdh"))];
    for (i, (k, lab)) in kind_choices.into_iter().enumerate() {
        kind_items.push(seg_item_at(format!("seg-kg-{i}"), lab, app.kg_kind == k, i + 1, kind_choices.len()).on_click(
            cx.listener(move |this, _: &ClickEvent, w, cx| this.set_keygen_kind(k, w, cx)),
        ));
    }
    let kinds = seg_track(kind_items);
    let mut body = div().flex().flex_col().gap(px(14.)).w_full();
    body = body.child(labelled(ts("ui.kg.kind"), help::T_KEYGEN, kinds, cx));
    match app.kg_kind {
        KeygenKind::OpenPgpRsa => {
            let mut bit_items = Vec::new();
            for (i, b) in KEY_BITS.iter().enumerate() {
                bit_items.push(seg_item_at(format!("seg-bits-{i}"), b.to_string(), app.bits_idx == i, i + 1, KEY_BITS.len()).on_click(cx.listener(
                    move |this, _: &ClickEvent, _w, cx| {
                        this.bits_idx = i;
                        cx.notify();
                    },
                )));
            }
            let bits = seg_track(bit_items);
            body = body
                .child(field(ts("ui.kg.uid"), ts("ui.kg.uid_hint"), app.uid.clone()))
                .child(labelled(ts("ui.kg.bits"), help::T_RSA_OAEP, bits, cx))
                .child(term_field(ts("ui.kg.pass"), ts("ui.kg.pass_hint"), help::T_PASSPHRASE, app.kg_pass.clone(), cx))
                .child(path_field(ts("ui.kg.pub_out"), ts("ui.kg.pub_hint_pgp"), app.kg_pub.clone(), Field::KgPub, "kg-pub", cx))
                .child(path_field(ts("ui.kg.sec_out"), ts("ui.kg.sec_hint_pgp"), app.kg_sec.clone(), Field::KgSec, "kg-sec", cx))
                .child(tip(ts("ui.kg.tip_rsa")));
        }
        KeygenKind::EcdhP256 => {
            body = body
                .child(tip(ts("ui.kg.tip_ecdh")))
                .child(path_field(ts("ui.kg.pub_out"), ts("ui.kg.pub_hint_pem"), app.kg_pub.clone(), Field::KgPub, "kg-pub", cx))
                .child(path_field(ts("ui.kg.sec_out"), ts("ui.kg.sec_hint_pem"), app.kg_sec.clone(), Field::KgSec, "kg-sec", cx));
        }
    }
    let body = body.child(foot_note(ts("ui.kg.foot")));
    let footer = Some(foot(
        div(),
        vec![
            btn("kg-cancel", ts("ui.common.cancel"), BtnKind::Normal).on_click(cx.listener(LfemApp::close_modal)).into_any_element(),
            btn("kg-run", ts("ui.kg.run"), BtnKind::Action).on_click(cx.listener(LfemApp::do_keygen)).into_any_element(),
        ],
    ));
    panel_sized(dialog_w_wide(), None, ic::KEY, ts("ui.kg.title"), ts("ui.kg.sub"), body, footer, Layer::Modal, cx)
}

fn modal_keyinspect(app: &LfemApp, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let mut body = div().flex().flex_col().gap(px(12.)).w_full();
    body = body
        .child(path_field(
            ts("ui.ki.file"),
            ts("ui.ki.file_hint"),
            app.ki_file.clone(),
            Field::KiFile,
            "ki-file",
            cx,
        ))
        .child(term_field(ts("ui.ki.pass"), ts("ui.ki.pass_hint"), help::T_PASSPHRASE, app.ki_pass.clone(), cx));
    if let Some(r) = &app.inspect_result {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(px(r_md()))
                .border_1()
                .border_color(rgb(line()))
                .bg(rgb(log_bg()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded_t(px(r_md()))
                        .border_b_1()
                        .border_color(rgb(log_border()))
                        .bg(rgb(log_head()))
                        .child(icon(ic::KEY, 11., log_title()))
                        .child(div().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(log_title())).child(ts("ui.ki.result"))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .p(px(12.))
                        .font_family(MONO_FONT)
                        .text_size(px(fs_xs()))
                        .text_color(rgb(log_text()))
                        .line_height(px(19.))
                        .child(lines(r)),
                ),
        );
    } else {
        body = body.child(tip(ts("ui.ki.tip")));
    }
    let body = body.child(foot_note(ts("ui.ki.foot")));
    let footer = Some(foot(
        div(),
        vec![btn("ki-run", ts("ui.ki.run"), BtnKind::Action).on_click(cx.listener(LfemApp::do_key_inspect)).into_any_element()],
    ));
    panel_sized(dialog_w_wide(), None, ic::SEARCH, ts("ui.ki.title"), ts("ui.ki.sub"), body, footer, Layer::Modal, cx)
}

// ---------------------------------------------------------------------------
// 主面板常驻视图（密钥库 / 审计 / 日志）：紧凑页头 + 可滚动数据区，不再用弹窗承载。
// 页壳与结果抽屉同规格：mx20 / mb12 / r_lg / line_soft 描边 / surface 底。
// ---------------------------------------------------------------------------

/// 主面板视图页头：小图标块 + 标题 + 一句说明（左对齐，无居中仪式头），右侧放工具按钮。
fn page_head(glyph: &'static str, title: &str, sub: &str, tools: Option<Div>) -> Div {
    let mut row = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .px(px(20.))
        .pt(px(14.))
        .pb(px(12.))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.))
                .h(px(28.))
                .rounded(px(r_md()))
                .bg(rgb(primary_soft()))
                .child(icon(glyph, 15., primary())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .id("page-head-title")
                        .role(Role::Heading)
                        .text_size(px(type_card_heading()))
                        .line_height(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(text()))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(fs_xs()))
                        .line_height(px(18.))
                        .text_color(rgb(muted()))
                        .text_ellipsis()
                        .child(sub.to_string()),
                ),
        );
    if let Some(t) = tools {
        row = row.child(t);
    }
    row
}

/// 主面板视图页壳：页头 + 可滚动主体（占满主内容面板剩余高度）。
fn page_shell(head: Div, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .mx(px(20.))
        .mb(px(12.))
        .rounded(px(r_lg()))
        .border_2()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface()))
        .child(head)
        .child(
            div()
                .id("page-body")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(20.))
                .pb(px(16.))
                .child(body),
        )
}

pub(crate) fn page_vault(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let locked = app.vault.as_ref().map(|v| v.is_locked()).unwrap_or(true);
    let (state_text, state_tone) = match &app.vault {
        None => (ts("ui.vault.state_none"), Tone::Neutral),
        Some(v) if v.is_locked() => (ts("ui.vault.state_locked"), Tone::Warn),
        Some(_) => (ts("ui.vault.state_unlocked"), Tone::Ok),
    };
    let id_txt = match &app.vault {
        Some(v) => t("ui.vault.id_gen", &[("id", v.vault_id()), ("gen", &v.generation().to_string())]),
        None => "—".to_string(),
    };
    let auto_txt = match &app.vault {
        None => "—".to_string(),
        Some(v) => match v.auto_lock_secs() {
            0 => ts("ui.vault.auto_off").to_string(),
            s => t("ui.vault.auto_secs", &[("s", &(s).to_string())]),
        },
    };
    let countdown = match (app.vault.as_ref().map(|v| v.is_locked()), app.lock_remaining()) {
        (Some(false), Some(rem)) => t("ui.vault.countdown", &[("rem", &mmss(rem))]),
        (Some(false), None) => ts("ui.vault.auto_locked_off").to_string(),
        (Some(true), _) => ts("ui.vault.locked_cleared").to_string(),
        _ => "—".to_string(),
    };
    let wraps_txt = match &app.vault {
        None => "—".to_string(),
        Some(v) => {
            let ws: Vec<String> = v
                .wraps()
                .iter()
                .map(|w| format!("{}[{}]{}", w.id, w.kind, w.label.as_ref().map(|l| format!(":{l}")).unwrap_or_default()))
                .collect();
            if ws.is_empty() {
                "—".to_string()
            } else {
                ws.join("  ")
            }
        }
    };

    let (st_bg, st_fg, st_ic) = match &app.vault {
        None => (surface3(), neutral(), ic::SHIELD),
        Some(v) if v.is_locked() => (warn_soft(), warn(), ic::LOCK),
        Some(_) => (success_soft(), success(), ic::UNLOCK),
    };
    let status = inset_panel()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .p(px(12.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(32.))
                        .h(px(32.))
                        .rounded(px(r_md()))
                        .bg(rgb(st_bg))
                        .child(icon(st_ic, 15., st_fg)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(soft_chip(state_text, state_tone))
                                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(id_txt))
                                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(t("ui.vault.auto_line", &[("auto_txt", &(auto_txt).to_string()), ("countdown", &(countdown).to_string())]))),
                        )
                        .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).text_ellipsis().child(app.vault_path.display().to_string())),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(icon(ic::KEY, 11., faint()))
                .child(div().flex_1().min_w(px(0.)).text_size(px(fs_xs())).text_color(rgb(muted())).child(t("ui.vault.wraps_line", &[("wraps_txt", &(wraps_txt).to_string())]))),
        );

    // 主口令框：解锁失败时一次性轻闪（`vault_fail_seq` 只在失败时递增；成功 / 关闭弹窗后不重播）
    let pass_box = div().flex_1().min_w(px(200.)).child(app.vault_pass.clone());
    let pass_box: AnyElement = if app.vault_fail_seq == 0 {
        pass_box.into_any_element()
    } else {
        motion::Slot::new("cue-vault", app.vault_fail_seq).cue(pass_box).into_any_element()
    };
    let unlock_row = div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(icon(ic::LOCK, 12., muted()))
                .child(pass_box)
                .child(
                    btn_icon("vault-unlock", if locked { ic::UNLOCK } else { ic::ACCEPT }, if locked { ts("ui.vault.unlock_create") } else { ts("ui.vault.unlocked") }, BtnKind::Action)
                        .on_click(cx.listener(LfemApp::vault_unlock_or_create)),
                )
                .child(btn_icon("vault-lock", ic::LOCK, ts("ui.vault.lock"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_lock))),
        )
        .when_some(app.vault_error.clone(), |s, err| {
            // §7-5：失败原因放在对应控件（解锁行）下方，紧邻主口令框
            s.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.))
                    .child(div().flex_none().pt(px(1.)).child(icon(ic::INFO, 11., error())))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(fs_xs())).line_height(px(18.)).text_color(rgb(error())).child(err)),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    check_item("vault-os-kek", ts("ui.vault.os_kek_unlock"), app.use_os_kek).on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.use_os_kek = !this.use_os_kek;
                        cx.notify();
                    })),
                ),
        );

    let keys = app.vault.as_ref().map(|v| v.keys()).unwrap_or_default();
    let sel_txt = app
        .vault_sel
        .as_ref()
        .and_then(|id| keys.iter().find(|k| &k.id == id).map(|k| format!("{} · {}", k.id, k.name)))
        .unwrap_or_else(|| ts("ui.vault.sel_none").to_string());

    let keybar = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.))
        .child(div().w(px(190.)).flex_none().child(app.key_name.clone()))
        .child(btn_sm("vault-add-key", ts("ui.vault.add_key"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_add_key)))
        .child(btn_sm("vault-rotate", ts("ui.vault.rotate"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_rotate)))
        .child(btn_sm("vault-revoke", ts("ui.vault.revoke"), BtnKind::Danger).on_click(cx.listener(LfemApp::vault_revoke)))
        .child(btn_sm("vault-export", ts("ui.vault.export"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_export)));

    let mut list = div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .w_full()
        .rounded(px(r_lg()))
        .border_1()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface()));
    list = list.child(
        div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(7.))
            .rounded_t(px(r_lg()))
            .bg(rgb(surface3()))
            .border_b_1()
            .border_color(rgb(line_soft()))
            .text_size(px(fs_xs()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(muted()))
            .child(div().w(px(132.)).flex_none().child(ts("ui.vault.col_id")))
            .child(div().flex_1().child(ts("ui.vault.col_name")))
            .child(div().w(px(84.)).flex_none().child(ts("ui.vault.col_kind")))
            .child(div().w(px(76.)).flex_none().child(ts("ui.vault.col_status")))
            .child(div().w(px(110.)).flex_none().child(ts("ui.vault.col_updated"))),
    );
    if keys.is_empty() {
        let hint = if app.vault.is_none() {
            ts("ui.vault.empty_none")
        } else if locked {
            ts("ui.vault.empty_locked")
        } else {
            ts("ui.vault.empty_unlocked")
        };
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(20.))
                .text_size(px(fs_sm()))
                .text_color(rgb(muted()))
                .child(icon(ic::KEY, 14., faint()))
                .child(hint),
        );
    } else {
        let total_keys = keys.len();
        let key_handles: Vec<gpui::FocusHandle> = {
            let mut hs = app.vault_row_focus.borrow_mut();
            while hs.len() < total_keys {
                hs.push(cx.focus_handle().tab_stop(true));
            }
            hs[..total_keys].to_vec()
        };
        for (ki, k) in keys.iter().enumerate() {
            let selected = app.vault_sel.as_deref() == Some(k.id.as_str());
            let id_for_click = k.id.clone();
            let (sbg, sfg) = match k.status.as_str() {
                "active" => (success_soft(), success()),
                "rotated" => (warn_soft(), warn()),
                _ => (error_soft(), error()),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("vk-{}", k.id)))
                    .role(gpui::Role::Row)
                    .aria_label(t("ui.vault.row_aria", &[("id", &k.id), ("name", &k.name), ("status", &k.status)]))
                    .aria_description(t("ui.vault.row_desc", &[("kind", &k.kind), ("updated", &short_time(k.updated))]))
                    .aria_selected(selected)
                    .aria_position_in_set(ki + 1)
                    .aria_size_of_set(total_keys)
                    .track_focus(&key_handles[ki])
                    .occlude()
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .mx(px(4.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(r_sm()))
                    .border_1()
                    .border_color(rgb(if selected { primary() } else { surface() }))
                    .bg(rgb(if selected { selected_row() } else { surface() }))
                    .cursor_pointer()
                    // 选中态常显：hover 不覆盖选中行的底 / 描边（§7-1）
                    .hover(move |s| if selected { s } else { s.bg(rgb(hover())).border_color(rgb(primary_border())) })
                    .focus_visible(|s| s.shadow(ring()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.vault_sel = Some(id_for_click.clone());
                        cx.notify();
                    }))
                    .child(div().w(px(132.)).flex_none().font_family(MONO_FONT).text_size(px(fs_xs())).text_color(rgb(muted())).child(k.id.clone()))
                    .child(div().flex_1().min_w_0().text_size(px(fs_sm())).text_color(rgb(text())).text_ellipsis().child(k.name.clone()))
                    .child(div().w(px(84.)).flex_none().text_size(px(fs_xs())).text_color(rgb(muted())).child(k.kind.clone()))
                    .child(div().w(px(76.)).flex_none().child(pill(k.status.clone(), sbg, sfg)))
                    .child(div().w(px(110.)).flex_none().text_size(px(fs_xs())).text_color(rgb(muted())).child(short_time(k.updated))),
            );
        }
    }

    let tools_row = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.))
        .child(btn_sm("vault-add-kek", ts("ui.vault.add_kek"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_add_os_kek)))
        .child(btn_sm("vault-autolock", ts("ui.vault.cycle_autolock"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_cycle_autolock)))
        .child(btn_sm("vault-anchor", ts("ui.vault.anchor"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_anchor)))
        .child(btn_sm("vault-reload", ts("ui.vault.reload"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_reload)))
        .child(div().flex().flex_row().items_center().gap(px(5.)).child(help_dot("q-vault", help::T_VAULT, cx)));

    // 硬件密钥（WebAuthn）区块：注册（PRF→KEK→webauthn-prf 封套）/ 断言解锁 / 移除
    let wa_status_txt = ws::status_line(&app.wa_status).0;
    let wa_status_ok = app.wa_status.api_version > 0 && app.wa_status.platform_uv_available;
    let wa_cred_txt = match &app.wa_cred {
        None => ts("ui.vault.wa_none").to_string(),
        Some(r) => t("ui.vault.wa_bound", &[
            ("fp", &r.fingerprint()),
            ("cnt", &r.sign_count.to_string()),
            ("prf", if r.prf_enabled { ts("ui.vault.wa_enabled") } else { ts("ui.vault.wa_not_returned") }),
            ("api", &r.api_version.to_string()),
        ]),
    };
    let wa_wrap_ok = app
        .vault
        .as_ref()
        .map(|v| v.wraps().iter().any(|w| w.label.as_deref() == Some(ws::WRAP_LABEL)))
        .unwrap_or(false);
    let wa_busy = app.wa_busy.is_some();
    let mut wa_row = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.))
        .child(btn_sm("vault-webauthn-register", ts("ui.vault.wa_register"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_webauthn_register)))
        .child(btn_sm("vault-webauthn-unlock", ts("ui.vault.wa_unlock"), BtnKind::Normal).on_click(cx.listener(LfemApp::vault_webauthn_unlock)))
        .child(btn_sm("vault-webauthn-remove", ts("ui.vault.wa_remove"), BtnKind::Danger).on_click(cx.listener(LfemApp::vault_webauthn_remove)))
        .child(div().flex().flex_row().items_center().gap(px(5.)).child(help_dot("q-vault-webauthn", help::T_WEBAUTHN, cx)));
    if wa_busy {
        wa_row = wa_row.child(soft_chip(app.wa_busy.unwrap_or(ts("ui.vault.wa_busy")), Tone::Warn));
    } else if wa_wrap_ok && app.wa_cred.is_some() {
        wa_row = wa_row.child(soft_chip(ts("ui.vault.wa_enabled"), Tone::Ok));
    }
    let wa_card = inset_panel()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .p(px(12.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(icon_tile(ic::CHECK_SHIELD, 15., 30., r_md(), accent_soft(), accent()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .min_w(px(0.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(semi(ts("ui.vault.wa_title"), fs_sm(), text()))
                                .child(soft_chip(if wa_status_ok { ts("ui.vault.wa_ok") } else { ts("ui.vault.wa_bad") }, if wa_status_ok { Tone::Ok } else { Tone::Warn })),
                        )
                        .child(tx(wa_cred_txt, fs_xs(), muted())),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(icon(ic::INFO, 11., if wa_status_ok { faint() } else { warn() }))
                .child(div().flex_1().min_w(px(0.)).text_size(px(fs_xs())).text_color(rgb(if wa_status_ok { muted() } else { warn() })).child(wa_status_txt)),
        )
        .child(wa_row);
    let wa_card = match &app.wa_msg {
        Some((true, m)) => wa_card.child(tx(m.clone(), fs_xs(), success())),
        Some((false, m)) => wa_card.child(tx(m.clone(), fs_xs(), error())),
        None => wa_card,
    };

    let body = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .w_full()
        .child(status)
        .child(unlock_row)
        .child(tip(ts("ui.vault.tip")))
        .child(wa_card)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .pt(px(2.))
                .child(icon(ic::KEY, 12., primary()))
                .child(semi(ts("ui.vault.keys_heading"), fs_sm(), text()))
                .child(help_dot("q-vault-keys", help::T_AUTOLOCK, cx))
                .child(tx(t("ui.vault.selected", &[("sel", &sel_txt)]), fs_xs(), muted())),
        )
        .child(keybar)
        .child(list)
        .child(tools_row);

    let body = body.child(foot_note(ts("ui.vault.foot")));
    let head = page_head(ic::SHIELD, ts("ui.vault.title"), ts("ui.vault.sub"), None);
    page_shell(head, body)
}

pub(crate) fn page_audit(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let head_txt = if app.audit_head.is_empty() {
        "—".to_string()
    } else {
        format!("{}…", &app.audit_head[..16.min(app.audit_head.len())])
    };
    let mut list = div()
        .id("audit-list")
        .role(Role::List)
        .aria_label(t("ui.audit.list_aria", &[("n", &app.audit_entries.len().to_string())]))
        .flex()
        .flex_col()
        .gap(px(2.))
        .w_full()
        .rounded(px(r_lg()))
        .border_1()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface()));
    list = list.child(
        div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(7.))
            .rounded_t(px(r_lg()))
            .bg(rgb(surface3()))
            .border_b_1()
            .border_color(rgb(line_soft()))
            .text_size(px(fs_xs()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(muted()))
            .child(div().w(px(44.)).flex_none().child("#"))
            .child(div().w(px(92.)).flex_none().child(ts("ui.audit.col_time")))
            .child(div().w(px(156.)).flex_none().child(ts("ui.audit.col_event")))
            .child(div().w(px(64.)).flex_none().child(ts("ui.audit.col_actor")))
            .child(div().w(px(120.)).flex_none().child(ts("ui.audit.col_hash")))
            .child(div().flex_1().child(ts("ui.audit.col_details"))),
    );
    if app.audit_entries.is_empty() {
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(24.))
                .text_size(px(fs_sm()))
                .text_color(rgb(muted()))
                .child(icon(ic::PAGE_LIST, 14., faint()))
                .child(ts("ui.audit.empty")),
        );
    } else {
        let audit_total = app.audit_entries.len();
        for (ai, e) in app.audit_entries.iter().rev().take(200).enumerate() {
            let h: String = e.hash.chars().take(16).collect();
            let details_txt = if e.details.is_null() {
                String::new()
            } else {
                e.details.to_string()
            };
            let actor_txt = e.actor.clone().unwrap_or_else(|| "-".into());
            let audit_label = if details_txt.is_empty() {
                format!("#{}，{}，{}，{}", e.seq, short_time(e.time), e.event, actor_txt)
            } else {
                format!("#{}，{}，{}，{}，{}", e.seq, short_time(e.time), e.event, actor_txt, details_txt)
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("audit-{}", e.seq)))
                    .role(Role::Row)
                    .aria_label(audit_label)
                    .aria_position_in_set(audit_total - ai)
                    .aria_size_of_set(audit_total)
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .mx(px(4.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(r_sm()))
                    .bg(rgb(if e.seq % 2 == 0 { surface2() } else { surface() }))
                    .text_size(px(fs_xs()))
                    .child(div().w(px(44.)).flex_none().font_family(MONO_FONT).text_color(rgb(faint())).child(format!("#{}", e.seq)))
                    .child(div().w(px(92.)).flex_none().text_color(rgb(muted())).child(short_time(e.time)))
                    .child(div().w(px(156.)).flex_none().font_weight(FontWeight::MEDIUM).text_color(rgb(primary())).text_ellipsis().child(e.event.clone()))
                    .child(div().w(px(64.)).flex_none().text_color(rgb(muted())).child(e.actor.clone().unwrap_or_else(|| "-".into())))
                    .child(
                        div()
                            .w(px(120.))
                            .flex_none()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(checkbox_radius()))
                            .bg(rgb(surface3()))
                            .font_family(MONO_FONT)
                            .text_color(rgb(muted()))
                            .child(format!("{h}…")),
                    )
                    .child(div().flex_1().min_w_0().font_family(MONO_FONT).text_color(rgb(muted())).text_ellipsis().child(details_txt)),
            );
        }
    }
    let body = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .w_full()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(icon(ic::SHIELD, 12., primary()))
                .child(help_dot("q-audit", help::T_AUDIT, cx))
                .child(tx(t("ui.audit.summary", &[("n", &app.audit_entries.len().to_string()), ("head", &head_txt)]), fs_xs(), muted())),
        )
        .child(list);
    let body = body.child(foot_note(ts("ui.audit.foot")));
    // 工具行从弹窗底栏迁到页头右侧：刷新（Normal）+ 校验（Action，本页唯一主按钮）
    let tools = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(btn_icon("audit-refresh", ic::REFRESH, ts("ui.audit.refresh"), BtnKind::Normal).on_click(cx.listener(LfemApp::do_audit_refresh)))
        .child(btn_icon("audit-verify", ic::CHECK_SHIELD, ts("ui.audit.verify"), BtnKind::Action).on_click(cx.listener(LfemApp::do_audit_verify)));
    let head = page_head(ic::CHECK_SHIELD, ts("ui.audit.title"), ts("ui.audit.sub"), Some(tools));
    page_shell(head, body)
}

pub(crate) fn page_log(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    let shown: Vec<&crate::app::LogEntry> = app.log.iter().rev().filter(|e| app.log_filter.matches(e.level)).take(400).collect();
    let mut body = div().flex().flex_col().gap(px(10.)).w_full();
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                btn_sm("log-filter", t("ui.log.filter", &[("label", app.log_filter.label())]), BtnKind::Normal).on_click(cx.listener(
                    |this, _: &ClickEvent, _w, cx| {
                        this.log_filter = this.log_filter.next();
                        cx.notify();
                    },
                )),
            )
            .child(help_dot("q-log", help::T_LOG, cx))
            .child(tx(t("ui.log.summary", &[("total", &app.log.len().to_string()), ("shown", &shown.len().to_string())]), fs_xs(), muted())),
    );
    let mut list = div()
        .id("log-list")
        .role(Role::List)
        .aria_label(t("ui.log.list_aria", &[("n", &shown.len().to_string())]))
        .flex()
        .flex_col()
        .gap(px(1.))
        .w_full()
        .p(px(12.))
        .rounded(px(r_md()))
        .border_1()
        .border_color(rgb(log_border()))
        .bg(rgb(log_bg()));
    if shown.is_empty() {
        list = list.child(div().text_size(px(fs_xs())).text_color(rgb(log_dim())).child(ts("ui.log.empty")));
    } else {
        let log_total = shown.len();
        for (li, e) in shown.iter().enumerate() {
            let (dot, text_c, lv) = match e.level {
                Level::Info => (log_title(), log_info_text(), ts("ui.log.lv_info")),
                Level::Ok => (log_ok(), log_ok_text(), ts("ui.log.lv_ok")),
                Level::Warn => (log_warn(), log_warn_text(), ts("ui.log.lv_warn")),
                Level::Err => (log_err(), log_err_text(), ts("ui.log.lv_err")),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("log-{li}")))
                    .role(Role::Row)
                    .aria_label(format!("{}，{}，{}", e.time, lv, e.text))
                    .aria_position_in_set(li + 1)
                    .aria_size_of_set(log_total)
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.))
                    .font_family(MONO_FONT)
                    .text_size(px(fs_xs()))
                    .line_height(px(19.))
                    .child(div().flex_none().mt(px(7.)).w(px(6.)).h(px(6.)).rounded_full().bg(rgb(dot)))
                    .child(div().flex_none().text_color(rgb(log_dim())).child(e.time.clone()))
                    .child(div().flex_1().min_w_0().text_color(rgb(text_c)).child(e.text.clone())),
            );
        }
    }
    body = body.child(list);
    let body = body.child(foot_note(ts("ui.log.foot")));
    // 工具行迁到页头右侧：导出（Normal）+ 清空（Danger，走与菜单一致的确认路径，不直接执行）
    let tools = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(
            btn_icon("log-export", ic::SAVE, ts("ui.log.export"), BtnKind::Normal)
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| { this.export_log(); cx.notify(); })),
        )
        .child(
            btn("log-clear", ts("ui.log.clear"), BtnKind::Danger)
                .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.request_clear_log(w, cx))),
        );
    let head = page_head(ic::SCROLL_TEXT, ts("ui.log.title"), ts("ui.log.sub"), Some(tools));
    page_shell(head, body)
}

fn modal_tool(app: &LfemApp, kind: ToolKind, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let mut body = div().flex().flex_col().gap(px(12.)).w_full();
    let (file_label, file_hint) = match kind {
        ToolKind::Check | ToolKind::Inspect => (ts("ui.tool.file_container"), ts("ui.tool.file_container_hint")),
        ToolKind::Sign => (ts("ui.tool.file_sign"), ts("ui.tool.file_sign_hint")),
        ToolKind::Verify => (ts("ui.tool.file_sign"), ts("ui.tool.file_verify_hint")),
        ToolKind::Hash => (ts("ui.tool.file_sign"), ts("ui.tool.file_hash_hint")),
        ToolKind::Merkle => (ts("ui.tool.file_sign"), ts("ui.tool.file_merkle_hint")),
    };
    body = body.child(path_field(file_label, file_hint, app.t_file.clone(), Field::TFile, "tool-file", cx));
    match kind {
        ToolKind::Sign => {
            body = body
                .child(path_field(ts("ui.tool.sign_key"), ts("ui.tool.sign_key_hint"), app.t_key.clone(), Field::TKey, "tool-key", cx))
                .child(term_field(ts("ui.tool.pass"), ts("ui.tool.pass_hint"), help::T_PRIVATE_KEY_PASS, app.t_pass.clone(), cx))
                .child(tip(ts("ui.tool.tip_sign")));
        }
        ToolKind::Verify => {
            body = body
                .child(path_field(ts("ui.tool.verify_key"), ts("ui.tool.verify_key_hint"), app.t_key.clone(), Field::TKey, "tool-key", cx))
                .child(path_field(ts("ui.tool.verify_sig"), ts("ui.tool.verify_sig_hint"), app.t_sig.clone(), Field::TSig, "tool-sig", cx))
                .child(tip(ts("ui.tool.tip_verify")));
        }
        ToolKind::Hash => {
            body = body.child(tip(ts("ui.tool.tip_hash")));
        }
        ToolKind::Merkle => {
            body = body
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(12.))
                        .child(param_field(ts("ui.tool.leaf"), app.t_leaf.clone(), 130., Some(("q-leaf", help::T_MERKLE)), 0, cx))
                        .child(param_field(ts("ui.tool.witness"), app.t_witness.clone(), 130., None, 0, cx)),
                )
                .child(tip(ts("ui.tool.tip_merkle")));
        }
        ToolKind::Check => {
            body = body
                .child(term_field(ts("ui.tool.check_pass"), ts("ui.tool.check_pass_hint"), help::T_CHECK, app.t_pass.clone(), cx))
                .child(tip(ts("ui.tool.tip_check")));
        }
        ToolKind::Inspect => {
            body = body.child(tip(ts("ui.tool.tip_inspect")));
        }
    }
    let body = body.child(foot_note(ts("ui.tool.foot")));
    let footer = Some(foot(
        div(),
        vec![
            btn_icon("tool-run", ic::PLAY, ts("ui.tool.run"), BtnKind::Action)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| this.run_tool(kind, cx)))
                .into_any_element(),
        ],
    ));
    panel_sized(dialog_w_wide(), None, tool_glyph(kind), kind.title(), kind.subtitle(), body, footer, Layer::Modal, cx)
}

fn tool_glyph(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Sign | ToolKind::Verify => ic::KEY,
        ToolKind::Hash | ToolKind::Merkle => ic::CHECK_SHIELD,
        ToolKind::Check => ic::SHIELD,
        ToolKind::Inspect => ic::PAGE_LIST,
    }
}

/// 不可逆操作确认弹窗（§7-4）：标题 / 后果 / 按钮动词都指名具体对象，不写「确定吗」
fn modal_confirm(kind: &crate::app::ConfirmKind, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let body = div()
        .flex()
        .flex_col()
        .gap(px(s_3()))
        .w_full()
        .child(div().text_size(px(fs_sm())).line_height(px(lh_sm())).text_color(rgb(text())).child(kind.body()));
    let footer = Some(foot(
        div(),
        vec![
            btn("cfm-cancel", ts("ui.common.cancel"), BtnKind::Normal).on_click(cx.listener(LfemApp::close_modal)).into_any_element(),
            btn("cfm-run", kind.action(), BtnKind::Danger).on_click(cx.listener(LfemApp::confirm_execute)).into_any_element(),
        ],
    ));
    panel_sized(dialog_w(), None, ic::WARN, kind.title(), kind.sub(), body, footer, Layer::Modal, cx)
}

/// RUI6：关于页「更新」行——状态说明 + 「获取更新」按钮（仅此按钮触发联网查询 GitHub Releases），
/// 发现新版本时追加「查看 Release」按钮（打开 Release 页面）。
fn about_update_row(app: &LfemApp, cx: &mut Context<LfemApp>) -> Div {
    use crate::app::{UpdateFail, UpdateState};
    let version = env!("CARGO_PKG_VERSION");
    let (text, tone) = match &app.about_update {
        UpdateState::Idle => (ts("ui.about.update_idle").to_string(), muted()),
        UpdateState::Checking => (ts("ui.about.update_checking").to_string(), muted()),
        UpdateState::UpToDate { tag } => (t("ui.about.update_latest", &[("tag", tag)]), success()),
        UpdateState::Available { tag, .. } => (
            t("ui.about.update_available", &[("tag", tag), ("version", version)]),
            primary(),
        ),
        UpdateState::Failed { kind, detail } => {
            let txt = match kind {
                UpdateFail::Auth => t("ui.about.update_failed_auth", &[("detail", detail)]),
                UpdateFail::Parse => t("ui.about.update_failed_parse", &[("detail", detail)]),
                UpdateFail::Other => t("ui.about.update_failed", &[("detail", detail)]),
            };
            (txt, error())
        }
    };
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .w_full()
        .py(px(5.))
        .border_b_1()
        .border_color(rgb(line_soft()))
        .child(
            div()
                .flex_none()
                .w(px(84.))
                .text_size(px(fs_xs()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(primary()))
                .child(ts("ui.about.update_label")),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(fs_xs()))
                .text_color(rgb(tone))
                .line_height(px(20.))
                .child(text),
        );
    if matches!(app.about_update, UpdateState::Available { .. }) {
        row = row.child(
            btn_sm("btn-about-release", ts("ui.about.update_view"), BtnKind::Normal)
                .on_click(cx.listener(LfemApp::about_open_release)),
        );
    }
    row.child(
        btn_sm("btn-about-update", ts("ui.about.update_btn"), BtnKind::Normal)
            .on_click(cx.listener(LfemApp::about_check_update)),
    )
}

/// R10：关于页重排——上半部两列字段（项目地址可点击跳转），下半部长段算法说明默认收进折叠区，
/// 底部三项操作：打开项目主页 / 复制版本信息 / 查看许可证全文。
fn modal_about(app: &LfemApp, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let version = env!("CARGO_PKG_VERSION");
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(9.))
        .w_full()
        .child(about_row(ts("ui.about.app_label"), ts("ui.about.app_value")))
        .child(about_row(ts("ui.about.ver_label"), &t("ui.about.ver_value", &[("version", &(version).to_string())])))
        .child(about_update_row(app, cx))
        .child(about_row(ts("ui.about.license_label"), ts("ui.about.license_value")))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.))
                .w_full()
                .py(px(5.))
                .border_b_1()
                .border_color(rgb(line_soft()))
                .child(
                    div().flex_none().w(px(84.)).text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.about.home_label")),
                )
                .child(link("lnk-about-home", ts("ui.about.github_value"), false).on_click(cx.listener(LfemApp::about_open_home))),
        )
        .child(about_row(ts("ui.about.ui_label"), ts("ui.about.ui_value")))
        .child(
            btn_icon(
                "btn-about-details",
                if app.about_details_open { ic::CHEV_UP } else { ic::CHEV_DOWN },
                ts("ui.about.details"),
                BtnKind::Ghost,
            )
            .on_click(cx.listener(LfemApp::toggle_about_details)),
        );
    if app.about_details_open {
        body = body
            .child(about_row(ts("ui.about.sym_label"), ts("ui.about.sym_value")))
            .child(about_row(ts("ui.about.asym_label"), ts("ui.about.asym_value")))
            .child(about_row(ts("ui.about.hybrid_label"), ts("ui.about.hybrid_value")))
            .child(about_row(ts("ui.about.integrity_label"), ts("ui.about.integrity_value")))
            .child(about_row(ts("ui.about.trust_label"), ts("ui.about.trust_value")))
            .child(about_row(ts("ui.about.privacy_label"), ts("ui.about.privacy_value")))
            .child(about_row(ts("ui.about.oss_label"), ts("ui.about.oss_value")))
            .child(about_row(ts("ui.about.icon_label"), ts("ui.about.icon_value")))
            .child(foot_note(ts("ui.about.foot")));
    }
    let footer = foot(
        div(),
        vec![
            btn_icon("btn-about-home", ic::EXTERNAL, ts("ui.about.open_home"), BtnKind::Normal)
                .on_click(cx.listener(LfemApp::about_open_home))
                .into_any_element(),
            btn_sm("btn-about-copy", ts("ui.about.copy_ver"), BtnKind::Normal)
                .on_click(cx.listener(LfemApp::about_copy_ver))
                .into_any_element(),
            btn_sm("btn-about-license", ts("ui.about.license_full"), BtnKind::Normal)
                .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.open_modal(Modal::License, w, cx)))
                .into_any_element(),
        ],
    );
    panel_sized(dialog_w_wide(), None, ic::INFO, ts("ui.about.title"), ts("ui.about.sub"), body, Some(footer), Layer::Modal, cx)
}

/// R10：MIT 许可证全文（只读参考信息，不占用关于主页面）
fn modal_license(cx: &mut Context<LfemApp>) -> Stateful<Div> {
    const MIT: &str = "MIT License\n\nCopyright (c) 2026 LFEM contributors\n\nPermission is hereby granted, free of charge, to any person obtaining a copy\nof this software and associated documentation files (the \"Software\"), to deal\nin the Software without restriction, including without limitation the rights\nto use, copy, modify, merge, publish, distribute, sublicense, and/or sell\ncopies of the Software, and to permit persons to whom the Software is\nfurnished to do so, subject to the following conditions:\n\nThe above copyright notice and this permission notice shall be included in all\ncopies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\nIMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,\nFITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE\nAUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER\nLIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,\nOUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE\nSOFTWARE.\n";
    let body = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w_full()
        .child(lines(MIT))
        .child(foot_note(ts("ui.about.license_value")));
    panel_sized(dialog_w_wide(), None, ic::PAGE, ts("ui.about.license.title"), ts("ui.about.license_value"), body, None, Layer::Modal, cx)
}

// ---------------------------------------------------------------------------
// 首次启动引导浮层（P1：1 屏「选择加密方式 + 一句话本地承诺」；只首次自动显示，关闭后写标记，可随时在「帮助 → 快速上手…」重看）
// ---------------------------------------------------------------------------

/// 引导里的「方式」示意分段（不可交互的静态 mock：选中段墨色实底，与真实分段控件同构）
fn guide_mock_seg(labels: &[&str], active: usize) -> Div {
    let mut g = div().flex().flex_row().items_center().gap(px(2.)).p(px(2.)).rounded(px(r_md())).bg(rgb(surface3()));
    for (i, l) in labels.iter().enumerate() {
        let on = i == active;
        g = g.child(
            div()
                .flex_none()
                .px(px(9.))
                .py(px(3.))
                .rounded(px(r_sm()))
                .bg(rgb(if on { action() } else { surface3() }))
                .text_color(rgb(if on { on_action() } else { neutral() }))
                .text_size(px(fs_xs()))
                .whitespace_nowrap()
                .child(l.to_string()),
        );
    }
    g
}

/// 引导里的「口令」示意输入框（静态 mock）
fn guide_mock_input(text: &str, width: f32) -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .h(px(30.))
        .w(px(width))
        .px(px(9.))
        .rounded(px(r_sm()))
        .border_1()
        .border_color(rgb(line_strong()))
        .bg(rgb(surface()))
        .text_size(px(fs_xs()))
        .text_color(rgb(crate::theme::text()))
        .child(text.to_string())
}

/// 引导「方式」示意标签
fn guide_mock_label(text: &str) -> Div {
    div().flex_none().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(neutral())).child(text.to_string())
}

pub fn render_guide(_step: usize, cx: &mut Context<LfemApp>, focus: &gpui::FocusHandle) -> AnyElement {
    let heading = ts("ui.guide.s0.heading");
    let lead = ts("ui.guide.s0.lead");

    // 视觉主体：一行「选择加密方式 + 口令」示意（同一套真实控件语言，但不可交互），下方是一句本地承诺
    let visual = div()
        .flex()
        .flex_col()
        .gap(px(s_2()))
        .w_full()
        .p(px(s_4()))
        .rounded(px(r_lg()))
        .border_1()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface2()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(s_3()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(guide_mock_label(ts("ui.label.enc_mode")))
                        .child(guide_mock_seg(&[ts("app.mode.passphrase"), ts("app.mode.public_key"), ts("app.mode.hybrid")], 0)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(guide_mock_label(ts("ui.settings.format")))
                        .child(guide_mock_seg(&[ts("app.format.container"), "OpenPGP"], 0)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(s_3()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(guide_mock_label(ts("ui.label.passphrase")))
                        .child(guide_mock_input("••••••••", 132.)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(s_1()))
                        .child(guide_mock_label(ts("ui.label.passphrase2")))
                        .child(guide_mock_input("••••••••", 132.)),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .px(px(14.))
                        .py(px(5.))
                        .rounded(px(r_sm()))
                        .bg(rgb(action()))
                        .text_size(px(fs_xs()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(on_action()))
                        .whitespace_nowrap()
                        .child(ts("app.view.encrypt")),
                ),
        );

    // 一句话承诺（暖纸面）
    let promise = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(s_2()))
        .w_full()
        .px(px(s_4()))
        .py(px(s_3()))
        .rounded(px(r_md()))
        .border_1()
        .border_color(rgb(line_soft()))
        .bg(rgb(paper_warm()))
        .child(icon(ic::LOCK, icon_sm(), primary()))
        .child(div().flex_1().min_w(px(0.)).text_size(px(fs_sm())).text_color(rgb(text())).line_height(px(lh_sm())).child(ts("ui.guide.s0.bottom")));

    let header = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(s_3()))
        .px(px(s_6()))
        .py(px(s_4()))
        .rounded_t(px(r_xl()))
        .bg(rgb(paper_warm()))
        .border_b_1()
        .border_color(rgb(line_soft()))
        // 品牌 Logo：与顶栏同一张图片徽标（40×40）
        .child(logo(40.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w(px(0.))
                .child(div().text_size(px(fs_md())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(text())).child(ts("ui.guide.title")))
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.guide.sub"))),
        )
        .child(div().flex_1())
        .child(soft_chip(ts("ui.guide.s0.chip"), Tone::Neutral));

    let body = div()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(s_4()))
        .px(px(s_6()))
        .py(px(s_5()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(s_1()))
                .w_full()
                .child(
                    div()
                        .id("guide-heading")
                        .role(Role::Heading)
                        .aria_label(heading.to_string())
                        .aria_level(2)
                        .text_size(px(type_page_title()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(text()))
                        .child(heading),
                )
                .child(div().text_size(px(fs_sm())).text_color(rgb(muted())).line_height(px(lh_sm())).child(lead)),
        )
        .child(visual)
        .child(promise);

    // 底部：左「跳过 / Esc」，右唯一主按钮「开始使用」（文案与动作结果一致：关掉引导直接开始）
    let next_btn = btn_icon("guide-next", ic::ACCEPT, ts("ui.guide.start"), BtnKind::Action)
        .px(px(18.))
        .on_click(cx.listener(LfemApp::guide_next));
    let footer = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(s_3()))
        .px(px(s_6()))
        .py(px(s_3()))
        .rounded_b(px(r_xl()))
        .bg(rgb(surface2()))
        .border_t_1()
        .border_color(rgb(line_soft()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(s_2()))
                .child(btn_sm("guide-skip", ts("ui.guide.skip"), BtnKind::Ghost).on_click(cx.listener(LfemApp::guide_skip)))
                .child(div().text_size(px(fs_xs())).text_color(rgb(muted())).child(ts("ui.guide.esc"))),
        )
        .child(next_btn);

    // 不挂 overflow_hidden：GPUI 的 ContentMask 无圆角；header / footer 各自按 r_xl 贴合上下圆角，
    // 外层面板只负责圆角边框 + 投影。
    let card = div()
        .relative()
        .id("guide-card")
        .role(Role::Dialog)
        .aria_label(ts("ui.guide.title"))
        .aria_description(heading.to_string())
        .flex()
        .flex_col()
        .w(px(620.))
        .rounded(px(r_xl()))
        .border_1()
        .border_color(rgb(line_soft()))
        .bg(rgb(surface()))
        .shadow(elev_3())
        .child(header)
        .child(body)
        .child(footer);

    // 遮罩本身可点击但不做动作：点击必须被这里消费掉，不能冒泡到根节点或穿透到底下的菜单/页签。
    // 入场：遮罩淡入 + 卡片淡入上浮。
    div()
        .id("guide-root")
        .occlude()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        // P1-8：引导层容器。Tab / Shift+Tab 由此困在引导层内（`LfemApp::move_tab` 用 `contains_focused` 判定边界）
        .track_focus(focus)
        .child(motion::fade_in(
            "guide-scrim",
            div().absolute().top_0().left_0().size_full().bg(rgba(scrim_strong())),
            dur_normal(),
        ))
        .child(motion::panel_in("guide-card", card, motion_page()))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// 名词解释浮层（目录 / 单个词条）
// ---------------------------------------------------------------------------

pub fn render_help(app: &LfemApp, which: Option<usize>, cx: &mut Context<LfemApp>) -> Div {
    let panel = match which {
        Some(idx) => {
            let t = help::term(idx).unwrap_or_else(|| help::term(0).unwrap());
            let body = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(fs_sm())).text_color(rgb(text())).line_height(px(23.)).child(lines(t.body)));
            let body = body.child(foot_note(ts("ui.help.term_foot")));
            let footer = Some(foot(
                div(),
                vec![
                    btn_icon("help-index", ic::PAGE_LIST, ts("ui.help.open_index"), BtnKind::Normal)
                        .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.open_help_index(w, cx);
                        }))
                        .into_any_element(),
                ],
            ));
            panel_sized(dialog_w(), None, ic::BOOK_OPEN, t.title, ts("ui.help.index_title"), body, footer, Layer::Help, cx)
        }
        None => {
            let chips = div()
                .id("term-chips")
                .role(Role::List)
                .aria_label(t("ui.help.index_aria", &[("n", &help::term_count().to_string())]))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(8.))
                .children((0..help::term_count()).map(|i| {
                let t = help::term(i).unwrap();
                div()
                    .id(SharedString::from(format!("term-{i}")))
                    .role(gpui::Role::Button)
                    .aria_label(t.title.to_string())
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(help::term_count())
                    .tab_index(0)
                    .occlude()
                    .flex_none()
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(r_sm()))
                    .border_1()
                    .border_color(rgb(line()))
                    .bg(rgb(surface()))
                    .text_size(px(fs_xs()))
                    .line_height(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(neutral()))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(primary())).bg(rgb(primary_soft())).text_color(rgb(primary_dark())))
                    .active(|s| s.bg(rgb(primary_border())))
                    .focus_visible(|s| s.border_color(rgb(primary())).shadow(shadow_focus()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                        this.open_term(i, w, cx);
                    }))
                    .child(t.title)
            }));
            let body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .w_full()
                .child(tip(ts("ui.help.index_tip")))
                .child(chips);
            let body = body.child(foot_note(&t("ui.help.index_foot", &[("n", &help::term_count().to_string())])));
            let footer: Option<Div> = None;
            panel_sized(dialog_w_wide(), Some(540.), ic::BOOK_OPEN, ts("ui.help.index_title"), ts("ui.help.index_sub"), body, footer, Layer::Help, cx)
        }
    };
    let key = match which {
        Some(i) => format!("help-panel-{i}"),
        None => "help-panel-index".to_string(),
    };
    // P1-8：名词解释层面板容器挂 `help_focus`，Tab / Shift+Tab 困在本层内
    let panel = panel.track_focus(&app.help_focus);
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(motion::fade_in(
            "help-scrim",
            div().absolute().top_0().left_0().size_full().bg(rgba(scrim())),
            dur_normal(),
        ))
        .child(motion::panel_in(SharedString::from(key), panel, motion_rise()))
}
