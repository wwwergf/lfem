# Arke 0.15.0 UI 技术栈拆解

> 分析对象：Arke 0.15.0 的 UI 技术栈（语言/框架/依赖/构建/许可）
> 数据来源：本地源码直读（`Cargo.toml`、`crates/ui/Cargo.toml`、`third_party/README.md`、`NOTICE`、`docs/`）
> 分析日期：2026-12-24
> 产物形态：HTML + Markdown
> 类型：技术栈拆解
> 副题：Rust 2024 + `gpui-pre = "=0.3.14"`（含 7 个打补丁的上游 crate）：一份「预发布框架怎么当生产用」的样本
> 结论：Arke 的 UI 栈表面是「Rust + GPUI」，实质是**「一个精确锁版本 + 7 个补丁 crate + 一套源码守卫」的工程化组合**。它把「上游预发布 API 不稳」这个最大风险，用 `=0.3.14` 精确锁版 + `third_party/patches/` 可复现补丁 + `cargo xtask gpui-patches check` 三步抵消掉了。版本要求 `rust-version = "1.100"`、`edition = "2024"`，是当前最激进的 Rust 工具链配置之一。

## 1. 七维度矩阵

| 维度 | Arke 实测 | 备注 |
| --- | --- | --- |
| 语言与版本 | Rust `edition = "2024"`、`rust-version = "1.100"` | 2024 edition 是 Rust 1.85 起才稳定的特性集 |
| UI 框架 | `gpui = { package = "gpui-pre", version = "=0.3.14" }` | crates.io 官方 `gpui` 停在 0.2.2，`gpui-pre` 是 Zed 的周快照（0.3.14 = `zed@f126950`） |
| 窗口/平台 | `gpui_platform` = `gpui-pre-platform = "=0.3.14"`；`gpui_windows` = `gpui-pre-windows = "=0.3.14"`；Windows 用 `windows 0.62` 系列 + Win32；Linux 用 `x11rb 0.13` + `zbus 5` + `ksni 0.3` | 平台 API 通过 `[patch.crates-io]` 指向 `third_party/` |
| 依赖形态 | workspace 14 个 member + `third_party` 排除在工作区外；`resolver = "3"` | `default-members = ["crates/app", "crates/indexd"]` |
| 构建与工具 | `tools/xtask`（`cargo xtask gpui-patches check/export/apply`）、`tools/genicon`、`tools/genfiles` | 补丁与副本一致性由 `check` 断言 |
| 测试 | `gpui` 开 `test-support` feature；`arke-ui` 定义 `test-support` feature（固定显示器 / 强制动画 / 录制帧） | `crates/ui` 129 测试、`crates/app` 2058 GPUI 测试 |
| 许可证 | **AGPL-3.0-only** + NOTICE 附加条款（§7(b) 署名、§7(c) 来源、§7(d) 名称、§7(e) 商标）+ `THIRD_PARTY_NOTICES.md` | 见 §4 |

## 2. 直接依赖（`crates/ui` 视角，最少的一组）

```toml crates/ui/Cargo.toml
[dependencies]
arke-core.workspace = true
gpui.workspace = true
log.workspace = true
parking_lot.workspace = true
raw-window-handle = "0.6"
serde.workspace = true
unicode-segmentation.workspace = true

[target.'cfg(windows)'.dependencies]
gpui_windows.workspace = true       # 鼠标穿过淡出中的 popup（Arke 补丁）
windows = { workspace = true, features = ["Win32_Foundation", "Win32_Graphics_Gdi", "Win32_UI_HiDpi", "Win32_UI_WindowsAndMessaging"] }

[target.'cfg(target_os = "linux")'.dependencies]
x11rb.workspace = true              # 显示器/工作区/输入形状
```

「直接依赖只有 7 个」是这套 UI 栈的一个显著特征：所有绘制、布局、事件、动画、可访问性都从 `gpui` 来；`arke-ui` 自己只补了「文本分割（`unicode-segmentation`）」「锁（`parking_lot`）」「窗口句柄（`raw-window-handle`）」「序列化（`serde`）」四件小事。

## 3. 上游补丁：`gpui-pre` 的 7 个补丁 crate

`[patch.crates-io]`（根 `Cargo.toml:277–291`）把 6 个上游 crate 替换为本地副本：

| 补丁 crate | 改了什么（据根 `Cargo.toml` 注释） | 为什么必须打 |
| --- | --- | --- |
| `gpui-pre` | Windows 下测试也构建可访问性树，测试才能读它（#322） | 否则 2058 个界面测试无法断言 aria |
| `gpui-pre-windows` | 鼠标可穿过淡出中的 popup | 否则退场幽灵会挡住点击 |
| `gpui-pre-linux` | Linux 平台侧对应改动 | 跨平台一致 |
| `gpui-pre-wgpu` | 渲染后端侧对应改动 | 同上 |
| `accesskit_windows` | 菜单项的 key 与 access key 要能到达 UI Automation（#795） | 键盘可达的读屏侧前提 |
| `xim-ctext` | GPUI 的 X11 输入法客户端只读 UTF-8 段，中文 ibus 会 panic | 否则 X11 上打不了中文 |
| `nucleo-matcher` | 名字以下游非 ASCII 结尾的子串匹配不到（#1648） | 模糊搜索正确性 |

**这 7 个补丁本身就是「技术选型的代价」清单**：每一个都对应一个「上游不修，只能自己打」的问题。对 LFEM 的启示是：**如果用 GPUI，就要准备好维护这样一套补丁**——或者接受对应的缺陷。

补丁的工程化方式值得抄（`third_party/README.md`）：

- 每个补丁是一个 `NNNN-name.patch`，按名排序用 `git apply`；文本在第一个 `diff --git` 之前是描述。
- `removed.txt` 记录从包里删掉的内容（`examples`/`tests`/`benches`），先于补丁应用，避免补丁携带删除的文件。
- `version.txt` 记录补丁适用的上游版本。
- `cargo xtask gpui-patches check` —— **不通过就报错，指名差异文件**；`export` 从副本反写补丁；`apply <version>` 把补丁重新打到新版本并报告「applied / merged / already upstream / conflicting」。
- 升级流程写得像 runbook：`apply` 冲突 → 手工改或 `--force` → 改根 `Cargo.toml` 的 `=` 版本 → 双平台构建测试 → `export` 重基。

## 4. 许可证与合规（这一节比技术栈本身更要注意）

Arke 的 `license = "AGPL-3.0-only"`，且 `NOTICE` 追加了 AGPL 第 7 条允许的附加条款：

1. **署名（7(b)）**：源码与交互界面的法律声明中保留 `Copyright (C) 2026 Koimsurai`。
2. **来源（7(c)）**：不得歪曲来源；修改版要「以合理方式标明与原件不同」（例如写明「Arke 的修改版」）。
3. **名称（7(d)）**：不得用 Koimsurai 之名推广修改版（声明来源的如实陈述始终允许）。
4. **商标（7(e)）**：不授予 Arke 名称/logo 作为修改版名称/logo 的权利（「based on Arke」这类如实陈述始终允许）。
5. AGPL 第 5 条还要求修改版携带醒目的「已修改」声明并注明日期。

| 对 LFEM 的问题 | 答案 |
| --- | --- |
| LFEM 是 MIT，能不能把 Arke 的 `.rs` 文件复制进来？ | **不能**。会把 LFEM 整体带入 AGPL 的 copyleft 范围（含网络交互条款），且必须满足上面的署名/来源/改名/标注修改等义务 |
| 能不能「照抄设计规范」——色值、间距、圆角、时长、曲线？ | **可以**。设计数值、令牌体系、交互模式属于**思想/方法**，不受著作权保护；自己重写代码不构成复制 |
| 能不能参考 `theme.rs` 写自己的 `theme.rs`？ | **可以**，但应当**重写而非逐行翻译**：变量名、函数组织、注释都要自己写；不要保留原文件的注释与结构痕迹 |
| 能不能抄 `docs/design.md` 的文字？ | 那是文档，受著作权保护。**改写**成 LFEM 自己的规范文档可以，整段照搬不行 |
| 能不能抄 `source_checks.rs` 的思路？ | 可以——「用测试断言禁止某些写法」是通用工程方法 |

> [!RED] 合规红线
> 本次改造方案给出的所有代码骨架，都是**按 Arke 的规范数值与规则重新编写**的，不复制任何 Arke 源文件内容。若团队后续需要直接复用 Arke 的某个组件，**先做许可证评估**（AGPL 传染性 + NOTICE 四项附加条款 + §5 修改声明）。

## 5. 依赖健康度与升级风险

| 风险 | 说明 | 缓解手段（Arke 已有） |
| --- | --- | --- |
| `gpui-pre` 是周快照，API 周更 | `=0.3.14` 精确锁版，不跟随 | 升级是一次独立任务：`xtask gpui-patches apply` + 双平台测试 |
| 上游可能并入补丁 | 补丁会被 `export` 自动丢弃（「already upstream」） | 自动检测 |
| `edition = "2024"` + `rust-version = "1.100"` | 工具链门槛高，CI 需固定 nightly/stable 版本 | — |
| `windows 0.62` 系列与 `windows-core 0.62` 必须同步 | 注释已写明「keep in step with windows」 | — |
| `LICENSE`/`NOTICE`/`TRADEMARK.md`/`THIRD_PARTY_NOTICES.md` 四份文件必须同步维护 | 新增依赖要登记 | `THIRD_PARTY_NOTICES.md` |

## 6. 二开成本评估（给 LFEM 的量化参考）

如果 LFEM 决定走「把 Arke 的 UI 体系搬过来」的路线，按依赖形态估成本：

| 方案 | 需要做什么 | 成本 | 风险 |
| --- | --- | --- | --- |
| A. 直接依赖 `arke-ui` crate | 把 `crates/ui` 作为 path 依赖引入，改 `Cargo.toml` 指向 | 低（1 天） | **许可证不兼容**（AGPL 传染）；且 `arke-ui` 依赖 `arke-core`，会拖入整个 Arke 的 core |
| B. 抄代码 + 重写 | 逐个文件按规范重写 `theme.rs`/`motion.rs`/组件 | 中（P0 2–3 周，P1 4–6 周） | 重写过程中容易漏掉守卫与边界（如 `LAST_TOGGLE`、`inert`） |
| C. 抄规范，自建实现（推荐） | 只拿「数值表 + 规则 + 交互模式」，LFEM 自己写 `theme.rs`/`motion.rs`/`widgets.rs` | 中（P0 1–2 周，P1 3–5 周） | 需自己补测试；但许可证干净、与现有 9909 行无缝整合 |

**推荐 C，且在 P0 阶段就把守卫测试一起写**（见 `LFEM-移植Arke-UI改造方案`）。理由：LFEM 目前 9909 行、单一浅色主题、`widgets.rs` 才 747 行——自建的成本远低于「引入 AGPL 依赖后被传染」的代价。

## 7. 工具未采集项（如实标注）

以下项目当前环境不具备采集条件，**未做推测**，附采集命令供后续补全：

| 项 | 状态 | 采集方式 |
| --- | --- | --- |
| `cargo tree` 依赖树 | 未采集（未在 Arke 目录跑 cargo） | `cargo tree -p arke-ui --depth 1` |
| 二进制体积 / 构建耗时 | 未采集 | `cargo build -p arke-app --release && ls -la target/release/` |
| `cargo clippy -- -W clippy::pedantic` 的实际告警数 | 未采集 | `cargo clippy -p arke-ui --all-targets` |
| 测试实际通过率 | 未采集（只做了静态计数） | `cargo test -p arke-ui` |
| `cargo deny` / 漏洞扫描 | 未采集 | `cargo deny check` |
| 渲染性能（帧时间） | 未采集 | 需运行应用 + 性能分析器 |

```bash 采集命令
# 在 D:/XIAZAI/Arke-0.15.0/Arke-0.15.0 下
cargo tree -p arke-ui --depth 1
cargo clippy -p arke-ui --all-targets 2>&1 | tail -40
cargo test -p arke-ui -- --list 2>&1 | tail -20
```

> [!INFO] 为什么不做「估」
> 技术栈的质量判断必须建立在实测上。「`cargo clippy` 大概不会有多少告警」这类结论没有信息量；写明「未采集 + 采集命令」比给一个猜的数更有用。
