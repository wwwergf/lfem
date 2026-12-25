# LFEM 桌面端 UI 美化更新方案（2026-12-25）

> 定位：**下一轮 UI 迭代的工作清单**，不是重写设计系统。`docs/DESIGN_SYSTEM.md` 仍是唯一事实来源；
> 本文提出的每一条改动落地时，必须同步回写 DESIGN_SYSTEM 对应章节（§2 色彩 / §3 组件 / §5 动效 / §6 a11y / §7 验收）。
> 依据：① 本地源码与文档直读（`apps/desktop/src/*`、`docs/DESIGN_SYSTEM.md`、`docs/analysis/*`、2026-12-25 工作日志的实机复核记录）；
> ② 近期高 star Rust + GPUI 项目的公开资料调研（来源见 §2，star 数为调研当日快照，GitHub API 当时不可达，未能逐一实时核对）。
> 方法论：Impeccable（反 AI 同质化审计）+ UI 设计系统（六维审查：层级 / 色彩 / 排版 / 间距 / 组件一致性 / 现代感）+ 既有 Arke 五层改造经验。
>
> **诚实边界**：本轮未运行桌面端、未查看新截图，现状判断基于源码与文档记载的实机结论；所有建议均为启发式评审，未经真实用户验证。
>
> **后续落地状态（2026-12-25 晚，以 `DESIGN_SYSTEM.md` 为准）**：文中「13 条源码守卫」为评审时历史值，现已 **39 条 = 设计 37 + 词条 2**（RUI 新增 `form_scrolls_inside_and_sidebar_groups_directions`）；P0-1 拖放反馈、P1-3 跟随系统暗色、P1-4 设置与任务参数分离、P2-4 队列状态过滤 chip 已由 P3 与《界面整改方案 v0.3.0》R05/R06/R08/R09 落地，P-3 操作链接噪声由 R11 统一按钮形态缓解（操作区 166px、蓝色文字链接仅留外链）；RUI 进一步把拖拽区改为与主面板同色 `surface()` + 三态状态反馈行、表单卡限高 `PARAMS_MAX_H=320` 卡内滚动 + 滚轮中继；**RUI2** 再调整为侧栏亮 `#F9F9F9` / 暗 `#0F0F0F`、去掉「加解密」组标题而加密 / 解密作为一级选项、拖放区在主内容面板左右居中并去除拖拽框、表单卡 / 队列区 / 页面壳外框加宽为 2px；**RUI3（2026-12-26）** 再加菜单外部点击收起（`#menu-backdrop` 透明遮罩 + `dismiss_menu_backdrop`）与窗口拖拽只认顶栏（删 `#window-drag-surface`，仅顶栏品牌块 / 中部空白条 `WindowControlArea::Drag`）。**RUI4（2026-12-26）** 再把顶栏与首次引导头部的「LF」文字徽标换成用户提供的图片 Logo（`apps/desktop/assets/logo.png`，原图裁去透明留白缩为 256×256 内嵌，`views::logo(20/40)` 走 `gpui::img`），新增守卫 `brand_logo_uses_provided_image_asset`。**RUI5（2026-12-26）** 把应用内图标换成用户提供的透明底图（`assets/logo.png` 亮 / `assets/logo_dark.png` 暗，`logo(size)` 按主题选图），并用 `UI区域名称.png` 生成 7 帧 `assets/icon.ico` 经 `icon.rc` + `build.rs`（`embed-resource`，资源 ID 1）内嵌为 exe / 任务栏图标（新增守卫 `exe_icon_is_embedded_from_provided_asset`）。**RUI6（2026-12-26）** 在关于页版本行之后新增「更新」行与「获取更新」按钮（手动查询 GitHub Releases 最新版本，唯一联网出口 `crates/lfem-platform/src/update.rs`，WinHTTP；状态机 `UpdateState` 五态，工作线程 `lfem-update` 经 `update_rx` 轮询回填，仓库已公开（2026-12-26），`LFEM_GITHUB_TOKEN` 为可选、`LFEM_UPDATE_REPO` 仅测试/分支用；i18n 847→857×2；守卫总数仍 39，全仓 207 passed）。其余 P-1/P-2/P0-2/P0-4/P1-1/P1-2/P1-5/P2-1..P2-3/P2-5 仍属后续迭代清单，未在此轮实现。

---

## 0. 结论先行

LFEM 的 UI **工程纪律已经是 GPUI 生态第一梯队**（令牌函数化、亮暗双模、五态 + 焦点环、离场幽灵、13 条源码守卫、完整 aria 语义），
这部分不需要再向任何项目学习。**剩下的差距集中在三处「体验层」**：

1. **反馈缺失**——拖文件进窗没有悬停高亮，复制/移除/批次完成没有轻量 toast，错误只活在弹窗和行内；
2. **列表工程**——文件行固定列宽在 920px 最小窗口下必然挤压/裁切，操作按钮常显造成噪声，数字非等宽会抖动；
3. **系统融合与脆弱常量**——暗色不跟随系统，菜单锚点靠实测硬编码 `MENU_X0 = 150.`（改品牌区/字体/缩放即漂移）。

对标结论：**视觉方向不动**（整体白底 + 中性灰阶 + 单主色靛蓝，是用户已确认的方向，也符合安全工具「冷静可信」的定位）；
借鉴重点是 **Argus 的状态标签与快捷键纪律、GPUI Kit 的表格与测试工程、Zed 的系统融合与实时预览、rustyfiles 的队列反馈**。

---

## 1. 现状分析

### 1.1 已经做对的（保持，不要在美化中破坏）

| 资产 | 现状 | 出处 |
| --- | --- | --- |
| 令牌体系 | 全函数化，亮/暗 × 三档密度 × 缩放三轴运行期切换；`theme.rs` 外零裸色值 | DESIGN_SYSTEM §2、guards |
| 组件状态 | 统一五态 + `ring()` 焦点环 + Tab 序列 + 层内焦点陷阱 | §3.1、§6.3 |
| 动效 | 菜单 80ms / 进场 180ms / 离场 120ms 幽灵；`reduce_motion` 真接入且可持久化 | §5 |
| 无障碍 | Role/aria 全覆盖、集合位置、进度数值语义；亮暗双模对比度断言 | §6 |
| 纪律 | 13 条源码守卫测试（无渐变、无图标字体、无裸字号圆角、不吞 Enter…） | guards.rs |
| 弹窗 | Arke 式居中窄卡、三档宽度、90% 高度封顶、无 overflow_hidden 圆角修复 | §3.10 |
| 信息安全表达 | 「本机离线运算 · 文件不上传」常驻状态栏；LOCAL 徽章；口令仅内存 | §3.15 |

### 1.2 问题清单（按影响排序，均有代码/文档依据）

| # | 问题 | 证据 | 影响 |
| --- | --- | --- | --- |
| **P-1** | **拖放无过程反馈**：`on_file_drop`（app.rs:1379）直接收路径入队，全项目无 drag-hover 状态；空队列虚线框只是静态装饰 | app.rs / views.rs grep 无 hover 拖拽态 | 用户拖文件悬停在窗口上时不知道「放这里有没有用」，违背 Nielsen「状态可见」；这是加解密工具最高频的入口动作 |
| **P-2** | **文件行固定列宽 + 无响应式收缩**：勾选 22 + 图标 30 + 大小 70 + 状态 70 + 进度 170 + ETA 50 + 操作 166（`overflow_hidden`）≈ 578px 固定列，加 gap/内边距约 660px；最小窗口 920 时文件名只剩 ~200px | views.rs `file_row`（861–1020）；§4.6 最小 920×640 | 窄窗下长文件名被截到不可辨认，操作区被直角裁切；「队列」是主界面唯一的数据区，却是布局最脆弱的部分 |
| **P-3** | **操作链接常显**：每行常驻「重试/结果/复制/定位/移除」文字链接（含 2 个 danger 红），166px 固定宽 | views.rs `file_row` actions 分支 | 10 行队列 = 30–50 个彩色文字链接同时可见，红色「移除」满屏都是；扫描成本高，误点风险高（Impeccable「所有按钮都设为主要」反模式的变体） |
| **P-4** | **无轻量反馈通道（toast）**：复制结果、移除文件、批次完成/失败摘要只有弹窗或行内状态；全项目无 toast/snackbar | grep 无 toast；结果走 `Modal::Result` | 高频小动作要么没反馈（移除了几项？），要么反馈过重（复制个路径也弹 760px 大弹窗）；批次结束后用户必须主动去翻结果 |
| **P-5** | **菜单锚点硬编码**：`MENU_X0 = 150.` 是 150% 缩放某次实机截图反推的常量，注释自认「改品牌区后必须重测」 | views.rs:282–294 | 换字体、改字号缩放轴、改 LOCAL 徽章都会让 5 个下拉菜单集体错位；这是已知的定时炸弹，不是风格问题但直接影响「精致感」 |
| **P-6** | **暗色不跟随系统**：`Mode` 仅 Light/Dark 两档手动切换，无 System 档、不读注册表 `AppsUseLightTheme` | theme.rs:68–85、views.rs:1571「亮色/暗色两档」 | 2026 年 Windows 桌面应用的基线预期（Zed/Argus/rustyfiles 全部跟随系统）；夜间用户打开一片白 |
| **P-7** | **数字非等宽**：进度百分比、速率、ETA、大小、状态栏计数用雅黑比例数字，全项目无 `tnum`/font_features | grep 无 font_features；file_row/statusbar | 运行中每帧数字跳动引起横向抖动，进度区「不稳重」；Arke 默认 tnum、Zed 等宽场景用 mono，均有先例 |
| **P-8** | **计数信息三处重复**：页签旁 chip「队列 N · 已选 M」+ 状态栏「共 N · 已选 M · 成功 K · 失败 J」+ 主按钮「开始加密 (n)」 | render_header / render_statusbar | 同一信息三份拷贝，占据三个黄金位置；Impeccable「重复用户已能看到的信息」反模式 |
| **P-9** | **弹窗一律居中仪式头**：56px 大图标 + 居中标题对「关于/确认」合适，但密钥库/审计/操作日志这类 760px 数据浏览弹窗也顶着居中大图标，压缩数据区且气质不符 | §3.10 全部弹窗统一 `dialog_head` | 数据型弹窗需要的是「左对齐标题 + 工具行 + 最大化数据区」；仪式头只该留给「事件型」弹窗（结果/确认/引导） |
| **P-10** | **长列表无虚拟化、无检索**：文件队列/审计/操作日志全量渲染；审计与日志弹窗无过滤/搜索 | render_file_pane / modal_audit / modal_log | 千级文件批次或长期积累的审计链下滚动掉帧、找一条记录靠肉眼；GPUI Kit 的 VirtualList/Table 正是为此而生 |
| **P-11** | **快捷键覆盖薄**：仅 Ctrl+O / Esc / Tab 系；开始任务、切页签、全选、删除选中均无键位；菜单项快捷键文案与实际绑定的一致性无守卫 | main.rs 键位表；§6.3 | 高频用户全程鼠标；Argus 的 Ctrl+1..9 / Ctrl+F / 按住 Ctrl 暂停刷新证明了工具类应用键位纪律的价值 |
| **P-12** | **队列无右键菜单、无批量摘要**：多选后只能靠主按钮重处理；无「移除已完成」「清空失败项」等整理动作 | app.rs select_all/invert_select 仅菜单入口 | 批处理收尾（清掉成功项、重试全部失败项）是加解密工具的固有节奏，目前要点很多次 |
| **P-13** | **参数区说明文字过长**：每种方式一段 60–90 字的机制说明常驻参数卡底部 | params_encrypt hint_text 各分支 | 首次有用、日常是噪声；应折叠为「了解此方式 ?」或移入名词解释（已有 TERMS 体系，复用成本低） |

> 无问题但需盯防：整体白底下层次全靠 1px 描边，**弹窗套弹窗**（如密钥库里再开确认）时白上叠白容易「飘」；
> 现有 `elev_3()` 投影是唯一分层线索，后续新增浮层务必带投影或遮罩，不要再加「白底无投影」的层。

---

## 2. 可借鉴的设计参考（近期高 star Rust + GPUI 项目）

> star 为 2026-12 调研快照（来源标注）；GitHub API 当日不可达，未逐一实时核对。
> **合规红线沿用既有结论**：Zed GPL / Arke、Argus AGPL——只借鉴数值、结构与思路，不复制源文件；
> GPUI Kit Apache-2.0、rustyfiles MIT 可参考实现，但引入依赖需评估（见 §4 P2-4）。

### 2.1 Zed（zed-industries/zed，~93–97k★，GPL；GPUI 已独立仓库 Apache-2.0）

| 维度 | 特点 | 对 LFEM 的启示 |
| --- | --- | --- |
| 视觉 | One Dark/One Light 低饱和主题；层级靠底色差与 hairline，不靠重投影 | 与 LFEM 现方向一致，验证「白底 + 描边」路线成立 |
| 布局 | 面板/停靠/状态栏皆可配置；`ui_density` 三档间距比例 0.75/1.0/1.25 | LFEM 密度系数 0.8/1.0/1.25 同构，无需改 |
| 配色 | 主题 = 语义键 JSON（`border.focused`、`elevated_surface.background`…），支持逐键 override | 长期可把 theme.rs 语义令牌导出为可覆盖主题文件（P2 之后，不急） |
| 交互 | **主题选择器方向键浏览即时预览、Enter 应用**；`theme.mode: system` 跟随系统；浅/深各配一套 | 直接可抄：外观设置里亮/暗/跟随系统三档 + 切换即时生效（LFEM 令牌已函数化，零重启成本已具备） |
| 字体 | UI/缓冲区/终端三组字体分治；行高 comfortable 1.618 / standard 1.3 | LFEM 已有 UI/mono 分治；行高体系已达标 |

### 2.2 GPUI Kit / gpui-component（longbridge，~22–24k★，Apache-2.0；商业交易终端 Longbridge Pro 生产验证）

| 维度 | 特点 | 对 LFEM 的启示 |
| --- | --- | --- |
| 组件 | 75+ 组件，shadcn/ui 风格 + macOS/Windows 原生控件气质；xs/sm/md/lg 四档尺寸；RenderOnce 无状态 | LFEM 组件两档（32/26）够用；**四档尺寸思想用于弹窗内密集表格行（sm）与主界面（md）区分** |
| 配色 | ThemeColor 语义令牌驱动多主题，明暗内置 | 与 LFEM 同路线；其主题 JSON schema 可作 P2 主题文件参考 |
| 列表 | **虚拟化 Table/List**：几十万行流畅，固定列/可调列宽/排序/单元格选择 | P-2/P-10 的正解参照：队列上千行时只渲染可见区；列宽策略「固定功能列 + 弹性名称列 + 优先级收缩」 |
| 测试 | **headless UI 集成测试**：真实渲染 + 注入指针/键盘 + 断言状态/焦点/布局/aria | LFEM 目前靠仓库外 Python 脚本实机验证（E:/lfem-build/uiwork），脆弱且不可回归；这是最值得投入的工程借鉴 |
| 架构 | 「行为归基础层，呈现归应用层」（gpui-base 零样式原语） | LFEM 不必引库，但 widgets.rs 应坚持「行为完整、样式全走令牌」的同一纪律 |

### 2.3 Argus（Ray-lea/Argus，~30k★，2026-10 创建两个月冲榜，AGPL；Rust + GPUI Kit + D3D11）

**与 LFEM 同平台（Windows）、同渲染栈（D3D11）、同「系统工具」定位，是最贴身的参照。**

| 维度 | 特点 | 对 LFEM 的启示 |
| --- | --- | --- |
| 视觉 | 现代极简，浅/深双主题，Win11 Mica + **跟随系统强调色**；曲线随刷新率连续平移而非跳格 | 「连续而非跳格」= LFEM 进度条流光已做对；Mica 是 P2 可选项（需处理投影撤销，Arke 分析已有结论） |
| 布局 | 顶部五条资源卡（克制密度：CPU 只标频率+功耗两个关键数）+ 主表格 + 底部状态栏 | 与 LFEM「参数卡 + 队列 + 状态栏」同构；**每行只给 2–3 个关键数**的克制值得对齐 |
| 状态表达 | **行内状态标签**：未响应/未签名/32 位/已暂停，一眼扫清，不用横拖找列 | P-3 的参照：状态用 chip 一眼可读（LFEM 已有 pill），**操作收进 hover/右键**，行内只留状态 |
| 交互 | **按住 Ctrl 暂停刷新**（防止列表跳动点错行）；Ctrl+F 全局搜；Ctrl+1..9 切页；Shift+Delete 跳过确认；拖文件进窗查占用 | 三条直接可抄：① 运行中队列排序/重排冻结（LFEM 队列运行中不重排，已天然满足，守住即可）；② 队列/日志 Ctrl+F 过滤；③ 拖放是窗口级一等入口（配 P-1 的悬停反馈） |
| 细节 | 危险操作二次确认 + 可跳过（Shift）；标准权限即可用，高危走独立服务 | LFEM 危险动作（移除/覆盖类）确认策略可沿用「默认确认 + 熟练用户跳过」 |

### 2.4 rustyfiles（gelenmedya/rustyfiles，~19–21k★，MIT；Rust + GPUI，资源管理器替代品）

| 维度 | 特点 | 对 LFEM 的启示 |
| --- | --- | --- |
| 视觉 | Fluent 风、颜色标签、四视图（详情/网格/列表/分栏） | LFEM 单任务不需要多视图；**颜色标签思想可用于队列分组**（按状态过滤即可，不必上颜色标签） |
| 交互 | **文件操作撤销/重做**；复制引擎带暂停/限速/逐字节校验；空格键预览；操作全部后台化不阻塞窗口 | ① 「移除文件」可撤销（toast + 撤销按钮，见 P-4）；② 队列任务取消/重试已有，补「暂停整批」评估；③ 空格预览选中文件的容器信息（inspect 摘要）是低成本高价值增强 |
| 工程 | 每项改动真机试用 + 4000 余自动化测试后才推送 | 与 LFEM 守卫文化同源；补 headless UI 测试后形成同等纪律 |

### 2.5 Arke 0.15（既有四份本地分析，AGPL；已移植其纪律层）

已吸收：令牌函数化、五态、离场幽灵、圆角恒等式、守卫。**尚未吸收且本轮相关**：
`tnum` 等宽数字默认开（P-7）、数据型窗口左对齐紧凑头（P-9）、accent/材质（P2 可选）。
其余（9 档 accent OKLCH 数学、Mica 颗粒）对单主色安全工具属过度设计，**明确不做**。

---

## 3. 视觉与交互改进建议（具体到令牌与文件）

> 原则：全部走现有 `theme.rs / widgets.rs / motion.rs / views.rs` 四层，不新增依赖、不引入渐变/图标字体/弹跳曲线，
> 每条注明落点文件与需要新增/调整的令牌，落地时同步 DESIGN_SYSTEM 章节号。

### 3.1 拖放全程反馈（修 P-1）

> **落地状态（2026-12-25，P3 已实现，实机拖拽复核待人工）**：GPUI 0.3 API 探针验证可用——系统文件拖放被翻译成 `ExternalPaths` 活动拖拽。实际落点：`drag_hover: Option<usize>`（带待落文件数）；**`on_drag_move` 挂在队列区容器 `file-pane`**（`DragMoveEvent.bounds` 是挂载元素自身 bounds，Capture 阶段整窗收事件，contains 判定即「指针在队列上方」；挂根节点会令判定恒真，守卫 `dropzone_hover_listener_lives_on_the_queue_pane` 钉死）；根节点保留 `on_drop`（整窗可落，从非工作区视图拖入自动 `goto_page(Nav::Work)`）与 `on_file_drop_exit`（离窗撤高亮）。悬停反馈：队列区 `drag_over::<ExternalPaths>` 切 2px `primary()` 虚线 + `drop_bg()` 底；空态卡片文案互换「松开以添加 {n} 个文件」（`ui.drop.hint/sub`），非空态居中浮提示胶囊。引导期间拒绝拖放。详见 DESIGN_SYSTEM §3.13。

- `app.rs` 增 `drag_hover: bool`，根节点挂 GPUI 拖拽悬停事件（`on_drag_move`/`on_drop` 配套；GPUI 0.3 若无 move 事件，用 `ExternalPaths` drag 事件 + 离开窗口清除，落地前先验证 API 可用性）。
- 悬停时：队列区覆盖一层 `DROP_BG` 底 + 2px `PRIMARY_BORDER` 虚线框 + 居中「松开以添加 N 个文件」；空队列态直接强化现有虚线框（边框切 `PRIMARY`、图标块放大一档不必做，改文案即可）。
- 落下后：入队 + toast「已添加 N 个文件」（见 3.4）；引导期间维持现状（拒绝拖放）。
- 令牌：复用 `drop_bg()/primary_border()/primary()`，不新增色值。落点：`app.rs`、`views.rs::render_file_pane`。

### 3.2 文件行重排：弹性名称列 + 优先级收缩 + hover 操作（修 P-2/P-3）

- **列宽策略**（参照 GPUI Kit Table）：勾选 22 / 图标 30 / 状态 pill 70 / 操作区为固定功能列；**名称列 `flex_1 min_w_0`**；大小 70、进度 170、ETA 50 为**可收缩列**——窗口 < 1100 时先收 ETA（并入进度列第二行），< 1000 时收大小列（并入名称列副行 detail），保证名称列永远 ≥ 240px。实现用窗口宽度分档（`window.viewport_size()`），不引容器查询。
- **操作区改 hover/选中/焦点时显现**：默认只显示状态 pill；行 hover、行内控件聚焦或行被勾选时淡入操作链接（`dur_fast()` 120ms 淡入，reduce_motion 直接终态）。键盘可达性不降级：操作链接始终在 Tab 序列中，聚焦即显现（守卫补一条「隐藏操作必须可被焦点唤出」）。
- 「移除」从 danger 红降为 `MUTED` 文字 + hover 才转 `ERROR`（红色只留给「取消运行中任务」与失败态）；批量移除走确认或可撤销 toast。
- 行高从 py7（约 44px）收到 py6，配合密度轴；表头列名与收缩档位联动。
- 落点：`views.rs::file_row / render_file_pane`、`widgets.rs`（如需 `row_actions` 容器）；DESIGN_SYSTEM §3.13/§4.6 增补。

### 3.3 数字等宽（修 P-7）

- 优先验证 GPUI 0.3 `FontFeatures`/`font_features` 是否暴露 `tnum`；若可用，给进度百分比/速率/ETA/大小/状态栏计数统一挂 `tnum`。
- 若不可用（GPUI 0.3 能力边界，与 aria_invalid 同类），退而求其次：这些数字位用 `MONO_FONT`（Consolas）+ `fs_xs()`，与日志面板气质一致；百分比定宽右对齐。
- 落点：`theme.rs`（如新增 `type_numeric()` 角色）、`views.rs`；守卫补「数字列不得用比例字体」断言（按最终方案定）。

### 3.4 轻量反馈通道：toast（修 P-4，新增组件）

- `widgets.rs` 新增 `toast(id, text, tone, action: Option<(&str, callback)>)`：右下角（状态栏上方 12px）、`SURFACE` 底 + `LINE` 描边 + `elev_3()` 投影 + `r_lg()`，`fs_sm()`，左侧状态点复用状态色；可带一个动作链接（「撤销」「查看结果」）。
- 动效：`motion.rs` 新增 `toast_in`（复用 `dur_normal()` 180ms 淡入 + `MOTION_RISE` 上浮）与 `Leaving<Toast>` 120ms 淡出；停留 3.5s（带动作 6s），hover 暂停计时；同屏最多 3 条堆叠，新的顶掉最旧。
- 触发点：添加/移除文件（移除带「撤销」，恢复 FileItem 快照）、复制结果/路径、批次结束（「完成 8 · 失败 1 → 查看结果」点击开 Result 弹窗）、Vault 解锁成功。
- a11y：`Role::Alert`（若 GPUI 0.3 无此 Role 则 `Role::Status` 或按钮容器 + aria_label，落地时验证）；toast 不抢焦点，动作链接 `tab_index(0)` 排在层尾。
- 落点：`widgets.rs / motion.rs / app.rs`（`Vec<Toast>` + on_tick 回收）；DESIGN_SYSTEM §3 新增小节 + §5 动效清单登记。

### 3.5 弹窗双头型：事件型居中 / 数据型左对齐（修 P-9）

- 保留 `dialog_head`（居中仪式头）用于：结果、关于、生成/查看密钥、确认类、名词解释词条。
- 新增 `dialog_head_compact(glyph, title, sub)`：左对齐 16px 图标 + `type_card_heading()` 14 SEMIBOLD 标题一行 + 右侧 ×，无 56px 大图标块；用于：**密钥库、审计日志、操作日志、名词解释目录、工具**（760/520 数据浏览型）。
- 数据型弹窗头部下加**工具行**：搜索框（见 3.7）+ 计数 chip + 动作按钮（如审计「校验链」「导出」）；数据区因此多出 ~90px 高度。
- 宽度三档不变（守卫不动）；`panel_sized` 加 head 型参数。落点：`views.rs`；DESIGN_SYSTEM §3.10 拆两型登记。

### 3.6 系统融合：暗色跟随系统 + 锚点去硬编码（修 P-5/P-6）

- **System 主题档**：`Mode::{Light, Dark, System}`；Windows 读 `HKCU\...\Themes\Personalize\AppsUseLightTheme`（lfem-platform 已有注册表封装，复用），启动时解析 + 设置里三档单选；监听 `WM_SETTINGCHANGE` 不可得时退化为每次窗口激活时重读（成本一次注册表读，可接受）。外观设置改 `seg_item_at` 三档，切换即时生效（令牌已函数化）。
- **菜单锚点动态化**：删除 `MENU_X0` 常量。方案 A（优先）：菜单触发器布局后把实际 bounds 写入 `app.menu_bounds: [Option<Bounds>; 5]`（GPUI `request_layout`/`after_layout` 回调或 `canvas` 探测），`menu_anchor` 读实测值；方案 B（兜底）：用 `window.text_system().measure_line` 按当前字体/缩放计算品牌区宽度推导锚点。两案都补守卫/单测：锚点必须来自测量而非常量。
- 落点：`theme.rs / app.rs / views.rs / lfem-platform`；DESIGN_SYSTEM §2.2（Mode）§3.11（锚点）改写。

### 3.7 检索与虚拟化（修 P-10）

- 第一步（低成本）：审计/操作日志/队列加 `Ctrl+F` 聚焦的过滤输入框（复用 TextInput），按名称/事件/级别子串过滤；过滤态在计数 chip 显示「显示 M / 共 N」（弹性文本规则：计数必须带语境）。
- 第二步（阈值触发）：队列 > 500 行或审计 > 2000 条时做**窗口化渲染**（只渲染可见区 ± 缓冲行，行高固定所以实现简单：`scroll offset / row_h` 求区间 + 上下 padding div）；不引入 gpui-kit 依赖，自写 ~100 行。
- 落点：`views.rs / app.rs`；DESIGN_SYSTEM §3.13 增补。

### 3.8 快捷键与右键菜单（修 P-11/P-12）

- 新键位（不违反「不绑 enter/space」守卫）：`Ctrl+Enter` 开始任务（守卫只禁裸 enter，需确认 `ctrl-enter` 不冲突并更新守卫白名单）、`Ctrl+1/2` 切加密/解密页、`Ctrl+A` 队列全选（非输入框上下文）、`Delete` 移除选中（带可撤销 toast）、`Ctrl+F` 过滤、`Ctrl+Shift+C` 复制选中结果。菜单项快捷键文案与绑定表加一致性守卫。
- 队列右键菜单（复用 `menu_row/menu_sep` 组件与 `Leaving<MenuId>` 动效）：开始处理 / 重试 / 移除 / 定位输出 / 复制路径 / 查看结果 / 全选 / 移除已完成。锚点用鼠标位置（`cx.mouse_position`），需做窗口边缘翻转。
- 落点：`main.rs / app.rs / views.rs`；DESIGN_SYSTEM §6.3 键位表更新。

### 3.9 文案与信息密度（修 P-8/P-13）

- 计数收敛为**一处权威**：状态栏保留全量「共 N · 已选 M · 成功 K · 失败 J」；页签旁 chip 删除（主按钮已带可操作数 n，语义是「将处理几个」而非重复库存）。
- 参数卡长说明改为单行摘要 + 「了解更多 ?」挂对应 TERMS 词条（词条内容已有，补充即可）；首次引导第 3 步保留完整解释。
- 状态栏「本机离线运算 · 文件不上传」保留——这是安全工具的信任锚点，不算冗余。
- 落点：`views.rs::render_header / params_encrypt / params_decrypt`、`help.rs`。

### 3.10 明确不做（反模式防线）

- 不上渐变、玻璃拟态、弹跳缓动、装饰性插画（守卫已禁，维持）。
- 不做 9 档 accent / 主题商店：单主色是安全工具的品牌纪律。
- 不给每个卡片加投影回到「卡片感」：白底 + 描边方向已定，浮层才投影。
- 不引入 gpui-kit 整库替换现有 widgets（Apache-2.0 虽兼容，但会推翻 13 条守卫与既有令牌体系，收益不成比例）；只借鉴其表格/测试/主题思路。
- 不做 Mica/颗粒材质（P2 之后再议，且需先解决投影撤销与 Win10 回退）。

---

## 4. 分阶段实施优先级

> 排序依据：先修「影响任务完成与信任」的（反馈/布局脆弱性），再做「效率与融合」，最后「工程与打磨」。
> 每阶段完成即跑 `cargo test -p lfem-desktop`（守卫全绿）+ `cargo test --workspace` + 实机复核，并同步 DESIGN_SYSTEM。

### P0 — 反馈与脆弱性止血（建议先做，约 1 个迭代）

| 项 | 内容 | 对应问题 | 验收 |
| --- | --- | --- | --- |
| P0-1 | 拖放悬停高亮 + 落放 toast 前置（先做高亮，toast 依赖 P0-3） | P-1 | 拖文件悬停队列区出现高亮框与文案；移出恢复；引导期不响应 |
| P0-2 | 菜单锚点动态测量，删 `MENU_X0` | P-5 | 100%/125%/150% 缩放 + 亮暗切换下 5 个菜单面板左缘与触发器对齐（±1 逻辑 px）；新增守卫禁硬编码锚点 |
| P0-3 | toast 组件 + 添加/移除/复制/批次完成接入；移除带撤销 | P-4 | 四类动作有轻反馈；撤销恢复队列快照；reduce_motion 下直接终态；同屏 ≤3 条 |
| P0-4 | 数字等宽（tnum 或 mono 回退） | P-7 | 运行中百分比/速率/ETA 逐帧宽度不变（截图对比或单测度量） |
| P0-5 | 计数收敛 + 参数说明折叠 | P-8/P-13 | 页签旁 chip 移除；参数卡说明 ≤1 行 + ? 词条可开 |

### P1 — 队列与弹窗体验（约 1–2 个迭代）

| 项 | 内容 | 对应问题 | 验收 |
| --- | --- | --- | --- |
| P1-1 | 文件行弹性布局 + 列收缩分档 + hover 操作区 | P-2/P-3 | 920px 最小窗口名称列 ≥240px 无裁切；操作链接键盘聚焦可唤出；danger 红只留取消/失败 |
| P1-2 | 弹窗双头型 + 数据型工具行 | P-9 | 密钥库/审计/日志/目录/工具换紧凑头，数据区增高；事件型弹窗不变；宽度守卫仍绿 |
| P1-3 | System 主题档 + 设置三档单选 | P-6 | 跟随系统切换亮暗（改注册表后激活窗口即生效）；手动档覆盖系统；持久化 appearance.json |
| P1-4 | 队列/日志 Ctrl+F 过滤 + 计数语境 | P-10 前半 | 过滤即时生效；「显示 M / 共 N」；Esc 清过滤退出 |
| P1-5 | 快捷键补全 + 菜单文案一致性守卫 + 队列右键菜单 | P-11/P-12 | 新键位全部可用且不吞 Enter/Space；右键菜单边缘翻转正确；守卫覆盖键位表 |

### P2 — 工程化与打磨（按需，约 1–2 个迭代）

| 项 | 内容 | 对应问题 | 验收 |
| --- | --- | --- | --- |
| P2-1 | 长列表窗口化渲染（队列 >500 / 审计 >2000 触发） | P-10 后半 | 5000 行队列滚动不掉帧（实机帧率采样）；焦点滚动追随仍正确 |
| P2-2 | headless UI 集成测试夹具（借鉴 gpui-kit::test 思路，自写最小版：渲染 + 注入点击/键入 + 断言 bounds/aria），逐步替代仓库外 Python 脚本 | 工程债 | 弹窗居中/菜单锚点/拖放高亮/toast 生命周期至少 8 条断言进 `cargo test` |
| P2-3 | 空格键预览选中文件容器信息（inspect 摘要浮层，复用 compact 头弹窗） | 增强 | 选中 .lfem/.asc 按空格出摘要；Esc 关闭 |
| P2-4 | 评估「暂停整批」与队列状态过滤 chip（全部/运行/失败/完成） | 增强 | 与 jobs.rs 取消语义不冲突；过滤不改变处理顺序 |
| P2-5 | （可选，需单独评审）Mica 材质 / 主题令牌文件化 | — | 先出技术验证：投影撤销、Win10 实色回退、D3D11 合成路径 |

### 依赖与风险

- P0-1 依赖 GPUI 0.3 拖拽悬停事件可用性——**动手前先写 10 行探针验证**；若无悬停事件，降级为「窗口级 drag 进入即高亮、drop/失焦清除」。
- P0-4 的 tnum 同样先验证 API；不可行即走 mono 方案，不阻塞。
- P1-3 读注册表走 lfem-platform 现成封装，注意 `LFEM_HOME` 测试隔离。
- 所有新增动效必须走 motion.rs 包装 + reduce_motion；所有新增可点控件必须五态 + tab_index + aria（守卫会自动拦截漏网）。
- 本轮未实机验证任何建议；每项落地后按 DESIGN_SYSTEM §7 的实机复核流程（150% 缩放截图 + 像素采样）补证。

---

## 5. 来源

- Zed 深度调研报告（2026-11-07，93,374★快照）：github.com/BANG644/project-collection；Zed 官方外观/视觉自定义文档（zed.dev/docs，ui_density、theme.mode、主题 override）。
- GPUI Kit 官网 gpui-kit.com（调研当日 23.8k★，v1.1.0，Apache-2.0；75+ 组件、虚拟化表格、headless UI 测试、AccessKit）；longbridge/gpui-component README（shadcn/ui 风格、xs–lg 尺寸、ThemeColor）。
- Argus：argustask.com 官网 + README 镜像 + 微信公众号评测（2026-12-22 快照 30,300+★，v0.9.2；行内状态标签、Ctrl 系快捷键、Mica/强调色跟随、30 天历史）。
- rustyfiles：githubplay/hiwiki 镜像与 appmoe 评测（2026-12 快照 19.6–20.7k★，MIT；撤销重做、空格预览、后台化文件操作、4000+ 测试纪律）。
- Arke 0.15：本仓库 `docs/analysis/` 四份报告 + `LFEM-移植Arke-UI改造方案.md`（AGPL 合规红线沿用）。
- 本地现状：`apps/desktop/src/{views,app,theme,widgets,motion}.rs`、`docs/DESIGN_SYSTEM.md`、`.workbuddy/memory/2026-12-25.md` 实机复核记录。