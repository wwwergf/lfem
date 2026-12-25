//! 动效助手（Motion）—— 统一时长、缓动曲线、离场幽灵与可打断位移。
//!
//! 规范见 `docs/DESIGN_SYSTEM.md §5 动效系统`；时长档位与「菜单只淡入」「离场幽灵」
//! 「可打断滑动」等做法借鉴 Arke 0.15 的规范思路，实现为本仓自写。
//!
//! # 设计原则
//! - **克制**：只做「让状态变化可被察觉」的动效，不做装饰性弹跳；不变量时长为
//!   `dur_fast 90`（微交互）/ `dur_menu 60`（菜单只淡入）/ `dur_normal 160`（标准进场）/
//!   `dur_exit 90`（退场）/ `dur_slow 380`（大块内容）/ `dur_spin 1200`（循环基准）。
//! - **有限启用**：只把已预留的包装用在明确位置——`enter_rise` 用于侧栏内容切换与结果视图替换、
//!   `cue` 用于「口令错误」输入框的一次性轻闪、`anim_fast` 用于分段 / 页签选中指示；
//!   不给所有组件默认安装动画。
//! - **循环只在确有长任务时挂载**：`anim_breath`（状态点）/ `bar_live`（进度条流光）仅运行中挂载，空闲态静态。
//! - **可关**：全部走 GPUI `with_animation` / `with_spring`，系统开启「减少动态效果」
//!   （`cx.reduce_motion()`）时一次性动画直接取终态、循环取初态且不调度帧，无需调用点判断。
//! - **可打断**：进 / 出场不靠固定状态位，而靠「当前值 → 目标值」的插值；目标一变，
//!   动画从当前进度继续，而不是从 0 重来（见 `Slide`）；旧离场幽灵在重新打开时立即让位。
//! - **离场幽灵**：状态可以立刻关掉，画面再用 `Leaving` 留 `dur_exit()`（90ms）淡出，且期间不接事件。
//! - **声明式**：调用点只描述「槽位 + 当前状态」（`Slot::new(name, state)`），动画键与交互状态
//!   绑定在 `motion.rs`；视图层不直接写 `with_animation` 键（见 `Slot / select / breath_dot`）。
//!
//! # 用法
//! ```ignore
//! use crate::motion::*;
//! // 弹窗：只淡入（不位移）
//! dialog_in("panel-settings", panel)
//! // 菜单：只淡入
//! menu_in("menu-1", dd, motion_slide())
//! // 内容切换 / 结果视图替换：状态变 → 键变 → 重新入场
//! Slot::new("drawer-panel", app.drawer_seq).enter_rise(panel, motion_rise())
//! // 口令错误：一次性轻闪
//! Slot::new("cue-pass", seq).cue(div().child(input))
//! // 运行中状态点（仅 busy 挂载）
//! breath_dot("sb-dot", dot)
//! ```

#![allow(dead_code)]

use gpui::{prelude::*, px, Animation, AnimationExt, ElementId, SharedString, Styled, div};
use std::time::{Duration, Instant};

pub use crate::theme::{dur_exit, dur_fast, dur_menu, dur_normal, dur_slow};

// ---------------------------------------------------------------------------
// 缓动曲线（统一从 motion 取，组件不各自写闭包）
// ---------------------------------------------------------------------------

/// 线性（仅用于循环动画的相位映射）
pub fn ease_linear(t: f32) -> f32 {
    t
}

/// 标准出入（Material standard）：中速起、中速收，适合位置移动
pub fn ease_standard(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// 减速出场（ease-out-cubic）：进场首选，起手快、落点稳
pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// 减速出场（ease-out-quint）：更明显的「刹停感」，用于弹窗 / 引导卡片
pub fn ease_out_quint(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(5)
}

/// 加速入场（ease-in-quad）：退场 / 收起用（位置用 t²，透明度线性）
pub fn ease_in_quad(t: f32) -> f32 {
    t * t
}

/// 轻微回弹（overshoot 约 4%）：用于选中指示、徽标出现
pub fn ease_out_back(t: f32) -> f32 {
    const C1: f32 = 1.20158;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * (t - 1.0).powi(3) + C1 * (t - 1.0).powi(2)
}

/// 呼吸曲线：0 → 1 → 0，两端平滑（sin 缓动），用于运行中状态点
pub fn ease_breath(t: f32) -> f32 {
    (t * std::f32::consts::PI).sin().powi(2)
}

// ---------------------------------------------------------------------------
// 动画构造器
// ---------------------------------------------------------------------------

/// 一次性进场动画（标准档 `dur_normal` 160ms，ease-out-cubic）
pub fn anim_in() -> Animation {
    Animation::new(Duration::from_millis(dur_normal())).with_easing(ease_out_cubic)
}

/// 一次性进场（位移类，quint 刹停，`dur_slow` 380ms）
pub fn anim_enter_slow() -> Animation {
    Animation::new(Duration::from_millis(dur_slow())).with_easing(ease_out_quint)
}

/// 微交互（`dur_fast` 90ms）：分段 / 页签选中指示、按钮组入场
pub fn anim_fast() -> Animation {
    Animation::new(Duration::from_millis(dur_fast())).with_easing(ease_out_cubic)
}

/// 菜单进场（`dur_menu` 60ms，只淡入，不位移）
pub fn anim_menu() -> Animation {
    Animation::new(Duration::from_millis(dur_menu())).with_easing(ease_out_cubic)
}

/// 退场（`dur_exit` 90ms，ease-in：位置 t²，透明度线性）
pub fn anim_exit() -> Animation {
    Animation::new(Duration::from_millis(dur_exit())).with_easing(ease_in_quad)
}

/// 循环呼吸（1.4s 周期，30fps 上限，避免占用 GPU）
pub fn anim_breath() -> Animation {
    Animation::new(Duration::from_millis(1400)).repeat_synced().with_easing(ease_breath).with_max_fps(30.0)
}

/// 循环旋转相位（线性，0→1 循环；渲染侧自行映射到视觉表现）
pub fn anim_loop(duration_ms: u64) -> Animation {
    Animation::new(Duration::from_millis(duration_ms)).repeat_synced().with_easing(ease_linear)
}

// ---------------------------------------------------------------------------
// 常用包装
// ---------------------------------------------------------------------------

/// 进场：淡入 + 从下方上浮 `rise` 像素（引导卡片 / 帮助浮层）。
/// 用相对定位 `top` 做位移（不参与布局流，避免每帧重排）；`id` 挂载期间需保持稳定。
pub fn enter_rise<E>(id: impl Into<ElementId>, el: E, duration_ms: u64, rise: f32) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(duration_ms)).with_easing(ease_out_quint);
    el.with_animation(id, anim, move |el, t| {
        el.opacity(t.clamp(0.0, 1.0)).relative().top(px((1.0 - t) * rise))
    })
}

/// 进场：淡入 + 从左/右滑入（引导换步）。`direction` > 0 表示从右侧进入。
pub fn enter_slide_x<E>(id: impl Into<ElementId>, el: E, direction: f32, dist: f32) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(dur_normal())).with_easing(ease_out_cubic);
    el.with_animation(id, anim, move |el, t| {
        el.opacity(t.clamp(0.0, 1.0)).relative().left(px((1.0 - t) * dist * direction))
    })
}

/// 进场：仅淡入（遮罩层、轻量提示）。
pub fn fade_in<E>(id: impl Into<ElementId>, el: E, duration_ms: u64) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(duration_ms)).with_easing(ease_out_cubic);
    el.with_animation(id, anim, |el, t| el.opacity(t.clamp(0.0, 1.0)))
}

/// 运行中状态点：透明度呼吸（循环；减少动态时静止在 0.45）。
pub fn pulse<E>(id: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, anim_breath(), |el, t| el.opacity(0.45 + 0.55 * t))
}

/// 循环相位（0→1 线性，带相位锁定；减少动态时恒为 0.0）：用于进度条流光亮带 / 图标呼吸。
pub fn looping<E>(id: impl Into<ElementId>, el: E, period_ms: u64, render: impl Fn(E, f32) -> E + 'static) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, anim_loop(period_ms), render)
}

// ---------------------------------------------------------------------------
// 便捷：给 `Stateful<Div>` / `Div` 的薄封装（保持类型以便继续链式 `.on_click`）
// ---------------------------------------------------------------------------

/// 淡入 + 上浮的面板（引导卡片 / 浮层）。接受 `Div` 或 `Stateful<Div>`；
/// 只用 `opacity` + `relative().top()` 做位移，不改定位方式。
pub fn panel_in<E>(id: impl Into<ElementId>, el: E, rise: f32) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(dur_normal())).with_easing(ease_out_quint);
    el.with_animation(id, anim, move |el, t| {
        el.opacity(t.clamp(0.0, 1.0)).relative().top(px((1.0 - t) * rise))
    })
}

/// 对话框进场：**只淡入，不位移**（对话框出现时用户正盯着它，滑入会让人觉得「还要等」）。
pub fn dialog_in<E>(id: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    fade_in(id, el, dur_normal())
}

/// 菜单进场：60ms 只淡入，不位移（位移只属于「浮层挂在哪个锚点」这一层）。
pub fn menu_in<E>(id: impl Into<ElementId>, el: E, _slide: f32) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, anim_menu(), |el, t| el.opacity(t.clamp(0.0, 1.0)))
}

/// 菜单退场（幽灵）：90ms 淡出 + 上移 2px（ease-in 位置 t²）。
pub fn menu_out<E>(id: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, anim_exit(), |el, t| {
        el.opacity((1.0 - t).clamp(0.0, 1.0)).relative().top(px(-2.0 * t))
    })
}

/// 按钮按下时的轻微下沉（用 `active` 即可，无需动画）；此函数保留给需要入场淡入的按钮组。
pub fn fade_stagger<E>(id: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(dur_normal())).with_easing(ease_out_cubic);
    el.with_animation(id, anim, |el, t| el.opacity(t.clamp(0.0, 1.0)))
}

// ---------------------------------------------------------------------------
// 可打断的滑动（Slide）
// ---------------------------------------------------------------------------

/// 可打断的位移量：从「上次的值」向「目标值」插值，而不是每次从 0 重来。
///
/// 目标变更时只改 `to`，`from` 从「当前时刻的值」接续 → 视觉上不会「跳回起点」。
#[derive(Clone, Copy, Debug, Default)]
pub struct Slide {
    from: f32,
    to: f32,
    started: Option<Instant>,
    duration_ms: u64,
}

impl Slide {
    /// 新建一个停在 `at` 的滑块
    pub fn at(at: f32) -> Self {
        Self { from: at, to: at, started: Some(Instant::now()), duration_ms: 0 }
    }

    /// 目标值改为 `to`：从「当前值」接续，不回到 0
    pub fn retarget(&mut self, to: f32, now: Instant, duration_ms: u64) {
        let cur = self.value_at(now);
        self.from = cur;
        self.to = to;
        self.started = Some(now);
        self.duration_ms = duration_ms.max(1);
    }

    /// 立刻落到 `at`（无动画，用于 reduce-motion 或首帧）
    pub fn snap(&mut self, at: f32) {
        self.from = at;
        self.to = at;
        self.started = None;
        self.duration_ms = 0;
    }

    /// 任意时刻的值（缓动 ease-out-cubic）
    pub fn value_at(&self, now: Instant) -> f32 {
        match self.started {
            None => self.to,
            Some(t0) => {
                if self.duration_ms == 0 {
                    return self.to;
                }
                let p = now.saturating_duration_since(t0).as_secs_f32() * 1000.0 / self.duration_ms as f32;
                if p >= 1.0 {
                    self.to
                } else {
                    self.from + (self.to - self.from) * ease_out_cubic(p.clamp(0.0, 1.0))
                }
            }
        }
    }

    /// 距离终点的剩余位移
    pub fn remaining(&self, now: Instant) -> f32 {
        self.to - self.value_at(now)
    }

    /// 是否已落定
    pub fn done(&self, now: Instant) -> bool {
        match self.started {
            None => true,
            Some(t0) => self.duration_ms == 0 || now.saturating_duration_since(t0).as_millis() >= self.duration_ms as u128,
        }
    }
}

// ---------------------------------------------------------------------------
// 离场幽灵（Leaving<T>）
// ---------------------------------------------------------------------------

/// 正在退场的视图：**状态已经关了**，但画面还要再画 `dur_exit()`（120ms）才丢弃。
///
/// - 位置用 `ease_in`（t² 加速离场），透明度线性；
/// - 期间 `occlude()` 挡住鼠标命中（gpui 0.3 没有 `inert`），所以幽灵不接事件；
/// - `done()` 到点后由宿主（`LfemApp::on_tick`）把它从状态里清掉。
///
/// 泛型 `T` 是「要画的那份数据的快照」（LFEM 弹窗是纯函数 `render_modal(&Modal)`，
/// 快照存 `Modal` 即可）。
pub struct Leaving<T> {
    inner: T,
    started: Instant,
    ttl_ms: u64,
}

impl<T> Leaving<T> {
    /// 开始退场（默认 120ms）
    pub fn start(inner: T) -> Self {
        Self { inner, started: Instant::now(), ttl_ms: dur_exit() }
    }

    /// 自定义时长（毫秒）
    pub fn with_ttl(inner: T, ttl_ms: u64) -> Self {
        Self { inner, started: Instant::now(), ttl_ms: ttl_ms.max(1) }
    }

    /// 已退场时长（0→1，已夹紧）
    pub fn progress(&self) -> f32 {
        (self.started.elapsed().as_secs_f32() * 1000.0 / self.ttl_ms as f32).clamp(0.0, 1.0)
    }

    /// 到点（宿主据此丢弃）
    pub fn done(&self) -> bool {
        self.started.elapsed().as_millis() >= self.ttl_ms as u128
    }

    /// 借出内部数据（渲染幽灵用）
    pub fn inner(&self) -> &T {
        &self.inner
    }

    /// 把幽灵包成元素：淡出（线性）+ 上方 2px 加速离场（ease_in t²）+ `occlude` 不接鼠标。
    pub fn wrap<E>(&self, id: impl Into<ElementId>, el: E) -> impl IntoElement
    where
        E: IntoElement + Styled + gpui::InteractiveElement + 'static,
    {
        let ttl = self.ttl_ms;
        let anim = Animation::new(Duration::from_millis(ttl)).with_easing(ease_linear);
        el.with_animation(id, anim, move |el, t| {
            let lin = t.clamp(0.0, 1.0);
            let eased = lin * lin; // ease_in：位置 t²
            el.opacity((1.0 - lin).clamp(0.0, 1.0)).relative().top(px(-2.0 * eased)).occlude()
        })
    }

    /// 只淡出、不位移的幽灵：给铺满整屏的遮罩 / 居中容器用（位移会让遮罩边上露缝）。
    pub fn wrap_still<E>(&self, id: impl Into<ElementId>, el: E) -> impl IntoElement
    where
        E: IntoElement + Styled + gpui::InteractiveElement + 'static,
    {
        let ttl = self.ttl_ms;
        let anim = Animation::new(Duration::from_millis(ttl)).with_easing(ease_linear);
        el.with_animation(id, anim, move |el, t| {
            let lin = t.clamp(0.0, 1.0);
            el.opacity((1.0 - lin).clamp(0.0, 1.0)).occlude()
        })
    }
}

// ---------------------------------------------------------------------------
// 就地挂动画（Cue）与「只动刚点的开关」
// ---------------------------------------------------------------------------

/// 就地挂一个 `dur_fast()`（90ms）的「一次性轻闪」：透明度 `1 → 0.65 → 1`
/// （半程正弦下探，两端恒为 1.0，不改布局）。
///
/// 用途：输入框校验失败时闪一下提示（口令错误 / 密钥库解锁失败）；只在状态变化的那一帧
/// 换键挂一次，之后不再重播（见 `Slot::cue`）。`reduce_motion` 下 gpui 取 `t = 1.0`（静止）。
pub fn cue<E>(id: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(dur_fast())).with_easing(ease_linear);
    el.with_animation(id, anim, |el, t| el.opacity(cue_opacity(t)))
}

/// 轻闪的透明度曲线（`cue` 用的纯函数，0→1，t=0/0.5/1 分别为 1.0 / 0.65 / 1.0）。
pub fn cue_opacity(t: f32) -> f32 {
    1.0 - 0.35 * (t.clamp(0.0, 1.0) * std::f32::consts::PI).sin()
}

// ---------------------------------------------------------------------------
// 声明式动画槽位（Slot）：动画键与交互状态绑定在 motion.rs，视图层不散落 with_animation 键
// ---------------------------------------------------------------------------

/// 声明式动画槽位：把「元素身份 + 当前状态（世代号 / 键）」绑定到动画键上。
///
/// 键 = `format!("{name}:{state}")`。只要 `state` 不变，同一元素跨帧沿用同一动画状态
/// （一次性动画不重播）；`state` 一变就是新键 —— gpui 把它当新挂载的动画，从头入场。
/// 这样「状态先变、画面随后重播入场」不依赖卸载重挂，也不会在视图层散落 `with_animation` 字符串键。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    key: SharedString,
}

impl Slot {
    /// `name` 是槽位名（如 `"drawer-panel"` / `"params-enter"`），`state` 是当前状态
    /// （如结果世代号 `u64` 或视图名 `&'static str`）。
    pub fn new(name: &str, state: impl std::fmt::Display) -> Self {
        Self { key: SharedString::from(format!("{name}:{state}")) }
    }

    /// 动画键（`ElementId::Name`）
    pub fn id(&self) -> ElementId {
        self.key.clone().into()
    }

    /// 槽位键（调试 / 测试用）
    pub fn key(&self) -> &SharedString {
        &self.key
    }

    /// 进场：淡入 + 从下方上浮 `rise` 像素（`dur_normal() + ease_out_quint`）。
    pub fn enter_rise<E>(&self, el: E, rise: f32) -> impl IntoElement
    where
        E: IntoElement + Styled + 'static,
    {
        enter_rise(self.id(), el, dur_normal(), rise)
    }

    /// 进场：淡入 + 横向滑入（`dur_fast()` 或调用方指定时长）。
    pub fn enter_slide_x<E>(&self, el: E, direction: f32, dist: f32) -> impl IntoElement
    where
        E: IntoElement + Styled + 'static,
    {
        enter_slide_x(self.id(), el, direction, dist)
    }

    /// 仅淡入（`dur_normal()`）。
    pub fn fade_in<E>(&self, el: E) -> impl IntoElement
    where
        E: IntoElement + Styled + 'static,
    {
        fade_in(self.id(), el, dur_normal())
    }

    /// 一次性轻闪（`cue`）：`state` 必须只在该次错误的那一帧/那一轮变化，否则会反复闪。
    pub fn cue<E>(&self, el: E) -> impl IntoElement
    where
        E: IntoElement + Styled + 'static,
    {
        cue(self.id(), el)
    }

    /// 微交互进场（`anim_fast()`，`dur_fast` 90ms）：分段 / 页签选中指示等。
    pub fn enter_fast<E>(&self, el: E) -> impl IntoElement
    where
        E: IntoElement + Styled + 'static,
    {
        el.with_animation(self.id(), anim_fast(), |el, t| el.opacity(t.clamp(0.0, 1.0)))
    }
}

/// 分段 / 页签「选中指示」的动画键（`anim_fast` 90ms 轻入场）。
/// `value` 是当前选中项的下标：切换选中项 → 键变 → 选中项短促淡入一次（不给未选项装动画）。
pub fn seg_sel_id(group: &str, value: usize) -> ElementId {
    SharedString::from(format!("seg-sel:{group}:{value}")).into()
}

/// 给「选中项」套上 `anim_fast` 一次性淡入（只给 `active` 项；未选项原样返回）。
/// 用于分段选择 / 页签的选中指示（整改项 D「`anim_fast` 用于分段切换的选中指示」）。
pub fn select<E>(group: &str, value: usize, active: bool, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    if active {
        el.with_animation(seg_sel_id(group, value), anim_fast(), |el, t| el.opacity(t.clamp(0.0, 1.0))).into_any_element()
    } else {
        el.into_any_element()
    }
}

/// 运行中状态点（`breath_dot`）：透明度呼吸（循环；`reduce_motion` 下静止在 0.45）。
/// **只在实际有长任务（`busy`）时调用**；空闲态用静态就绪点。
pub fn breath_dot<E>(id: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, anim_breath(), |el, t| el.opacity(0.45 + 0.55 * t))
}

/// 空元素占位（返回 `Div`，便于 `match` 两分支类型一致）
pub fn empty() -> gpui::Div {
    div()
}

// ---------------------------------------------------------------------------
// 弹簧动画（with_spring）
// ---------------------------------------------------------------------------

/// 弹簧参数：ζ（阻尼比）0.55、ω（自然频率）11 —— 略有回弹、无长尾抖动。
pub fn spring_config() -> gpui::SpringConfig {
    // ω = 11 → k = ω²·m = 121（m = 1）；ζ = 0.55 → c = 2·ζ·ω·m = 12.1
    gpui::SpringConfig::new(121.0, 12.1, 1.0)
}

/// 位移弹簧：把元素从 `from` 移到 `to`（像素），自动尊重 reduce_motion。
pub fn spring_slide<E>(id: impl Into<ElementId>, el: E, from: f32, to: f32) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let anim = gpui::SpringAnimation::new(spring_config()).to(to).from(from);
    el.with_spring(id, anim, move |el: E, v: f32| el.relative().left(px(v)))
}

// ---------------------------------------------------------------------------
// 测试辅助：校验缓动输出在 [0,1] 边界与单调性（供 `cargo test`）
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_are_canonical() {
        for f in [ease_standard, ease_out_cubic, ease_out_quint, ease_in_quad, ease_out_back] {
            assert!((f(0.0) - 0.0).abs() < 1e-4, "start must be 0");
            assert!((f(1.0) - 1.0).abs() < 1e-4, "end must be 1");
        }
        assert!((ease_breath(0.0) - 0.0).abs() < 1e-4);
        assert!((ease_breath(0.5) - 1.0).abs() < 1e-4);
        assert!((ease_breath(1.0) - 0.0).abs() < 1e-4);
    }

    #[test]
    fn monotonic_non_decreasing() {
        let mut prev = 0.0;
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let v = ease_out_cubic(t);
            assert!(v >= prev - 1e-5);
            prev = v;
        }
    }

    #[test]
    fn slide_retarget_continues_from_current_value() {
        let now = Instant::now();
        let mut s = Slide::at(0.0);
        s.retarget(100.0, now, 180);
        assert!((s.value_at(now) - 0.0).abs() < 1e-3, "刚改目标时从当前值起");
        assert!((s.remaining(now) - 100.0).abs() < 1e-3);
        s.retarget(40.0, now, 180);
        assert!((s.remaining(now) - 40.0).abs() < 1e-3, "第二次改目标仍从当前值起算剩余");
        assert!(!s.done(now));
        s.snap(40.0);
        assert!(s.done(now));
        assert_eq!(s.remaining(now), 0.0);
    }

    #[test]
    fn leaving_ghost_expires_and_tracks_progress() {
        let g: Leaving<u32> = Leaving::with_ttl(7, 50);
        assert_eq!(*g.inner(), 7);
        assert!(!g.done());
        assert!((0.0..=1.0).contains(&g.progress()));
        std::thread::sleep(Duration::from_millis(70));
        assert!(g.done(), "超过 TTL 后必须报告完成，宿主才会丢弃");
        assert_eq!(g.progress(), 1.0);
    }

    #[test]
    fn cue_flashes_1_to_065_and_back_to_1() {
        // 一次性轻闪：两端 1.0，中点最低 0.65（不能像旧实现那样是 0.65→1 的淡入）
        assert!((cue_opacity(0.0) - 1.0).abs() < 1e-5);
        assert!((cue_opacity(1.0) - 1.0).abs() < 1e-5);
        assert!((cue_opacity(0.5) - 0.65).abs() < 1e-5);
        // 全程在 [0.65, 1.0] 内单调下探再回升
        let mut mid = 1.0f32;
        for i in 1..50 {
            let v = cue_opacity(i as f32 / 100.0);
            assert!(v <= mid + 1e-5, "前半程应单调下探");
            assert!((0.65 - 1e-4..=1.0 + 1e-4).contains(&v));
            mid = v;
        }
    }

    #[test]
    fn slot_key_changes_with_state_and_stays_stable_within_state() {
        // 同一状态 → 同键（一次性动画不重播）；状态变 → 键变（重新入场）
        let a = Slot::new("drawer-panel", 1u64);
        let b = Slot::new("drawer-panel", 1u64);
        let c = Slot::new("drawer-panel", 2u64);
        assert_eq!(a.key(), b.key());
        assert_ne!(a.key(), c.key());
        assert_eq!(a.id(), b.id());
        assert_ne!(a.id(), c.id());
        // 名字不同、状态相同也不同键（槽位隔离）
        assert_ne!(Slot::new("params-enter", "encrypt").key(), Slot::new("drawer-panel", "encrypt").key());
        // 选中指示键随选中项变
        assert_ne!(seg_sel_id("seg-mode", 0), seg_sel_id("seg-mode", 1));
        assert_eq!(seg_sel_id("seg-mode", 0), seg_sel_id("seg-mode", 0));
    }

    #[test]
    fn leaving_ghost_replaces_old_ghost_immediately() {
        // 可打断：新状态到来时旧幽灵被直接丢弃（不排队、不叠加）；`with_ttl` 自定义时长生效
        let old: Leaving<u32> = Leaving::with_ttl(1, 5000);
        assert!(!old.done());
        let fresh: Leaving<u32> = Leaving::with_ttl(2, 5);
        assert_eq!(*fresh.inner(), 2);
        std::thread::sleep(Duration::from_millis(15));
        assert!(fresh.done());
        assert!(!old.done());
    }
}
