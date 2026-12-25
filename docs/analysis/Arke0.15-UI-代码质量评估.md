# Arke 0.15.0 UI 体系代码质量评估

> 分析对象：Arke 0.15.0 的 `crates/ui`（17,757 行）与 `crates/app` 界面相关源码
> 数据来源：本地源码直读 + 脚本计数（Python/Grep 实测，可复现）
> 分析日期：2026-12-24
> 产物形态：HTML + Markdown
> 类型：代码质量评估
> 副题：数字说话：17757 行设计系统里 0 处硬编码颜色、11 个 unwrap 全在测试里、6 个最大文件占了 56% 的代码
> 结论：**整体质量高，风险集中在「巨石文件」与「守卫盲区」两处**。令牌纪律实测接近满分（`theme.rs` 外字面色 0 处、5301 处 `theme::*()`）；测试密度足够（129 + 2058）；生产代码无 `unwrap()`、无 `todo!()`、12 处 `unsafe` 全部限定在 `win_popup.rs` 的 Win32 调用。真正的问题：`text_input.rs`(3791) / `theme.rs`(3248) / `popup.rs`(1731) / `motion.rs`(1165) 四个文件占 ui crate 的 56%，且源码守卫有 3 处实测漏网。

## 1. 规模与分布（实测）

| 文件 | 行数 | 占 ui crate 比例 | 判断 |
| --- | --- | --- | --- |
| `crates/ui/src/text_input.rs` | 3791 | 21.3% | 巨石，改编自 GPUI 示例，27 个测试 |
| `crates/ui/src/theme.rs` | 3248 | 18.3% | 巨石，但属「唯一事实来源」，合理性高 |
| `crates/ui/src/popup.rs` | 1731 | 9.7% | 偏大，含平台分支 |
| `crates/ui/src/motion.rs` | 1165 | 6.6% | 偏大，含大量测试 |
| `crates/ui/src/components/dialog.rs` | 619 | 3.5% | 正常 |
| `crates/ui/src/components/button.rs` | 569 | 3.2% | 正常 |
| `crates/ui/src/components/dropdown.rs` | 501 | 2.8% | 正常 |
| `crates/ui/src/scrollbar.rs` | 487 | 2.7% | 正常 |
| `crates/ui/src/a11y.rs` | 477 | 2.7% | 正常 |
| 其余 24 个文件 | 约 5,100 | 28.7% | 全部 < 400 行 |
| **ui crate 合计** | **17,757** | 100% | 4 个文件占 56% |

`crates/app` 侧（83,758 行，含 152 个测试文件）：18 个文件 > 1500 行，最大 `settings.rs` 5617 行、`tests.rs` 3636 行、`recycle_bin.rs` 3457 行。app 层的巨石是「按功能切分」，与 ui 层的「按能力切分」性质不同，不构成设计系统质量问题。

## 2. 令牌纪律（实测合规度）

| 指标 | 实测值 | 目标 | 结论 |
| --- | --- | --- | --- |
| `theme.rs` 外 `rgb(` / `rgba(` / `hsla(` 字面色 | **0 处** | 0 | 达成 |
| `theme::*()` 引用总数 | 5,301 处 | — | 纪律好 |
| `rounded(theme::` vs `rounded(px(` | 310 : 3 | 0 漏网 | 3 处漏网（`checkbox.rs:146` 等） |
| `gap/p/px(theme::` vs `px(` | 717 : 7 | 0 漏网 | 7 处漏网 |
| `with_animation` 调用 | 43 处 | — | 动画走统一入口 |
| `Leaving::start` | 17 处 | — | 离场幽灵已铺开 |
| app 中 `motion::` | 275 处 | — | — |
| `key_stop()` | 107 处 | — | 键盘可达覆盖面 |
| `a11y` / `label_scope` | 155 处 | — | — |

**边界说明**：上表的 3 + 7 处漏网不是「找不到」，而是守卫的正则覆盖不了全部写法（例如链式调用、变量中转、单引号）。守卫是 9 类字面量模式匹配，命中率已很高；漏网靠 code review 兜。

## 3. 测试与可测性（实测）

| 指标 | 实测 |
| --- | --- |
| `crates/ui` 测试函数 | 129 个（theme 19 / motion 9 / text_input 27 / 其余组件） |
| `crates/app` `#[gpui::test]` | 2058 个，跨 152 个测试文件 |
| `crates/app` `#[test]` | 100 个 |
| 测试夹具 | `components::testing::{open,redraw,click,tab_and_press,aria,Count}` |
| 源码守卫测试 | `source_checks.rs` 2 条（令牌 / locale） + `theme.rs` 内 2 条（圆角恒等式 / 对比度目标） |

测试可断言的内容是这套质量的关键：`testing` 模块允许无头驱动「Tab 到某控件 → 回车 → 读 aria → 数渲染次数」。这比「只测纯函数」强很多——界面最容易回退的行为（焦点顺序、aria 状态、多余重绘）都在断言范围内。

## 4. 代码健康度代理指标（实测）

| 检查组 | 命令口径 | 实测 | 说明 |
| --- | --- | --- | --- |
| 生产代码 `unwrap()` | `grep "\.unwrap()" crates/ui/src` | 11 处，**全部在测试/夹具内** | `assets.rs:305,317`（测试）、`components.rs:122,140,141`（夹具）、`dropdown.rs:486`（测试）等 |
| `todo!()` / `unimplemented!()` | 同上 | **0 处** | — |
| `panic!` | 同上 | 6 处，**全部为测试断言**（`unwrap_or_else(\|\| panic!(...))`） | `button.rs:549`、`dialog_buttons.rs:197`、`components.rs:111,139`、`assets.rs:308`、`place_art.rs:91` |
| `unsafe` | 同上 | 12 处，**全部在 `win_popup.rs`**（Win32 `EnumDisplayMonitors`/`GetMonitorInfoW`/`ClientToScreen`） | 平台边界集中，未污染 UI 逻辑 |
| 单文件 > 800 行 | — | 4 个（见 §1） | — |

结论：**ui crate 的生产代码没有「会崩的写法」**。`unwrap()` 全在测试，`unsafe` 全在 Win32 封装层。这是「把危险集中到边界」的典型做法，质量上是加分项。

## 5. 复杂度代理：按函数长度看热点

对 `crates/ui` 没有做精确圈复杂度（无工具链），以下用「函数体长度 + 分支数」作为代理。可测到的热点：

| 位置 | 观察 | 影响 |
| --- | --- | --- |
| `theme.rs` 的 `LIGHT`/`DARK`/`GRAY`/`PURE` 常量块 + 165 个语义函数 | 单文件 3248 行，但每个函数 1–2 行（`pub fn text() -> Rgba { ... }`） | 行数大 ≠ 复杂；真正的直觉成本在「要读多少个函数」而不是「读懂一个函数」 |
| `motion.rs` 的 `Leaving<T> + Slide + Flip + Glide` | 1165 行里 1/3 是测试；组合子之间互相引用 | 读顺序：`remaining` → `Slide` → `Flip`/`Glide` |
| `text_input.rs` | 3791 行，IME / 选区 / 快捷键 / `bounds_for_range` 全在一个 `InputState` | **最需要拆的文件**；没有内部模块切分 |
| `popup.rs` + `win_popup.rs` + `linux_popup.rs` + `other_popup.rs` | 1731 + 161 + 305 + 35 = 2232 行跨 4 文件做同一件事 | 平台分支已分离（好），但总量偏大 |
| `button.rs` 的 `Look::of` | 8 变体 × 2 尺寸的条件分支集中在一个函数 | 用「查表式」代替「条件式」，比散落各处的 if 好 |

## 6. 盲区与风险

**P0（会直接导致缺陷或违反规范）**

| 编号 | 问题 | 位置 | 影响面 |
| --- | --- | --- | --- |
| P0-1 | 守卫有 3 + 7 处漏网字面量 | `checkbox.rs:146` 等 | 规范一致性；无功能缺陷 |
| P0-2 | `text_input.rs` 3791 行无内部模块切分 | `text_input.rs` 全文 | 可维护性；改动风险随字数线性增长 |
| P0-3 | 强依赖 `gpui-pre = "=0.3.14"` + `third_party` 补丁 | `Cargo.toml` | 升级即需 rebase 补丁，锁死版本 |

**P1（影响可维护性/可移植性）**

| 编号 | 问题 | 位置 | 影响面 |
| --- | --- | --- | --- |
| P1-1 | `theme.rs` 3248 行、165 个函数、4 套色板，无内部分节 | `theme.rs` | 新人上手；但这同时是它的价值 |
| P1-2 | `AnchoredPopup` 依赖多窗口 + 物理像素定位，跨平台分支 4 文件 | `popup.rs`/`win_popup.rs`/`linux_popup.rs`/`other_popup.rs` | 移植到 LFEM 时只能学思路 |
| P1-3 | 无障碍「每元素只写一次 node」是隐式约定，无断言 | `a11y.rs` | 新组件若重复写 node，无自动拦截 |
| P1-4 | `Slide`/`Flip`/`Glide` 三个可打断动效组合子只有 9 个 motion 测试 | `motion.rs` | 中途打断/反向的边界覆盖有限 |

**P2（打磨项）**

| 编号 | 问题 | 位置 | 影响面 |
| --- | --- | --- | --- |
| P2-1 | 6 处 `panic!` 在测试辅助里，文案依赖 `{id} drawn` 之类上下文 | 见 §4 | 测试失败时定位略慢 |
| P2-2 | `components.rs` 的 `testing` 模块与正式导出混在一个文件 | `components.rs` | 仅组织问题 |
| P2-3 | `elev_*` 7 档在亮色/Mica/暗色间分支逻辑集中在 `theme.rs` 一处 | `theme.rs:2206–2310` | 既是一个文件，也是单一真相点 |

## 7. 与 LFEM 的差距（同一口径实测）

| 指标 | Arke 0.15 | LFEM（`apps/desktop/src`，9909 行） | 差距 |
| --- | --- | --- | --- |
| 主题模式 | 亮 + 暗 3 档 + 9 accent + 缩放 + 密度 | **仅浅色** | 结构级差距 |
| `theme.rs` 外十六进制字面量 | 0 | **33**（widgets 23 / views 8 / text_input 2） | 需要守卫 |
| `text_size(px(` | 0（守卫禁） | **98**（views 74 / widgets 22） | 需要守卫 |
| `.rounded(` 裸值 | 3 | **54**（views 36 / widgets 17） | 需要守卫 |
| `.shadow(` 裸值 | 0（走 `elev_*`） | **20**（views 11 / widgets 8） | 需要 `elev_*` 体系 |
| `p/px/py/gap(px(` 视图+控件 | 7 | **218** | 需要 `s_*` 函数化 |
| 硬编码 `px(...)`（views） | — | **349** 次（`px(8)` 37、`px(12)` 37、`px(6)` 36…） | 需要令牌替换 |
| S*/R_* 令牌使用 | — | 52 次 | — |
| FS_* 使用 | — | 98 次 | — |
| 焦点/状态覆盖 | 107 处 `key_stop()`、五态统一 | `tab_stop/tab_index` 全项目仅 **2 处**；checkbox 0/0/0；seg_item hover 有、active/focus 无；tab focus_visible 仅 border | 需要五态重构 |
| 离场动画 | `Leaving<T>` 17 处 | **无**（只有进场：fade_in/panel_in/menu_in） | 需要补机制 |
| 守卫测试 | 2 条源码断言 + 2 条 theme 断言 | **无** | 需要补 |
| 弹窗规格 | 420 / 520 两档，`r_12`，`elev_3` | 580–900，`R_XL`(16)，`modal_head` 58px | 需要收窄 |
| 图标体系 | 133 个内嵌 SVG 掩码 | MDL2 字体（`\uE72C` 等） | 需要迁 SVG |

## 8. 评估总表

| 维度 | 评级 | 依据 |
| --- | --- | --- |
| 令牌纪律 | A | 0 字面色 / 5301 引用 / 守卫覆盖 9 类 |
| 测试充分性 | A | 129 UI 测试 + 2058 GPUI 测试 + 可测夹具 |
| 生产代码健壮性 | A | 无生产 `unwrap`、无 `todo!`、`unsafe` 局限 Win32 |
| 结构与模块化 | B | 4 个文件占 56%，`text_input.rs` 无可切分边界 |
| 规范可执行性 | B+ | 守卫有效但正则漏网 3+7 处；a11y 约束无自动化 |
| 依赖稳定性 | C+ | `gpui-pre` 预发布精确锁版 + 补丁 |
| 可移植性（对 LFEM） | B | 令牌/组件/守卫可直接抄；`AnchoredPopup`/滚动条只能学思路 |

> [!OK] 结论
> 如果要「抄 Arke 的 UI」，**最该抄的三样是：令牌函数化、五态 + 焦点环规范、源码守卫测试**——它们的投入产出比最高，且不依赖 GPUI 预发布 API 的特殊细节。**最不该抄的是：`text_input.rs` 的整体结构（它的巨石问题 LFEM 不该复制）和 `AnchoredPopup` 的多窗口方案（LFEM 单窗口架构用不上）**。
