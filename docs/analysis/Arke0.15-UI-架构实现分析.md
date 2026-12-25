# Arke 0.15.0 UI 体系架构实现分析

> 分析对象：Arke 0.15.0（Rust 2024 + GPUI，`gpui-pre 0.3.14`）的 `crates/ui` 与 `crates/app` 界面层
> 数据来源：本地源码直读（`D:\XIAZAI\Arke-0.15.0\Arke-0.15.0`，976 个 `.rs` / 631,492 行）
> 分析日期：2026-12-24
> 产物形态：HTML + Markdown
> 类型：架构实现分析
> 副题：一个 6,000 行级设计系统如何用「函数令牌 + 语义守卫 + 离场幽灵」把 63 万行 Rust 界面的视觉与交互锁在同一套规则里
> 结论：Arke 的 UI 层不是「一套样式表」，而是一台三层约束机器——**函数令牌**（`theme.rs` 2600 行，5301 处引用）消除魔法值，**语义守卫**（`source_checks.rs` 把违规变成编译期红灯）防止规则腐化，**动效基础设施**（`Leaving<T>`/`Cue`/`Flip`/`Glide`）把「状态已变但视觉还没变」这类瞬时态变成可复用的类型。三者叠加，才让 16 个组件模块、129 个 UI 测试和 2058 个 GPUI 测试在 38 个版本的高速迭代里没有散架。

## 1. 仓库总览：规模与结构

Arke 是一个多 crate workspace。与界面直接相关的只有两个 crate：`crates/ui`（设计系统本体，被所有前台功能复用）与 `crates/app`（应用装配与全部界面视图）。

| 维度 | 实测值 | 说明 |
| --- | --- | --- |
| 全仓 `.rs` 文件 | 976 个 | 含 `third_party/` 打补丁的 gpui |
| 全仓 Rust 代码 | 631,492 行 | 2024 edition |
| `crates/ui` 组成 | `theme.rs`(3248) / `motion.rs`(1165) / `text_input.rs`(3791) / `popup.rs`(1731) / `scrollbar.rs`(487) / `a11y.rs`(477) / `components/`(16 模块) + 其余支撑模块 | 设计系统唯一事实来源，全 crate 17,757 行 |
| `crates/ui` 测试 | 129 个 | theme 19、motion 9、text_input 27 等 |
| `crates/app` 测试 | 152 个文件，2058 个 `#[gpui::test]` + 100 个 `#[test]` | 界面级交互回归 |
| 版本演进 | 38 个版本（0.1.0 → 0.15.0） | 见 `CHANGELOG.md` |
| GPUI 来源 | `gpui = { package = "gpui-pre", version = "=0.3.14" }` | 上游预发布版 + `third_party` 补丁 |

## 2. 分层图：依赖是单向的

Arke 的 UI 层有一条硬规矩：**下层不知道上层存在**。`theme.rs` 不引用任何组件，`motion.rs` 不引用任何主题，`components/*` 只依赖 `theme` 与 `motion`，`app` 才允许把 `ui` 与业务状态缝在一起。

:::raw
<div class="layers">
  <div class="layer l-plain">
    <div class="lname"><span class="badge badge-plain">装配层</span>crates/app · 视图与业务</div>
    <div class="ldesc">根渲染 <code>impl Render</code> 拼装 topbar / header / 文件区 / 状态栏 / 弹窗 / 菜单 / 帮助 / 引导；持有 <code>AppState</code> 与全部动作分发。</div>
    <div class="lfiles"><span>app.rs</span><span>views.rs</span><span>modal_*</span><span>handle_msg</span><span>apply_ws</span><span>build_tasks</span></div>
  </div>
  <div class="layer l-agent">
    <div class="lname"><span class="badge badge-agent">组件层</span>crates/ui/components · 16 个模块 / 37 个导出</div>
    <div class="ldesc">Button / IconButton / Toggle / Switch / Checkbox / Link / Segmented / segment_radius / MenuRow / Dropdown / Card / Keycap / field_frame / search_frame / Dialog / DialogButtons / SnapToDefault / error_line / swatch / hue_strip。多数实现 <code>Styled</code> + <code>into_div()</code>，可被任意容器包。</div>
    <div class="lfiles"><span>button.rs</span><span>switch.rs</span><span>checkbox.rs</span><span>segmented.rs</span><span>dialog.rs</span><span>dropdown.rs</span><span>field.rs</span><span>card.rs</span><span>keycap.rs</span><span>toggle.rs</span><span>menu_row.rs</span><span>icon_button.rs</span><span>swatch.rs</span><span>hue_strip.rs</span><span>dialog_buttons.rs</span><span>link.rs</span></div>
  </div>
  <div class="layer l-base">
    <div class="lname"><span class="badge badge-base">令牌层</span>crates/ui · 设计系统原子</div>
    <div class="ldesc">语义函数 + 缩放宏 + 排版角色 + 阴影层级 + 动效曲线 + 能力模块（弹窗/标题栏/吸底滚动条/滑块/分隔条/键盘导航/无障碍/图标资源/输入框）。</div>
    <div class="lfiles"><span>theme.rs</span><span>motion.rs</span><span>chrome.rs</span><span>popup.rs</span><span>scrollbar.rs</span><span>slider.rs</span><span>splitter.rs</span><span>keynav.rs</span><span>a11y.rs</span><span>assets.rs</span><span>text_input.rs</span></div>
  </div>
  <div class="layer l-domain">
    <div class="lname"><span class="badge badge-domain">平台底</span>gpui-pre 0.3.14（third_party 补丁）</div>
    <div class="ldesc">窗口、绘制、事件、动画、可访问性树。Arke 只通过 fork 补丁改必要处，业务侧不直接写平台调用。</div>
    <div class="lfiles"><span>gpui</span><span>gpui-pre</span><span>third_party/</span></div>
  </div>
</div>
:::

这张图的要点不是「分了四层」，而是**每一层的出口都是窄接口**：`theme` 出口是 165 个 `pub fn` 与 4 套 `Palette`；`motion` 出口是 5 个时长常量 + 4 条曲线 + 一组 `Cue`/`Slide`/`Glide` 组合子；`components` 出口是 `RenderOnce` 结构体 + `ClickHandler`/`ToggleHandler` 回调。上层要越权，只能绕过接口直接写 `rgb()`——而这正是守卫要抓的。

## 3. 模块职责表（12 个支撑模块 + 16 个组件模块）

| 模块 | 行数 | 职责 | 关键公开符号 | 依赖 |
| --- | --- | --- | --- | --- |
| `theme.rs` | 3248 | 颜色/字号/间距/圆角/阴影/排版的唯一来源 | `Palette`、`Density`、`DarkStyle`、`AccentPreset`、`s_2..s_32`、`h_*`、`r_4/r_8/r_12`、`type_*`、`elev_*`、`focus_ring` | `gpui`（仅 `px`/`rgba` 原语） |
| `motion.rs` | 1165 | 动效时长、曲线、组合子、离场幽灵 | `FAST/MENU/BASE/EXIT/FLASH`、`ease_out`、`spring`、`Cue`、`Slide`、`Flip<K>`、`Glide<K>`、`Leaving<T>`、`Swell` | `gpui` |
| `components.rs` | 158 | 组件再出口 + 测试驱动 | 37 个导出、`ClickHandler`、`ToggleHandler`、`TooltipBuilder`、`testing::{open,redraw,click,tab_and_press,aria,Count}` | 全部组件 |
| `chrome.rs` | 188 | 自绘标题栏 | `ChromeExt::caption_area`、`DECORATIONS=Client`、非 Windows 鼠标拖动/双击最大化 | `gpui`、`theme` |
| `popup.rs` | 1731 | 独立浮层窗口 | `AnchoredPopup`、`place_at/place_beside/place_below/place_above`、`SHADOW_X=28/TOP=20/BOTTOM=36` | `gpui` |
| `scrollbar.rs` | 487 | 覆盖式细滚动条 | `THUMB_THIN=2`、`THUMB_WIDE=6`、`GROW_SECS` | `theme`、`motion` |
| `slider.rs` | 104 | 滑块 | `track 4`、`knob 18` | `theme` |
| `splitter.rs` | 359 | 可拖动分隔条 | 拖拽热区 + 指针光标 | `theme` |
| `reorder.rs` | 201 | 拖拽重排 | 放置指示线 | `motion` |
| `press.rs` | 13 | 点击语义 | 偶数次点击才算双击 | `gpui` |
| `keynav.rs` | 318 | 键盘停靠 | `KeyStop::key_stop`（`tab_index(0)` + `focus_visible` + `focus_ring` + `scroll_to`）、`next_within/prev_within` | `theme`、`a11y` |
| `a11y.rs` | 477 | 无障碍同步 | `sync(window)` 每帧记录读屏 ACTIVE、`A11yExt::{a11y,a11y_node,aria_toggled,a11y_disabled,label_scope}` | `gpui` |
| `assets.rs` | 337 | 内嵌图像资源 | 133 个单色 SVG 掩码（`assets/icons`）+ `file_art`/`place_art` 全彩 | `gpui` |
| `text_input.rs` | 3791 | 文本输入控件 | `actions!`、`InputState`、`EntityInputHandler`、`bounds_for_range`、IME 组合 | `theme`、`motion`、`a11y` |

组件层里值得单独点名的三个，是整套「控件规范」的样板：

- `components/button.rs`：`ButtonVariant`（`button.rs:24–48`）8 个变体 × 2 档尺寸。定义全在 `Look::of`（`button.rs:365`）：每个变体对应一套 **高度/内距/字号/圆角/gap/图标尺寸/文字色/hover/pressed**。它不是「8 个 if 分支画 8 个按钮」，而是「1 个函数返回 1 个 `Look` 结构，渲染时照单执行」——加第 9 个变体只需加一行枚举 + 一段 `Look`。
- `components/dialog.rs`：面板本体 `p(dialog_pad) gap(dialog_gap) rounded(r_12) bg(overlay) shadow(elev_3)`（`dialog.rs:296–302`），veil 在 `dialog.rs:327`，进场 `enter`（`dialog.rs:359`）**只淡入不位移**。键盘契约在这里也一并给出：`DialogNext`/`DialogPrev` 把 Tab 困在对话框内，`SnapToDefault` 把指针吸到默认按钮，`DialogWidth` 只允许 420 / 520 两档。
- `components/switch.rs`：`TRAVEL = 20 - 2 - 2 = 16` 的行程按 `40×20` 外形、`14` 拇指算出（`switch.rs:27`）；`LAST_TOGGLE` 是 `thread_local`，只有「刚被点过的那一个」播放动画，刷新状态的其他开关保持静止（`switch.rs:178`）。这一条细节决定了「设置页一屏 20 个开关，点一个只动一个」。

## 4. 结合机制：主题是「算出来的」，不是「写出来的」

这是 Arke 与 LFEM 现状差距最大、也最值得抄的一点。

### 4.1 色板 → 语义：两段式

第一段是 4 套原始色板常量：`LIGHT`（`theme.rs:894`）、`DARK`（`theme.rs:928`）、`GRAY`（`theme.rs:962`）、`PURE`（`theme.rs:985`），每套 10 个左右画布色 + 若干透明档位。

第二段是 165 个 `pub fn` 语义函数，全部 = 「一个墨色/信号色按调好的 alpha 叠在纸面上」：

```rust theme.rs 语义色合成（LIGHT 档位）
// 亮色：纸面 #f3f4f6 系，墨 #1b1b1b，信号 #c2410c
// 关键透明度档位（与注释实测 WCAG 对比度一致）
muted    = a_muted       .78   // 8.26 on surface
subtle   = a_subtle      .63   // 4.94 on surface
line     = a_line        .10
line_strong = a_line_strong .22
wash     = a_wash        .045
wash_strong = a_wash_strong .08
signal_wash = a_signal_wash .12
selected = a_selected    .12
```

暗色同理：`ground #101012` / `surface #18191b` / `overlay #222326` / `ink #cdd0d5` / `signal #fb923c` / `a_selected .20`。`DarkStyle`（`theme.rs:1002`）在 Dark 上再分 Black / Gray / Pure 三档，PURE 用 `#000000`（`theme.rs:1033–1046`）供 OLED。

**为什么这样写而不是「LIGHT/DARK 两套 40 个语义常量」**：因为语义值要和「界面缩放 80–150% × 文字大小 90–200% × 密度 Content/Standard/Comfortable」联动。写成常量就无法缩放；写成计算函数，缩放变了，语义函数跟着变，调用点一个字都不用改。

### 4.2 缩放宏：把「px 乘系数」藏进宏

```rust theme.rs 缩放令牌（theme.rs:214 / 294 / 344）
scaled_px(px)          // 基准像素 × 界面缩放系数
height_for_text(text)  // 按字号算高度
fs_14()                // 正文 14 = WinUI body
s_2()..s_32()          // 间距 4 的倍数，随缩放走
h_ctl() 32 / h_ctl_md 30 / h_ctl_sm 26 / h_ctl_xs 24
h_row() 32（compact 21 / tight 28 / comfortable 40）
r_4 / r_8 / r_12 / R_FULL
dialog_w 420 / dialog_w_wide 520 / dialog_pad 20 / dialog_gap 12
menu_min_w 240 / menu_inset 4 / tooltip_gap 8 / POINTER_CLEARANCE 20
```

这套宏的收益在守卫测试里变成可量化的东西：`theme.rs` 之外的 5301 处 `theme::*()` 引用、`rounded(theme::` 310 处 vs `rounded(px(` 仅 3 处、`gap/p/px(theme::` 717 处 vs 7 处。

### 4.3 圆角与阴影：一个是几何恒等式，一个是光学层级

圆角不是「随便挑个值」，而是**外角减内距 = 内角**：`r_12(12) − menu_inset(4) = r_8(8)`；`r_8 − s_2(2) = r_6`。`components/segmented.rs` 里 `segment_radius = r_8 − s_2` 就是这个恒等式的直接实现——所以分段控件的轨道与滑块能严丝合缝地套在一起，不需要手调。

阴影是 7 档命名层级，而不是「模糊半径随便填」：`elev_1`（发丝边卡片，`theme.rs:2206`）、`elev_2`（纸面，`theme.rs:2221`：亮色 = hairline + 6% 下 4 blur 32；暗色 = 黑描边 45% + 18% 投影 + 内 hairline，Mica 下自动去掉）、`elev_tooltip`（`:2236`）、`elev_float`（`:2256`）、`elev_menu`（`:2283`）、`elev_3`（对话框，`:2310`：暗色 0.35 1/3 + 0.40 6/12 + 内 hairline 0.14；亮色 light_edge 0.16 sigma2 + 0.16 3/8）、`elev_window`。焦点环 `focus_ring()`（`theme.rs:2144`）是 `inset 0 偏移 spread 2 文本色`——不是蓝色描边，而是「文字色外扩 2px」，所以在任意底色上都可读。

### 4.4 排版：角色名，不是字号名

调用点写的是 `type_page_title()` / `type_card_heading()` / `type_nav_group()` / `type_caption()` / `type_mono()`（`theme.rs:775–841`），而不是「16 号字」。角色内部映射到 `fs_11..fs_30`，这样「正文提到 15px」或「密度切到 Compact」时改的是角色表，不是 600 个调用点。字体是 `Segoe UI Variable Text` / `Cascadia Mono`（`theme.rs:32`），默认开 `tnum` 等宽数字，UI 字体允许用户覆盖。

## 5. 动效基础设施：三件套撑起全部「顺滑」

`motion.rs` 1165 行，只定义 5 个时长、4 条曲线、一组组合子，但把「顺滑」这件事拆成了可复用的类型。

| 时长 | 值 | 语义范围 |
| --- | --- | --- |
| `FAST` | 120ms | 原地状态变化：开关拇指、箭头旋转 |
| `MENU` | 80ms | 菜单/下拉/提示：**只淡入，不位移** |
| `BASE` | 180ms | 表面进入/移动：flyout `NUDGE 4`、面板 `SLIDE 8`、Quick Look `SLIDE_LG 12`、对话框只淡入 |
| `EXIT` | 120ms | 退场：位置 `ease_in` 用 `t²`，透明度线性 |
| `FLASH` | 1600ms | 高亮回闪 |

曲线：`ease_out`（quint）、`ease_out_soft`（cubic，给按自身宽度滑动的侧栏）、`spring`（ζ=0.55、ω=11，**只用于尺寸/位置**，不用于透明度）、`ease_in`（`motion.rs:105–119`）。

组合子（这才是关键）：

- `Cue`（`motion.rs:254`）：把动画**就地挂在元素上**，不包 wrapper。理由很硬——包一层 wrapper 会让子元素重新挂载，键盘焦点和按键绑定就丢了。
- `Leaving<T>`（`motion.rs:423`）：**离场幽灵**。真实状态立刻关闭（数据、焦点、按键绑定全部即时生效），同时把旧视图塞进 `Leaving` 画 120ms 淡出，再由 timer 丢弃；`inert` 防止它接鼠标。选择类命令立刻关，只有 dismissal 才淡出。`Leaving::start` 全仓 17 处。
- `Slide`/`remaining`（`motion.rs:503–510`）：记录「滑到哪了」，**中途重定向不跳变**——侧栏关到一半又打开，会从当前位置接着滑。
- `Flip<K>`（`motion.rs:552`）与 `Glide<K>`（`motion.rs:854`）：列表重排按 FLIP 滑移；当前项高亮跨 `BASE` 滑行。`settle_offset`（`:602`）算落点。
- `Swell`（`:323`）拖拽悬停图标 spring 放大 1.25；`shrink_into`（`:364`）放下的文件缩进图标；`drop_in`（`:413`）、`arrive`（`:404`）。
- 减少动态：`set_system_setting` + `App::set_reduce_motion` 走「全局终态」，并且**不为 ghost 计时**（`Leaving` 直接不启动）。

app 中 `motion::` 275 处、`with_animation` 43 处、`Leaving::start` 17 处——数量级说明这不是「加了个 transition」，而是全应用统一的动画词汇表。

## 6. 一次「点击 → 状态 → 画面」的数据流

以「点开一个菜单项，触发一个会改写列表的动作」为例，把 Arke 的链路串起来：

1. **指针事件** → `press.rs` 判定是否为偶数次点击（双击语义），`components::MenuRow` 的 `ClickHandler` 被调。
2. **回调不直接改状态**，而是 `cx.emit(...)` / 调 `entity.update(cx, |m, cx| { ... })`，把 `MenuState.open = false`、业务字段、`selected` 一起改。
3. **离场**：菜单若正在关闭，`Leaving::start` 把旧菜单视图接管 80ms 淡出；真实状态已经是关的，焦点回到 `keynav` 记录的 `KeyStop`；`Leaving` 视图 `inert`，不接事件。
4. **布局**：`app.rs:2676–2742` 的 `impl Render` 用新的 `AppState` 重新拼子树——根节点 `BG`、`TEXT`、`UI_FONT`、`FS_SM` 被重新求值，`theme::*()` 里的 `scaled!` 宏按当前「缩放/字号/密度」算出新像素值。
5. **绘制**：GPUI 做脏区 diff；只有变化的元素重绘。`Flip<K>` 接管列表重排，`Glide<K>` 接管高亮移动，`Cue` 把 `with_animation` 挂在元素自身，`a11y::sync(window)` 每帧记录读屏是否接入，元素上的 `a11y_node` 只在有读屏时才写一次（每元素一次 node edit）。

注意第 3 步与第 4 步的**顺序约束**：视觉离场（ghost）必须晚于状态离场（open=false），否则焦点会卡在已消失的元素上。Arke 用「状态即时 + ghost 延迟」把这对矛盾解耦——这正是 LFEM 目前没有任何东西覆盖的场景（LFEM 的 `motion.rs` 只有进场动画，没有离场）。

## 7. 守卫体系：把规范写进测试

这是 Arke 最「不像界面代码」的部分：`crates/app/src/tests/source_checks.rs` 直接**对源码文本做断言**。

| 守卫 | 位置 | 规则 | 违反后果 |
| --- | --- | --- | --- |
| `ui_code_uses_theme_tokens` | `source_checks.rs:13` | 禁 9 类字面量：`rgb(0x`、`rgba(0x`、`hsla(`、`.rounded_`、`.shadow_sm/md/lg(`、`text_size(px(`、Tailwind 式 `.gap_2` 等；扫 app + ui 全量，除 `theme.rs` 与 tests | 测试红，CI 拦 |
| `ui_text_comes_from_locales` | `source_checks.rs:73` | 禁硬编码 CJK UI 文案；且每个 locale key 在 `crates/app/locales/*.yml` 每种语言都必须存在 | 测试红 |
| `surfaces_nest_their_radii_and_spacing` | `theme.rs:2611` | 外角减内距 = 内角、间距嵌套关系 | 测试红 |
| `text_roles_meet_contrast_targets` | `theme.rs:2703` | 排版角色达到 WCAG 目标对比度 | 测试红 |
| `ui` crate 测试 | 129 个 | theme 19 / motion 9 / text_input 27 | 测试红 |
| `app` 测试 | 2058 个 `#[gpui::test]` + 100 个 `#[test]` | 交互回归（含 `testing` 模块的 `click`/`tab_and_press`/`aria`/`Count`） | 测试红 |

实测合规度（我扫的，不是作者说的）：

| 指标 | 实测 | 备注 |
| --- | --- | --- |
| `theme.rs` 外 `rgb(`/`rgba(`/`hsla(` 字面色 | 0 处 | 守卫目标达成 |
| `theme::*()` 引用 | 5301 处 | — |
| `rounded(theme::` vs `rounded(px(` | 310 : 3 | 3 处在 `checkbox.rs:146` 等滑过守卫 |
| `gap/p/px(theme::` vs `px(` | 717 : 7 | — |
| `with_animation` / `Leaving::start` | 43 / 17 | app 中 `motion::` 275 处 |
| `key_stop()` 调用 | 107 处 | 键盘可达的覆盖面 |
| `a11y`/`label_scope` | 155 处 | — |
| 文档 | `docs/design.md` 202 行、`docs/keyboard.md` | 角色规范 + Copy 规则（sentence case、省略号只用「…」、可撤回动作即时做、Cancel 后接动词按钮） |

守卫的价值不在「第 6 节那三处漏网」，而在于它把「规范」从**口头约定**变成**可失败的机械断言**。`docs/design.md` 里写「正文 14」「不要用 0xxxx 底色」，守卫负责抓违反；文档负责解释为什么。两边分工明确，所以 2058 个交互测试没人去查「有没有用裸 px」。

## 8. 优势与代价

**优势**

1. **改动成本被压到调用点之外**：切换密度、缩放、暗色三档 DarkStyle、9 个 accent 预设 + 色相条，改的是 `theme.rs` 的几行，5301 处调用自动跟随。accent 用 OKLCH 调整并保 4.5:1 对比度、暗色明度上限 0.75（`theme.rs:1099–1248`），所以「允许用户自定义主题色」不会自动把可读性弄坏。
2. **瞬时态有类型，不靠手写 `if`**：`Leaving<T>`/`Slide`/`Flip<K>`/`Glide<K>` 把「关到一半」「重排」「高亮滑行」这些最容易被写乱的中间态变成类型参数，中途打断不跳变，减少动态还能一键退化到终态。
3. **守卫让规范可执行**：9 类字面量禁令 + locale 完整性 + 圆角恒等式 + 对比度目标，全部是自动断言。这是 38 个版本快速迭代而不散架的真正原因。
4. **可测试性进设计目标**：`components.rs` 内置 `testing` 模块（`open`/`redraw`/`click`/`tab_and_press`/`aria`/`Count`），组件天生可被无头测试驱动；129 个 UI 测试里有 27 个专测 `text_input` 的 IME/选区边界。
5. **平台细节被封装在 ui crate 内**：自绘标题栏（`chrome.rs`）、独立浮层窗口 `AnchoredPopup`（永不激活不抢焦点、物理像素定位、四周留阴影区不接鼠标）、覆盖式细滚动条（2px→6px 悬停变宽）、`press.rs` 偶数点击判双击——app 层不需要知道这些。

**代价**

1. **学习曲线集中在 `theme.rs`**：3248 行、165 个函数、4 套色板、5 个缩放宏、7 档阴影、11 个排版角色。新人要写对一个 `elev_2` 得先理解「亮色是 hairline 为主、暗色是投影为主、Mica 下投影要撤」——这不是读一遍能记住的。
2. **宏与闭包让跳转变差**：`scaled!`/`font_size!`/`line_box!`/`text_width!` 是宏生成函数，IDE 的 go-to-definition 经常落到宏定义；`Cue` 用闭包把动画挂在元素上，读代码要顺两层。
3. **守卫是字符串匹配，有漏网**：`checkbox.rs:146` 的 `rounded(px(`、7 处 `px(` 仍是漏的——因为三种写法（单引号/链式/变量）不可能正则穷尽。真实防线是 code review。
4. **强依赖 `gpui-pre` 预发布版 + `third_party` 补丁**：`gpui = { package = "gpui-pre", version = "=0.3.14" }`，锁死精确版本；上游改 API 就得跟补丁一起 rebase。
5. **`text_input.rs` 3791 行是单点巨石**：改编自 `gpui` 的 `examples/input.rs`，IME 组合、`bounds_for_range`、Windows 快捷键、27 个测试都挤在一个文件里。可维护性上是全 crate 最大的债。
6. **`components/` 的 16 个模块并不覆盖所有控件**：Slider、Splitter、Reorder、Scrollbar 是独立模块而不是 `RenderOnce` 组件；组合使用时状态归属要调用方自己定（这正是它灵活的地方，也是要写样板的地方）。

> [!WARN] 合规提示
> Arke 采用 **AGPL-3.0-only + NOTICE 附加条款**（署名 Koimsurai、来源声明、名称/商标限制）。LFEM 为 MIT。**借鉴规范、令牌数值、交互模式并自行重写实现**不构成侵权；**直接复制 `.rs` 源码**会触发 copyleft 与署名/来源义务。移植方案里的每一段代码骨架都是按「读规范后重写」的口径给的，请勿整文件搬运。
