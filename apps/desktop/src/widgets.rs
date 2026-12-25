//! 控件构建器：LFEM 设计系统的实现层（按钮 / 状态标签 / 页签 / 表单字段 / 分段选择 / 提示框 /
//! 卡片 / 进度条 / 图标 / 开关 / 复选框 / 菜单行），以及「专有名词 ? 帮助点」。
//!
//! # 组件层（P1-5）
//! 核心组件 `Btn` / `IconBtn` / `Switch` / `Checkbox` / `Segmented` 均为 `RenderOnce`
//! 结构体，经 `#[derive(IntoElement)]` 成为可嵌套的组件；同时保留历史 `btn()/btn_sm()/switch()/...`
//! 构建函数（内部委托给结构体 `build()`），调用方照旧链 `.on_click(...)`。
//!
//! 视觉规范见 `docs/DESIGN_SYSTEM.md §3 组件规范`；本文件所有颜色 / 圆角 / 间距只取 `theme.rs` 的语义令牌，
//! 不写十六进制色值。所有可点击元素统一返回 `Stateful<Div>` 且带 `.id(...)`、无障碍 `role` / `aria_label`，
//! 调用方在其后链 `.on_click(cx.listener(..))`。
//!
//! # 五态模型（每个可交互控件都必须覆盖）
//! 1. 默认  2. 悬停 `hover`  3. 按下 `active`  4. 键盘焦点 `focus_visible`（`ring()` =
//!    `theme::focus_ring()`：文字色外扩 2px 的 inset 环，随亮暗走，不是固定蓝）  5. 禁用（调用方 `.opacity(0.5)`）。
//!
//! 焦点环只走 `focus_visible`：鼠标点击不出现环，只有 Tab 到达才出现。
//! `tab_index(0)` 让控件进入 Tab 序列（gpui 0.3 中 `tab_stop(true)` 单独不生效：
//! 只有 `focusable` 且带 element state 的节点才会真正创建 FocusHandle 并登记 tab stop）。

#![allow(dead_code)]

use crate::app::LfemApp;
use crate::motion;
use crate::text_input::TextInput;
use crate::theme::*;
use crate::i18n::{t, ts};
use gpui::{
    div, prelude::*, px, rgb, AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, IntoElement, RenderOnce, Role,
    SharedString, Stateful, Window, WindowControlArea,
};

// ---------------------------------------------------------------------------
// 图标（P1-7 起：自绘 SVG 掩码，见 `crate::icons`；不再使用图标字体）
// ---------------------------------------------------------------------------

/// 图标常量与绘制入口统一从 `crate::icons` 导出：
/// `ic::*` / `win_ic::*` 为内联 SVG 文档，`icon(glyph, size, color)` 返回按 alpha 掩码着色的 `Svg`。
/// 图标是纯装饰：所在控件（按钮 / 菜单项 / 标签）负责提供 `aria_label`，图标不另设无障碍节点。
pub use crate::icons::{ic, icon, win_ic};

/// 焦点环（装配用）：来自 `theme::focus_ring()`，调用点写 `.shadow(ring())`。
pub fn ring() -> Vec<gpui::BoxShadow> {
    vec![focus_ring()]
}

// ---------------------------------------------------------------------------
// 按钮（Btn / IconBtn —— RenderOnce 组件，传统构建函数保留为薄包装）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    /// 默认提交 / 当前状态（已弃用为靛蓝实底，保留历史调用点语义：等价于 [`BtnKind::Action`]）
    Primary,
    /// 主执行操作：墨色实底（亮）/ 浅墨实底（暗），页面唯一强色（去蓝化后主按钮走它）
    Action,
    Normal,
    Ghost,
    Danger,
}

/// 按钮尺寸规格（高度 / 横向内边距 / 字号 / 圆角）。
/// 圆角分级：标准按钮 r_md(6)，小号按钮 r_sm(4)——不搞全局统一圆角。
struct BtnMetrics {
    h: f32,
    px: f32,
    fs: f32,
    radius: f32,
}

fn metrics(small: bool) -> BtnMetrics {
    if small {
        BtnMetrics { h: h_ctl_sm(), px: 10., fs: fs_xs(), radius: r_sm() }
    } else {
        BtnMetrics { h: h_ctl(), px: 14., fs: fs_sm(), radius: r_md() }
    }
}

/// 按钮组件（`RenderOnce`）：纯色实底 + 硬描边，不用渐变、不投影（由边框与底色做层级）。
/// - `Action`：**主执行操作**——墨色实底（亮 `#272e36` / 暗浅墨）+ 深色硬边，hover 压深；文字 SEMIBOLD。
///   页面唯一强色，只给默认提交按钮（开始加密 / 解密、执行、下一步、解锁…）。
/// - `Primary`：历史名，**等价于 `Action`**（去蓝化后不再有靛蓝实底按钮）。
/// - `Normal`：白底 + 强描边，hover 浅灰底 + 强描边（不再闪蓝框）。
/// - `Ghost`：无底无框，hover 才浮出浅灰底（工具栏 / 行内次级动作）。
/// - `Danger`：白底 + 红描边 + 红字，hover 浅红底。
#[derive(IntoElement)]
pub struct Btn {
    id: SharedString,
    text: SharedString,
    kind: BtnKind,
    small: bool,
    glyph: Option<&'static str>,
}

impl Btn {
    pub fn new(id: impl Into<SharedString>, text: impl Into<String>, kind: BtnKind) -> Self {
        Self { id: id.into(), text: text.into().into(), kind, small: false, glyph: None }
    }

    /// 小号档（26 高 / 12 字 / r_sm）
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// 前置图标（装饰性，颜色跟随按钮前景）
    pub fn glyph(mut self, glyph: &'static str) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// 构建为 `Stateful<Div>`（调用方继续链 `.on_click(...)` 与布局样式）。
    pub fn build(self) -> Stateful<Div> {
        let m = metrics(self.small);
        let glyph_color = match self.kind {
            BtnKind::Primary | BtnKind::Action => on_action(),
            BtnKind::Danger => error(),
            _ => neutral(),
        };
        // (bg, fg, border, hover_bg, hover_fg, hover_border, active_bg)
        let (bg, fg, border, hbg, hfg, hborder, pushed) = match self.kind {
            BtnKind::Primary | BtnKind::Action => (
                action(),
                on_action(),
                action_border(),
                action_hover(),
                on_action(),
                action_border(),
                action_pressed(),
            ),
            BtnKind::Normal => (surface(), crate::theme::text(), line_strong(), hover(), crate::theme::text(), text(), surface3()),
            BtnKind::Ghost => (hover(), neutral(), hover(), hover(), crate::theme::text(), line(), surface3()),
            BtnKind::Danger => (surface(), error(), error_line(), error_soft(), error_dark(), error(), error_soft()),
        };
        let is_ghost = matches!(self.kind, BtnKind::Ghost);
        let weight = if matches!(self.kind, BtnKind::Primary | BtnKind::Action) { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM };
        let label = self.text.clone();
        let mut b = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(label.clone())
            .tab_index(0)
            .occlude()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .h(px(m.h))
            .px(px(m.px))
            .rounded(px(m.radius))
            .text_size(px(m.fs))
            .line_height(px(m.fs + 4.))
            .text_color(rgb(fg))
            .font_weight(weight)
            .whitespace_nowrap()
            .cursor_pointer()
            .when(!is_ghost, |s| {
                s.border_1()
                    .border_color(rgb(border))
                    .bg(rgb(bg))
                    .hover(move |s| s.bg(rgb(hbg)).text_color(rgb(hfg)).border_color(rgb(hborder)))
                    .active(move |s| s.bg(rgb(pushed)))
            })
            .when(is_ghost, |s| {
                s.bg(gpui::transparent_black())
                    .hover(move |s| s.bg(rgb(hbg)).text_color(rgb(hfg)))
                    .active(move |s| s.bg(rgb(pushed)))
            })
            // 焦点环：文字色外扩 2px 的 inset 环（不占布局、不改边框宽度）
            .focus_visible(|s| s.border_color(rgb(primary())).shadow(ring()));
        if let Some(g) = self.glyph {
            b = b.child(icon(g, 12., glyph_color));
        }
        b.child(label)
    }
}

impl RenderOnce for Btn {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 标准按钮（13px 文字，32px 高）
pub fn btn(id: impl Into<SharedString>, text: impl Into<String>, kind: BtnKind) -> Stateful<Div> {
    Btn::new(id, text, kind).build()
}

/// 小号按钮（12px 文字，26px 高，用于弹窗、列表与工具条）
pub fn btn_sm(id: impl Into<SharedString>, text: impl Into<String>, kind: BtnKind) -> Stateful<Div> {
    Btn::new(id, text, kind).small().build()
}

/// 带前置图标的按钮（图标颜色跟随按钮前景）。
pub fn btn_icon(id: impl Into<SharedString>, glyph: &'static str, text: impl Into<String>, kind: BtnKind) -> Stateful<Div> {
    Btn::new(id, text, kind).glyph(glyph).build()
}

/// 纯图标方形按钮（标题栏「名词解释目录 / 操作日志」等）：无底无框，hover 浅灰底。
#[derive(IntoElement)]
pub struct IconBtn {
    id: SharedString,
    glyph: &'static str,
    label: String,
    icon_size: f32,
    w: f32,
    h: f32,
}

impl IconBtn {
    pub fn new(id: impl Into<SharedString>, glyph: &'static str, label: impl Into<String>) -> Self {
        Self { id: id.into(), glyph, label: label.into(), icon_size: 14., w: 36., h: 32. }
    }

    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = size;
        self
    }

    pub fn build(self) -> Stateful<Div> {
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .tab_index(0)
            .occlude()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(px(self.w))
            .h(px(self.h))
            .rounded(px(r_tight()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(topbar_hover())))
            .active(|s| s.bg(rgb(topbar_open())))
            .focus_visible(|s| s.bg(rgb(topbar_hover())).shadow(ring()))
            .child(icon(self.glyph, self.icon_size, topbar_fg()))
    }
}

impl RenderOnce for IconBtn {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 纯图标按钮（顶栏图标按钮薄包装）
pub fn icon_btn(id: impl Into<SharedString>, glyph: &'static str, label: impl Into<String>) -> Stateful<Div> {
    IconBtn::new(id, glyph, label).build()
}

/// 行内文字按钮（表格「操作」列、文字链接）
pub fn link(id: impl Into<SharedString>, text: impl Into<String>, danger: bool) -> Stateful<Div> {
    let label: SharedString = text.into().into();
    let (fg, hbg, hfg) = if danger { (error(), error_soft(), error_dark()) } else { (primary(), primary_soft(), primary_dark()) };
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .occlude()
        .flex_none()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(r_tight()))
        .text_size(px(fs_xs()))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .cursor_pointer()
        .whitespace_nowrap()
        .hover(move |s| s.bg(rgb(hbg)).text_color(rgb(hfg)))
        .active(|s| s.opacity(0.75))
        .focus_visible(|s| s.bg(rgb(hbg)).shadow(ring()))
        .child(label)
}

// ---------------------------------------------------------------------------
// 状态标签（chip / soft_chip / pill）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Ok,
    Warn,
    Bad,
    Busy,
    Accent,
}

/// 状态徽标（薄描边 + 极浅底）。`Tone::Busy` 为**中性墨色**（去蓝化）：强调「有活动」但不铺蓝色。
pub fn chip(text: impl Into<String>, tone: Tone) -> Div {
    let label: SharedString = text.into().into();
    let (fg, border, bg) = match tone {
        Tone::Neutral => (muted(), line(), surface()),
        Tone::Ok => (success(), success_line(), success_soft()),
        Tone::Warn => (warn(), warn_line(), warn_soft()),
        Tone::Bad => (error(), error_line(), error_soft()),
        Tone::Busy => (neutral(), line_strong(), surface2()),
        Tone::Accent => (accent(), accent_border(), accent_soft()),
    };
    div()
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(r_sm()))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .text_size(px(fs_xs()))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .whitespace_nowrap()
        .child(label)
}

/// 实心浅底状态标签。`Tone::Busy` 为中性墨色（去蓝化）：浅底 + 墨字，不铺蓝色。
pub fn soft_chip(text: impl Into<String>, tone: Tone) -> Div {
    let label: SharedString = text.into().into();
    let (bg, fg) = match tone {
        Tone::Neutral => (surface3(), muted()),
        Tone::Ok => (success_soft(), success()),
        Tone::Warn => (warn_soft(), warn()),
        Tone::Bad => (error_soft(), error()),
        Tone::Busy => (surface3(), crate::theme::text()),
        Tone::Accent => (accent_soft(), accent()),
    };
    div()
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(r_sm()))
        .bg(rgb(bg))
        .text_size(px(fs_xs()))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(fg))
        .whitespace_nowrap()
        .child(label)
}

/// 表格里的状态药丸（胶囊形：与列表行的直角形成形状对比）
pub fn pill(text: impl Into<String>, bg: u32, fg: u32) -> Div {
    let label: SharedString = text.into().into();
    div()
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(r_pill()))
        .border_1()
        .border_color(rgb(fg).opacity(0.22))
        .bg(rgb(bg))
        .text_size(px(fs_xs()))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(fg))
        .whitespace_nowrap()
        .child(label)
}

// ---------------------------------------------------------------------------
// 复选框（Checkbox：16px，三态）与开关（Switch：40×20 拇指 14 行程 16）
// ---------------------------------------------------------------------------

/// 复选框三态（规格：16px、圆角 3）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckState {
    Unchecked,
    Checked,
    Mixed,
}

impl CheckState {
    /// 由 `bool` 转（历史调用点）
    pub fn from_bool(checked: bool) -> Self {
        if checked {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        }
    }
}

/// 复选框组件（`RenderOnce`，纯展示，点击事件挂在 id 所在行上）。
/// 勾选 / 半选统一改自绘图标与色块，不用字符「✓ / −」（避免字体基线抖动）。
#[derive(IntoElement)]
pub struct Checkbox {
    state: CheckState,
}

impl Checkbox {
    pub fn new(state: CheckState) -> Self {
        Self { state }
    }

    pub fn build(self) -> Div {
        let side = checkbox_side();
        let base = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(px(side))
            .h(px(side))
            .rounded(px(checkbox_radius()))
            .border_1();
        match self.state {
            CheckState::Unchecked => base.bg(rgb(surface())).border_color(rgb(line_strong())),
            CheckState::Checked => base
                .bg(rgb(primary()))
                .border_color(rgb(primary_dark()))
                .child(icon(ic::ACCEPT, 10., on_primary())),
            CheckState::Mixed => base
                .bg(rgb(primary()))
                .border_color(rgb(primary_dark()))
                .child(div().w(px(8.)).h(px(2.)).rounded(px(r_tight())).bg(rgb(on_primary()))),
        }
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 16px 复选框（纯展示，点击事件挂在外层行或按钮上）。
pub fn checkbox_state(state: CheckState) -> Div {
    Checkbox::new(state).build()
}

/// 复选框（历史签名；内部转 16px 三态勾选/未选）
pub fn checkbox(checked: bool) -> Div {
    checkbox_state(CheckState::from_bool(checked))
}

/// 开关组件（`RenderOnce`）：轨道 40×20（r_pill）、拇指 14、行程 16。
/// 开：轨道主色、拇指在右；关：轨道 line_strong、拇指在左。拇指保留 1px 接触影（控件浮在轨道上）。
#[derive(IntoElement)]
pub struct Switch {
    on: bool,
}

impl Switch {
    /// `_key` 仅为保持历史签名（`switch(key, on)`）；开关不再用线程局部的「最后点击」标记压暗自己，
    /// 状态变化由轨道色 / 拇指位置即时表达（符合五态模型与「不依赖动画说明状态」）。
    pub fn new(_key: &'static str, on: bool) -> Self {
        Self { on }
    }

    /// 拇指左侧偏移（纯函数，供单测校验几何）
    pub fn thumb_x(on: bool) -> f32 {
        if on { switch_travel() } else { 0. }
    }

    pub fn build(self) -> Div {
        let on = self.on;
        let track = if on { primary() } else { line_strong() };
        div()
            .flex_none()
            .relative()
            .w(px(switch_w()))
            .h(px(switch_h()))
            .rounded(px(r_pill()))
            .bg(rgb(track))
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(3. + Switch::thumb_x(on)))
                    .w(px(switch_thumb()))
                    .h(px(switch_thumb()))
                    .rounded_full()
                    .bg(rgb(surface()))
                    .shadow(elev_1()),
            )
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 开关（历史签名）。
pub fn switch(key: &'static str, on: bool) -> Div {
    Switch::new(key, on).build()
}

/// 开关行：开关 + 文案（整行可点，带 `role=CheckBox` 与 `aria_toggled`）。
/// 点击后状态（轨道色 / 拇指位置 / `aria_toggled`）立即更新，不挂一次性动画、不残留压暗。
pub fn switch_row(id: impl Into<SharedString>, key: &'static str, label: impl Into<String>, on: bool) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .tab_index(0)
        .occlude()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(4.))
        .py(px(3.))
        .rounded(px(r_sm()))
        .cursor_pointer()
        .text_size(px(fs_sm()))
        .line_height(px(20.))
        .text_color(rgb(crate::theme::text()))
        .whitespace_nowrap()
        .hover(|s| s.bg(rgb(hover())))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.bg(rgb(primary_soft())).shadow(ring()))
        .child(switch(key, on))
        .child(label)
        .accessibility_id(SharedString::from(format!("swr-{key}")))
}

/// 装饰性徽标方块：小圆角图标容器（列表文件类型 / 区块图标）。
pub fn icon_tile(glyph: &'static str, size: f32, tile: f32, radius: f32, bg: u32, fg: u32) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(tile))
        .h(px(tile))
        .rounded(px(radius))
        .bg(rgb(bg))
        .child(icon(glyph, size, fg))
}

pub fn tx(text: impl Into<String>, size: f32, color: u32) -> Div {
    div().text_size(px(size)).line_height(px(size + 6.)).text_color(rgb(color)).child(text.into())
}

pub fn semi(text: impl Into<String>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size + 6.))
        .text_color(rgb(color))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn mono(text: impl Into<String>, size: f32, color: u32) -> Div {
    div().font_family(MONO_FONT).text_size(px(size)).line_height(px(size + 6.)).text_color(rgb(color)).child(text.into())
}

/// 表单字段：上方 12px 标签（可带右侧提示），下方为任意输入控件。
pub fn field_el(label: &str, hint: &str, control: impl IntoElement) -> Div {
    let mut head = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(div().text_size(px(fs_xs())).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(neutral())).child(label.to_string()));
    if !hint.is_empty() {
        head = head.child(div().flex_1().min_w_0().text_size(px(fs_xs())).line_height(px(18.)).text_color(rgb(muted())).text_ellipsis().child(hint.to_string()));
    }
    div().flex().flex_col().gap(px(5.)).min_w_0().child(head).child(control)
}

/// 表单字段（输入框版）
pub fn field(label: &str, hint: &str, input: Entity<TextInput>) -> Div {
    field_el(label, hint, input)
}

/// 行内字段：标签 + 定宽输入框。
pub fn inline_input(label: &str, width: f32, input: Entity<TextInput>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(div().flex_none().text_size(px(fs_xs())).font_weight(FontWeight::SEMIBOLD).text_color(rgb(neutral())).child(label.to_string()))
        .child(div().w(px(width)).child(input))
}

/// 可勾选选项（13px 文本 + 16px 方框）。整块可点，带 `role=CheckBox` 与 `aria_toggled`。
pub fn check_item(id: impl Into<SharedString>, label: impl Into<String>, checked: bool) -> Stateful<Div> {
    check_item_state(id, label, CheckState::from_bool(checked))
}

/// 三态可勾选选项（`CheckState::Mixed` = 半选）
pub fn check_item_state(id: impl Into<SharedString>, label: impl Into<String>, state: CheckState) -> Stateful<Div> {
    let label_text: SharedString = label.into().into();
    let id = id.into();
    let id_for_a11y = id.clone();
    let toggled = match state {
        CheckState::Checked => gpui::Toggled::True,
        CheckState::Unchecked => gpui::Toggled::False,
        CheckState::Mixed => gpui::Toggled::Mixed,
    };
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label_text.clone())
        .aria_toggled(toggled)
        .tab_index(0)
        .occlude()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.))
        .px(px(4.))
        .py(px(3.))
        .rounded(px(r_sm()))
        .cursor_pointer()
        .text_size(px(fs_sm()))
        .line_height(px(20.))
        .text_color(rgb(crate::theme::text()))
        .whitespace_nowrap()
        .hover(|s| s.bg(rgb(hover())))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.bg(rgb(primary_soft())).shadow(ring()))
        .child(checkbox_state(state))
        .child(label_text)
        .accessibility_id(id_for_a11y)
}

// ---------------------------------------------------------------------------
// 分段选择器（Segmented / SegItem）
// ---------------------------------------------------------------------------

/// 分段项组件（`RenderOnce`）：**选中 = 白底 + 强描边 + 深墨 SEMIBOLD**，未选 = 透明底放进轨道里。
/// 去蓝化（2026-12-25）：「当前选了什么」靠表面 + 描边 + 字重表达，不用主色实底铺色；
/// 靛蓝只留给 `.focus_visible` 焦点环。圆角走 `segment_radius()` = `r_md() − seg_pad()`（嵌套恒等式）。
/// `pos` / `size` 供无障碍集合位置（0 表示不设置）。
#[derive(IntoElement)]
pub struct SegItem {
    id: SharedString,
    label: SharedString,
    active: bool,
    pos: usize,
    size: usize,
}

impl SegItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<String>, active: bool) -> Self {
        Self { id: id.into(), label: label.into().into(), active, pos: 0, size: 0 }
    }

    /// 在集合中的位置（1 起）与总数，用于 `aria_position_in_set` / `aria_size_of_set`。
    pub fn place(mut self, pos: usize, size: usize) -> Self {
        self.pos = pos;
        self.size = size;
        self
    }

    pub fn build(self) -> Stateful<Div> {
        let active = self.active;
        let id_text: SharedString = self.id.clone();
        let mut item = div()
            .id(self.id)
            .role(Role::RadioButton)
            .aria_label(self.label.clone())
            .aria_selected(active)
            .when(self.pos > 0 && self.size > 0, |s| s.aria_position_in_set(self.pos).aria_size_of_set(self.size))
            .tab_index(0)
            .occlude()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(h_ctl_sm()))
            .px(px(11.))
            .rounded(px(segment_radius()))
            .text_size(px(fs_xs()))
            .line_height(px(16.))
            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .cursor_pointer()
            .whitespace_nowrap()
            // 常驻 1px 边框：颜色在 line_strong（选中）/ line（未选）间切换，避免选中时 1px 布局抖动
            .border_1()
            .border_color(rgb(if active { line_strong() } else { line() }))
            // 选中底由下方挂载的选中指示层绘制（`anim_fast` 90ms 淡入，整改项 D）；
            // 未选透明，直接露出轨道底色
            .bg(gpui::transparent_black())
            .text_color(rgb(if active { text() } else { neutral() }))
            // hover 未选：浅灰底 + 描边加深 + 字色上调（不再闪蓝边蓝字）
            .hover(move |s| if active { s } else { s.bg(rgb(surface())).border_color(rgb(line_strong())).text_color(rgb(text())) })
            .active(move |s| if active { s } else { s.bg(rgb(surface3())) })
            .focus_visible(|s| s.shadow(ring()));
        if active {
            // 选中指示层：只挂载在选中项上 → 切换时新选中项的层是「新挂载」，anim_fast 从 0 淡入到 1；
            // 旧选中项的层随未选一起卸载（不排队、不叠加）。不设边框，焦点环与描边仍由外层绘制。
            let fill = div()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full()
                .rounded(px(segment_radius()))
                .bg(rgb(surface()));
            item = item.child(motion::select(&id_text, 1, true, fill));
        }
        item.child(self.label)
    }
}

impl RenderOnce for SegItem {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 分段按钮（历史签名）：不带集合位置信息。
pub fn seg_item(id: impl Into<SharedString>, label: impl Into<String>, active: bool) -> Stateful<Div> {
    SegItem::new(id, label, active).build()
}

/// 带集合位置的分段按钮（`pos` 从 1 起，`size` 为同组总数）。
pub fn seg_item_at(id: impl Into<SharedString>, label: impl Into<String>, active: bool, pos: usize, size: usize) -> Stateful<Div> {
    SegItem::new(id, label, active).place(pos, size).build()
}

/// 分段选择器轨道组件（`RenderOnce`）：一组 `seg_item` 放在轨道底里（内距 `seg_pad()`，圆角 `r_md()`）。
#[derive(IntoElement)]
pub struct Segmented {
    items: Vec<Stateful<Div>>,
}

impl Segmented {
    pub fn new(items: Vec<Stateful<Div>>) -> Self {
        Self { items }
    }

    pub fn build(self) -> Div {
        let mut g = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .p(px(seg_pad()))
            .rounded(px(r_md()))
            .bg(rgb(surface3()));
        for c in self.items {
            g = g.child(c);
        }
        g
    }
}

impl RenderOnce for Segmented {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 分段选择器轨道（历史签名）
pub fn seg_track(children: Vec<Stateful<Div>>) -> Div {
    Segmented::new(children).build()
}

/// 说明框：左侧主色竖线 + 浅底。
pub fn tip(text: impl Into<String>) -> Div {
    div()
        .flex_none()
        .px(px(11.))
        .py(px(8.))
        .rounded(px(r_sm()))
        .border_l_3()
        .border_color(rgb(primary_light()))
        .bg(rgb(surface2()))
        .text_size(px(fs_xs()))
        .text_color(rgb(muted()))
        .line_height(px(19.))
        .child(text.into())
}

/// 警告说明框
pub fn tip_warn(text: impl Into<String>) -> Div {
    div()
        .flex_none()
        .px(px(11.))
        .py(px(8.))
        .rounded(px(r_sm()))
        .border_l_3()
        .border_color(rgb(accent()))
        .bg(rgb(warn_soft()))
        .text_size(px(fs_xs()))
        .text_color(rgb(warn_dark()))
        .line_height(px(19.))
        .child(text.into())
}

/// 页签（主界面「加密 / 解密」方向切换）：**选中 = 白底 + 强描边 + 深墨 SEMIBOLD**，未选 = 白底 + 常规描边。
/// 去蓝化（2026-12-25）：不再用主色实底白字；与 `SegItem` 同一套「表面 + 描边 + 字重」选中语言，
/// 二者放在 `seg_track` 轨道里视觉一致。`tab_icon*` 保留为历史兼容（图标颜色随前景）。
pub fn tab(id: impl Into<SharedString>, label: impl Into<String>, active: bool) -> Stateful<Div> {
    tab_build(id, label, active, 0, 0)
}

/// 带集合位置的页签（`pos` 从 1 起，`size` 为同组总数；用于 `aria_position_in_set` / `aria_size_of_set`）。
pub fn tab_at(id: impl Into<SharedString>, label: impl Into<String>, active: bool, pos: usize, size: usize) -> Stateful<Div> {
    tab_build(id, label, active, pos, size)
}

fn tab_build(id: impl Into<SharedString>, label: impl Into<String>, active: bool, pos: usize, size: usize) -> Stateful<Div> {
    let id: SharedString = id.into();
    let label_text: SharedString = label.into().into();
    let mut tab = div()
        .id(id.clone())
        .role(Role::Tab)
        .aria_label(label_text.clone())
        .aria_selected(active)
        .when(pos > 0 && size > 0, |s| s.aria_position_in_set(pos).aria_size_of_set(size))
        .flex_none()
        .tab_index(0)
        .occlude()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.))
        // 与 SegItem 同规格：置入 seg_track 后满足嵌套圆角恒等式（外 r_md − 内距 seg_pad = segment_radius）
        .h(px(h_ctl_sm()))
        .px(px(11.))
        .rounded(px(segment_radius()))
        .border_1()
        .border_color(rgb(if active { line_strong() } else { line() }))
        // 选中底由选中指示层绘制（`anim_fast` 90ms），未选透明露出轨道底
        .bg(gpui::transparent_black())
        .text_size(px(fs_sm()))
        .line_height(px(18.))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(rgb(if active { text() } else { neutral() }))
        .cursor_pointer()
        .whitespace_nowrap()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(rgb(hover())).border_color(rgb(line_strong())).text_color(rgb(text()))
            }
        })
        .active(move |s| if active { s } else { s.bg(rgb(surface3())) })
        .focus_visible(|s| s.border_color(rgb(primary())).shadow(ring()));
    if active {
        let fill = div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .rounded(px(segment_radius()))
            .bg(rgb(surface()));
        tab = tab.child(motion::select(&id, 1, true, fill));
    }
    tab.child(label_text)
}

/// 带图标的页签（历史兼容；去蓝化后默认页签不再带图标，方向切换改用 `tab_at`）
pub fn tab_icon(id: impl Into<SharedString>, glyph: &'static str, label: impl Into<String>, active: bool) -> Stateful<Div> {
    tab(id, label, active).child(icon(glyph, 13., if active { text() } else { neutral() }))
}

/// 带图标且带集合位置的页签（历史兼容）
pub fn tab_icon_at(
    id: impl Into<SharedString>,
    glyph: &'static str,
    label: impl Into<String>,
    active: bool,
    pos: usize,
    size: usize,
) -> Stateful<Div> {
    tab_at(id, label, active, pos, size).child(icon(glyph, 13., if active { text() } else { neutral() }))
}

// ---------------------------------------------------------------------------
// 自绘标题栏的窗口控制按钮（最小化 / 最大化·还原 / 关闭）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WinBtn {
    Min,
    Max,
    Restore,
    Close,
}

/// 窗口按钮：36×24 热区（随 32px 顶栏降高），图标用自绘 SVG 掩码绘制（min/max/restore/close）。
/// 整块按钮标为 `WindowControlArea`，由系统处理拖动与点击。
pub fn win_button(id: &'static str, kind: WinBtn) -> Stateful<Div> {
    let close = matches!(kind, WinBtn::Close);
    let (glyph, size) = match kind {
        WinBtn::Min => (win_ic::MIN, 13.),
        WinBtn::Max => (win_ic::MAX, 12.),
        WinBtn::Restore => (win_ic::RESTORE, 12.),
        WinBtn::Close => (win_ic::CLOSE, 12.),
    };
    let label = match kind {
        WinBtn::Min => ts("ui.widget.win_min"),
        WinBtn::Max => ts("ui.widget.win_max"),
        WinBtn::Restore => ts("ui.widget.win_restore"),
        WinBtn::Close => ts("ui.widget.win_close"),
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .occlude()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(36.))
        .h(px(24.))
        .rounded(px(r_tight()))
        .cursor_pointer()
        .window_control_area(match kind {
            WinBtn::Min => WindowControlArea::Min,
            WinBtn::Max | WinBtn::Restore => WindowControlArea::Max,
            WinBtn::Close => WindowControlArea::Close,
        })
        .hover(move |s| {
            if close {
                // 关闭钮 hover 时整块转红；Svg 掩码不继承 text_color，图标仍用反白色。
                s.bg(rgb(topbar_close()))
            } else {
                s.bg(rgb(topbar_hover()))
            }
        })
        .active(move |s| if close { s.opacity(0.85) } else { s.bg(rgb(topbar_open())) })
        .focus_visible(|s| s.shadow(ring()))
        .group("winbtn")
        // 非 hover：三枚按钮统一用深色前景（关闭钮原来写死反白色 → 白底上完全看不见）；
        // hover 关闭钮时整块转红，图标经 group_hover 转反白。
        .child(icon(glyph, size, topbar_fg()).group_hover("winbtn", move |s| {
            if close {
                s.text_color(rgb(on_primary()))
            } else {
                s
            }
        }))
}

/// 专有名词旁的「?」：点击弹出名词解释（浮在当前界面或弹窗之上，关闭后回到原处）。
/// 读屏标签带上词条名（「查看名词解释：AES-GCM」），避免一屏多个 `?` 播报完全相同。
pub fn help_dot(id: impl Into<SharedString>, term: usize, cx: &mut Context<LfemApp>) -> Stateful<Div> {
    let term_title = crate::help::term(term).map(|t| t.title).unwrap_or(ts("ui.widget.help_fallback"));
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(t("ui.widget.help_view", &[("term", &term_title.to_string())]))
        .tab_index(0)
        .occlude()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(16.))
        .h(px(16.))
        .rounded_full()
        .border_1()
        .border_color(rgb(line_strong()))
        .bg(rgb(surface()))
        .text_size(px(fs_2xs()))
        .line_height(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(primary()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(primary_soft())).border_color(rgb(primary())).text_color(rgb(primary_dark())))
        .active(|s| s.bg(rgb(primary_border())))
        .focus_visible(|s| s.bg(rgb(primary_soft())).border_color(rgb(primary())).shadow(ring()))
        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
            cx.stop_propagation();
            this.open_term(term, w, cx);
        }))
        .child("?")
}

// ---------------------------------------------------------------------------
// 卡片 / 面板 / 进度条 / 空状态
// ---------------------------------------------------------------------------

/// 一级卡片：白底 + 1px 描边，不投影（新方向：投影只给浮层，卡片靠边框 / 底色 / 留白分区）
pub fn card() -> Div {
    div().rounded(px(r_lg())).border_1().border_color(rgb(line())).bg(rgb(surface()))
}

/// 表面卡片（无投影的浅底容器：状态卡、Wa 卡片、提示块）。
pub fn inset_panel() -> Div {
    div().rounded(px(r_lg())).border_1().border_color(rgb(line())).bg(rgb(surface2()))
}

/// 进度条：轨道 + 填充 + 运行中可选流光亮带（用 `bar_live`）。
/// 纯视觉版本（无 id，不进无障碍树）；需要向读屏播报进度时用 `bar_a11y`。
pub fn bar(frac: f32, h: f32, bg_color: u32, fg: u32) -> Div {
    div()
        .h(px(h))
        .w_full()
        .rounded_full()
        .bg(rgb(bg_color))
        .overflow_hidden()
        .child(div().h_full().rounded_full().bg(rgb(fg)).w(gpui::relative(frac.clamp(0.0, 1.0))))
}

/// 带无障碍语义的进度条：`role=ProgressIndicator` + `aria_numeric_value(0–100)` + `aria_min/max`。
/// 无交互，不设 `tab_index`，读屏按数值播报。
pub fn bar_a11y(id: impl Into<SharedString>, frac: f32, h: f32, bg_color: u32, fg: u32, label: impl Into<String>) -> Stateful<Div> {
    let pct = ((frac.clamp(0.0, 1.0) * 100.0).round()) as f64;
    div()
        .id(id.into())
        .role(Role::ProgressIndicator)
        .aria_label(label.into())
        .aria_numeric_value(pct)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .h(px(h))
        .w_full()
        .rounded_full()
        .bg(rgb(bg_color))
        .overflow_hidden()
        .child(div().h_full().rounded_full().bg(rgb(fg)).w(gpui::relative(frac.clamp(0.0, 1.0))))
}

/// 运行中的进度条：在填充段上叠加一条 22px 柔光胶囊，`anim_loop(1600)` 线性循环扫过
/// （1.6s 周期；减少动态时停在起点、被填充段裁掉而不可见，填充宽度仍实时反映进度）。
pub fn bar_live(id: impl Into<gpui::ElementId>, frac: f32, h: f32, bg_color: u32, fg: u32) -> impl IntoElement {
    let fill = div()
        .h_full()
        .rounded_full()
        .bg(rgb(fg))
        .w(gpui::relative(frac.clamp(0.0, 1.0)))
        .relative()
        .overflow_hidden()
        .child(motion::looping(
            id,
            div().absolute().top(px(0.)).w(px(22.)).h_full().rounded_full().bg(gpui::rgba(white_veil())),
            BAR_LIVE_PERIOD_MS,
            |el, t| el.left(px(-24. + t * 260.)),
        ));
    div().h(px(h)).w_full().rounded_full().bg(rgb(bg_color)).overflow_hidden().child(fill)
}

/// 运行中的进度条（带无障碍语义）：语义同 `bar_a11y`，流光动画键由 `id` 派生。
pub fn bar_live_a11y(
    id: impl Into<SharedString>,
    frac: f32,
    h: f32,
    bg_color: u32,
    fg: u32,
    label: impl Into<String>,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let anim_id = id.clone();
    let pct = ((frac.clamp(0.0, 1.0) * 100.0).round()) as f64;
    let fill = div()
        .h_full()
        .rounded_full()
        .bg(rgb(fg))
        .w(gpui::relative(frac.clamp(0.0, 1.0)))
        .relative()
        .overflow_hidden()
        .child(motion::looping(
            anim_id,
            div().absolute().top(px(0.)).w(px(22.)).h_full().rounded_full().bg(gpui::rgba(white_veil())),
            BAR_LIVE_PERIOD_MS,
            |el, t| el.left(px(-24. + t * 260.)),
        ));
    div()
        .id(id)
        .role(Role::ProgressIndicator)
        .aria_label(label.into())
        .aria_numeric_value(pct)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .h(px(h))
        .w_full()
        .rounded_full()
        .bg(rgb(bg_color))
        .overflow_hidden()
        .child(fill)
}

/// 运行中进度条流光周期（ms）：1600ms 扫过一次（`motion::anim_loop`）
pub const BAR_LIVE_PERIOD_MS: u64 = 1600;

/// 键盘快捷键提示胶囊（Kbd 样式）
pub fn kbd(text: impl Into<String>) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(checkbox_radius()))
        .border_1()
        .border_color(rgb(line_strong()))
        .bg(rgb(surface()))
        .font_family(MONO_FONT)
        .text_size(px(fs_2xs()))
        .line_height(px(15.))
        .text_color(rgb(muted()))
        .child(text.into())
}

/// 区块标题行：小图标 + 标题
pub fn section_title(glyph: &'static str, text: &str, color: u32) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.))
        .child(icon(glyph, 13., color))
        .child(div().text_size(px(fs_sm())).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(crate::theme::text())).child(text.to_string()))
}

/// 带无障碍语义的区块标题：`role=Heading` + `aria_level` + `aria_label(标题文字)`。
/// gpui 中只有带 `id` 的节点才会进入无障碍树，故给调用方传稳定 id。
pub fn section_heading(id: impl Into<SharedString>, glyph: &'static str, text: &str, color: u32, level: usize) -> Stateful<Div> {
    div()
        .id(id.into())
        .role(Role::Heading)
        .aria_label(text.to_string())
        .aria_level(level)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.))
        .child(icon(glyph, 13., color))
        .child(div().text_size(px(fs_sm())).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(crate::theme::text())).child(text.to_string()))
}

/// 分隔线（1px 水平）
pub fn divider() -> Div {
    div().h(px(1.)).w_full().flex_none().bg(rgb(line_soft()))
}

// ---------------------------------------------------------------------------
// 菜单行（MenuRow：行高 30、小圆角 r_sm、五态；RenderOnce 组件）
// ---------------------------------------------------------------------------

/// 单个菜单行组件（`RenderOnce`）：左侧文字，右侧可选快捷键（等宽字体）。
/// 调用方取 `.build()` 链 `.on_click(...)`，或把结构体直接作为子元素。
#[derive(IntoElement)]
pub struct MenuRow {
    id: SharedString,
    label: String,
    shortcut: String,
}

impl MenuRow {
    pub fn new(id: impl Into<SharedString>, label: &str, shortcut: &str) -> Self {
        Self { id: id.into(), label: label.to_string(), shortcut: shortcut.to_string() }
    }

    pub fn build(self) -> Stateful<Div> {
        let label = self.label;
        let shortcut = self.shortcut;
        let has_shortcut = !shortcut.is_empty();
        let mut row = div()
            .id(self.id)
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .tab_index(0)
            .occlude()
            .when(has_shortcut, |s| s.aria_keyshortcuts(shortcut.clone()))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .h(px(menu_row_h()))
            .px(px(10.))
            .rounded(px(r_sm()))
            .text_size(px(fs_xs()))
            .line_height(px(18.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(crate::theme::text()))
            .cursor_pointer()
            .whitespace_nowrap()
            .hover(|s| s.bg(rgb(primary_soft())).text_color(rgb(primary_dark())))
            .active(|s| s.bg(rgb(primary_border())))
            .focus_visible(|s| s.bg(rgb(hover())).shadow(ring()))
            .child(label);
        if has_shortcut {
            row = row.child(div().flex_none().font_family(MONO_FONT).text_size(px(fs_xs())).text_color(rgb(faint())).child(shortcut));
        }
        row
    }
}

impl RenderOnce for MenuRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.build()
    }
}

/// 单个菜单行（历史签名）：左侧文字，右侧可选快捷键。返回 `Stateful<Div>`，调用方挂 `.on_click`。
pub fn menu_row(id: impl Into<SharedString>, label: &str, shortcut: &str) -> Stateful<Div> {
    MenuRow::new(id, label, shortcut).build()
}

/// 菜单分隔线
pub fn menu_sep() -> Div {
    div().flex_none().h(px(1.)).my(px(5.)).mx(px(4.)).bg(rgb(line_soft()))
}

// ---------------------------------------------------------------------------
// 阴影层级（历史函数名 → theme 的光学层级）
// ---------------------------------------------------------------------------

/// 卡片投影（新方向：卡片不投影，返回空；保留函数兼容旧调用）
pub fn shadow_card() -> Vec<gpui::BoxShadow> {
    Vec::new()
}

/// 浮层投影（= `elev_2()`）
pub fn shadow_pop() -> Vec<gpui::BoxShadow> {
    elev_2()
}

/// 强调色投影（新方向：主按钮不投影，返回空；保留函数兼容旧调用）
pub fn shadow_accent() -> Vec<gpui::BoxShadow> {
    elev_accent()
}

/// 焦点环（= `focus_ring()`，随亮暗走的 inset 2px 环，不再是固定蓝散射）
pub fn shadow_focus() -> Vec<gpui::BoxShadow> {
    vec![focus_ring()]
}

/// 任意内容包一层元素，便于类型擦除
pub fn any(el: impl IntoElement) -> AnyElement {
    el.into_any_element()
}
