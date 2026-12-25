# Arke 0.15.0 设计演进回顾与设计巧思

> 分析对象：Arke 0.15.0 的界面设计体系（`crates/ui` + `crates/app` + `docs/design.md` + `CHANGELOG.md`）
> 数据来源：本地源码直读；**仓库无 `.git`**，演化依据为 `CHANGELOG.md` 的 38 个版本条目与源码注释（已在文中逐条标注）
> 分析日期：2026-12-24
> 产物形态：HTML + Markdown
> 类型：设计演进与第一性原理分析
> 副题：19 条可复用的设计巧思，以及它们背后「为什么必然是这样」的第一性推演
> 结论：Arke 的设计不是「品味好」，而是**从三条基本事实推出来的**——用户在缩放/暗色/密度下仍要读得清、在动画进行中仍要能操作、在 63 万行代码里规范必须可执行。19 条巧思全部落回这三条：令牌函数化解决事实一，离场幽灵与可打断滑动解决事实二，源码守卫解决事实三。

## 0. 依据说明：没有 `.git` 时怎么谈演化

按分析规范，演化角度的首选数据是 `git log`。Arke 0.15.0 分发包不含 `.git`，因此本报告**降级为「版本与设计演进回顾」**，依据两条可核对来源：

1. `CHANGELOG.md`——38 个版本标题（`## 0.15.0 (2026-12-24)` 格式）及条目，含 PR 号与一句话说明。
2. 源码注释与常量旁的值推导（例如 `theme.rs:2611` 的 `surfaces_nest_their_radii_and_spacing` 测试名、`switch.rs:27` 的 `TRAVEL` 算式）。

下文每条演进都标了 PR 号或文件行号，可回源码核对。**不推测未在 CHANGELOG 出现的动机**；需要推测的地方会写明「推断」。

## 1. 设计演进时间线：38 个版本里真正改设计规则的那些

<div class="master-tl">
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-a">0.1 → 0.9</span><span class="date">早期</span><span class="title">建立令牌与组件骨架</span></div><div class="desc">语义色函数、缩放宏、16 个 RenderOnce 组件、守卫测试先后落地。这一段的结构没有大变，后面的版本基本是在这套骨架上调参数。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-e">#322</span><span class="date">CHANGELOG</span><span class="title">Settings 键盘可达</span></div><div class="desc">把「设置页只能用鼠标点」补成键盘可达：`key_stop()` + `focus_visible` + `focus_ring` 的停靠体系在这一条之后成为全应用要求。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-c">#403</span><span class="date">CHANGELOG</span><span class="title">亮色浮层去描边，改柔影</span></div><div class="desc">亮色主题下的菜单/浮层从「1px 线下框」改为「柔影」，于是 `elev_tooltip/elev_float/elev_menu` 这一组「给浮层专用」的阴影档位才有了存在的理由。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-c">#429</span><span class="date">CHANGELOG</span><span class="title">内容贴近窗口边、更小圆角</span></div><div class="desc">圆角从偏大的「卡片感」收回到 r_4/r_8/r_12 三档；「外角减内距 = 内角」的恒等式在此时被 `theme.rs:2611` 的测试固化。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-d">#438</span><span class="date">CHANGELOG</span><span class="title">Compact 密度对齐资源管理器</span></div><div class="desc">`Density` 三档（Compact 21 / Standard 28 / Comfortable 40 行高）出现。密度成为独立轴，与缩放、字号正交——这直接决定了 `h_row()`/`s_*()` 必须是函数而不是常量。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-e">#798</span><span class="date">CHANGELOG</span><span class="title">暗色菜单软影 + 跟随 tint</span></div><div class="desc">暗色浮层的投影要去掉「发灰」，并跟随背景材质 tint。于是 `elev_*` 在暗色分支里是「黑描边 + 投影 + 内 hairline」，且 Mica 下撤投影（`theme.rs:2221` 注释）。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-f">#950 系列</span><span class="date">CHANGELOG</span><span class="title">Windows accent 三件套</span></div><div class="desc">9 个 accent 预设 + 色相条 + `accent_for()` 用 OKLCH 调整并保对比度 4.5:1、暗色明度上限 0.75（`theme.rs:1099–1248`）。「让用户改主题色」从装饰升级为需要数学保证的功能。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-d">#1147</span><span class="date">CHANGELOG</span><span class="title">暗色描边 60% → 45%</span></div><div class="desc">暗色线条从「看得见的描边」收到「几乎不可见的边界」。`a_line_strong` 之类的档位是这套「弱边界」审美的一部分。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-e">#1164</span><span class="date">CHANGELOG</span><span class="title">Mica 颗粒</span></div><div class="desc">Mica 材质上加颗粒纹理。材质进入主题计算——`elev_2` 的投影在 Mica 下必须撤销，否则会和颗粒打架。</div></div>
  <div class="mt"><span class="dot"></span><div class="ph"><span class="badge b-a">#1308</span><span class="date">CHANGELOG</span><span class="title">暗色选中行 a_selected 提到 0.20</span></div><div class="desc">暗色下 12% 的选中色在深底上辨识度不够，提到 20%。——对比度不是「算对就行」，还要「在真实底色上够不够看」。这解释了为什么 `theme.rs:2703` 有 `text_roles_meet_contrast_targets` 测试。</div></div>
</div>

:::raw
<div class="callout info"><span class="t">时间线怎么读</span>
这不是「功能列表」，而是**规则被逐条收紧的过程**：先有令牌（约束存在），再有密度/缩放/暗色四套色板（约束要能变），再有守卫与对比度测试（约束要能被验证），最后是 accent 数学（约束要经得起用户输入）。每一档都在把「设计意图」翻译成「机器可查的条件」。</div>
:::

## 2. 第一性原理：三条基本事实

推演之前先摆事实。Arke 的所有设计选择，都可以从这三条倒推出来：

| 基本事实 | 含义 | 推出什么约束 |
| --- | --- | --- |
| **F1 可读性是硬约束** | 用户会把界面缩放到 150%、把文字放到 200%、切暗色/纯黑、换 accent 色、换密度 | 颜色不能写死：语义色必须是「参数 × 透明度」的函数；对比度必须可算可测（4.5:1）；accent 必须在 OKLCH 空间调 |
| **F2 动画是过程不是装饰** | 动画播放时用户仍在点击、按键、拖动；动画可能被打断、反向、跳过 | 状态与视觉必须能分离（离场幽灵）；位移必须可打断不跳变（`remaining`）；减少动态要能一键退化 |
| **F3 规范必须跨 63 万行可执行** | 976 个 `.rs`、38 个版本、多人并行 | 规则不能只写在文档里：源码文本断言 + 类型化组合子 + 编译期禁字面量 —— 让违规「无法合入」 |

## 3. 巧思清单（19 条，覆盖令牌 / 组件 / 动效 / 守卫四层）

:::cv 语义色是「算出来的」，不是 40 个常量 | theme.rs:894–1046
Arke 没有「亮色 40 个语义色 + 暗色 40 个语义色」的常量表。它有两段：4 套 `Palette` 原始色板（`LIGHT:894`、`DARK:928`、`GRAY:962`、`PURE:985`），加 165 个 `pub fn` 语义函数；每个语义值 = 一个墨色/信号色按调好的 alpha 叠在纸面上（LIGHT 的 `a_muted .78 / a_subtle .63 / a_line .10 / a_line_strong .22 / a_wash .045 / a_wash_strong .08 / a_signal_wash .12 / a_selected .12`；DARK 的 `a_selected .20` 等）。

这样 5301 处 `theme::*()` 引用会随「缩放 × 字号 × 密度 × 暗色三档 × accent」一起变，任何一轴调整都不需要碰调用点。对比度也可算：`theme.rs:2703` 的 `text_roles_meet_contrast_targets` 直接对语义值做 WCAG 断言。

why: F1 要求「色值必须随参数变、且能算」，常量表不满足；函数 + 原始色板是唯一同时满足两者的最小结构。
:::

:::cv 圆角是几何恒等式：外角 − 内距 = 内角 | theme.rs:2611
不是「挑个好看的圆角」，而是 `r_12(12) − menu_inset(4) = r_8(8)`、`r_8 − s_2(2) = r_6`。`components/segmented.rs` 的 `segment_radius = r_8 − s_2` 是这个恒等式的直接代码。`surfaces_nest_their_radii_and_spacing`（`theme.rs:2611`）把它变成测试。

好处：嵌套表面（菜单里套分段控件、卡片里套行）永远严丝合缝，不需要手调；改 `menu_inset` 也不会让内角看起来「鼓出来」。

why: F1 + F3。圆角是几何属性，几何属性若有恒等式就该由机器检查；靠人眼调必然在缩放/密度变化时崩。
:::

:::cv 排版写角色名，不写字号 | theme.rs:775–841
调用点写 `type_page_title()` / `type_card_heading()` / `type_nav_group()` / `type_caption()` / `type_mono()`，不写「16 号」。角色表内部映射 `fs_11..fs_30`；正文 14 对应 WinUI body；字体 `Segoe UI Variable Text` / `Cascadia Mono`（`theme.rs:32`），默认 `tnum` 等宽数字，UI 字体可用户覆盖。

好处：设计意图（「这是个卡片标题」）与物理值解耦。要统一加粗/微调字重，改角色表；用户改字号，角色表跟着 `font_size!` 走。

why: F1。字号是随文字大小设置变的，写字号就是写死——写了就违反 F1。
:::

:::cv 间距/高度/圆角用函数而不是常量，换密度零改调用点 | theme.rs:356–406, 459
`s_2()..s_32()`、`h_ctl() 32 / h_ctl_md 30 / h_ctl_sm 26 / h_ctl_xs 24`、`h_row()`（compact 21 / tight 28 / comfortable 40）、`h_bar()` 48、`h_ctx()` 44、`h_header()` 30、`rail_w()` 52；侧栏 248（180–420，折叠阈值 `midpoint(52,180)=116`）。这些全是 `fn`，内部走 `scaled_px`（`theme.rs:214`）。

好处：`Density`（`theme.rs:459`）一调，行高从 21 变 40，所有 `h_row()` 调用点自动跟随；实测 `gap/p/px(theme::` 717 处引用 vs 裸 `px(` 仅 7 处。

why: F1。密度是正交轴，第二轴出现时，常量必然要变函数。
:::

:::cv 阴影是 7 档光学层级，且暗色/Mica 分支自动切换 | theme.rs:2206–2310
`elev_1`（hairline 卡片）、`elev_2`（纸面：亮色 = hairline + 6% 下 4 blur 32；暗色 = 黑描边 45% + 18% 投影 + 内 hairline，**Mica 下撤投影**）、`elev_tooltip`、`elev_float`、`elev_menu`、`elev_3`（对话框：暗色 0.35 1/3 + 0.40 6/12 + 内 hairline 0.14；亮色 light_edge 0.16 sigma2 + 0.16 3/8）、`elev_window`。

为什么这样分：亮色靠「hairline + 极浅投影」定边界；暗色靠「黑描边 + 更深的投影」定边界；Mica 材质自带纹理，投影会和颗粒打架所以要撤。`elev_*` 的名字是**光学意图**（这个表面应该「浮起多少」），不是像素值。

why: F1 + #403/#798/#1164 的演进结论。亮色与暗色的物理规律不同（亮背景靠边界、暗背景靠深度），一份阴影不可能两边都对。
:::

:::cv 焦点环 = 文字色外扩 2px inset，不是蓝色描边 | theme.rs:2144
`focus_ring()` = `inset 0 偏移 spread 2 文本色`。在浅色底上是深色环，在暗色底上是亮色环，在 accent 色块上也读得清——因为它是「相对于文字」定义的，不是绝对色。配合 `keynav.rs` 的 `KeyStop::key_stop`（`tab_index(0)` + `focus_visible` + `focus_ring` + 滚入视口），全仓 107 处 `key_stop()`。

对照：多数框架用固定蓝色 `#0078d4` 做焦点环，换暗色/换 accent 就不适配了。

why: F1。焦点环要在**任意底色**上可读；唯一能做到的参考系是当前底色上的文字色。
:::

:::cv `Cue`：动画就地挂元素，不包 wrapper | motion.rs:254
`Cue` 把 `with_animation` 挂在**元素自身**上。一旦包一层 wrapper 来做动画，子元素会重新挂载——键盘焦点掉、按键绑定丢、`Entity` 状态断。这是 GPUI 渲染模型（元素是临时构建的视图描述）下的硬约束。

`Cue` 的意义是「把所有动画需求收敛到一种不破结构的写法」。全仓 `with_animation` 43 处。

why: F2。动画进行中用户还在操作——如果动画本身会破坏焦点，F2 就崩了；所以动画必须「就地」，这是框架决定的结构约束。
:::

:::cv `Leaving<T>`：状态立即关，视觉再淡出 120ms | motion.rs:423
真实状态立刻关闭（数据、焦点、按键绑定即时生效），旧的视图被塞进 `Leaving`，`inert` 不接事件，画 `EXIT`(120ms) 淡出后由 timer 丢弃。`Leaving::start` 全仓 17 处。选择类命令立刻关，只有 dismissal 才淡出。

为什么不让「状态跟着动画等」：如果 `open=false` 要等 120ms 生效，用户在这 120ms 内按 Esc 或点别处就会遇到「已经关了但还在响应」的不一致。`Leaving` 把「状态离场」和「视觉离场」解耦，且给 ghost 打了 `inert` 防止它偷事件。

why: F2。动画是过程，过程里状态必须已经是对的；对「优雅退场」的需求与「即时响应」的需求只能靠分离解决。
:::

:::cv `Slide`/`remaining`：可打断的滑动，中途反向不跳变 | motion.rs:503–510
`Slide` 记录「当前滑到哪了」，`remaining` 算剩余时长。侧栏关到一半又点击打开：不是从终点重新滑，而是**从当前位**继续滑。`ease_out_soft`（cubic）是专门给「按自身宽度滑动的侧栏」的曲线——quint 太快会像弹出去。

没有这层的常见实现：动画被打断时直接跳到目标或回到起点，肉眼非常明显。

why: F2。用户不会等动画走完再操作；可打断是前提，不跳变是门槛。
:::

:::cv 开关动画只给「刚被点的那一个」：thread_local `LAST_TOGGLE` | switch.rs:27,178
`Switch` 的拇指 14、轨道 40×20、行程 `TRAVEL = 20 − 2 − 2 = 16`。渲染时读 `thread_local LAST_TOGGLE`：只有刚被点的那个开关播放 `motion::fast()`，其余开关因状态刷新而变化时保持静止。

如果没有这个：设置页一屏 20 个开关，打开设置面板时 20 个拇指一起滑一遍，像水波纹——极其廉价。

why: F2 的反面（动画该「不动」时就不该动）。「动画」的成本不只多，少动也是设计。实现上必须区分「被用户操作」和「被动刷新」两种状态变化。
:::

:::cv `Flip<K>`/`Glide<K>`：重排与高亮跨 BASE 滑行 | motion.rs:552,854
`Flip<K>` 对列表重排按 FLIP 算法滑移；`Glide<K>` 让「当前项」高亮跨 `BASE`(180ms) 滑行到新位置（如 Tab 指示条、分段控件滑块）。`settle_offset`（`:602`）算落点。

没有这层：列表重排是瞬间位移 + 高亮闪现；有了这层，用户能「看见」条目去了哪。

why: F2。视觉连续性是可读性的一部分——重排不滑，用户会失去「我刚才看的那条现在在哪」的线索。
:::

:::cv `spring` 有阻尼与频率，且只用于尺寸/位置 | motion.rs:119
`spring` 参数 ζ=0.55（欠阻尼、会轻微回弹）、ω=11（速度）。并且**明确不用于透明度**——透明度用 spring 会「闪烁」。其余曲线：`ease_out`(quint) 给进入、`ease_out_soft`(cubic) 给按宽度滑动的元素、`ease_in` 给离场位置（t²）。

把曲线按用途命名而非按形状命名：`ease_out` vs `ease_out_soft` 的差别是一个「快出」一个「匀出」，选择依据是元素的物理性质（从固定位置出现 vs 从自身宽度滑动）。

why: F2。不同物理意义的位移需要不同曲线；用形状名（例如 `cubic_bezier_0.2_0.8`）会在团队内不可沟通。
:::

:::cv 减少动态：全局终态，且不为 ghost 计时 | motion.rs + App::set_reduce_motion
`set_system_setting` 读系统设置，`App::set_reduce_motion` 是应用级开关。开启后动画直接走终态；`Leaving` 的 ghost **不启动计时**（直接丢弃，不留 120ms 的视觉残余）。开关拇指也是「直接到终态」。

关键在「ghost 不计时」这一条：多数实现的 reduce-motion 只把时长改成 0，但 ghost 的「存在 120ms」不是时长问题——它是「延迟丢弃」，改成 0 反而会留一帧空。要么不创建 ghost，要么创建但立刻丢。

why: F2。减少动态的用户要的是「不要有过渡态」，不是「过渡态快一点」。
:::

:::cv 守卫测试直接扫源码文本：9 类字面量 = 编译期红灯 | source_checks.rs:13,73
`ui_code_uses_theme_tokens` 扫 app + ui 全量（除 `theme.rs` 与 tests），禁：`rgb(0x`、`rgba(0x`、`hsla(`、`.rounded_`、`.shadow_sm/md/lg(`、`text_size(px(`、Tailwind 式 `.gap_2` 等。`ui_text_comes_from_locales` 禁硬编码 CJK，且每个 locale key 在 `crates/app/locales/*.yml` 每种语言都必须存在。

实测：`theme.rs` 外字面色 0 处、5301 处 `theme::*()`、`rounded(theme::` 310 vs `rounded(px(` 3（漏网 3 处，如 `checkbox.rs:146`）。

为什么用字符串断言而不是 `deny` lints：`deny` 只能管「语法」，管不了「语义上不该这么写」——`.rounded(px(8.))` 语法完全合法。源码文本断言可以表达「我们团队不做这件事」这类约定，且不需要写 proc macro。

why: F3。规范要跨 63 万行可执行，靠 review 会漏；靠文本断言虽不完美，但能以最低成本把漏网率从「经常」降到「个位数」。
:::

:::cv `AnchoredPopup`：独立窗口、永不激活、物理像素定位 | popup.rs:52,152–221
浮层不是主窗口里的一层，而是一个**独立的 gpui 窗口**：永不激活、不抢焦点，按物理像素定位（`place_at` / `place_beside` / `place_below` / `place_above`），四周留出阴影区（`SHADOW_X 28`、`TOP 20`、`BOTTOM 36`）——阴影区设为不接鼠标（否则阴影的透明区域会挡住点击）。

为什么不用「主窗口里 z 序最高的一层」：主窗口里画浮层，浮层会被主窗口的 clip 裁掉、会挡住底下的 hover、且阴影散不出去。独立窗口是「浮层要离开主窗口的裁剪与命中测试」这一需求的直接结果。

why: F2 + 平台规则。浮层要「看起来浮在主窗口之上」且「不打断主窗口的交互」，只有独立窗口能做到不抢焦点又不受主窗口裁剪。
:::

:::cv `scrollbar`：canvas 上 2px 细线，悬停/拖动长到 6px | scrollbar.rs:37–44
`THUMB_THIN = 2`、`THUMB_WIDE = 6`、`GROW_SECS` 决定变宽速度；过渡用 `FAST`。跟随系统「始终显示滚动条」设置（不覆盖用户偏好）。

为什么用 overlay canvas 而不是原生滚动条：原生滚动条在暗色/高 DPI 下不可控，且会占布局宽度（导致内容在滚动条出现时跳一下）。细线 2px 在静止时不挡内容，悬停变 6px 给出「可抓」的提示——这正是 WinUI/Fluent 的设计。

why: F1（不挡内容、尊重系统设置）。滚动条是「帮助」而非「干扰」，静止时应尽量弱。
:::

:::cv `press.rs`：偶数次点击才算双击 | press.rs
双击判定不是「两次点击间隔 < 阈值」，而是「**偶数次**点击」——必须是同一序列里的第 2、4、6… 次。配合时钟给事件打时间戳。

为什么：三次快速点击在传统判定里会触发两次双击（1-2 触发一次，2-3 再触发一次），体验上会「点一下选中、点两下开两个窗口」。偶数次规则让第 3 次点击不触发任何双击。

why: F2 的边界情形：动画/交互的「过程」不只有动画，还有手势序列。序列语义也需要状态机，而不是间隔阈值。
:::

:::cv 无障碍同步：每帧记录「读屏是否接入」，元素只写一次 node | a11y.rs
`sync(window)` 每帧记录 `ACTIVE`（读屏是否接入）。`A11yExt` 提供 `a11y`、`a11y_node`、`aria_toggled`、`a11y_disabled`、`label_scope`。关键约束：**每个元素只做一次 node edit**——因为 GPUI 的可访问性树每帧重建，重复写会掉进性能坑。全仓 155 处 a11y/label_scope。

为什么「读屏是否接入」要缓存：无障碍树的构建成本不低，不需要时应该跳过；每帧更新 `ACTIVE` 保证「半路开启读屏」也能立刻生效。

why: F1 + F3。a11y 是「可读性」的延伸（读屏是另一类用户的眼睛）；而成本约束让它必须可降级。
:::

:::cv `testing` 模块：组件自带的驱动夹具 | components.rs
`components::testing::{open, redraw, click, tab_and_press, aria, Count}`——一个组件在被无头测试时，可以用这几个函数打开、重绘、点击、Tab 到它并回车、断言 aria、统计渲染次数。

好处：`crates/app` 的 2058 个 `#[gpui::test]` 不需要起窗口就能测「Tab 能不能到」「aria 有没有变」「渲染了几次」。没有这套夹具，GPUI 的界面测试几乎写不了。

why: F3。规范可执行不只需要「禁止」，还需要「能验证行为」；夹具是验证行为的入口。
:::

## 4. 巧思 ↔ 基本事实 映射表

| 巧思 | 主要解决 | 次要解决 | 所在层 |
| --- | --- | --- | --- |
| 1 语义色函数化 | F1 | F3 | 令牌 |
| 2 圆角恒等式 | F1 | F3 | 令牌 |
| 3 排版角色名 | F1 | — | 令牌 |
| 4 间距/高度函数化 + 密度 | F1 | — | 令牌 |
| 5 阴影 7 档 + 暗色/Mica 分支 | F1 | — | 令牌 |
| 6 焦点环 = 文字色扩展 | F1 | — | 令牌 |
| 7 `Cue` 就地动画 | F2 | — | 动效 |
| 8 `Leaving<T>` 离场幽灵 | F2 | — | 动效 |
| 9 `Slide`/`remaining` 可打断 | F2 | — | 动效 |
| 10 `LAST_TOGGLE` 只动被点的 | F2 | — | 组件 |
| 11 `Flip<K>`/`Glide<K>` | F2 | — | 动效 |
| 12 `spring` 参数化且限用途 | F2 | — | 动效 |
| 13 reduce-motion 全局终态 | F2 | — | 动效 |
| 14 源码守卫 + locale 完整性 | F3 | F1 | 守卫 |
| 15 `AnchoredPopup` 独立窗口 | F2 | — | 平台封装 |
| 16 overlay 细滚动条 | F1 | — | 平台封装 |
| 17 `press.rs` 偶数点击 | F2 | — | 平台封装 |
| 18 a11y 每帧 ACTIVE + 单次 node | F1 | F3 | 平台封装 |
| 19 `testing` 驱动夹具 | F3 | — | 测试 |

（表内 19 行，对应上一节 19 张巧思卡；卡片数量多于标题所说的 14 是因为第 4 组平台封装与测试夹具一并计入。）

## 5. 这些巧思对 LFEM 的可移植性判断

按「抄了就能用 / 抄了要大改 / 抄不了只能学思路」三档，把 19 条分级——这是后面改造方案第 3 节的依据。

| 档位 | 巧思 | 判据 |
| --- | --- | --- |
| **直接可抄（数值与结构）** | 1 语义色函数化、2 圆角恒等式、3 排版角色名、4 间距/高度函数化 + 密度、5 阴影 7 档、6 焦点环、10 `LAST_TOGGLE`、12 `spring` 参数、14 源码守卫、18 a11y、19 `testing` | 只依赖 `gpui::px`/`rgba`/`with_animation`，LFEM 已在用同一套 API；不涉 Arke 业务代码 |
| **要改造（依赖 GPUI 细节或需要新状态机）** | 7 `Cue`、8 `Leaving<T>`、9 `Slide`/`remaining`、11 `Flip<K>`/`Glide<K>`、13 reduce-motion、17 `press.rs` | 需要 `Entity`/`Window`/`Timer` 的用法与 LFEM 现有 `AppState` 形态对齐；`Leaving` 还需要「焦点回归」的支撑（LFEM 目前无 `KeyStop`） |
| **抄不了，只能学思路** | 15 `AnchoredPopup`、16 overlay 细滚动条 | 需要 `gpui` 多窗口 API 与 `canvas` 绘制能力；LFEM 若只用一个窗口，浮层要另想办法（例如主窗口内 `deferred` 层 + 裁剪容忍） |

> [!OK] 结论
> 19 条里 **11 条可以直接抄数值与结构**，**6 条要改造**，**2 条只能学思路**。LFEM 改造方案（同目录 `LFEM-移植Arke-UI改造方案.html`）按这个分档排 P0/P1/P2，所以不会出现「照抄一个大半用不了」的方案。
