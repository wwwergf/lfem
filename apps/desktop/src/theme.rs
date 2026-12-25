//! 设计令牌（Design Tokens）——LFEM 桌面端视觉规范唯一事实来源。
//!
//! 规范全文见 `docs/DESIGN_SYSTEM.md`；本文件只放「值」，不放组件。
//!
//! # 视觉方向：专业工程工具（Instrument Panel）
//! 不是柔和 SaaS 面板：信息密度高、边界清晰、克制的装饰。
//! 1. **一处强色 + 一处点缀**：主执行操作（`action()`，亮色墨黑 `0x272e36` / 暗色浅墨 `0xe8ebef`）
//!    是页面唯一的强色实底填充，只给默认提交按钮与当前状态；靛蓝（`primary()`）**不再是常驻填充色**，
//!    只留给焦点环、链接与品牌识别；辅助色**焦橙** `0xb03a0a`（暗 `0xf08a4b`）只做局部强对比点缀
//!    （离线 LOCAL 徽标、强调标记），不参与大面积铺色。状态色（成功 / 警告 / 错误）保持「深字 + 浅底 + 同色系描边」成对。
//!    「当前选了什么」靠**表面 + 描边 + 字重**表达，不靠彩色底块（2026-12-25 去蓝化）。
//! 2. **整体白底 + 灰度层次**：页面底（`bg`）、顶栏（`topbar`）、状态栏（`statusbar`）统一为白，
//!    不再出现「外面灰、中间白」的断裂；层次靠次级表面（`surface2` 浅灰）→ 三级（`surface3`）→
//!    三档描边（`line_soft` / `line` / `line_strong`）与留白区分。
//! 3. **圆角分级**：`r_tight`(2) 微件 → `r_sm`(4) 小控件 / 菜单行 → `r_md`(6) 按钮 / 输入框 / 行 →
//!    `r_lg`(10) 弹窗 / 面板 → `r_xl`(14) 大容器；列表行 / 表头 / 分隔结构用 `r_none`(0) 直角。
//!    **禁止所有容器同一圆角**；分段控件保留嵌套恒等式（外角 − 内距 = 内角）。
//! 4. **阴影按需**：只有真正浮起的层（菜单 / 弹窗 / 离场幽灵 / 开关拇指接触面）才有投影，且投影
//!    收紧、低模糊、高对比（不是大范围柔光）；卡片、参数区、列表区一律用边框 + 底色 + 留白区分。
//! 5. **排版分级**：标题字重拉满（BOLD 700）且行高收紧；正文行高放宽（`lh_body` 24）；小字备注
//!    紧凑（`lh_xs` 17）；等宽字体用于路径 / 摘要 / 快捷键。
//! 6. **动效分档**：微反馈更快（`dur_fast` 90 / `dur_menu` 60），页面级转场更慢（`dur_slow` 380）；
//!    列表行、图标容器、占位符**不加动画**，不做 hover 放大淡入。
//!
//! # 令牌分层（从底到面，组件只引用语义令牌，不直接写十六进制色值）
//! 1. **色阶（Palette）**：`GRAY_*` / `BRAND_*` / `EMBER_*` / `GREEN_*` / `AMBER_*` / `RED_*`
//!    —— 原始色板，仅用于组合语义令牌，组件不得直接使用。
//! 2. **语义色（Semantic）**：全部是**函数**（`bg()` / `surface()` / `text()` / `muted()` …），
//!    随 [`set_mode`]（亮 / 暗）、[`set_density`]（Compact / Standard / Comfortable）、
//!    [`set_scale`]（界面缩放 80–150%）变化。下游只调用函数，不读常量。
//! 3. **字号 / 行高 / 字重**：5 档字号 + 行高角色 + `fw::*` 字重；`type_*()` 排版角色映射到字号。
//! 4. **间距**：4px 基准 8 级（`s_1()..s_8()`，随缩放与密度变化）。
//! 5. **圆角**：`r_tight/r_sm/r_md/r_lg/r_xl/r_pill/r_none`；嵌套恒等式：外角 − 内距 = 内角。
//! 6. **投影 / 层级**：`elev_1/2/3/menu()` + `focus_ring()`（亮暗分支）。
//! 7. **动效**：时长 `dur_fast/menu/normal/exit/slow/spin`、位移 `motion_rise/slide/page`（曲线在 `motion.rs`）。
//!
//! # 可访问性（WCAG 2.1 AA）
//! - 正文与控件文字对比度 ≥ 4.5:1；大号文字 / 图形 ≥ 3:1（见 `guards.rs` 对比度断言）。
//! - `faint()`（≈3.1:1）只用于**装饰性图标 / 分隔符 / 序号**，不承载信息文字；信息文字最低用 `muted()`（≥5.3:1）。
//! - 占位符用 `placeholder()`（≥5.3:1），不用 `faint()`。
//! - 状态色均为「深色前景 + 浅色底 + 同色系描边」成对出现，三态对比度 ≥ 5.0:1。
//! - 焦橙 `accent()` 对 `surface()` ≥ 6.0:1、对 `accent_soft()` ≥ 5.3:1，可承载信息文字。

#![allow(dead_code)]

use std::cell::Cell;

// ===========================================================================
// 0. 运行期主题状态（亮 / 暗、密度、缩放）
// ===========================================================================

/// 亮色 / 暗色。默认亮色。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Light,
    Dark,
}

/// 界面密度。默认 Standard；Compact 对齐资源管理器（行高更小、间距更紧）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Density {
    Compact,
    #[default]
    Standard,
    Comfortable,
}

thread_local! {
    static MODE: Cell<Mode> = const { Cell::new(Mode::Light) };
    static DENSITY: Cell<Density> = const { Cell::new(Density::Standard) };
    /// 界面缩放：100 = 1.0 倍（80–150%）
    static SCALE: Cell<u16> = const { Cell::new(100) };
}

pub fn mode() -> Mode {
    MODE.with(|c| c.get())
}
pub fn density() -> Density {
    DENSITY.with(|c| c.get())
}
/// 界面缩放倍率（0.8–1.5）
pub fn scale() -> f32 {
    SCALE.with(|c| c.get()) as f32 / 100.0
}

pub fn set_mode(m: Mode) {
    MODE.with(|c| c.set(m));
}
pub fn set_density(d: Density) {
    DENSITY.with(|c| c.set(d));
}
/// 设置界面缩放（80–150，越界夹紧）
pub fn set_scale(percent: u16) {
    SCALE.with(|c| c.set(percent.clamp(80, 150)));
}

/// 按缩放系数把一个像素值放大（几何令牌内部统一走它）
#[inline]
fn sc(v: f32) -> f32 {
    v * scale()
}

/// 密度对间距的乘数：Compact 更紧（0.8）、Comfortable 更松（1.25）
#[inline]
fn dk() -> f32 {
    match density() {
        Density::Compact => 0.8,
        Density::Standard => 1.0,
        Density::Comfortable => 1.25,
    }
}

// ===========================================================================
// 1. 色阶（Palette）—— 组件不直接引用，只用于下面的语义令牌
// ===========================================================================

// 冷调中性灰阶（工程灰：从纸白到墨黑，8 档层次）
pub const GRAY_0: u32 = 0xffffff;
pub const GRAY_25: u32 = 0xfbfcfd;
pub const GRAY_50: u32 = 0xf7f8f9;
pub const GRAY_100: u32 = 0xf2f4f6;
pub const GRAY_150: u32 = 0xe9ecef;
pub const GRAY_200: u32 = 0xe1e5e9;
pub const GRAY_250: u32 = 0xd2d8de;
pub const GRAY_300: u32 = 0xb4bcc5;
pub const GRAY_400: u32 = 0x8a939e;
pub const GRAY_500: u32 = 0x626c78;
pub const GRAY_600: u32 = 0x56606c;
pub const GRAY_700: u32 = 0x3d454f;
pub const GRAY_800: u32 = 0x272e36;
pub const GRAY_850: u32 = 0x1a1f25;
pub const GRAY_900: u32 = 0x161b21;

// 主色靛蓝（Indigo，高饱和、偏冷）
pub const BRAND_50: u32 = 0xeef2fd;
pub const BRAND_100: u32 = 0xdfe7fb;
pub const BRAND_200: u32 = 0xbfcdf5;
pub const BRAND_300: u32 = 0x94aef0;
pub const BRAND_400: u32 = 0x4a70e0;
pub const BRAND_500: u32 = 0x2856d6;
pub const BRAND_600: u32 = 0x1f4bd0;
pub const BRAND_700: u32 = 0x173aa8;
pub const BRAND_800: u32 = 0x122d82;

// 辅助焦橙（Ember：有性格的暖色，只做局部强对比点缀）
pub const EMBER_50: u32 = 0xfbeee4;
pub const EMBER_100: u32 = 0xf7dcc8;
pub const EMBER_200: u32 = 0xf2c2a8;
pub const EMBER_600: u32 = 0xb03a0a;
pub const EMBER_700: u32 = 0x8f2f08;

// 成功绿
pub const GREEN_50: u32 = 0xe4f5ec;
pub const GREEN_200: u32 = 0xa9dfc2;
pub const GREEN_600: u32 = 0x0a6b3d;
pub const GREEN_700: u32 = 0x08542f;

// 警告琥珀
pub const AMBER_50: u32 = 0xfdf1e0;
pub const AMBER_200: u32 = 0xf0cfa0;
pub const AMBER_600: u32 = 0x8f4a00;
pub const AMBER_700: u32 = 0x743c00;

// 错误红
pub const RED_50: u32 = 0xfbebe9;
pub const RED_200: u32 = 0xf0bcb6;
pub const RED_600: u32 = 0xc0271a;
pub const RED_700: u32 = 0x9c1f14;

// ===========================================================================
// 1a. 暖中性纸面色板（P1「极轻的暖度」：只用于空状态纸面 / 引导承诺，不用于正文与控件）
// 低饱和暖灰：打破全冷灰的机械感；亮/暗双模都须过 4.5:1 文字对比度断言（见 guards.rs）
// ===========================================================================

/// 暖中性纸面：亮色 `#f7f5f1`（偏暖米白，与冷灰 `bg` 有肉眼可辨的温差）
pub const WARM_100: u32 = 0xf7f5f1;

// 1b. 暗色原始色板（冷调近黑，层次靠表面明度 + 描边，不靠投影）
// ===========================================================================

const DK_GROUND: u32 = 0x121417;
/// 暗色暖中性纸面：`#1e1c19`（略暖的近黑，压低饱和度避免发黄）
const DK_WARM: u32 = 0x1e1c19;
const DK_SURFACE: u32 = 0x191c20;
const DK_SURFACE2: u32 = 0x1f2328;
const DK_SURFACE3: u32 = 0x282d34;
const DK_LINE: u32 = 0x30363e;
const DK_LINE_SOFT: u32 = 0x24282e;
const DK_LINE_STRONG: u32 = 0x454d57;
const DK_INK: u32 = 0xe8ebef;
const DK_NEUTRAL: u32 = 0xc7ced6;
const DK_MUTED: u32 = 0x9aa4af;
const DK_FAINT: u32 = 0x646d78;
const DK_PLACEHOLDER: u32 = 0x8b95a1;
const DK_SIGNAL: u32 = 0x5b86f5;
const DK_SIGNAL_DARK: u32 = 0x4a75e6;
const DK_SIGNAL_LIGHT: u32 = 0x82a4f8;
const DK_SIGNAL_SOFT: u32 = 0x1a2440;
const DK_SIGNAL_BORDER: u32 = 0x2e3f6b;
const DK_ACCENT: u32 = 0xf08a4b;
const DK_ACCENT_SOFT: u32 = 0x2a1a12;
const DK_ACCENT_BORDER: u32 = 0x6b452c;
const DK_SUCCESS: u32 = 0x3fc78a;
const DK_SUCCESS_SOFT: u32 = 0x10251c;
const DK_SUCCESS_LINE: u32 = 0x1e4634;
const DK_WARN: u32 = 0xdda24a;
const DK_WARN_SOFT: u32 = 0x2a1f10;
const DK_WARN_LINE: u32 = 0x4d3a1c;
const DK_ERROR: u32 = 0xf26b5c;
const DK_ERROR_SOFT: u32 = 0x2a1512;
const DK_ERROR_LINE: u32 = 0x4d2620;

// ===========================================================================
// 2. 语义色（Semantic）—— 全部是函数，亮暗分支写在各函数内
// ===========================================================================

// —— 表面与线条 ——
/// 页面底色（亮：白 0xffffff，与卡片统一；暗：近黑 0x121417）
pub fn bg() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => DK_GROUND,
    }
}
/// 卡片 / 弹窗 / 输入框表面
pub fn surface() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => DK_SURFACE,
    }
}
/// 次级表面（表头、弹窗底栏、状态卡内底）
pub fn surface2() -> u32 {
    match mode() {
        Mode::Light => GRAY_50,
        Mode::Dark => DK_SURFACE2,
    }
}
/// 三级表面（分段轨道、行悬停、弱化标签底）
pub fn surface3() -> u32 {
    match mode() {
        Mode::Light => GRAY_200,
        Mode::Dark => DK_SURFACE3,
    }
}
/// 左侧栏底色（RUI2）：亮 `#f9f9f9`（与主面板纯白拉开一档浅灰）、暗 `#0f0f0f`（比页面底 `#121417` 更深）
pub fn sidebar() -> u32 {
    match mode() {
        Mode::Light => 0xf9f9f9,
        Mode::Dark => 0x0f0f0f,
    }
}
pub fn titlebar() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => DK_GROUND,
    }
}
pub fn titlebar_end() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => DK_GROUND,
    }
}
pub fn menubar() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => DK_SURFACE,
    }
}
/// 底部状态栏（与页面底同为白色，仅以 1px 上边线分隔）
pub fn statusbar() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => 0x15181c,
    }
}
/// 暖中性纸面（P1 极轻暖度）：只用于空状态纸面 / 引导一句话承诺的底，
/// 不用于正文与控件；信息文字落在它上面仍须 ≥ 4.5:1（断言见 guards.rs）。
pub fn paper_warm() -> u32 {
    match mode() {
        Mode::Light => WARM_100,
        Mode::Dark => DK_WARM,
    }
}
/// 默认描边（面板 / 容器边界）
pub fn line() -> u32 {
    match mode() {
        Mode::Light => GRAY_250,
        Mode::Dark => DK_LINE,
    }
}
/// 极浅分隔线（表格行分隔、分隔线项）
pub fn line_soft() -> u32 {
    match mode() {
        Mode::Light => 0xe4e8ec,
        Mode::Dark => DK_LINE_SOFT,
    }
}
/// 强描边（输入框、次级按钮边界）
pub fn line_strong() -> u32 {
    match mode() {
        Mode::Light => GRAY_300,
        Mode::Dark => DK_LINE_STRONG,
    }
}
/// 进度条 / 滑轨底
pub fn track() -> u32 {
    match mode() {
        Mode::Light => 0xdde2e7,
        Mode::Dark => 0x262b31,
    }
}
/// 悬停底
pub fn hover() -> u32 {
    match mode() {
        Mode::Light => 0xeff1f4,
        Mode::Dark => 0x24282e,
    }
}

// —— 文字 ——
/// 一级文字（标题、正文主信息）
pub fn text() -> u32 {
    match mode() {
        Mode::Light => GRAY_900,
        Mode::Dark => DK_INK,
    }
}
/// 二级文字（表单标签、正文）
pub fn neutral() -> u32 {
    match mode() {
        Mode::Light => GRAY_700,
        Mode::Dark => DK_NEUTRAL,
    }
}
/// 三级文字（辅助说明、时间、单位）—— 信息文字最低档，对比度 ≥ 5.3:1
pub fn muted() -> u32 {
    match mode() {
        Mode::Light => GRAY_600,
        Mode::Dark => DK_MUTED,
    }
}
/// 装饰性弱化（图标、序号、分隔符）—— 不承载信息文字
pub fn faint() -> u32 {
    match mode() {
        Mode::Light => GRAY_400,
        Mode::Dark => DK_FAINT,
    }
}
/// 输入框占位符（≥ 5.3:1，满足 AA）
pub fn placeholder() -> u32 {
    match mode() {
        Mode::Light => GRAY_500,
        Mode::Dark => DK_PLACEHOLDER,
    }
}
/// 主色之上的前景文字（亮：白字；暗：深字——亮靛蓝上白字对比不足）
pub fn on_primary() -> u32 {
    match mode() {
        Mode::Light => 0xffffff,
        Mode::Dark => 0x0e1116,
    }
}

// —— 交互色 ——
/// 靛蓝：**焦点环 / 链接 / 品牌识别**，不做常驻填充。
/// 选中态（分段 / 页签 / 列表行）用中性墨色系（`surface()` + `line_strong()` + `text()`）；
/// 主执行按钮用 [`action()`]。仅 `.focus_visible`、`link()`、`tip()` 左边线等小面积语义保留蓝色。
pub fn primary() -> u32 {
    match mode() {
        Mode::Light => BRAND_600,
        Mode::Dark => DK_SIGNAL,
    }
}
pub fn primary_dark() -> u32 {
    match mode() {
        Mode::Light => BRAND_700,
        Mode::Dark => DK_SIGNAL_DARK,
    }
}
pub fn primary_light() -> u32 {
    match mode() {
        Mode::Light => BRAND_400,
        Mode::Dark => DK_SIGNAL_LIGHT,
    }
}
pub fn primary_soft() -> u32 {
    match mode() {
        Mode::Light => BRAND_50,
        Mode::Dark => DK_SIGNAL_SOFT,
    }
}
pub fn primary_border() -> u32 {
    match mode() {
        Mode::Light => BRAND_200,
        Mode::Dark => DK_SIGNAL_BORDER,
    }
}
/// 历史渐变上端别名：已改为纯色（不再使用均匀渐变），等价于 `primary()`
pub fn primary_grad_top() -> u32 {
    primary()
}
/// 已过步骤 / 弱激活态
pub fn primary_muted() -> u32 {
    match mode() {
        Mode::Light => BRAND_300,
        Mode::Dark => DK_SIGNAL_BORDER,
    }
}
/// 唯一强色：**主执行操作**（亮：墨色实底配白字 `#272e36`；暗：浅墨实底配深字 `#e8ebef`）。
/// 页面唯一的大面积强色填充——默认提交按钮（`BtnKind::Action`）。（顶栏 / 引导的品牌展示已改为图片 Logo `views::logo`，不再占用此色。）
/// 对比度：亮 13.72:1 / 暗 15.43:1，由 `guards::action_button_text_is_readable_in_both_modes` 断言。
pub fn action() -> u32 {
    match mode() {
        Mode::Light => GRAY_800,
        Mode::Dark => DK_INK,
    }
}
/// 主执行操作底色上的前景文字（亮：白字；暗：深字）
pub fn on_action() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => DK_GROUND,
    }
}
/// 主执行操作按钮悬停底色（比常态再深/再浅一档）
pub fn action_hover() -> u32 {
    match mode() {
        Mode::Light => GRAY_900,
        Mode::Dark => 0xd8dee6,
    }
}
/// 主执行操作按钮按下底色（明亮分支同悬停：状态间靠字重与边框叠加反馈）
pub fn action_pressed() -> u32 {
    match mode() {
        Mode::Light => GRAY_900,
        Mode::Dark => 0xcbd3dc,
    }
}
/// 主执行操作按钮的描边色（与底色同强一档，保持「纯色硬边」的按钮观感）
pub fn action_border() -> u32 {
    match mode() {
        Mode::Light => GRAY_900,
        Mode::Dark => DK_INK,
    }
}

/// 辅助强调色：焦橙（局部强对比点缀；不参与大面积铺色）
pub fn accent() -> u32 {
    match mode() {
        Mode::Light => EMBER_600,
        Mode::Dark => DK_ACCENT,
    }
}
pub fn accent_soft() -> u32 {
    match mode() {
        Mode::Light => EMBER_50,
        Mode::Dark => DK_ACCENT_SOFT,
    }
}
pub fn accent_border() -> u32 {
    match mode() {
        Mode::Light => EMBER_200,
        Mode::Dark => DK_ACCENT_BORDER,
    }
}
/// 选中行底色（比 primary_soft 更克制，避免整行发蓝）
pub fn selected_row() -> u32 {
    match mode() {
        Mode::Light => 0xe9eefb,
        Mode::Dark => 0x1b2338,
    }
}

// —— 状态色（只表示状态；深色前景 + 浅色底 + 同色系描边成对）——
pub fn success() -> u32 {
    match mode() {
        Mode::Light => GREEN_600,
        Mode::Dark => DK_SUCCESS,
    }
}
pub fn success_dark() -> u32 {
    match mode() {
        Mode::Light => GREEN_700,
        Mode::Dark => 0x66d9a2,
    }
}
pub fn success_soft() -> u32 {
    match mode() {
        Mode::Light => GREEN_50,
        Mode::Dark => DK_SUCCESS_SOFT,
    }
}
pub fn success_line() -> u32 {
    match mode() {
        Mode::Light => GREEN_200,
        Mode::Dark => DK_SUCCESS_LINE,
    }
}
pub fn warn() -> u32 {
    match mode() {
        Mode::Light => AMBER_600,
        Mode::Dark => DK_WARN,
    }
}
pub fn warn_dark() -> u32 {
    match mode() {
        Mode::Light => AMBER_700,
        Mode::Dark => 0xf0c07a,
    }
}
pub fn warn_soft() -> u32 {
    match mode() {
        Mode::Light => AMBER_50,
        Mode::Dark => DK_WARN_SOFT,
    }
}
pub fn warn_line() -> u32 {
    match mode() {
        Mode::Light => AMBER_200,
        Mode::Dark => DK_WARN_LINE,
    }
}
pub fn error() -> u32 {
    match mode() {
        Mode::Light => RED_600,
        Mode::Dark => DK_ERROR,
    }
}
pub fn error_dark() -> u32 {
    match mode() {
        Mode::Light => RED_700,
        Mode::Dark => 0xff9c91,
    }
}
pub fn error_soft() -> u32 {
    match mode() {
        Mode::Light => RED_50,
        Mode::Dark => DK_ERROR_SOFT,
    }
}
pub fn error_line() -> u32 {
    match mode() {
        Mode::Light => RED_200,
        Mode::Dark => DK_ERROR_LINE,
    }
}
pub fn info() -> u32 {
    primary()
}

// —— Popover（菜单 / 下拉 / 小浮层统一表面，P1：同类浮层不再各自近似）——
/// 浮层表面：与 `topbar()` 同为 `surface()` 白（暗色 `DK_SURFACE`），统一走一枚令牌
pub fn popover_bg() -> u32 {
    surface()
}
/// 浮层描边：用 `line()`（与菜单 / 下拉一致）；弹窗与浮层共用同一描边档
pub fn popover_border() -> u32 {
    line()
}
/// 浮层圆角：`r_lg()`（10）——与弹窗保持一致，菜单 / 下拉不再另用一档
pub fn popover_radius() -> f32 {
    r_lg()
}

// —— 模态遮罩 / 拖放区 ——
/// 弹窗遮罩（40% 深墨；对齐 Arke 浮层遮罩的轻量观感）
pub fn scrim() -> u32 {
    match mode() {
        Mode::Light => 0x0a0f1966,
        Mode::Dark => 0x000000b3,
    }
}
/// 引导 / 首次浮层遮罩（70% 深墨）
pub fn scrim_strong() -> u32 {
    match mode() {
        Mode::Light => 0x0a0f19b3,
        Mode::Dark => 0x000000d9,
    }
}
/// 拖放区描边
pub fn drop_line() -> u32 {
    match mode() {
        Mode::Light => BRAND_200,
        Mode::Dark => DK_SIGNAL_BORDER,
    }
}
pub fn drop_bg() -> u32 {
    match mode() {
        Mode::Light => GRAY_25,
        Mode::Dark => 0x161a20,
    }
}
pub fn drop_bg_end() -> u32 {
    match mode() {
        Mode::Light => GRAY_50,
        Mode::Dark => 0x1c222b,
    }
}

// —— 深色日志 / 输出面板（终端观感；本身固定深色，两种模式都用同一套）——
pub fn log_bg() -> u32 {
    0x0c1119
}
pub fn log_head() -> u32 {
    0x131a26
}
pub fn log_head_hover() -> u32 {
    0x1c2536
}
pub fn log_border() -> u32 {
    0x1d2637
}
pub fn log_btn_border() -> u32 {
    0x33405a
}
pub fn log_title() -> u32 {
    0x8ea2c8
}
pub fn log_text() -> u32 {
    0xdfe7f5
}
pub fn log_dim() -> u32 {
    0x7f8ea8
}
pub fn log_ts() -> u32 {
    0x64748b
}
pub fn log_ok() -> u32 {
    0x3ecf8e
}
pub fn log_ok_text() -> u32 {
    0x9fe8c2
}
pub fn log_warn() -> u32 {
    0xf5a623
}
pub fn log_warn_text() -> u32 {
    0xffd28a
}
pub fn log_err() -> u32 {
    0xf97066
}
pub fn log_err_text() -> u32 {
    0xffb3ac
}
pub fn log_info_text() -> u32 {
    0xc7d3e8
}

// —— 自绘标题栏与窗口按钮 ——
pub fn title_text() -> u32 {
    match mode() {
        Mode::Light => 0x1a1f25,
        Mode::Dark => 0xe8ebef,
    }
}
pub fn title_hover() -> u32 {
    match mode() {
        Mode::Light => 0xe3e8ee,
        Mode::Dark => 0x24282e,
    }
}
pub fn title_close_hover() -> u32 {
    match mode() {
        Mode::Light => 0xc42b1e,
        Mode::Dark => 0xd93b2c,
    }
}
/// 合并顶栏（白底横栏 + 深墨文字菜单 + 线形图标，底部 1px 硬边）
pub fn topbar() -> u32 {
    match mode() {
        Mode::Light => GRAY_0,
        Mode::Dark => 0x17191d,
    }
}
pub fn topbar_fg() -> u32 {
    match mode() {
        Mode::Light => 0x1a1f25,
        Mode::Dark => DK_INK,
    }
}
pub fn topbar_hover() -> u32 {
    match mode() {
        Mode::Light => 0xe3e7ec,
        Mode::Dark => 0x23272d,
    }
}
pub fn topbar_open() -> u32 {
    match mode() {
        Mode::Light => 0xd6dce3,
        Mode::Dark => 0x2b3037,
    }
}
pub fn topbar_close() -> u32 {
    match mode() {
        Mode::Light => 0xc42b1e,
        Mode::Dark => 0xd93b2c,
    }
}
pub fn topbar_border() -> u32 {
    match mode() {
        Mode::Light => GRAY_250,
        Mode::Dark => 0x2c3138,
    }
}

/// 主色之上的前景（`on_primary()` 的别名，方便调用点表达意图）
pub fn text_on_primary() -> u32 {
    on_primary()
}

// ===========================================================================
// 3. 字体与字号
// ===========================================================================

pub const UI_FONT: &str = "Microsoft YaHei UI";
pub const MONO_FONT: &str = "Consolas";
// 图标自 P1-7 起全部改为自绘 SVG 掩码（见 `icons.rs`），不再使用 Segoe MDL2 Assets 图标字体。

/// 统一字阶（P1 收紧重叠；整改 UI 建议 §4.3）：页面标题 22 · 区块标题 15 · 正文 13 · 辅助 12 · 微标签 10。
/// 字重差：600（页面 / 区块标题与关键标签） / 500（控件文字） / 400（正文与说明）。
/// 旧 `fs_md 16 / fs_lg 20` 与 `type_dialog_title 18 / type_page_title 26` 的重复档已收敛：
/// `fs_md()` 与 `fs_lg()` 仍保留为别名（分别指向 15 / 22），不再产生新的中间档。
/// 字号随界面缩放走（sc），不随密度变——密度的差异交给高度/间距。
pub fn fs_2xs() -> f32 {
    sc(10.)
}
pub fn fs_xs() -> f32 {
    sc(12.)
}
pub fn fs_sm() -> f32 {
    sc(13.)
}
/// 区块标题 15（旧 16 档收为 15，与 `type_card_heading()` 同值）
pub fn fs_md() -> f32 {
    sc(15.)
}
/// 页面标题 22（旧 20 档收为 22，与 `type_page_title()` / `type_window_title()` 同值）
pub fn fs_lg() -> f32 {
    sc(22.)
}
/// 小字备注行高：紧凑（12px → 18px，1.5 倍）
pub fn lh_xs() -> f32 {
    sc(18.)
}
/// 控件文字行高（13px → 21px，约 1.6 倍）
pub fn lh_sm() -> f32 {
    sc(21.)
}
/// 正文行高：宽松（13px → 21px，约 1.6 倍；P1 收敛：原 24px/14px 随正文降到 13px）
pub fn lh_body() -> f32 {
    sc(21.)
}

/// 字重常量（与 gpui::FontWeight 数值一致，避免组件各自写字面量）
/// 工程感：标题用 BOLD(700)，控件/标签用 SEMIBOLD(600)，正文 REGULAR(400)，
/// 拉开 400 / 600 / 700 三档差距，不再大量使用 500。
pub mod fw {
    pub const REGULAR: u16 = 400;
    pub const MEDIUM: u16 = 500;
    pub const SEMIBOLD: u16 = 600;
    pub const BOLD: u16 = 700;
}

// ===========================================================================
// 4. 间距（4px 基准，8 级；随缩放与密度变化）
// ===========================================================================

pub fn s_1() -> f32 {
    sc(4.) * dk()
}
pub fn s_2() -> f32 {
    sc(8.) * dk()
}
pub fn s_3() -> f32 {
    sc(12.) * dk()
}
pub fn s_4() -> f32 {
    sc(16.) * dk()
}
pub fn s_5() -> f32 {
    sc(20.) * dk()
}
pub fn s_6() -> f32 {
    sc(24.) * dk()
}
pub fn s_7() -> f32 {
    sc(32.) * dk()
}
pub fn s_8() -> f32 {
    sc(48.) * dk()
}

// ===========================================================================
// 5. 圆角（不随缩放变：圆角是几何常数）
// # 分级，禁止所有容器同一圆角
// ===========================================================================

/// 2：微件（复选框 / 快捷键胶囊 / 小徽标）
pub fn r_tight() -> f32 {
    2.
}
/// 0：直角（列表行、表头、分区边界）
pub fn r_none() -> f32 {
    0.
}
/// 4：小控件（小按钮 / 菜单行 / 分段项）
pub fn r_sm() -> f32 {
    4.
}
/// 6：标准按钮 / 输入框 / 行内联动
pub fn r_md() -> f32 {
    6.
}
/// 10：弹窗 / 面板 / 下拉菜单
pub fn r_lg() -> f32 {
    10.
}
/// 14：大块容器（引导卡片 / 特大浮层）
pub fn r_xl() -> f32 {
    14.
}
/// 胶囊（状态标签 / 开关 / 进度条）
pub fn r_pill() -> f32 {
    999.
}

// ===========================================================================
// 6. 尺寸（高度 / 行高）
// ===========================================================================

/// 控件高 32（按钮标准档 / 输入框）
pub fn h_ctl() -> f32 {
    sc(32.)
}
/// 小控件高 26（小按钮 / 分段项）
pub fn h_ctl_sm() -> f32 {
    sc(26.)
}
/// 极小控件高 24（图标按钮）
pub fn h_ctl_xs() -> f32 {
    sc(24.)
}
/// 行高：随密度变（compact 22 / standard 30 / comfortable 40）
pub fn h_row() -> f32 {
    match density() {
        Density::Compact => sc(22.),
        Density::Standard => sc(30.),
        Density::Comfortable => sc(40.),
    }
}
/// 顶栏 32（标题栏 + 菜单栏合并为一条紧凑横栏；P3 由 40 收低，与 views::TOPBAR_H 一致）
pub fn h_bar() -> f32 {
    sc(32.)
}
/// 弹窗头 44（历史令牌：弹窗改为居中图标版式后保留以兼容旧引用）
pub fn h_header() -> f32 {
    sc(44.)
}

// —— 组件几何令牌 ——

/// 分段控件轨道内边距（轨道圆角 − 该内距 = 分段项圆角，恒等式见 `segment_radius()`）
pub fn seg_pad() -> f32 {
    sc(2.)
}
/// 分段项圆角：`r_md() − seg_pad()` = 6 − 2 = 4（嵌套恒等式：外角 − 内距 = 内角）
pub fn segment_radius() -> f32 {
    r_md() - seg_pad()
}

/// 弹窗内边距（对话框统一 20）
pub fn dialog_pad() -> f32 {
    sc(20.)
}
/// 弹窗内容间距（对话框统一 12）
pub fn dialog_gap() -> f32 {
    sc(12.)
}
/// 弹窗窄档宽 420：确认 / 输入 / 结果类
pub fn dialog_w() -> f32 {
    sc(420.)
}
/// 弹窗宽档 520：表单 / 列表类
pub fn dialog_w_wide() -> f32 {
    sc(520.)
}
/// 弹窗超宽档 760：密钥库 / 审计 / 日志这类多列表格（LFEM 特有，非 Arke）
pub fn dialog_w_xl() -> f32 {
    sc(760.)
}
/// 弹窗顶部居中图标块边长 56（Arke 式「大图标 + 居中标题」头部）
pub fn dialog_icon_tile() -> f32 {
    sc(56.)
}
/// 弹窗顶部居中图标字形 26（图标块内居中）
pub fn dialog_icon_glyph() -> f32 {
    sc(26.)
}

/// 开关轨道宽 40 / 高 20 / 拇指 14 / 行程 16
pub fn switch_w() -> f32 {
    sc(40.)
}
pub fn switch_h() -> f32 {
    sc(20.)
}
pub fn switch_thumb() -> f32 {
    sc(14.)
}
pub fn switch_travel() -> f32 {
    switch_w() - switch_thumb() - sc(6.)
}
/// 复选框边长 16、圆角 3
pub fn checkbox_side() -> f32 {
    sc(16.)
}
pub fn checkbox_radius() -> f32 {
    3.
}
/// 菜单行高 30
pub fn menu_row_h() -> f32 {
    sc(30.)
}
/// 菜单最小宽度 216
pub fn menu_w() -> f32 {
    sc(216.)
}

// —— 两栏骨架（P1：左侧窄侧栏 + 右侧主任务区）——
/// 侧栏首选宽度 232（落在 220–260 区间内，逻辑像素；随缩放走，不随密度变）
pub fn sidebar_w() -> f32 {
    sc(232.)
}
/// 侧栏最小宽度 220（窗口再窄也不低于此值；主任务区仍保留可读宽度）
pub fn sidebar_w_min() -> f32 {
    sc(220.)
}
/// 侧栏最大宽度 260（上限，防止侧栏挤占主任务区）
pub fn sidebar_w_max() -> f32 {
    sc(260.)
}
/// 侧栏收起态宽度 56（纯图标窄栏：32px 图标按钮 + 两侧 12px 留白）
pub fn sidebar_collapsed_w() -> f32 {
    sc(56.)
}
/// 结果抽屉宽度：与主任务区等宽（抽屉不跨侧栏，侧栏仍是持久导航）
pub fn drawer_w() -> f32 {
    sc(760.)
}

// —— 图标三档（P1：16 菜单 / 侧栏小图标 · 20 控件内图标 · 24 空状态 / 引导）——
/// 16：菜单 / 侧栏小图标
pub fn icon_sm() -> f32 {
    sc(16.)
}
/// 20：控件内图标
pub fn icon_md() -> f32 {
    sc(20.)
}
/// 24：空状态 / 引导大图标
pub fn icon_lg() -> f32 {
    sc(24.)
}

// ===========================================================================
// 7. 动效（时长与位移；曲线函数在 `motion.rs`）
// 节奏分档：微反馈更快、转场更慢、列表行无动画
// ===========================================================================

/// 微交互：hover / active / 焦点圈 / 图标切换（≤ 100ms）
pub fn dur_fast() -> u64 {
    90
}
/// 菜单 / 下拉 / 提示：只淡入，不位移（瞬时）
pub fn dur_menu() -> u64 {
    60
}
/// 弹窗 / 浮层进场
pub fn dur_normal() -> u64 {
    160
}
/// 退场：比进场更快
pub fn dur_exit() -> u64 {
    90
}
/// 大块内容 / 页面级转场：引导卡片换步、切页（比进场慢一档）
pub fn dur_slow() -> u64 {
    380
}
/// 循环动画：运行中状态点呼吸、加载
pub fn dur_spin() -> u64 {
    1200
}
/// 进场位移：弹窗 / 浮层从下方上浮的距离（逻辑像素）
pub fn motion_rise() -> f32 {
    sc(3.)
}
/// 菜单从锚点下方滑入的距离
pub fn motion_slide() -> f32 {
    sc(6.)
}
/// 引导卡片换步的横向滑入距离
pub fn motion_page() -> f32 {
    sc(18.)
}
/// 阴影抬升（保留字段，兼容历史引用）
pub fn motion_shadow_lift() -> f32 {
    sc(8.)
}

// ===========================================================================
// 8. 排版角色（调用点写「是什么」，不写「多大」）
// ===========================================================================

/// 页标题（引导 / 空状态，字重 600，行高收紧）：统一字阶 22
pub fn type_page_title() -> f32 {
    fs_lg()
}
/// 窗口标题：统一字阶 22
pub fn type_window_title() -> f32 {
    fs_lg()
}
/// 对话框标题：统一字阶 22（与页面标题同档，靠字重与居中区分层级）
pub fn type_dialog_title() -> f32 {
    fs_lg()
}
/// 卡片 / 区块标题：统一字阶 15（与 `fs_md()` 同档）
pub fn type_card_heading() -> f32 {
    fs_md()
}
/// 正文：统一字阶 13（与 `fs_sm()` 同档）
pub fn type_body() -> f32 {
    fs_sm()
}
/// 说明文字：统一字阶 12（与 `fs_xs()` 同档）
pub fn type_caption() -> f32 {
    fs_xs()
}
/// 等宽正文：统一字阶 12（与 `fs_xs()` 同档）
pub fn type_mono() -> f32 {
    fs_xs()
}

// ===========================================================================
// 9. 阴影层级（按需投影：只给真正浮起的层，收紧 / 低模糊 / 硬边界）
// ===========================================================================

/// `elev_1`：接触面投影（开关拇指 / 轻抬升）——1px 接触影，不是全局卡片软阴影。
/// 卡片一律改用边框 + 底色，不再挂此投影。
pub fn elev_1() -> Vec<gpui::BoxShadow> {
    match mode() {
        Mode::Light => vec![gpui::BoxShadow::new(gpui::px(0.), gpui::px(1.), gpui::rgba(0x0a0f1924).into()).blur_radius(gpui::px(2.))],
        Mode::Dark => vec![gpui::BoxShadow::new(gpui::px(0.), gpui::px(1.), gpui::rgba(0x00000080).into()).blur_radius(gpui::px(2.))],
    }
}

/// 浮层（popover / 浮起小面板）：硬边 1px 轮廓 + 短投影，不拉长尾。
pub fn elev_2() -> Vec<gpui::BoxShadow> {
    match mode() {
        Mode::Light => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x0a0f1912).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(6.), gpui::rgba(0x0a0f1936).into())
                .blur_radius(gpui::px(16.))
                .spread_radius(gpui::px(-6.)),
        ],
        Mode::Dark => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x000000b3).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(8.), gpui::rgba(0x00000099).into())
                .blur_radius(gpui::px(20.))
                .spread_radius(gpui::px(-6.)),
        ],
    }
}

/// 对话框阴影（elev_3）：深而紧（不是大范围柔光），确保模态层级一眼可辨。
pub fn elev_3() -> Vec<gpui::BoxShadow> {
    match mode() {
        Mode::Light => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x0a0f190f).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(8.), gpui::rgba(0x0a0f1938).into())
                .blur_radius(gpui::px(24.))
                .spread_radius(gpui::px(-8.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(30.), gpui::rgba(0x0a0f1952).into())
                .blur_radius(gpui::px(64.))
                .spread_radius(gpui::px(-20.)),
        ],
        Mode::Dark => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x000000bf).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(12.), gpui::rgba(0x00000099).into())
                .blur_radius(gpui::px(28.))
                .spread_radius(gpui::px(-8.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(40.), gpui::rgba(0x000000b3).into())
                .blur_radius(gpui::px(80.))
                .spread_radius(gpui::px(-24.)),
        ],
    }
}

/// 菜单阴影：比浮层更紧（贴近锚点）。
pub fn elev_menu() -> Vec<gpui::BoxShadow> {
    match mode() {
        Mode::Light => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x0a0f1914).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(4.), gpui::rgba(0x0a0f1930).into())
                .blur_radius(gpui::px(12.))
                .spread_radius(gpui::px(-4.)),
        ],
        Mode::Dark => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x000000cc).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(6.), gpui::rgba(0x00000099).into())
                .blur_radius(gpui::px(14.))
                .spread_radius(gpui::px(-4.)),
        ],
    }
}

/// 极轻的浮层表面投影（P1）：菜单 / 下拉 / 小浮层统一用它——比 `elev_menu` 更轻，
/// 只给表面一层 1px 轮廓 + 短投影，让浮层与底纸有层级差而不抢焦点。圆角 / 描边 / 投影
/// 与 `popover_*()` 令牌一起构成「统一 popover surface」。
pub fn elev_surface() -> Vec<gpui::BoxShadow> {
    match mode() {
        Mode::Light => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x0a0f1912).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(3.), gpui::rgba(0x0a0f1926).into())
                .blur_radius(gpui::px(10.))
                .spread_radius(gpui::px(-2.)),
        ],
        Mode::Dark => vec![
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(0x000000cc).into())
                .blur_radius(gpui::px(0.))
                .spread_radius(gpui::px(1.)),
            gpui::BoxShadow::new(gpui::px(0.), gpui::px(4.), gpui::rgba(0x00000080).into())
                .blur_radius(gpui::px(12.))
                .spread_radius(gpui::px(-2.)),
        ],
    }
}

/// 焦点环：文字色外扩 2px 的 inset 环（随底色走，高对比硬环，不是固定蓝）。
/// 亮色下是深墨环、暗色下是浅白环，主按钮 / 次级按钮 / 行内链接都清晰可见。
pub fn focus_ring() -> gpui::BoxShadow {
    let ink = text();
    gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba((ink << 8) | 0xb3).into())
        .blur_radius(gpui::px(0.))
        .spread_radius(gpui::px(2.))
        .inset()
}

/// 焦点环（历史别名，指向 `focus_ring`）
pub fn shadow_focus_ring() -> Vec<gpui::BoxShadow> {
    vec![focus_ring()]
}

/// 输入框聚焦环：主色 2px 外扩硬环（低模糊，不用柔光晕）
pub fn input_focus_ring() -> Vec<gpui::BoxShadow> {
    let glow = input_focus_glow();
    vec![gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgba(glow).into())
        .blur_radius(gpui::px(0.))
        .spread_radius(gpui::px(2.))]
}

/// 主按钮投影：按新方向主按钮不再投影（保留函数以兼容旧调用，返回空）。
pub fn elev_accent() -> Vec<gpui::BoxShadow> {
    Vec::new()
}

// ===========================================================================
// 10. 派生工具（由上面令牌推导，不引入新的字面量）
// ===========================================================================

/// 主色之上的次级前景（暗色下主色是亮靛蓝，白字对比不足 → 用深字）
pub fn on_primary_muted() -> u32 {
    on_primary()
}

/// 中性外环颜色（随文字色，不是固定蓝）。
pub fn ring_color() -> u32 {
    (text() << 8) | 0x66
}

/// 焦点环的宽松版（用于无边框的输入 / 列表行）
pub fn ring_color_loose() -> u32 {
    (text() << 8) | 0x40
}

/// 文本选区底色（主色 20% 透明，叠在输入框表面上）
pub fn text_selection() -> u32 {
    match mode() {
        Mode::Light => 0x1f4bd038,
        Mode::Dark => 0x5b86f566,
    }
}

/// 输入框聚焦时的外环（主色，硬环）
pub fn input_focus_glow() -> u32 {
    match mode() {
        Mode::Light => 0x1f4bd059,
        Mode::Dark => 0x5b86f580,
    }
}

/// 半透明白（暗色下主色之上的图标 / 选中态覆盖层）
pub fn white_veil() -> u32 {
    match mode() {
        Mode::Light => 0xffffff4d,
        Mode::Dark => 0xffffff26,
    }
}
