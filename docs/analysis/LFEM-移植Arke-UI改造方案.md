# LFEM 移植 Arke UI 体系改造方案

> 分析对象：LFEM 桌面端（`apps/desktop`，9,909 行，Rust + GPUI 0.3）对照 Arke 0.15.0 UI 体系
> 数据来源：本地源码直读（`apps/desktop/src/{theme,motion,widgets,views,app,text_input}.rs`、`docs/DESIGN_SYSTEM.md`）+ 本目录 4 份 Arke 报告
> 分析日期：2026-12-24
> 产物形态：HTML + Markdown
> 类型：改造方案
> 对比对象：Arke 0.15.0 `crates/ui`（theme 3248 行 / motion 1165 行 / 16 组件模块）↔ LFEM `apps/desktop/src`（theme 273 行 / motion 213 行 / widgets 747 行）
> 副题：P0 十二项、P1 九项、P2 六项：按「可直接抄数值 / 要改造 / 只能学思路」三档排期，每项带现状行号、改法与验收断言
> 结论：LFEM 的差距**不在视觉好不好看，在结构**——只有浅色一套、token 是常量不是函数、控件只有「常态 +  hover」两态、没有离场动效、没有守卫测试。**P0 只需 1–2 周**（token 函数化 + 五态/焦点环 + 守卫 + 弹窗收窄 + 暗色），就能拿到 Arke 80% 的观感与 90% 的纪律；**P1 的 3–5 周**（Leaving 幽灵、可打断滑动、组件重写、图标迁 SVG）才是「像 Arke」的临门一脚。

## 0. 合规红线（先读这一节）

Arke 是 **AGPL-3.0-only + NOTICE 附加条款**；LFEM 是 **MIT**。本方案的所有代码骨架均为**按 Arke 的规范数值与规则重新编写**，不含 Arke 源文件内容。

| 要做 | 不要做 |
| --- | --- |
| 抄**数值**（色值、透明度、间距、圆角、时长、曲线参数） | 不要整文件复制 `.rs`（触发 copyleft + 署名/来源/改名义务） |
| 抄**结构**（语义函数分层、五态、离场幽灵的思路） | 不要把 `text_input.rs` 3791 行搬过来 |
| 抄**方法**（源码守卫测试、对比度断言） | 不要抄 `docs/design.md` 的文字（改写为 LFEM 自己的规范） |
| 重写实现，变量名/注释/组织全部自写 | 不要保留 Arke 的注释痕迹（`Copyright (C) 2026 Koimsurai` 之类） |

> **执行状态（2026-12-23）**：P0 12 项已全部落地（令牌函数化 / 暗色 / 五态 + 焦点环 / 弹窗收窄 / 守卫 / reduce_motion 真接入 / 字面色归零）；
> P1 前 4 项 + P1-6（`Leaving` 离场幽灵、`MENU 80ms`、`Slide` 可打断、`Cue`、`Switch` + `LAST_TOGGLE`）已落地；
> P1-5（组件 `RenderOnce` 化）、P1-7（图标 SVG）、P1-8（KeyStop 焦点陷阱）、P1-9（a11y 深化）与 P2 各项仍待办。
> 本文 §1 的「改前基线」数字保留作为对照，不要当成当前值。

## 1. 现状基线（同一口径实测）

### 1.1 规模与结构

| 文件 | 行数 | 角色 | Arke 对应 | 差距 |
| --- | --- | --- | --- | --- |
| `theme.rs` | 273 | 150 个 `pub const` | `theme.rs` 3248 行，165 个 `pub fn` | **常量 → 函数化** |
| `motion.rs` | 213 | 6 条曲线 + 9 个包装 | `motion.rs` 1165 行，5 时长 + 4 曲线 + 9 组合子 | **无离场/无打断/无 reduce_motion 实现** |
| `widgets.rs` | 747 | 20+ 个 `pub fn` 拼装函数 | `components/` 16 模块 / 37 导出 | **无独立组件类型、无五态** |
| `views.rs` | 2716 | 全部界面渲染（`modal_vault` 373 行、`render_guide` 312 行…） | `app` 87358 行（分功能） | 需要按组件重排 |
| `app.rs` | 2742 | 根渲染 + 全部消息处理 | `app.rs` / 分功能 | — |
| `text_input.rs` | 657 | 输入控件（含 IME） | 3791 行 | 结构尚可，需补 a11y |
| `webauthn.rs`/`jobs.rs`/`files.rs`/`dialog.rs` | 538/1092/386/294 | 业务 | — | — |
| `docs/DESIGN_SYSTEM.md` | 526 | 设计规范（含 §6.3 已知缺口） | `docs/design.md` 202 行 | 文档本身质量好，缺执行 |

### 1.2 令牌体系对照

| 维度 | LFEM 现状 | Arke 做法 | 差距等级 |
| --- | --- | --- | --- |
| 色板 | 14 档 Slate + 9 档 Indigo + 紫/绿/琥珀/红，共约 40 常量（`theme.rs:36–85`） | 4 套 `Palette`（LIGHT/DARK/GRAY/PURE） | 缺暗色 |
| 语义色 | `BG/SURFACE/SURFACE2/SURFACE3`、`LINE/LINE_SOFT/LINE_STRONG`、`TEXT/NEUTRAL/MUTED/FAINT/PLACEHOLDER`、`PRIMARY*`、`SUCCESS/WARN/ERROR*`、`SELECTED_ROW`、`SCRIM`（`theme.rs:88–198`） | 165 个 `pub fn`，每个 = 墨色 × alpha 叠纸面 | 语义名齐，但**是常量**，无法随缩放/暗色变 |
| 表面 | 4 级 + `SIDEBAR/TITLEBAR/TITLEBAR_END/MENUBAR/STATUSBAR/TOPBAR` 等（`theme.rs:93–198`） | 4 级 + `surface()` 系列函数 + 材质（Mica/Acrylic） | 多套「硬编码表面」是暗色改造的债 |
| 字体 | `UI_FONT "Microsoft YaHei UI"`、`MONO_FONT "Consolas"`、`ICON_FONT "Segoe MDL2 Assets"`（`theme.rs:204–206`） | `Segoe UI Variable Text` + `Cascadia Mono`，图标 133 SVG | 图标字体要迁 SVG |
| 字号 | 4 档：`FS_XS 12 / FS_SM 13 / FS_MD 16 / FS_LG 20`（`theme.rs:209–212`） | 角色名 `type_*` 11 种 + `fs_11..30` | **角色名缺失**；无缩放因子 |
| 间距 | 8 级 `S1..S8` = 4/8/12/16/20/24/32/48（`theme.rs:230–237`） | `s_2..s_32` 函数 + 密度 | 是常量（不随密度变） |
| 圆角 | `R_SM 6 / R_MD 8 / R_LG 12 / R_XL 16 / R_PILL 999`（`theme.rs:243–248`） | `r_4/r_8/r_12/R_FULL` + **外角减内距=内角** | 有 `R_XL 16` 被弹窗用到过大 |
| 阴影 | `shadow_card/pop/accent/focus`（`widgets.rs:717–743`） | 7 档 `elev_*` + 分段控件 thumb | 无层级命名；无亮暗分支 |
| 动效 | 时长 `120/200/320/1200`、位移 `10/6/14`（`theme.rs:255–269`） | 5 时长 `FAST/MENU/BASE/EXIT/FLASH` + `NUDGE/SLIDE/SLIDE_LG` + 曲线 | **缺 `EXIT`/`MENU 80`**；位移量偏大（10 vs 4） |
| 交互范围 | 无缩放、无密度、无暗色、无 accent | 80–150% 缩放 × 90–200% 字号 × 3 密度 × 3 暗色 × 9 accent | 结构级差距 |
| 守卫 | 无 | `source_checks.rs` 2 条 + `theme.rs` 2 条 | **直接可抄** |

### 1.3 绕过令牌的实测（这是 P0 的核心工作量）

| 模式 | 总数 | 分布 | 说明 |
| --- | --- | --- | --- |
| `theme.rs` 外十六进制字面量 | **33** | `widgets.rs` 23 / `views.rs` 8 / `text_input.rs` 2 | 全部要归到语义令牌 |
| `text_size(px(` | **98** | views 74 / widgets 22 / app 1 / text_input 1 | 全部要归到 `fs_*` 或角色 |
| `.rounded(` 裸值 | **54** | views 36 / widgets 17 / text_input 1 | 全部要归到 `r_*` |
| `.shadow(` 裸值 | **20** | views 11 / widgets 8 / text_input 1 | 全部要归到 `elev_*` |
| `px(...)` 字面量（views） | **349** | `px(8)` 37、`px(12)` 37、`px(6)` 36、`px(5)` 20、`px(10)` 18… | 全部要归到 `s_*` |
| `p/px/py/gap(px(`（views+widgets） | **218** | — | 全部要归到 `s_*` |
| `S*` / `R_*` 令牌使用 | 52 次 | — | 令牌有了但没被用 |
| `FS_*` 使用 | 98 次 | — | 同上 |

**读法**：LFEM 不是「没有令牌」，是「令牌有了但被绕开」。33 处字面色 + 98 处裸字号 + 54 处裸圆角 + 20 处裸阴影 + 349 处裸 px，是 P0 的**实际工作量**。

### 1.4 控件状态覆盖（实测）

| 控件 | 默认 | hover | active | focus_visible | disabled | 文件/行 |
| --- | --- | --- | --- | --- | --- | --- |
| `checkbox` | 有 | **无** | **无** | **无** | 无 | `widgets.rs:268` |
| `seg_item` | 有 | 有 | **无** | **无** | 无 | `widgets.rs:386` |
| `tab` | 有 | 有 | 有 | 仅 border | 无 | `widgets.rs:482` |
| `btn`（4 变体） | 有 | 有 | 有 | 有（`shadow_focus`） | 无 | `widgets.rs:98–155` |
| `win_button` | 有 | 有 | 有 | **无** | 无 | `widgets.rs:547` |
| `kbd`/`card`/`chip`/`bar` | 有 | — | — | — | — | — |

全项目 `tab_stop` / `tab_index` 出现 **2 次**（`tab()` 的 `tab_stop(true)`）——非输入控件几乎没有键盘可达性。`docs/DESIGN_SYSTEM.md §6.3` 自己也写了：「非输入控件无 Tab 遍历/激活、无 aria_invalid/aria_modal/aria_keyboard_shortcut」。

### 1.5 动效现状（实测）

`motion.rs` 有 6 条曲线（`ease_linear:32`、`ease_standard:37`、`ease_out_cubic:46`、`ease_out_quint:51`、`ease_in_quad:56`、`ease_out_back:61`、`ease_breath:68`）、9 个包装（`anim_in:77`、`anim_enter_slow:82`、`anim_fast:87`、`anim_breath:92`、`anim_loop:97`、`enter_rise:107`、`enter_slide_x:118`、`fade_in:129`、`pulse:138`、`looping:146`、`panel_in:159`、`menu_in:171`、`fade_stagger:179`）。

**实际调用**（全项目 grep）：`fade_in` × 3、`panel_in` × 3、`menu_in` × 1、`anim_breath` × 1、`anim_loop` × 1。**213 行的动效库，被用了 9 次**。

| 问题 | 说明 |
| --- | --- |
| 没有 `EXIT` 时长，没有离场动画 | 关弹窗 = 瞬间消失（`views.rs` 里关模态是直接 `self.modal = None`） |
| 没有 `MENU 80ms` | `menu_in` 写死 160ms，比 Arke 的 `MENU 80` 长一倍，菜单会「肉」 |
| 没有「可打断」概念 | `panel_in` 每次都是从头播，没有 `Slide`/`remaining` |
| 没有 reduce_motion 的实际门控 | 注释（`motion.rs:8`）说「`cx.reduce_motion()` 自动呈现终态」，但全项目 **0 处** `reduce_motion` 调用（grep 只命中这行注释）——**这是个真 bug**：文档承诺了不存在的功能 |
| 没有 `Leaving<T>` | 关掉的弹窗/菜单不能被「幽灵」留住 120ms |
| 位移量偏大 | `MOTION_RISE 10` vs Arke `NUDGE 4`；`MOTION_SLIDE 6` vs `SLIDE 8`（方向不同，其实 6 可接受） |

## 2. 总路线图：三阶段、27 项

| 阶段 | 目标 | 项数 | 工作量 | 验收标准 |
| --- | --- | --- | --- | --- |
| **P0** | 结构止血：令牌函数化、五态、守卫、弹窗收窄、暗色 | 12 | 1–2 周 | 33+98+54+20 归零；守卫测试绿；暗色可切；弹窗 420/520 |
| **P1** | 动效与组件：离场幽灵、可打断、组件重写、图标 SVG | 9 | 3–5 周 | 关弹窗有淡出；菜单 80ms；6 组件成 `RenderOnce`；图标无字体依赖 |
| **P2** | 打磨与生态：测试夹具、a11y 断言、材质、密度、accent | 6 | 2–3 周 | `testing` 夹具可用；a11y 断言覆盖 3 类；密度可切 |

### 2.1 P0 清单（12 项，先做这些）

| 编号 | 项 | 现状（文件:行） | 改法 | 验收 |
| --- | --- | --- | --- | --- |
| <span class="badge-p0">P0-1</span> | `theme.rs` 常量 → 语义函数 | `theme.rs:93` `pub const BG` … 150 个 const | 引入 `Mode`/`Density`/`Scale` 状态，`pub fn bg()` 等；保留 const 名做 `#[deprecated]` 过渡；见 §3.2 | 全项目编译通过，`theme::bg()` 可随模式变 |
| <span class="badge-p0">P0-2</span> | 新增暗色一套 `Palette` | 仅浅色 | 加 `Palette` 结构 + `LIGHT`/`DARK` 两套原始值；语义函数按 `mode()` 分支 | 切暗色后所有表面/文字可读（对比度断言） |
| <span class="badge-p0">P0-3</span> | 字号角色化 | `theme.rs:209` `FS_XS/SM/MD/LG` | 加 `pub fn type_body()` / `type_title()` / `type_caption()` / `type_dialog_title()` / `type_mono()` 映射到 `fs_*` | views 中 `text_size(px(` 归零（由 P0-11 守卫验证） |
| <span class="badge-p0">P0-4</span> | 间距/圆角函数化 + 去 `R_XL` 弹窗 | `theme.rs:230–248` | `S1..S8` → `s_1()..s_8()`；`R_SM/MD/LG` → `r_sm()/r_md()/r_lg()`；弹窗从 `R_XL 16` 改 `r_12`（见 P0-9） | `px(` 写法 349 → 0（守卫验证） |
| <span class="badge-p0">P0-5</span> | 控件五态补全 | `widgets.rs:268` checkbox 0/0/0、`386` seg_item hover 有 focus 无、`547` win_button 无焦点 | 统一 `.hover().active().focus_visible()` 三段；`focus_visible` 用 `shadow_focus` 改 `focus_ring`（文字色外扩 2px） | tab_stop 从 2 → ≥ 20 |
| <span class="badge-p0">P0-6</span> | 真焦点环 | `widgets.rs:740` `shadow_focus()` | 改成 Arke 的 `focus_ring()`：`inset 0 0 0 2px <文字色>`，不再用固定蓝 | 暗色下焦点环可读 |
| <span class="badge-p0">P0-7</span> | 阴影层级化 | `widgets.rs:717–743` `shadow_card/pop/accent/focus` | 改 `elev_1`/`elev_2`/`elev_3`/`elev_menu`；亮暗分支（亮=hairline+浅投影，暗=黑描边+投影+内 hairline） | `.shadow(` 裸值 20 → 0 |
| <span class="badge-p0">P0-8</span> | 弹窗规格收窄 | `views.rs:128` `panel_sized` 580–900；`views.rs:68` `modal_head` 58px | 两档宽：`dialog_w 420` / `dialog_w_wide 520`；`dialog_pad 20`、`dialog_gap 12`；`r_12`；`elev_3`；头部高度 30（`h_header`） | 新建/确认类弹窗统一 420，复杂类 520 |
| <span class="badge-p0">P0-9</span> | 新增 `source_checks` 守卫测试 | 无 | 见 §3.6，两条：禁字面量 + 禁裸 px | 测试通过对改前会红 |
| <span class="badge-p0">P0-10</span> | 清 33 处字面色 | 33 处（widgets 23 / views 8 / text_input 2） | 逐处换成语义函数；若无对应语义，先在 theme 里补语义再引用 | 守卫 `theme.rs` 外字面色 = 0 |
| <span class="badge-p0">P0-11</span> | 清 98 处裸字号 + 54 处裸圆角 | 见 §1.3 | 批量 sed 后人工复核（不要 script 盲替，见 §3.7 迁移策略） | `text_size(px(` = 0；`.rounded(px(` = 0 |
| <span class="badge-p0">P0-12</span> | 修 reduce_motion 假实现 | `motion.rs:8` 注释承诺，全项目 0 处调用 | 加 `App::set_reduce_motion(bool)` 或读 `cx.reduce_motion()`；`with_animation` 外层加 `if reduce { terminal }`；逐包检查 | 开启系统减少动态后动画为终态 |

### 2.2 P1 清单（9 项）

| 编号 | 项 | 依据 | 要点 |
| --- | --- | --- | --- |
| <span class="badge-p1">P1-1</span> | `Leaving<T>` 离场幽灵 | Arke `motion.rs:423` | 状态立即关；旧视图 `inert` 存 120ms 淡出后丢；`Leaving::start` 替换现有「直接 `modal = None`」 |
| <span class="badge-p1">P1-2</span> | `MENU 80ms` + 只淡入不位移 | `motion.rs:59` | `menu_in` 160ms → 80ms，去掉 `relative().top()` 位移 |
| <span class="badge-p1">P1-3</span> | `Slide`/`remaining` 可打断 | `motion.rs:503–510` | 侧栏/面板滑动记录当前位置；反向时从当前位置继续；配合 `ease_out_soft` |
| <span class="badge-p1">P1-4</span> | `Cue` 就地动画 | `motion.rs:254` | 把 `with_animation` 挂在元素自身，不包 wrapper（防重挂载丢焦点） |
| <span class="badge-p1">P1-5</span> | 组件 `RenderOnce` 化（6 个核心） | Arke `components/` | `Btn`/`IconBtn`/`Switch`/`Checkbox`/`Segmented`/`MenuRow` 从 `pub fn` 改 `RenderOnce` struct + `Look` |
| <span class="badge-p1">P1-6</span> | `Switch` 与 `LAST_TOGGLE` | `switch.rs:27,178` | 40×20 轨道，14 拇指，行程 16；thread_local 只动刚点的那个 |
| <span class="badge-p1">P1-7</span> | 图标迁 SVG 掩码 | Arke `assets.rs` 133 个 | 先做「用到的 20 个」；去掉 `ICON_FONT` 依赖（MDL2 在非 Win 平台会缺字） |
| <span class="badge-p1">P1-8</span> | `KeyStop` 键盘停靠 | `keynav.rs` | `tab_index(0)` + `focus_visible` + `focus_ring` + `scroll_to`；`next_within/prev_within` 做弹窗内 Tab 困住 |
| <span class="badge-p1">P1-9</span> | a11y 基础 | `a11y.rs` | `sync(window)` 每帧；每元素一次 node edit；`aria_toggled`/`a11y_disabled`/`label_scope` |

### 2.3 P2 清单（6 项）

| 编号 | 项 | 依据 | 要点 |
| --- | --- | --- | --- |
| <span class="badge-p2">P2-1</span> | `testing` 驱动夹具 | `components.rs:testing` | `open/redraw/click/tab_and_press/aria/Count`，让无头测界面 |
| <span class="badge-p2">P2-2</span> | 对比度断言测试 | `theme.rs:2703` | `text_roles_meet_contrast_targets` 移植到 LFEM theme |
| <span class="badge-p2">P2-3</span> | 圆角恒等式测试 | `theme.rs:2611` | `外角 − 内距 = 内角` 断言（分段控件、菜单、卡片） |
| <span class="badge-p2">P2-4</span> | 密度三档 | `theme.rs:459` | `Density::{Compact, Standard, Comfortable}`，`h_row()` 21/28/40 |
| <span class="badge-p2">P2-5</span> | accent 可配置 | `theme.rs:1099–1248` | 9 预设 + 色相条；OKLCH 调整保 4.5:1、暗色明度上限 0.75 |
| <span class="badge-p2">P2-6</span> | 材质（Mica/Acrylic） | #1164 | 材质下撤 `elev_2` 投影；跟随 tint |

## 3. P0 落地细节（可直接抄的骨架）

> 下面所有代码都是**按 Arke 规范重写**的 LFEM 版本，不是 Arke 源码。变量名、组织、注释全部自写。

### 3.1 LFEM `theme.rs` 新骨架：从常量到函数

```rust apps/desktop/src/theme.rs P0-1/P0-2 目标形态
//! 设计令牌 —— 唯一事实来源（改造后：全部为函数，随 Mode/Density/Scale 变化）

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode { #[default] Light, Dark }

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Density { Compact, #[default] Standard, Comfortable }

// —— 原始色板：只被语义函数引用，组件不得直接用 ——
pub struct Palette {
    pub ground: u32, pub surface: u32, pub overlay: u32,
    pub ink: u32, pub signal: u32,
}
pub const LIGHT: Palette = Palette {
    ground: 0xf1f4fa, surface: 0xffffff, overlay: 0xffffff,
    ink: 0x101828, signal: 0x2f55e0,
};
pub const DARK: Palette = Palette {
    ground: 0x0e1015, surface: 0x16181d, overlay: 0x1e2128,
    ink: 0xe6e9ef, signal: 0x6d8cf5,
};

// —— 运行期状态（由 App 在启动/设置变更时写入；渲染读值）——
thread_local! {
    static MODE: std::cell::Cell<Mode> = const { std::cell::Cell::new(Mode::Light) };
}
pub fn set_mode(m: Mode) { MODE.with(|c| c.set(m)); }
fn mode() -> Mode { MODE.with(|c| c.get()) }

// —— 语义函数：每个 = 墨色/信号色按 alpha 叠在纸面上 ——
fn mix(over: u32, under: u32, a: f32) -> u32 {
    let (o, u) = (over, under);
    let ch = |s: u32| (((o >> s) & 0xff) as f32 * a + ((u >> s) & 0xff) as f32 * (1.0 - a)) as u32;
    0xff00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

pub fn bg() -> u32 { if mode() == Mode::Light { LIGHT.ground } else { DARK.ground } }
pub fn surface() -> u32 { if mode() == Mode::Light { LIGHT.surface } else { DARK.surface } }
pub fn overlay() -> u32 { if mode() == Mode::Light { LIGHT.overlay } else { DARK.overlay } }
pub fn ink() -> u32 { if mode() == Mode::Light { LIGHT.ink } else { DARK.ink } }
pub fn text_muted() -> u32 { mix(ink(), surface(), 0.78) }
pub fn text_subtle() -> u32 { mix(ink(), surface(), 0.63) }
pub fn line() -> u32 { mix(ink(), surface(), 0.10) }
pub fn line_strong() -> u32 { mix(ink(), surface(), 0.22) }
pub fn wash() -> u32 { mix(ink(), surface(), 0.045) }
pub fn wash_strong() -> u32 { mix(ink(), surface(), 0.08) }
pub fn signal() -> u32 { if mode() == Mode::Light { LIGHT.signal } else { DARK.signal } }
pub fn signal_wash() -> u32 { mix(signal(), surface(), 0.12) }
pub fn selected() -> u32 { mix(signal(), surface(), if mode() == Mode::Light { 0.12 } else { 0.20 }) }
```

要点三条：

1. **透明度的数值直接抄 Arke 的实测档位**（`.78/.63/.10/.22/.045/.08/.12/.20`），这些不是审美，是 WCAG 算出来的：LIGHT 的 `muted` 8.26:1、`subtle` 4.94:1，都在 4.5 以上。
2. `DARK.signal` 的 `0x6d8cf5` 不是 Arke 的 `#fb923c`（橙）——LFEM 的品牌色是靛蓝，改成暗底下的亮靛蓝；**Arke 的橙色是它的品牌选择，不要抄**。同理 `DARK.ground/surface` 的灰阶按 LFEM 的 Slate 冷调延伸，别抄 Arke 的 `#101012` 暖黑。
3. 函数化之后 `theme::bg()` 是函数调用——在 `div().bg(rgb(theme::bg()))` 里完全合法，调用点只改 `.bg(rgb(BG))` → `.bg(rgb(theme::bg()))`，一次 sed 换名字即可。

### 3.2 字号/间距/圆角/阴影：函数化对照表

```rust 函数化对照（左=现状常量，右=目标函数）
// 字号（P0-3）
FS_XS 12            → fs_11() 11 / fs_12() 12 / fs_13() 13 / fs_14() 14 / fs_15() 15
FS_SM 13            → 正文用 type_body()（14），辅助用 type_caption()（12）
FS_MD 16            → type_dialog_title()（20）/ type_page_title()（24）
FS_LG 20            → type_window_title()（24）

// 排版角色（调用点写「是什么」，不写「多大」）
type_page_title()    → 24 / 700
type_window_title()  → 24 / 600
type_dialog_title()  → 20 / 700
type_card_heading()  → 15 / 600
type_body()          → 14 / 400
type_caption()       → 12 / 400
type_mono()          → 13 / 400

// 间距（P0-4）：4 的倍数，随密度/缩放
s_1()=4 s_2()=8 s_3()=12 s_4()=16 s_5()=20 s_6()=24 s_7()=32 s_8()=48
h_ctl()=32  h_ctl_sm()=26  h_ctl_xs()=24  h_row()=32（compact 21 / comfortable 40）
h_bar()=48  h_header()=30  rail_w()=52

// 圆角：不是 4/8/12/16 随便给，是「外角 − 内距 = 内角」
r_sm()=6  r_md()=8  r_lg()=12  r_full()=999
// 弹窗：从 R_XL(16) 收到 r_lg(12)（P0-8）
// 分段控件：segment_radius = r_md − s_1 = 6（轨道 rg=8，内距 2）

// 阴影（P0-7）：命名是光学意图，不是像素值
elev_1()  → 卡片：1px 描边 only（亮）；暗：描边 + 极浅投影
elev_2()  → 纸面：亮 = hairline + 6% 下 3 blur 24；暗 = 黑描边 45% + 18% 投影 + 内 hairline
elev_3()  → 对话框：亮 = 边 0.16 + 0.16 下 3 blur 8；暗 = 0.35 1/3 + 0.40 6/12 + 内 hairline 0.14
elev_menu() → 浮层：同 elev_2 但 blur 更紧
focus_ring() → inset 0 0 0 2px ink()（不是固定蓝！）
```

### 3.3 五态与焦点环（P0-5 / P0-6）

LFEM 现在的 `seg_item`（`widgets.rs:386`）只有 hover，`checkbox`（`widgets.rs:268`）纯展示。目标：**每个可交互元素都有五态，且 `focus_visible` 用 `focus_ring`**。

```rust 五态骨架（以 seg_item 为例，按 LFEM 现有 API 改）
pub fn seg_item(id: impl Into<SharedString>, label: impl Into<String>, active: bool) -> Stateful<Div> {
    div().id(id)
        .px(px(s_3())).h(px(h_ctl_sm()))            // 令牌化：S3 → s_3()，26 → h_ctl_sm()
        .rounded(px(segment_radius()))              // = r_md − s_1
        .text_size(px(fs_13()))
        .text_color(rgb(if active { text_strong() } else { text_muted() }))
        .cursor_pointer()
        .tab_stop(true)                             // P1-8：先补 tab 停靠
        .on_click(...)                              // 业务回调不变
        // 五态（互斥，不是叠加）
        .when(!active, |el| el
            .hover(|s| s.bg(rgb(wash())))
            .active(|s| s.bg(rgb(wash_strong()))))
        .when(active, |el| el.bg(rgb(segment_thumb())))
        // 焦点：只读键盘时出现（focus_visible），不是 always
        .focus_visible(|s| s.shadow(vec![focus_ring()]))
}
```

核心规则（**这三条是 Arke 的「抄」点，也是 LFEM 现在没有的**）：

1. **五态互斥**：`hover` 在 `active` 态不显示 `hover` 色（当前项悬停不该再加深）。用 `.when()` 而不是让两个 `color` 叠。
2. **焦点只用 `focus_visible`**：鼠标点击不出现焦点环，只有 Tab 到达才出现——不然鼠标用户永远看到一圈蓝。
3. **焦点环是 `focus_ring()`（文字色外扩 2px inset）**，不是 `shadow_focus()` 那种固定蓝散射。`widgets.rs:740` 的 `shadow_focus` 改成：

```rust 改造 widgets.rs:740
// 改前（LFEM 现状）：固定蓝色散射，暗色下刺眼
pub fn shadow_focus() -> Vec<BoxShadow> { ... 固定 #2f55e0 ... }

// 改后：随底色走，浅底深环 / 暗底亮环
pub fn shadow_focus() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgba((theme::ink() << 8) | 0x33),  // 用 ink + 20% alpha
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
        ..Default::default()
    }]
}
```

### 3.4 弹窗收窄（P0-8）

LFEM 现在的弹窗规格（`views.rs:68` `modal_head` 58px、`views.rs:128` `panel_sized` 580–900）：

| 项 | LFEM 现状 | Arke | 改法 |
| --- | --- | --- | --- |
| 宽度档 | 580 / 720 / 900（`panel_sized` 参数） | `dialog_w 420` / `dialog_w_wide 520` | 两档：确认/输入类 420，列表/表单类 520；900 宽的表单拆成两栏或独立页面 |
| 圆角 | `R_XL 16` | `r_12` | 改 `r_lg()` |
| 内边距 | 视视图而定 | `dialog_pad 20` / `dialog_gap 12` | 统一 20/12 |
| 头部 | `modal_head` 58px 大标题栏 | 30px（`h_header`） | 58 → 36（图标 + 标题 + 关闭按钮一行） |
| 阴影 | `shadow_pop` | `elev_3` | 换 P0-7 的 `elev_3()` |
| 遮罩 | `SCRIM 0x0a141f73` | veil（45%–72% 分支） | 保留 `SCRIM` 数值，改成函数 |
| 进场 | `panel_in`（200ms 上浮 10px） | 对话框**只淡入不位移** | 改 `fade_in(id, el, BASE)` |

> [!WARN] 改宽度的连带影响
> 弹窗从 900 收到 520 会有内容溢出：`modal_vault`（`views.rs:1496`，373 行）这种大表单在 520 宽下要重排。**建议：先做 P0-3 令牌化，再动宽度**——否则重排时会顺手写新的裸 px。

### 3.5 离场幽灵 `Leaving<T>`（P1-1 的核心，但骨架先给：P0 要预留接口）

LFEM 现在是「`self.modal = None` → 下一帧就没了」。要改成：

```rust apps/desktop/src/motion.rs 新增（按 LFEM 的 App 状态形状）
/// 正在退场的视图：状态已经关了，但还要画 120ms 再丢。
pub struct Leaving<T: 'static> {
    inner: T,
    started_at: std::time::Instant,
    id: ElementId,
}

impl<T: Render + 'static> Leaving<T> {
    pub fn start(inner: T, id: impl Into<ElementId>) -> Self {
        Self { inner, started_at: std::time::Instant::now(), id: id.into() }
    }
    /// 120ms 用 ease_in t² 淡出；到点由 App 的 timer 把它 drop。
    pub fn render(&self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.started_at.elapsed().as_secs_f32() / 0.12;
        if t >= 1.0 { return div().into_any_element(); }
        let eased = t * t;                       // ease_in：位置用 t²，透明度线性
        div()
            .id(self.id.clone())
            .opacity(1.0 - eased)                // 透明度线性
            .inert()                              // 关键：不接鼠标/键盘
            .child(self.inner.render(window, cx))
            .into_any_element()
    }
    pub fn done(&self) -> bool { self.started_at.elapsed().as_secs_f32() >= 0.12 }
}
```

配套三件（缺一不可）：

- **App 状态里加 `leaving: Option<Leaving<ModalKind>>`**：关弹窗时把旧的塞进去，而不是直接丢。
- **timer**：`cx.spawn(async move { Timer::after(Duration::from_millis(120)).await; ... })` 到点清 `leaving`。**注意**：`done()` 里的 0.12 与这里 120ms 要同步（同一个常量）。
- **`inert()`**：ghost 不能接事件。LFEM 目前没有 `inert` 用法——如果 `gpui 0.3` 的 `Div` 没有 `inert()`，用「不挂 `.on_click` + `occlude()`」达到等效。

**与焦点回归的关系**：Arke 的 `Leaving` 依赖 `KeyStop` 把焦点还给触发前的元素。LFEM 如果 P1-8 没做，ghost 期间焦点会留在已关闭的弹窗上——**所以 P1-8 必须先于或同时于 P1-1**。

### 3.6 守卫测试（P0-9）：这是「抄 Arke」最划算的一步

`apps/desktop/src/tests/` 新建 `source_checks.rs`（或放进 `main.rs` 的 `#[cfg(test)] mod`）：

```rust apps/desktop/src/source_checks.rs 新建
//! 源码守卫：把 DESIGN_SYSTEM 里的「不要」变成测试红灯（思路借鉴 Arke，实现按 LFEM 自写）。
#[cfg(test)]
mod source_checks {
    use std::fs;
    use std::path::{Path, PathBuf};

    fn sources(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(sources(&p)); }
            else if p.extension().is_some_and(|x| x == "rs") { out.push(p); }
        }
        out
    }

    /// 规则 1：theme.rs 之外不得出现 hex 字面色 / 裸 px 字号 / 裸圆角 / 裸阴影。
    #[test]
    fn ui_code_uses_theme_tokens() {
        let banned = [
            "0x",            // 十六进制字面色（theme.rs 外）
            "text_size(px(",
            ".rounded(px(",
            ".shadow(",
            "px(8)", "px(12)", "px(6)", "px(5)",   // 间距字面量（P0-11 清完后开启）
        ];
        for f in sources(Path::new("src")) {
            let name = f.file_name().unwrap().to_string_lossy();
            if name == "theme.rs" || name == "source_checks.rs" { continue; }
            let text = fs::read_to_string(&f).unwrap();
            for (i, line) in text.lines().enumerate() {
                // 跳过注释与测试
                let t = line.trim_start();
                if t.starts_with("//") || t.starts_with("///") { continue; }
                for b in banned {
                    assert!(
                        !line.contains(b),
                        "{}:{} 出现禁用写法 {:?} —— 请改用 theme 令牌: {}",
                        name, i + 1, b, line.trim()
                    );
                }
            }
        }
    }

    /// 规则 2：UI 文案必须来自文案表（若 LFEM 有 i18n）；此处先只查「硬编码中文是否出现在视图文件」。
    #[test]
    fn ui_text_comes_from_locales() {
        // LFEM 当前无 i18n：先做「views.rs 里中文只允许出现在 chip/label 字面量」的过渡版本，
        // 或直接把这条置为 #[ignore] 并在此写清原因（比留一个假绿灯好）。
    }
}
```

**注意顺序**：现在写这条守卫会**立刻红**（33 + 98 + 54 + 20 处）。正确做法是：

1. 先写守卫 → `#[ignore]`。
2. 做 P0-10/P0-11 → 逐条清。
3. 清完取消 `#[ignore]`，守卫变绿。
4. 之后 CI 永远拦新违规。

### 3.7 33 处字面色的迁移策略（别一把 sed）

| 步骤 | 做什么 | 避免什么 |
| --- | --- | --- |
| 1 | 导出 `grep -rn "0x[0-9a-fA-F]\{6\}" src --include=*.rs | grep -v theme.rs` 的 33 行清单 | 不知道从哪来 |
| 2 | 逐行判断「这个色 = 哪个语义」；若没有，先在 `theme.rs` 补语义函数（如 `text_on_signal()`） | 硬凑到最接近的语义，导致两处相近色漂移 |
| 3 | 改成 `theme::xxx()` | — |
| 4 | 跑守卫 | 漏改 |
| 5 | 目视检查（对比度可能变） | 改成同明度但不同色相的「近似色」 |

**不要**用正则批量替换——33 处里既有 `bg(0xffffff)`（→ `surface()`），也有 `text_color(0x8492a6)`（→ `text_faint()`），语义不同。

## 4. 对照表：改前 vs 改后（一屏看懂变化）

| 维度 | 改前（LFEM 现状） | 改后（Arke 式） |
| --- | --- | --- |
| 主题 | 仅浅色，`BG #f1f4fa` + 靛蓝 | 亮/暗两套 + 语义函数，切换不重启 |
| 主按钮 | `PRIMARY` 实底 + 渐变（`PRIMARY_GRAD_TOP`→`PRIMARY_DARK`） | `signal` 实底，hover/active 用明度微调，不用渐变 |
| 弹窗宽度 | 580 / 720 / 900 | 420 / 520 |
| 弹窗圆角 | `R_XL 16` | `r_12` |
| 弹窗进场 | 上浮 10px + 淡入 200ms | 只淡入 180ms |
| 弹窗退场 | 无（瞬间消失） | 淡出 120ms + `inert` |
| 菜单进场 | 滑入 6px + 淡入 160ms | 只淡入 80ms（不位移） |
| 开关 | 无（用 checkbox 代替） | `Switch` 40×20，拇指 14，行程 16，只动刚点的 |
| 复选框 | 15px 纯展示 | 16px r_4，Unchecked/Checked/Mixed，aria |
| 焦点环 | 固定蓝 `shadow_focus` | 文字色外扩 2px inset |
| 字号 | `FS_XS/SM/MD/LG` 4 档常量 | 11 个排版角色 + `fs_11..30` |
| 间距 | `S1..S8` 常量 | `s_1()..s_8()` 函数 |
| 阴影 | `shadow_card/pop/accent` | `elev_1/2/3/menu` |
| 嵌套圆角 | 各写各的 | 外角 − 内距 = 内角（有测试） |
| 图标 | `Segoe MDL2 Assets` 字符 | 内嵌 SVG 掩码（去掉字体依赖） |
| 守卫 | 无 | 2 条源码断言 + 2 条 theme 断言 |
| 键盘 | `tab_stop` 2 处 | `key_stop` ≥ 20 处 + 弹窗内 Tab 困住 |
| 动效库 | 213 行，用了 9 次 | 5 时长 + 4 曲线 + `Leaving/Slide/Cue` |

## 5. 工作量与风险

| 阶段 | 项 | 量级 | 主要风险 | 缓解 |
| --- | --- | --- | --- | --- |
| P0 | 12 | 1–2 周 | 函数化会让 5301 处等价调用点要改（LFEM 约 1500 处：`widgets.rs` 747 + `views.rs` 2716 里大量 `BG` 引用） | 保留 `pub const` 名做 `#[deprecated]` 别名，函数化只新增不删除；分两次提交（先加函数，再逐文件换名） |
| P0 | 弹窗收窄 | 含在 P0 | 520 宽装不下 `modal_vault` 的大表单 | 先令牌化，再单独排「`modal_vault` 重排」为独立任务；重排前临时允许它用 520 + 内部两栏 |
| P1 | 9 | 3–5 周 | `Leaving` 需要 `inert` + 焦点回归（依赖 P1-8 的 `KeyStop`） | P1-8 与 P1-1 一起做；`inert` 若无 API 用 `occlude` 等效 |
| P1 | 组件 RenderOnce 化 | 含在 P1 | `widgets.rs` 的 `pub fn` 被 `views.rs` 大量调用（`apps/desktop/src/views.rs` 2716 行） | 逐个组件迁，保留旧 fn 名指向新 struct（`pub fn btn(...) -> impl IntoElement { Button::new(...).into_any_element() }`） |
| P2 | 6 | 2–3 周 | 密度切换会改变所有高度，可能暴露布局假设 | 密度切换只在「设置里」提供，默认 Standard（= 现状） |

**总工期估算**：P0 1–2 周 + P1 3–5 周 + P2 2–3 周 ≈ **6–10 周**（1 人；若只做 P0 则 1–2 周拿到主要观感提升）。

## 6. 建议的执行顺序（一周一周）

| 周 | 做什么 | 交付物 |
| --- | --- | --- |
| W1 | P0-1/2/3/4 令牌函数化（加函数，不改调用点）+ P0-9 守卫（`#[ignore]`） | `theme.rs` 新函数、守卫测试框架 |
| W1 末 | 跑一次全量测试，确认函数化没改行为 | `cargo test` 绿 |
| W2 | P0-5/6/7 五态 + 焦点环 + 阴影；P0-8 弹窗收窄；P0-12 reduce_motion | 控件观感对齐 Arke |
| W2 末 | P0-10/11 清字面色/裸 px；删 `#[ignore]` | 守卫绿，P0 完成 |
| W3–W5 | P1-1/2/3/4 动效（`Leaving`/`MENU 80`/`Slide`/`Cue`） | 关弹窗有淡出、菜单变脆 |
| W5–W7 | P1-5/6 组件 RenderOnce 化 + Switch；P1-7 图标 SVG；P1-8 `KeyStop`；P1-9 a11y | 组件库成型 |
| W8–W10 | P2-1..6 | 测试夹具、对比度断言、密度、accent、材质 |

## 7. 验收清单（**五层全部完成**：主题 → 图标 → 组件 → 键盘 → a11y，2026-12-23 实测）

> 口径：实测命令在 `apps/desktop/src/` 下执行；守卫测试在 `apps/desktop/src/guards.rs`。
> 本次终态：`cargo check -p lfem-desktop` 零警告；`cargo test -p lfem-desktop` **37 passed**（含 13 条守卫）；
> `cargo test --workspace` **134 passed**。

- [x] `grep -rn "0x[0-9a-fA-F]\{6\}" apps/desktop/src --include=*.rs | grep -v theme.rs` → **0 行**（`theme.rs` / `guards.rs` 除外；由 `colors_only_live_in_theme` 守卫）
- [x] `grep -rn "text_size(px(" apps/desktop/src` → 实为令牌调用 `text_size(px(fs_sm()))`；**裸数字 0 处**（`font_sizes_and_radii_use_tokens` 守卫）
- [x] `grep -rn "\.rounded(px(" apps/desktop/src` → 实为 `rounded(px(r_md()))`；**裸数字 0 处**（同上守卫）
- [x] `grep -rn "\.shadow(" apps/desktop/src` → 只剩 `elev_*()` / `ring()` / `input_focus_ring()`；手搓 `BoxShadow::new` 在 `theme.rs` 外 **0 处**（`shadows_are_built_from_elevation_tokens` 守卫）
- [x] `grep -rn "tab_stop\|tab_index" apps/desktop/src` → 源码 **20 处停靠点**：`widgets.rs` 10 处 `.tab_index(0)`（Btn / IconBtn / link / switch_row / check_item_state / SegItem / tab_build / win_button / help_dot / MenuRow）+ `views.rs` 6 处 `.tab_index(0)`（`modal-x`、菜单触发器、`top-help`、`top-log`、`chk-all`、词条 chip）+ 显式句柄 `cx.focus_handle().tab_stop(true)` 4 处（`text_input.rs`、`views.rs` 行勾选框、`views.rs` 密钥库行）+ `guards.rs` 断言 1 处；另 10 处为注释（总计 35 行命中，目标 ≥20 已达成，未刻意凑数）
- [x] `grep -rn "reduce_motion" apps/desktop/src` → **21 处**真实调用（`theme/views/app` + 设置页开关 + 持久化）
- [x] `cargo test -p lfem-desktop guards` 通过（**13 条守卫 / 断言**）
- [x] 切暗色后所有表面/文字对比度 ≥ 4.5（`guards::text_roles_meet_contrast_targets_in_both_modes` + `primary_button_text_is_readable_in_both_modes`，亮暗双模各测一遍）
- [x] 弹窗宽度收窄为三档：`dialog_w()=420 / dialog_w_wide()=520 / dialog_w_xl()=760`（`modal_widths_use_dialog_tokens` 守卫）
- [x] 点「关闭弹窗」有 120ms 淡出（`Leaving<Modal>` + `wrap_still`），淡出期间 `occlude()` 挡住命中（gpui 0.3 无 `inert`，等效替代）
- [x] 菜单打开 80ms 淡入、不位移（`menu_in` → `dur_menu()`，已去掉 `relative().top()` 位移）
- [x] **P1-5/6 组件 `RenderOnce` 化**：`Btn / IconBtn / SegItem / MenuRow / Checkbox / Switch / CheckItem` 均为 `RenderOnce` 结构体，旧 `pub fn` 名保留转发；`seg_item_at / tab_at / tab_icon_at / bar_a11y / bar_live_a11y / section_heading` 等带语义的新签名加入。
- [x] **P1-7 图标自绘**：删除 `ICON_FONT`（`Segoe MDL2 Assets`），`icons.rs` 26 个 `ic::*` + 4 个 `win_ic::*` 全部由 `ic_svg! / ic_svg_thin!` 生成 `<svg xmlns viewBox='0 0 24 24'>` 掩码（`guards::icons_are_hand_drawn_svgs_not_an_icon_font` 守卫）；界面代码无渐变 API（`no_gradient_api_in_ui` 守卫）。
- [x] **P1-8 键盘 `KeyStop`**：`tab / shift-tab` 全局 + `TextInput` 两条绑定；`move_tab` 在浮层内用 `contains_focused` 困住焦点；`on_tick` 初始焦点落位（引导 > 名词解释 > 弹窗 > 根）；`file_scroll` + `row_focus` + `scroll_to_item` 行滚动追随；引入 `vault_row_focus` 让密钥库行可 Tab 聚焦；gpui 0.3 内建 Enter/Space 键盘激活（`ClickEvent::Keyboard`），已删除原先吞键的全局 `enter → GuideNextAction` 绑定（`keybindings_keep_tab_escape_and_never_bind_enter` 守卫）。
- [x] **P1-9 无障碍语义**：`seg_item_at / tab_at / tab_icon_at` 写 `aria_position_in_set + aria_size_of_set`（视图层 16 处 `seg_item_at`、2 处 `tab_icon_at`）；文件行 / 密钥库行 / 审计 / 日志行带集合位置与 `aria_description`；`bar_a11y / bar_live_a11y` 暴露 `Role::ProgressIndicator + aria_numeric_value(0–100) + min/max`；`Role::List` 容器 4 处；`section_heading` + `#guide-heading` 带 `Role::Heading + aria_level`；菜单面板 `Role::Menu` + `aria_label("菜单")`；菜单项 `aria_keyshortcuts`；`help_dot` 标签带词条名（`guards::a11y_set_and_progress_semantics_are_wired` 守卫）。
- [x] `docs/DESIGN_SYSTEM.md` §6.3「已知缺口」逐条核对：① Tab 遍历与 Enter/Space 激活 **已解决**（`tab_index(0)` + gpui 内建激活）；② 初始焦点落位 **已解决**（`on_tick`）；③ 菜单项快捷键 **已解决**（`aria_keyshortcuts`）；**仅剩** ② `aria_invalid` 与 ③ `aria_modal` 两项属于 GPUI 0.3 能力边界（无对应 API，已在 §6.2 如实记录）。

> [!OK] 一句话结论
> **先做 P0 的 12 项（1–2 周）**：令牌函数化 + 五态/焦点环 + 守卫 + 暗色 + 弹窗收窄。这 12 项做完，LFEM 的观感与「纪律」就与 Arke 同级；P1 的动效与组件重写是「锦上添花」，P2 的密度/accent/材质是「可选项」。**不要从 P1 开始**——没有令牌函数化就做动效，等于在沙子上盖楼。
