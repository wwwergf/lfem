# LFEM 设计规范系统（Design System）

> 适用范围：LFEM 桌面端（`apps/desktop`，Rust + GPUI 0.3 原生界面）。本文是视觉、组件、动效与可访问性的**唯一事实来源**；
> 代码侧对应实现：`src/theme.rs`（令牌值）→ `src/motion.rs`（动效）→ `src/widgets.rs`（组件）→ `src/views.rs`（页面组合）。
> 文中「§n」章节号被 `theme.rs / widgets.rs / motion.rs` 的文件头注释直接引用，调整结构时请同步。
>
> **五层改造后（主题 → 图标 → 组件 → 键盘 → a11y）**：令牌全部函数化（`bg()` / `text()` / `r_md()` …，见 §2.2），
> 支持 亮/暗 × 紧凑/标准/宽松 × 缩放 三轴运行期切换（`theme::set_mode/set_density/set_scale`，设置弹窗「外观」区可切），
> 交互控件统一五态 + `ring()` 焦点环 + `.tab_index(0)` 进 Tab 序列（`TextInput` 与行勾选框走显式 `tab_stop(true)`），
> 弹窗/菜单/抽屉关闭走 `Leaving<T>` 90ms 离场幽灵；图标全部为 `icons.rs` 自绘 SVG 掩码（无图标字体、无渐变）；
> P1-8 键盘停靠（Tab/Shift+Tab 层内困住、初始焦点落位、文件行滚动追随）与 P1-9 无障碍语义（Role / aria_* / 集合位置 / 进度数值）已落地；
> **P1 主界面骨架（2026-12-25《整改 UI 建议》P1 全量）**：顶部 40px 顶栏保持不变，下方改为**两栏**——左侧 `sidebar_w()` 窄侧栏（4 个持久入口：加解密 / 密钥库 / 审计 / 日志）+ 右侧主任务区（方向分段 → 参数卡 → 文件队列 → 底部可关闭结果抽屉）；参数**渐进披露**（默认只露「加密方式」与「加密格式」两项，算法 / KDF / 分块 / 压缩 / Armor / ZIP 收进「高级」折叠区且按格式过滤）；结果**就地呈现**（底部 `render_drawer`，不再用结果弹窗盖住队列）；首次引导由 4 步压成**单屏**；新增 `sidebar()` / `paper_warm()` / `popover_*()` / `elev_surface()` / `icon_sm|md|lg` / `sidebar_w|min|max` / `drawer_w` 令牌与统一字阶 `22·15·13·12·10`；
> **P2 动效与原生手感（2026-12-25《整改 UI 建议》P2 首批）**：动效全部收进 `motion.rs` 的**声明式槽位**——`Slot::new(槽位名, 状态)`（键 = `槽位名:状态`，状态变即重播）、`cue()`（一次性轻闪 1→0.65→1）、`select()`（分段/页签选中指示 `anim_fast`）、`breath_dot()`（仅忙时呼吸点）、`looping()`（`bar_live` 流光）；`views.rs` 不再出现 `with_animation` / `AnimationExt`，开关改**即时切换**（删 `mark_toggle / toggle_cue / is_last_toggle` 与 7 处调用）。落点：结果抽屉 `drawer-panel:{drawer_seq}`、侧栏参数 `params-enter:{encrypt|decrypt}`、口令框 `cue-field:{seq}`、密钥库主口令框 `cue-vault:{seq}`（口令错误轻闪一次，失败原因写进抽屉 / 文件行 / 密钥库解锁行下方）；循环动画只在长任务时挂载（状态栏忙点、运行中进度条），空态静态就绪点。原生手感：菜单触发器打开态**常显**（hover / focus_visible 不覆盖 `topbar_open()`），密钥库行 hover 不压选中态；**浮层关闭后焦点回到触发控件**（`focus_return` 栈 + `menu_focus` + `is_rendered` 校验 + `pop_return` 清 `need_root_focus`，菜单 / 弹窗 / 名词解释 / 结果抽屉的显式关闭与 Esc 逐层关闭均接入）；`switch_view` 丢弃菜单离场幽灵并归零轻闪世代（连续切换不叠加、不重播旧闪）；密钥库主口令错（`Code::Auth`）在解锁行下方给出「为什么 + 下一步」并轻闪主口令框；新增词条 `app.err.vault_bad_pass`（词库 781×2）。
> **P2 后续（原生交互细节 §7-2～§7-5，2026-12-25）**：文件行右键 `ContextMenu`（popover 四令牌 + `motion::menu_in` / `Leaving` 可打断 + `Shift+F10` 键盘路径，`file_menu_rows` 与行内链接共用同一批 `LfemApp` 命令方法）；行内动作收敛为「状态主操作 + 可逆移除」，复制 / 定位 / 源文件定位进右键菜单；破坏性分级——清空列表 / 移除单项 / 移除已完成项直接执行并提供 `QueueUndo` 撤销条（清空到空态仍可见），吊销密钥 / 清空日志弹带具体对象与后果的 `Modal::Confirm`，取消或执行后回来源弹窗；空队列去 40px 品牌块与长段说明（只留一句「拖入文件或点添加」+ 一个明确入口），单屏引导承诺条去重复句；词库 781 → **796×2**（新增 15 键）。
> **P3 导航与落点改版（2026-12-25，用户清单 8 项）**：① 侧栏「加解密」父项 + **加密 / 解密子项**（`nav_sub_item`，与菜单同源 `switch_view`；主区方向分段移除，`render_header` 只留当前方向标题）；② **密钥库 / 审计 / 日志去弹窗化**——`Modal::{Vault,Audit,Log}` 删除，改为主内容面板常驻视图 `page_vault / page_audit / page_log`（`page_head` 紧凑页头 + 工具行 + `page_shell` 可滚动主体；`set_modal(None)` 不再复位 `nav`）；③ **侧栏可收起**为 `sidebar_collapsed_w()=56` 纯图标窄栏（`toggle_sidebar` 持久化到 `appearance.json` 的 `sidebar_collapsed`），底部右下角**设置图标**（`side-settings` → `Modal::Settings`）+ 收起/展开开关（`side-collapse`）；④ **顶栏降高** `TOPBAR_H` 40→32、菜单触发器 h24 / 字号 `fs_sm`、品牌徽标 20、窗口按钮 36×24（`MENU_W/MENU_X0` 按新品牌块推算，**待实机截图复核**）；⑤ **拖放全程反馈**（§3.13 / UI_REFRESH_PLAN §3.1）：队列区容器（`file-pane`）挂 `on_drag_move::<ExternalPaths>`（Capture 阶段整窗收事件、按本区 bounds 判定有效落点）→ `drag_hover: Option<DragHover>`，队列区 `drag_over::<ExternalPaths>` 切 2px 主色虚线 + `drop_bg()`，空态文案换「松开以添加 {n} 个文件」、非空态居中浮提示胶囊；`on_file_drop_exit` 撤高亮；从非工作区视图拖入/添加文件自动 `goto_page(Nav::Work)`；⑥ 清空日志统一 `request_clear_log`（菜单与日志页头共用确认路径）；词库 796 → **800×2**（新增 `ui.sidebar.collapse/expand`、`ui.drop.hint/sub` 4 键）。
> **界面整改方案 v0.3.0（R01–R12，2026-12-25）**：① 高级入口由蓝字链接改带箭头的 Ghost 按钮 `btn-adv`（R02）；② 口令强度弱/中/强三档 + 具体原因 + 固定「口令不写入磁盘」说明 + 二次确认不一致就近报错，高级区补 KDF/分块/压缩/认证加密说明与 `fast + 短口令` 弱组合提示（R03/R04，不拦截）；③ 拖拽四态（空闲 / 悬停 / 无效拖入 / 队列非空窄条），`DragHover { count, reason }` 检视不可访问与超限文件，队列新增按状态筛选 `FileFilter`，状态栏改为左状态进度 / 中计数 / 右常驻高亮「本机运行 · 文件不上传」（R05/R06/R07）；④ 设置弹窗只留外观与语言偏好，加密参数留在加密页高级区；外观草稿预览 + 应用 / 取消 / 恢复默认（二次确认）（R08/R09）；⑤ 关于页上半部两列只读字段 + 项目地址外链、算法与实现细节默认折叠、底部三操作 + MIT 许可证全文弹窗 `Modal::License`（R10）；⑥ 本地操作统一按钮形态，蓝色文字链接只保留项目主页外链 `lnk-about-home`（R11）；R01 侧栏层级与 R12 OpenPGP 参数联动沿用前序 P3/P1 实现。词库 800 → **847×2**。
> **界面局部修复（RUI，2026-12-25）**：① 拖拽区底色与主面板一致（`surface()`，去掉独立暖纸面色块），只用虚线边框标识拖拽区；原有标题 / 说明（含 Ctrl+V）/ 添加按钮在所有状态下不变，三态反馈改为额外一行状态提示（默认无 / 悬停主色「松开以添加 {n} 个文件」/ 无效警示色「不支持该内容 · 原因」），非空窄条同套逻辑。② 侧栏「加解密」分组加 1px 竖向导轨（与组标题左缘对齐，串起加密 / 解密缩进子项），折叠态不变。③ 表单卡限高 `PARAMS_MAX_H=320` + 卡内 `overflow_y_scroll`（`.id("params-scroll")`）+ `params_scroll` 句柄 + 右缘 4px 细滚动条；`params_wheel_relay` 在 paint 时注册窗口级捕获监听接管卡内滚轮（卡内控件均 `occlude()`，指针停在控件上时原生滚动容器收不到滚轮）；队列区最小高度 `FILE_PANE_MIN_H=232`，展开高级参数时拖拽区始终留在视口内。词库仍 **847×2**（仅改写 `ui.drop.invalid` 为「不支持该内容 / Unsupported content」）。
> **RUI2 局部修复（2026-12-25 晚，第二轮）**：① 左侧栏底色亮 `#F9F9F9` / 暗 `#0F0F0F`（`theme::sidebar()`，守卫 `sidebar_and_drawer_widths_follow_tokens` 断言两值）；② 侧栏**去掉「加解密」字样**（组标题 / 缩进子项 / 导轨 / `ui.nav.work` 入口全部移除），**加密 / 解密升为一级选项**（`nav_view_item`，与密钥库 / 审计 / 日志同款规格：`h_ctl()`、`px(s_3)`、`icon_sm()`；点击 `switch_view`）；③ 拖放区域在**主内容面板中左右居中**（`empty` 容器 `items_center` + 卡片 `items_center` + 标题 / 说明 `text_center()` + 按钮居中），**去除拖拽区域的框**（空态卡片不再有虚线边框 / 底色；非空窄条同样无边框无底色；`drag_over` 不再画虚线，只把主面板描边改为主色 / 警示色），保留原提示行三态反馈；④ **其他主界面外框加宽 1px**：表单卡、队列区 `file-pane` 与页面壳 `page_shell` 由 `border_1()` 改为 `border_2()`；词库仍 **847×2** 未增删键。
> **RUI3 局部修复（2026-12-26，第三轮）**：① **点菜单外部收起**：根节点在菜单打开时（`open_menu.is_some() || file_menu.is_some()`，且无弹窗 / 帮助 / 引导）于状态栏之后、菜单面板之前插入透明遮罩 `views::render_menu_backdrop`（`#menu-backdrop`、`top(TOPBAR_H)` 以下整窗、`.occlude()`、左 / 右键 `on_mouse_down` → `LfemApp::dismiss_menu_backdrop`）；遮罩消费这次点击不穿透底层控件，顶栏不被遮 → 触发器可切换 / 收起、帮助与窗口按钮照常可用。② **窗口拖拽只认顶栏**（标题栏语义）：删除根节点覆盖整窗的 `#window-drag-surface`（Drag 属系统非客户区，会吞掉主界面空白处点击 → 菜单点外部收不起、任意位置按住左键都能拖窗），仅保留顶栏品牌块与顶栏中部空白条的 `WindowControlArea::Drag`。守卫在 `overlays_return_focus_to_their_trigger` 内追加断言（遮罩结构、`dismiss_menu_backdrop` 三条收起路径、app.rs 不得再现 `window-drag-surface`、顶栏至少两处 Drag 热区）；守卫总数不变 **37**，词库不变 **847×2**。
> **RUI4 局部修复（2026-12-26，第四轮 · 品牌 Logo）**：顶栏品牌徽标与首次引导头部的「LF」文字方块统一替换为**用户提供的图片 Logo**（`apps/desktop/assets/logo.png`：文件 + 挂锁图形；原图 2048×2048 裁去透明留白（tile bbox 413..1639 × 386..1671）后等比缩为 **256×256**，42 KB 随二进制内嵌）；`views.rs` 新增 `LOGO_PNG`（`include_bytes!("../assets/logo.png")`）与 `logo(size)`（`gpui::img(Arc<Image>)` + `Image::from_bytes(ImageFormat::Png, …)` + `ObjectFit::Contain`，`OnceLock` 缓存句柄、解码结果由 GPUI 按图片字节 id 缓存只解一次）：顶栏 `.child(logo(20.))`（占位仍 20×20，`MENU_X0` 菜单锚点不变）、引导头部 `.child(logo(40.))`；两处均不再出现「LF」文字徽标与 `action()` 实底。新增守卫 `brand_logo_uses_provided_image_asset`，改写 `selected_states_do_not_use_primary_fill` 的品牌断言；守卫总数 37 → **38**（设计 36 + 词条 2），词库仍 **847×2**。
> **RUI5 应用内 / exe 图标（2026-12-26，第五轮 · 两类图标分用）**：① **应用内图标**改用用户提供的透明底图（`白色区域转透明底.png`，1536×1536 RGBA）：按白底混合模型重算覆盖度 alpha（去掉原图抗锯齿白边残留）→ 裁去留白居中放入 256×256 RGBA `apps/desktop/assets/logo.png`（原色深蓝 `#0b3f79`，亮色主题用）；暗色主题自动切同形状提亮到 `DK_SIGNAL #5b86f5` 的 `assets/logo_dark.png`（深蓝在 `#17191d` 顶栏上几乎不可读），`logo(size)` 按 `theme::mode()` 选图，顶栏 20 / 引导 40 两处不变。② **exe / 任务栏图标**用用户提供的 `UI区域名称.png`（白底圆角方块 + 蓝色文件/挂锁）：裁出圆角方块（去底部淡影与右下角残留）→ 方形画布 → 生成 7 帧 `apps/desktop/assets/icon.ico`（16/24/32/48/64/128/256，RGBA）；新增 `apps/desktop/icon.rc`（`1 ICON "assets/icon.ico"`，资源 ID 1）与 `apps/desktop/build.rs`（`embed-resource` 3 + `.manifest_optional()`，仅 `CARGO_CFG_TARGET_OS=windows` 时把 `icon.rc` 编成资源链接进 exe；GNU 工具链走 PATH 的 `windres`，MSVC 走 `rc.exe`），`Cargo.toml` 增 `[build-dependencies] embed-resource = "3"`。GPUI Windows 后端的窗口类图标本就是 `LoadImageW(module, 1, IMAGE_ICON, …)`，资源 ID 1 生效后任务栏 / Alt+Tab / 资源管理器统一显示该图标（`main.rs` 无需改，`WindowOptions.icon` 仍仅 X11）；实机任务栏按钮已见白底圆角方块图标。新增守卫 `exe_icon_is_embedded_from_provided_asset`、`brand_logo_uses_provided_image_asset` 扩为双变体 + `mode()` 选图；守卫总数 38 → **39**（设计 37 + 词条 2），词库仍 **847×2**。
> 并由 `src/guards.rs` 的 `source_checks` 源码守卫（**39 条** = 设计 37 + 词条 2，含去蓝化 `action` 对比度与「选中态不铺主色」、每屏单一 `Action`、暖纸面对比度、popover 共享令牌、侧栏/抽屉宽度令牌（含侧栏两模式底色）、渐进披露结构、P2 动效声明式 / 循环只在长任务 / 浮层焦点回归 / 口令轻闪 / 主要命令入口、P3 拖放监听落点、R03–R11 四条整改守卫、RUI 表单卡内滚动与侧栏一级选项守卫、RUI4/RUI5 品牌 Logo 与 exe 图标资源守卫）把「不写裸色值 / 裸字号 / 裸圆角 / 手搓阴影 / 无图标字体 / 无渐变 / 键位不吞 Enter / 可点控件必进 Tab 序列 / 集合与进度语义必接 / 动画键不散落」钉死在测试里。P3 同步改写 3 条守卫的落点标记（`page_vault/page_audit` 替代 `modal_vault/modal_audit`；清空日志确认断言移到 `request_clear_log` 并补「菜单与日志页共用」断言），并新增 `dropzone_hover_listener_lives_on_the_queue_pane`（拖拽悬停监听必须挂在队列区容器，根节点挂会令 bounds 判定恒真）；R 系列改写 `advanced_params_are_disclosed_by_default` 的 `lnk-adv` → `btn-adv`，并新增 `passphrase_strength_and_param_tradeoffs_are_visible` / `appearance_settings_are_separated_from_task_parameters` / `dropzone_filter_and_statusbar_match_remediation_plan` / `about_page_and_clickable_affordances_are_unified`；RUI 将 `empty_state_and_guide_use_warm_paper` 改写为 `dropzone_uses_surface_and_guide_keeps_warm_paper`，并新增 `form_scrolls_inside_and_sidebar_top_level_options`（RUI2 更名，覆盖加密 / 解密一级入口、侧栏双模式底色、空态去框居中与主界面 `border_2()`）；RUI4 改写 `selected_states_do_not_use_primary_fill` 的品牌断言（顶栏必须挂 `logo(20.)` 且品牌块不得含 `bg(gpui::rgb(primary()))` / `bg(rgb(action()))`），并新增 `brand_logo_uses_provided_image_asset`；RUI5 扩充该守卫（双变体透明底 PNG）并新增 `exe_icon_is_embedded_from_provided_asset`（`build.rs` / `icon.rc` / 多尺寸 `.ico` 资源）；RUI6 扩充 `about_page_and_clickable_affordances_are_unified`（关于页更新行 / 按钮、app 状态机与平台 `update.rs` 断言），守卫总数仍 39。

> **RUI6 关于页「获取更新」（2026-12-26，第六轮 · 手动查询 GitHub Release）**：① 关于页版本行之后新增「更新」行（`views::about_update_row`）：左侧 84px 标签列 `ui.about.update_label`，右侧按状态着色显示文案（空闲 / 获取中 `muted()`、已最新 `success()`、发现新版 `primary()`、失败 `error()`），常驻按钮 `btn-about-update`「获取更新」（`BtnKind::Normal`，`about_check_update`），`Available` 时追加 `btn-about-release`「查看 Release」（`about_open_release` 只对 `https://github.com/` 前缀 URL 调 `cx.open_url`）。② 状态机 `UpdateState { Idle, Checking, UpToDate{tag}, Available{tag,url}, Failed{kind,detail} }`（`UpdateFail::{Auth,Parse,Other}`）：点击后起工作线程 `lfem-update` 调 `lfem_platform::update::latest_release`，结果经 `mpsc` 由 120ms `on_tick` 轮询回填 `apply_update`，并写操作日志（成功 Info / 失败 Warn）。③ 唯一网络出口：`crates/lfem-platform/src/update.rs` 用 WinHTTP（自动代理，设 `HTTPS_PROXY` 时改用命名代理；`WINHTTP_FLAG_SECURE`；超时 5/8/8/15s；响应上限 `MAX_BODY` = 512 KiB）GET `api.github.com/repos/{repo}/releases/latest`，默认仓库 `DEFAULT_REPO = "wwwergf/lfem"`（`LFEM_UPDATE_REPO` 覆盖），只读 Token 取 `LFEM_GITHUB_TOKEN` / `GITHUB_TOKEN`（仅请求头、不落盘不进日志；校验可见 ASCII ≤512 且禁 CR/LF/`;` 防头注入）；响应做 UTF-8 / JSON 校验，`tag_name` 必填 ≤128 且无控制字符、`name` 截 256、`html_url` 仅 `https://github.com/` 前缀且 ≤512 可用（否则回退仓库 releases 页）；`status_error` 把 401/403/404 归为 `Code::Auth` 并附 GitHub `message` 截 200；版本比较 `version_is_newer` 忽略 `v` 前缀与 `+build`、预发布低于同核心版本、任一侧无法解析返回 false。④ 文案：新增 10 键 `ui.about.update_label/update_btn/update_idle/update_checking/update_latest/update_available/update_view/update_failed/update_failed_auth/update_failed_parse`，改写 `ui.about.ui_value`（隐私行：本机运行；仅获取更新时联网访问 GitHub），词库 **847 → 857 条 ×2**。⑤ 守卫 `about_page_and_clickable_affordances_are_unified` 追加 RUI6 断言（`about_update_row` token、`modal_about` 挂载、`app.rs` 的 `about_check_update / apply_update / update_rx / LFEM_UPDATE_REPO / LFEM_GITHUB_TOKEN / cx.open_url(&url)`、平台 `update.rs` 的 `api.github.com` / `/releases/latest` / `WINHTTP_FLAG_SECURE` / `version_is_newer` / `https://github.com/`），总数仍 **39**；平台单测 10 → **15**，全仓 202 → **207 passed**。
---

## 1. 设计原则（Principles）

| 原则 | 含义 | 落地例子 |
| --- | --- | --- |
| **单任务聚焦** | 主界面只保留完成加解密必需的元素：**顶栏 → [左侧窄侧栏（4 个持久入口）｜主任务区（方向分段 → 参数卡 → 文件队列 → 底部结果抽屉）] → 状态栏**；参数默认只露「方式 + 格式」两项，其余收进「高级」折叠区且按格式过滤；其余全部收进弹窗或浮层 | 设置、生成/查看密钥、工具、关于、名词解释都不占主界面版面；侧栏只放 4 个入口，不再是整屏弹窗导航 |
| **冷静可信** | 浅色中性灰阶 + 单一品牌靛蓝；状态色只表达状态，不做装饰 | 页面底 `BG #ffffff`（整体白底），主色 `PRIMARY #1f4bd0` 只用于焦点 / 链接 / 品牌识别，**主执行按钮为墨色 `ACTION #272e36`**，成功绿只出现在状态胶囊与状态点 |
| **层级靠表面与描边，而不是靠花哨投影** | 页面 / 卡片 / 列表一律不投影，层次靠 1px 描边（`line_soft()` 收敛为卡片默认边）+ 底色差 + 留白；只有真正浮起的层才给投影（`elev_1` 开关拇指、`elev_3` 弹窗、`elev_menu` 兼容保留、**`elev_surface()` 统一 popover / 抽屉表面**），亮暗各一套 | 卡片无投影、`line_soft()` 描边；菜单 / 抽屉 / 侧栏弹层走 `popover_bg() + popover_border() + popover_radius() + elev_surface()`；弹窗 `elev_3()` |
| **可读性优先** | 语义文字最低 `MUTED`（≥ 5.0:1），占位符单独一档 `PLACEHOLDER`；弱化灰只用于装饰图形；**暖中性纸面 `paper_warm()`（亮 `#f7f5f1` / 暗 `#1e1c19`）只作单屏引导承诺条的底（RUI 起空态改为与面板同色 `surface()`），其上信息文字亮暗均 ≥ 4.5:1** | `FAINT` 不承载信息文字；`paper_warm()` 只出现在 `render_guide` |
| **动效克制、可关** | 只做「让状态变化可被察觉」的动效；单次 ≤ 380ms（常规进场 160ms、菜单 60ms、离场 90ms，`dur_slow` 380 仅页面级预留），不做弹跳与视差；**不给所有组件默认装动画**——只有状态变化（侧栏内容切换、结果替换、口令错误、选中指示）才挂；循环动画只在确有长任务时挂载；系统「减少动态效果」开启时自动呈现终态 | 弹窗淡入 160ms（不位移）；结果抽屉淡入 + 上浮 3px（每次替换重播）；侧栏参数按视图键换槽重播；口令框一次性轻闪（1→0.65→1，90ms）；进度条流光仅在运行中；`cx.reduce_motion()` 全量兜底 |
| **每个交互都带读屏语义，键盘可达** | 可点击元素必带 `role` / `aria_label` 并写 `focus_visible` 样式；集合控件带 `aria_position_in_set + aria_size_of_set`；纯装饰图标不另设节点（GPUI 0.3 未暴露 `aria_hidden`），由所在控件提供文字标签；键盘 Tab 遍历 + Enter/Space 激活已可用，剩余缺口见 §6.3 | 按钮 `Role::Button`、菜单触发器 `Role::Menu + aria_expanded`、文件行 `Role::Row + aria_selected`、弹窗 `Role::Dialog`、进度条 `Role::ProgressIndicator + aria_numeric_value` |
| **不写裸色值** | 组件只引用 `theme.rs` 语义令牌（函数），不写字面量十六进制；由 `guards.rs::colors_only_live_in_theme` 守卫 | 语义令牌形如 `bg()` / `text()` / `line()`，唯一 0x 定义处是 `theme.rs` |

---

## 2. 色彩系统（Color）

### 2.1 色阶（Palette，组件不得直接使用）

| 家族 | 色阶（500/600 为常用档） |
| --- | --- |
| 中性灰 `GRAY_*`（Arke 式灰阶） | 0 `#ffffff` · 25 `#fbfcfd` · 50 `#f7f8f9` · 100 `#f2f4f6` · 150 `#e9ecef` · 200 `#e1e5e9` · 250 `#d2d8de` · 300 `#b4bcc5` · 400 `#8a939e` · 500 `#626c78` · 600 `#56606c` · 700 `#3d454f` · 800 `#272e36` · 850 `#1a1f25` · 900 `#161b21` |
| 品牌靛蓝 `BRAND_*` | 50 `#eef2fd` · 100 `#dfe7fb` · 200 `#bfcdf5` · 300 `#94aef0` · 400 `#4a70e0` · 500 `#2856d6` · 600 `#1f4bd0` · 700 `#173aa8` · 800 `#122d82` |
| 强调焦橙 `EMBER_*`（原 `VIOLET_*`，已替换为 Arke 式橙） | 50 `#fbeee4` · 100 `#f7dcc8` · 200 `#f2c2a8` · 600 `#b03a0a` · 700 `#8f2f08` |
| 成功绿 `GREEN_*` | 50 `#e4f5ec` · 200 `#a9dfc2` · 600 `#0a6b3d` · 700 `#08542f` |
| 警告琥珀 `AMBER_*` | 50 `#fdf1e0` · 200 `#f0cfa0` · 600 `#8f4a00` · 700 `#743c00` |
| 错误红 `RED_*` | 50 `#fbebe9` · 200 `#f0bcb6` · 600 `#c0271a` · 700 `#9c1f14` |

> 2026-12-25 色板已整体切换为中性灰阶（白底 + 灰层次，去蓝调）：页面底、卡片、顶栏、状态栏统一 `GRAY_0` 白；
> 划分层次改用描边与浅灰底（`LINE #d2d8de` / `SURFACE2 #f7f8f9` / `TEXT #161b21`）；主色 `BRAND_600 #1f4bd0`，强调色 `EMBER_600 #b03a0a`。

### 2.2 语义令牌（Semantic Tokens，组件唯一可用色）

> **第三层起全部是函数**：`bg()` / `surface()` / `text()` … 而不是 `BG` / `SURFACE` / `TEXT` 常量。
> 函数在调用时读取 `mode()`（亮/暗）并叠纸面透明度（Arke 的「墨色 × alpha 叠纸面」思路），因此
> **切换主题后无需重启**——下一次渲染即取新值。下表列的是亮色下的取值；暗色分支见 `theme.rs` 的 `DK_*` 私有常量。

**表面（Surface）**

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `BG` | `#ffffff` | 页面底色（**已与卡片统一为白**，见 §2.3 规则 6） |
| `SURFACE` | `#ffffff` | 卡片 / 弹窗 / 输入框 |
| `SURFACE2` | `#f7f8f9` | 表头、弹窗底栏、状态卡内底、幽灵按钮底 |
| `SURFACE3` | `#e1e5e9` | 分段轨道、行悬停、弱化标签底 |
| `STATUSBAR` | `#ffffff` | 底部状态栏（与页面底同为白，仅以 1px 上边线分隔） |
| `HOVER` | `#eff1f4` | 列表行悬停底 |
| `SELECTED_ROW` | `#e9eefb` | 选中行底色（比 `PRIMARY_SOFT` 更克制） |
| `TOPBAR` | `#ffffff` | 合并顶栏 |
| `SIDEBAR`（`sidebar()`） | 亮 `#f9f9f9`（RUI2） / 暗 `#0f0f0f`（RUI2） | **左侧窄侧栏底**；与主区以 1px `line_soft()` 右边界分隔（亮色比主面板纯白低一档浅灰，暗色比页面底 `#121417` 更深一档；两值由 `sidebar_and_drawer_widths_follow_tokens` 断言） |
| `PAPER_WARM`（`paper_warm()`） | `#f7f5f1`（暗 `DK_WARM #1e1c19`） | **P1 暖中性纸面**：只用于空状态纸面卡片与单屏引导的头部 / 承诺条，不用于正文与控件；其上 `text()/neutral()/muted()` 亮暗均 ≥ 4.5:1（实测亮 15.9 / 8.92 / 5.87，暗 14.22 / 10.71 / 6.72；守卫 `warm_paper_meets_contrast_in_both_modes`），且 `paper_warm() != surface()` |
| `POPOVER_BG` / `POPOVER_BORDER` / `POPOVER_RADIUS`（`popover_bg()` / `popover_border()` / `popover_radius()`） | 分别等于 `surface()` / `line()` / `r_lg()`（10） | **P1 统一 popover surface**：下拉菜单面板、结果抽屉共用同一组（底 + 描边 + 圆角），搭配 `elev_surface()`；守卫 `popovers_share_surface_tokens` 保证 `render_menu_body` 与 `drawer_panel` 四个令牌一个不少 |
| `TRACK` | `#dde2e7` | 进度条轨道 |

**线条（Line）**

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `LINE` | `#d2d8de` | 默认描边（卡片、弹窗、面板、分隔） |
| `LINE_SOFT` | `#e4e8ec` | 极浅分隔（列表行分隔线、弹窗内行分隔） |
| `LINE_STRONG` | `#b4bcc5` | 输入框 / 次级按钮边界 |
| `TOPBAR_BORDER` | `#d2d8de` | 顶栏底边 |

**文字（Text）**

| 令牌 | 值 | 对 `SURFACE` 对比度 | 用途 |
| --- | --- | --- | --- |
| `TEXT` | `#161b21` | 17.31:1 | 一级文字：标题、主信息 |
| `NEUTRAL` | `#3d454f` | 9.71:1 | 二级文字：表单标签、正文 |
| `MUTED` | `#56606c` | 6.39:1 | 三级文字：说明、时间、单位（**信息文字最低档**） |
| `PLACEHOLDER` | `#626c78` | 5.34:1 | 输入框占位符 |
| `FAINT` | `#8a939e` | 3.11:1 on `BG` | **仅装饰**：图标、分隔符、序号，不承载信息文字 |
| `TOPBAR_FG` | `#1a1f25` | 16.58:1 | 顶栏菜单文字 |

**交互（Interactive）**

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `PRIMARY` | `#1f4bd0` | 焦点描边与焦点环、链接、**品牌识别**（弹窗顶部图标块内图标、侧栏选中项的 2px 左侧指示条与图标、结果抽屉标题图标、引导承诺条锁图标）；**不再用于主按钮铺色** |
| `PRIMARY_DARK` | `#173aa8` | 主色文字 hover / 按下（链接、主色文字）、深色描边 |
| `PRIMARY_SOFT` | `#eef2fd` | 主色浅底：菜单项 hover 底、复选框焦点底、弹窗顶部图标块底、**侧栏选中项底** |
| `PRIMARY_BORDER` | `#bfcdf5` | 主色描边：图标块描边、聚焦 / 悬停边界、分段按下底 |
| `PRIMARY_MUTED` | `#94aef0` | 弱激活态（焦点外圈；旧引导进度条已随单屏化移除） |
| `ACCENT` / `ACCENT_SOFT` | `#b03a0a` / `#fbeee4` | 强调焦橙：PGP 密钥类图标块、强调标记（原紫色已废弃） |
| `TOPBAR_HOVER` / `TOPBAR_OPEN` / `TOPBAR_CLOSE` | `#e3e7ec` / `#d6dce3` / `#c42b1e` | 顶栏菜单触发器 hover / 展开底 / 关闭按钮 hover 底 |

**状态（Status：深色前景 + 浅底 + 同色系描边成对出现）**

| 状态 | 前景 | 深色 | 浅底 | 描边 |
| --- | --- | --- | --- | --- |
| 成功 | `SUCCESS #0a6b3d` | `SUCCESS_DARK #08542f` | `SUCCESS_SOFT #e4f5ec` | `SUCCESS_LINE #a9dfc2` |
| 警告 | `WARN #8f4a00` | `WARN_DARK #743c00` | `WARN_SOFT #fdf1e0` | `WARN_LINE #f0cfa0` |
| 错误 | `ERROR #c0271a` | `ERROR_DARK #9c1f14` | `ERROR_SOFT #fbebe9` | `ERROR_LINE #f0bcb6` |

**模态遮罩与拖放区**

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `SCRIM` | `#0a0f19 @ 40%`（`0x0a0f1966`） | 弹窗 / 帮助浮层遮罩 |
| `SCRIM_STRONG` | `#0a0f19 @ 70%`（`0x0a0f19b3`） | 首次引导浮层遮罩 |
| `DROP_BG` | `#fbfcfd`（暗 `#161a20`） | **拖放悬停底（P3 恢复调用点）**：系统文件拖拽悬停在队列区上方时，`drag_over::<ExternalPaths>` 把外框 / 空态卡片底切到它（配 2px `primary()` 虚线）；静态空态与引导头部仍用 `paper_warm()`。`DROP_BG_END #f7f8f9`、`DROP_LINE #bfcdf5` 只作历史保留，新代码不得引用 |

**深色日志 / 输出面板 `LOG_*`**（终端观感，与浅色主界面形成受控反差）

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `LOG_BG` / `LOG_HEAD` / `LOG_BORDER` | `#0d1526` / `#121c31` / `#1e2a42` | 面板底 / 标题条 / 描边（结果抽屉深色输出面板、日志主面板视图） |
| `LOG_HEAD_HOVER` / `LOG_BTN_BORDER` | `#1c2944` / `#334155` | 已登记，当前无调用点（预留：标题条悬停 / 按钮描边）。`LOG_HOVER` 在 `theme.rs` **并未定义**，勿引用 |
| `LOG_TEXT` / `LOG_TITLE` / `LOG_DIM` / `LOG_TS` | `#dfe7f5` / `#8ea2c8` / `#7f8ea8` / `#64748b` | 正文 / 标题 / 弱化 / 时间戳（`LOG_TS` 当前无调用点） |
| `LOG_OK` / `LOG_OK_TEXT` | `#3ecf8e` / `#9fe8c2` | 成功级别标记 / 文本 |
| `LOG_WARN` / `LOG_WARN_TEXT` | `#f5a623` / `#ffd28a` | 警告级别 |
| `LOG_ERR` / `LOG_ERR_TEXT` | `#f97066` / `#ffb3ac` | 错误级别 |
| `LOG_INFO_TEXT` | `#c7d3e8` | 信息级文本 |

**顶栏窗口按钮**：`TOPBAR_CLOSE #e81123`（关闭 hover 底，白字 4.63:1）。`TITLE_*` 系列（旧系统标题栏令牌）已全部被 `TOPBAR_*` 取代，当前无调用点，新增界面不得使用。`theme.rs` 里另有一组同为 0 调用点的旧壳令牌（`SIDEBAR / TITLEBAR / TITLEBAR_END / MENUBAR`）与 `DROP_LINE`，同样只作历史保留，新代码不得引用。

### 2.3 用色规则

1. **一屏只有一个强色动作**（2026-12-25 去蓝化；P1 起由守卫 `each_surface_has_a_single_action_button` 钉死）：每屏只有一个 `BtnKind::Action`（等价旧名 `BtnKind::Primary`；主界面是「开始加密 / 开始解密」，弹窗里是主确认或主操作，单屏引导是「开始使用」）。强色 = `action()` 墨色实底（亮 `#272e36` / 暗 `#e8ebef`），**不再是靛蓝**。靛蓝 `primary()` 只留给焦点环、链接与品牌识别（`link()` / `tip()` 左边线 / 弹窗图标 / 侧栏选中指示条）。`views.rs` 中不得再出现 `BtnKind::Primary`；主界面页签条里的「添加文件…」在队列非空时才出现且是 `Normal`，空队列的「+ 添加文件…」也是 `Normal`（同屏唯一 `Action` 只留给「开始加密 / 开始解密」）。
2. **状态色不用于装饰**：成功绿只出现在运行结束后的成功胶囊、就绪状态点；警告 / 错误只出现在对应级别的胶囊、提示条与日志。
3. **选中 ≠ 激活**：选中行用 `SELECTED_ROW`（克制）+ 复选框 `PRIMARY` 实底白勾；而「当前视图」这一层（页签选中、分段激活、顶栏方向切换）用**白底 + 强描边 + 深墨 SEMIBOLD**（`surface()` + `line_strong()` + `text()`，**不再用主色实底**）；**侧栏选中项**用 `primary_soft()` 浅靛底 + 2px 左侧 `primary()` 指示条 + `primary()` 图标 + `text()` SEMIBOLD（`guards::selected_states_do_not_use_primary_fill` 只禁 `SegItem` / 页签铺主色实底，顶栏品牌已改为图片 Logo（`logo(20.)`，该守卫同时禁止品牌块再铺实色底），侧栏的 2px 指示条 `primary()` 属于品牌识别，不算铺色）。
4. **禁用**：不新增颜色令牌，统一 `opacity(0.5–0.55) + cursor_not_allowed()`。
5. **深色面板内的文字必须取 `LOG_*` 组**，禁止在 `LOG_BG` 上使用浅色主题的 `MUTED / FAINT`。
6. **整体白底（2026-12-25 统一）**：页面底 `bg()`、卡片 `surface()`、顶栏 `topbar()`、状态栏 `statusbar()` 全部是 `GRAY_0 #ffffff`——不再有「中间白卡片 + 外边浅灰页底」的双层底色。层次只靠 1px 描边（**P1 起卡片 / 面板 / 面板边界的默认边收敛为 `line_soft()`**，`line()` 留给弹窗面板与标题类描边，`line_strong()` 留给输入框与次级按钮边界）、浅灰底（`surface2()` / `surface3()`）与字重字号区分；新增容器**不要**再引入异色页底或卡片底。**唯一例外是暖中性纸面 `paper_warm()`**：只用于空状态卡片与单屏引导的头部 / 承诺条（亮 `#f7f5f1` / 暗 `#1e1c19`），其余任何地方不得使用。
7. **不写裸色值**：组件层只调用 `theme.rs` 函数；`guards.rs::colors_only_live_in_theme` 守卫，`theme.rs` 之外出现 `0x` 字面量即红。
8. **描边收敛（P1）**：主任务区各容器——参数卡 `render_params`、文件面板 `render_file_pane`、空态卡片、表头底线、单屏引导卡片与头部——一律 `line_soft()`，不再使用旧的 `line()` 卡片厚边或 `PRIMARY_BORDER` 虚线框；结果抽屉内的深色输出面板仍走 `log_border()`（深色日志面板令牌，属 §2.2 `LOG_*` 组）。

---

## 3. 组件规范（Components）

> 实现位置：`src/widgets.rs`（通用控件），`src/views.rs`（页面组合）。所有可点击控件统一返回 `Stateful<Div>`，
> 带 `.id(...)`、`role`、`aria_label`，调用方后接 `.on_click(cx.listener(..))`。

### 3.1 状态矩阵（每个交互控件必须覆盖）

| 状态 | 视觉 | 实现 |
| --- | --- | --- |
| 默认 | 按下方各组件规格 | — |
| 悬停 `hover` | 底色 / 文字 / 描边切到 hover 组 | `.hover(|s| ...)` |
| 按下 `active` | 比 hover 再深一档（`PRIMARY_DARK` / `SURFACE3`） | `.active(|s| ...)` |
| 焦点 `focus_visible` | 统一 `ring()`（文字色 inset 2px 焦点环）或主色描边 | `.focus_visible(|s| ...)` + `.tab_index(0)`（显式 `track_focus` 的控件用 `tab_stop(true)`） |
| 禁用 | `opacity(0.5–0.55)` + 禁止光标，不响应点击 | 调用方包裹 |
| 选中 / 激活 `selected` | 两种强度：**视图级激活**（页签、分段）用白底 + `line_strong()` 描边 + `text()` SEMIBOLD（2026-12-25 去蓝化，不再用主色实底）；**条目级选中**（文件行、密钥库行）用 `SELECTED_ROW` 底（密钥库行另加 `PRIMARY` 描边） | 组件参数 `active` / 行内 `selected` |
| 展开 `expanded` | 顶栏触发器 `TOPBAR_OPEN` 底 + `MEDIUM` 字重 | `.aria_expanded(open)` |

> 说明：`focus_visible` 样式由 GPUI 在「元素持有焦点句柄 且 最近一次输入为键盘」时应用。**第四/五层起**：
> - 通过工厂函数（`btn / btn_sm / btn_icon / icon_btn / link / switch_row / check_item_state / seg_item_at / tab_icon_at / win_button / help_dot / menu_row`、`top-help`、`chk-all`、菜单触发器、`modal-x`、侧栏 `nav-*`、抽屉 `drawer-x`、词条 chip）创建的可点控件统一写 **`.tab_index(0)`**（gpui 0.3 由 element-state 生成句柄并写入 `tracked_focus_handle`，同时进入 Tab 序列并启用内建 Enter/Space 激活）；
> - 自带显式 `FocusHandle` 的控件（文本输入框、文件行勾选框、密钥库行）则用 **`cx.focus_handle().tab_stop(true)`** + `.track_focus(&handle)`（只写 `track_focus` 而不设 `tab_stop(true)` 时 Tab 会跳过该控件）；
> - 焦点环统一走 `ring()` = `vec![focus_ring()]`（文字色 inset 2px 环，亮暗自适应），不再用固定的 `PRIMARY_MUTED` 蓝散射。

### 3.2 按钮（`btn / btn_sm / btn_icon / link`）

| 规格 | 高 | 横向内边距 | 字号 | 圆角 |
| --- | --- | --- | --- | --- |
| 标准 | `h_ctl 32` | 14 | `FS_SM 13` | `r_md 6` |
| 小号（`_sm`） | `h_ctl_sm 26` | 10 | `FS_XS 12` | `r_sm 4` |

| 类型 `BtnKind` | 默认（底 / 字 / 边） | 悬停 | 按下 |
| --- | --- | --- | --- |
| `Action`（旧名 `Primary` 等价） | `ACTION`（亮 `#272e36` / 暗 `#e8ebef`）/ `ON_ACTION` / `ACTION_BORDER`（纯色实底 + 深色硬边，不再渐变/投影；**页面唯一强色**） | `ACTION_HOVER` / `ON_ACTION` / `ACTION_BORDER` | `ACTION_PRESSED` |
| `Normal` | `SURFACE` / `TEXT` / `LINE_STRONG` | `HOVER` / `TEXT` / `TEXT`（不再闪蓝框） | `SURFACE3` |
| `Ghost` | 透明 / `NEUTRAL` / — | `HOVER` / `TEXT` / `LINE` | `SURFACE3` |
| `Danger` | `SURFACE` / `ERROR` / `ERROR_LINE` | `ERROR_SOFT` / `ERROR_DARK` / `ERROR` | `ERROR_SOFT` |

- 字重：`Action` / `Primary` 用 `SEMIBOLD 600`，其余 `MEDIUM 500`；图标按钮 `btn_icon(id, glyph, 文案, kind)` 间距 5px（图标 11px，继承文字色）。
- 链接 `link(id, text, danger)`：`px6 py3 R_SM`，12px `MEDIUM`，无底无边，主色文字（danger 用 `ERROR`）；悬停 `PRIMARY_SOFT` 浅底 + 深一档文字（`PRIMARY_DARK` / `ERROR_DARK`），按下 `opacity .75`。
- 焦点：`focus_visible` = 1px `PRIMARY` 描边 + `PRIMARY_MUTED` 2px 外圈（四类按钮统一），链接为 `PRIMARY_MUTED` 2px 外圈 + hover 底。

### 3.3 标签与胶囊（`chip / soft_chip / pill`）

三种共用几何：`px8`、`r_pill()`、字号 `FS_XS 12`、行高 16、`whitespace_nowrap`；区别在描边与字重。

| 组件 | 几何 | 字重 | 底色 / 描边 / 字色 |
| --- | --- | --- | --- |
| `chip(text, Tone)` | `px8 py3`，1px 描边 | `MEDIUM 500` | 按 Tone 取「浅底 + 同色系描边 + 前景」：Neutral `SURFACE/LINE/MUTED`、Ok `SUCCESS_SOFT/SUCCESS_LINE/SUCCESS`、Warn `WARN_SOFT/WARN_LINE/WARN`、Bad `ERROR_SOFT/ERROR_LINE/ERROR`、Busy `PRIMARY_SOFT/PRIMARY_BORDER/PRIMARY`、Accent `ACCENT_SOFT/ACCENT_BORDER/ACCENT` |
| `soft_chip(text, Tone)` | `px8 py3`，无描边 | `SEMIBOLD 600` | 同 Tone 的「浅底 + 前景」：Neutral `SURFACE3/MUTED`、Ok `SUCCESS_SOFT/SUCCESS` …（队列计数、`LOCAL` 徽章、步骤胶囊） |
| `pill(text, bg, fg)` | `px8 py2`，1px `fg @ 22%` 描边 | `SEMIBOLD 600` | 调用方给 `(bg, fg)`：成功 `SUCCESS_SOFT/SUCCESS_DARK`、失败 `ERROR_SOFT/ERROR_DARK`、等待 `SURFACE3/MUTED`、运行 `PRIMARY_SOFT/PRIMARY_DARK` |

- 状态胶囊文本用「状态词 + 百分比」模式（如 `加密中 42%`），不单靠颜色传达状态。

### 3.4 复选框与开关（`checkbox / check_item / switch / switch_row`）

- `checkbox(checked)`（纯展示）→ 转发 `checkbox_state(CheckState)`：边长 `checkbox_side()=16`、圆角 `checkbox_radius()=4`、1px 描边；未选 `SURFACE` 底 + `LINE_STRONG` 边；选中 `PRIMARY` 实底 + `on_primary()` 勾 `✓`（`fs_2xs()`）。
- **三态** `CheckState::{Unchecked, Checked, Mixed}`：`Mixed` 显示 `−` 横杠 + 强描边（表头/组选可用），`aria_toggled(Toggled::Mixed)`。
- `check_item_state(id, label, state)`（整块可点）：`px4 py3`、`gap 7`、`r_sm()`，13px；悬停 `HOVER` 底，按下 `opacity .8`；焦点 `PRIMARY_SOFT` 底 + `ring()`；`.tab_index(0)`；`role(CheckBox)` + `aria_label` + `aria_toggled` + `accessibility_id`。`check_item` = 三态版的布尔简写。
- **`switch(_key, on)`**：轨道 `switch_w()=40 × switch_h()=20`、`r_pill()`；开 = `primary()` 底，关 = `line_strong()` 底；拇指 `switch_thumb()=14` 白色、绝对定位 `left(3 + travel)`，`travel = switch_w() − switch_thumb() − 6 = 20`（`Switch::thumb_x(on)` 纯函数）；拇指带 `elev_1()`（开关本身是纯视觉件，可聚焦/可点击的宿主是 `switch_row`）。**P2 起即时切换**：没有位移动画，也不再按「刚点的那个」压暗透明度（旧的 `mark_toggle / is_last_toggle / toggle_cue` 与 `key` 字段已删，`_key` 只为签名兼容保留）。
- **`switch_row(id, key, label, on)`**（整块可点）：`role(CheckBox)` + `aria_label` + `aria_toggled` + `.tab_index(0)` + `focus_visible` `ring()`，内部含 `switch`。调用方在 `on_click` 里直接改状态（不再调 `mark_toggle`）。
- 文件行勾选框（`views::file_row` 内 `chk-{id}`）与表头全选框 `chk-all`：`role(CheckBox)` + `aria_label` + `aria_toggled` + `focus_visible` `ring()`；行内勾选框挂显式焦点句柄 `cx.focus_handle().tab_stop(true)`（`LfemApp::row_focus` 按下标复用），`chk-all` 与其余控件一样走 `.tab_index(0)`。
- 表头全选框（`views::render_file_pane` 的 `chk-all`）保持二态（全选才算 `true`）；文件行内复选框热区 22px 宽，`role(CheckBox) + aria_toggled`。

### 3.5 分段选择（`seg_item / seg_track`）

- 轨道 `seg_track`：`SURFACE3` 底 + `r_md()` 圆角 + `p(seg_pad()=2)` 内边距 + `gap 2`。
- **圆角恒等式**（Arke 的核心几何不变量）：外角 − 内距 = 内角 → `r_md() − seg_pad() = segment_radius()`（6−2=4）；由 `guards::geometry_identity_holds` 断言。
- 项 **`seg_item_at(id, label, active, pos, size)`**（带集合位置，视图层一律用它）：`h_ctl_sm()=26`、`px11`、圆角 `segment_radius()`、`FS_XS 12`、行高 16。**选中 = `primary()` 实底 + `on_primary()` 字 + `SEMIBOLD` + 深色描边**（纯色，不用渐变）；未选 = 透明底 + `NEUTRAL` + `MEDIUM`；悬停未选 `SURFACE` 底 + `PRIMARY_DARK` 字；按下未选 `SURFACE3` 底；`focus_visible` `ring()`（text 色 inset 2px）；`.tab_index(0)`。`seg_item(id, label, active)` 为不带位置的旧签名（`pos=0,size=0` 时跳过集合属性），**视图层禁止再用**（`guards` 守卫）。
- `role(RadioButton)` + `aria_label(选项文字)` + `aria_selected(active)`（**不是** `aria_checked`）+ **`aria_position_in_set(pos)` / `aria_size_of_set(size)`**（`pos ≥ 1` 且 `size > 0` 时才写）。
- **「界面语言」分段**（设置弹窗「外观」区，`appearance_language_block`）：三段 = 跟随系统 / 简体中文 / English。
  两个语言项的文案恒用 `Locale::native_name()`（**语言自称不翻译**，英文界面里也显示「简体中文」），
  「跟随系统」走 `ui.settings.lang.system` 词条。点击即 `apply_appearance`：全量重绘 + 改窗口标题 + 写 `appearance.json.language`。
  详见 [`I18N.md`](I18N.md)。**注意**：切语言会改变标签宽度与弹窗高度（中文字形更紧凑），
  实机脚本里的固定坐标必须在切语言后重新测量。

### 3.6 页签（`tab_at / tab_icon_at`；旧签名 `tab / tab_icon`）

- 主界面页签（加密 / 解密）：`h_ctl()=32`、`px20`、`r_md()`、1px 描边、`FS_SM 13`、行高 18。
- **选中 = 白底 + 强描边 + 深墨 SEMIBOLD**（`surface()` + `line_strong()` + `text()`，去蓝化 2026-12-25）；未选 = `SURFACE` 底 + `LINE` 边 + `NEUTRAL` 字 `MEDIUM`。与 `SegItem` 同规格（`h_ctl_sm()=26` / `px11` / `segment_radius()`），并排进 `seg_track` 轨道使用（方向切换）；hover 未选 = `hover()` 底 + `line_strong()` 边 + `text()` 字，不闪蓝。
- 悬停未选：`HOVER` 底 + `PRIMARY_BORDER` 边 + `PRIMARY_DARK` 字；按下：选中态 `opacity .92`，未选态 `SURFACE3` 底；`focus_visible` 边色切 `PRIMARY` + `ring()`；**`.tab_index(0)`**。
- `role(Tab)` + `aria_label` + `aria_selected(active)` + **`aria_position_in_set(pos)` / `aria_size_of_set(size)`**（`tab_at` / `tab_icon_at` 带位置，视图层用这两个；`tab_build` 内部统一写集合属性）；`tab_icon_at` 在同款页签前补 13px 自绘图标（选中 `on_primary()` / 未选 `neutral()`）。

### 3.7 输入框（`src/text_input.rs`）

- 高 `h_ctl()=32`，圆角 `r_md()`，`px(s_2()) py5`，1px 描边：默认 `LINE_STRONG`，聚焦 `PRIMARY` + `input_focus_ring()` 光晕；`SURFACE` 底，`FS_SM 13`，行高 `LH_SM 21`，文字 `TEXT`。
- 占位符 `PLACEHOLDER`（**非** `FAINT`）；口令框（`masked`）以 `•` 逐字符回显；选区 `rgba(47,85,224,.18)`（`0x2f55e02e`）；光标 2px `PRIMARY`、仅在聚焦时绘制。
- 校验失败不靠输入框变色表达：由提交结果 / 结果弹窗 / 状态提示承载（输入框仅两态：默认 / 聚焦）。
- 无障碍（已实现）：外层 `div` 带 `.id(("text-input", entity_id))`、`role`（`masked` 为 `PasswordInput`，否则 `TextInput`）、`aria_label` 与 `aria_placeholder` 均取占位提示文案（例如「口令（仅保存在本进程内存中）」）+ `.key_context("TextInput")` + `.track_focus(&focus_handle)`。**焦点句柄自带 `tab_stop(true)`**（`cx.focus_handle().tab_stop(true)`；只写 `track_focus` 时 gpui 不读 div 上的 `tab_index`，Tab 会跳过输入框）。**未实现** `aria_invalid`（GPUI 0.3 `Div` 未暴露该属性）。
- 表单项：`field_el(label, hint, control)` 竖向 `gap 5`，标签 `FS_XS 12 SEMIBOLD NEUTRAL`，提示 `FS_XS 12 MUTED`（超长省略）；`term_field` 额外带 `help_dot`；`path_field` 在输入框右侧拼「浏览… / 选择…」小按钮；`param_field` 为行内「标签（可带 ?）+ 定宽输入框」。
- `field(label, hint, input)` = `field_el` 的输入框版；`inline_input(label, width, input)` 为「标签 + 定宽框」横向排布。

### 3.8 提示条（`tip / tip_warn`）

- `tip(text)`：左侧 3px 主色竖线（`border_l_3`，`primary_light()`）+ `SURFACE2` 底，`px11 py8`、`r_sm()`、`FS_XS 12`、行高 19、`MUTED` 字。无图标、无整圈描边。
- `tip_warn(text)`：同几何，左侧 3px `WARN` 竖线 + `WARN_SOFT` 底 + `WARN_DARK` 字。
- 需要「图标 + 整圈描边」的提示（如底栏 `foot_hint`）用 `icon(ic::INFO, 11, FAINT)` + `FS_XS MUTED` 自行组合，不改变 `tip` 的形态。

### 3.9 卡片与容器（`card / inset_panel / section_title / divider`）

- `card()`：`SURFACE` 底 + `LINE` 1px 描边 + `r_lg()` 圆角（`shadow_card()` 现返回空，卡片不投影、由描边与底色分层）。**P1 起主任务区容器在 `views.rs` 中直接内联更收敛的描边**：参数卡 `render_params` 为 `r_md()` + **`line_soft()`** + `surface()`，`mx20 mb20 px18 py14 gap12`；文件面板 `render_file_pane` 为 `r_lg()` + `line_soft()` + `surface()`，表头底线 `line_soft()`；空态卡片为 1px 虚线 `line_soft()` + `paper_warm()`（见 §3.13）。`card()` 保留为设计系统标准件但当前无调用点。
- `inset_panel()`：`SURFACE2` 底 + `LINE` 1px 描边 + `r_lg()`（无投影），用于状态卡、Wa 卡片（`page_vault`，P3 起为主面板视图）。
- `section_title(glyph, text, color)`：13px `SEMIBOLD` `TEXT` + 前置 13px 图标；`divider()`：1px `LINE_SOFT` 横线。
- `section_heading(id, glyph, text, color, level)`：与 `section_title` 同视觉，但带 `Role::Heading` + `aria_label(text)` + `aria_level(level)`（设置弹窗「外观」区用 `sec-appearance`、`level=2`）。
- `icon_tile(glyph, size, tile, radius, bg, fg)`：`tile×tile` 圆角色块内居中图标；实际用法为文件类型图标块 30×30 `R_MD`（`PRIMARY_SOFT/PRIMARY` 盾牌、`ACCENT_SOFT/ACCENT` 钥匙、`WARN_SOFT/WARN` 文件夹、`SURFACE3/NEUTRAL` 文档）与密钥库行图标块 30×30 `R_MD`（`ACCENT_SOFT/ACCENT`）。
- **预留未用**：`card()`、`kbd()`、`section_title()`、`divider()`、`tip_warn()` 目前无调用点，保留为设计系统的标准件（`#[allow(dead_code)]`），新增界面优先复用。

### 3.10 弹窗（`render_modal → panel_sized / dialog_head / modal_close / foot`）

> **2026-12-25 Arke 式居中窄卡改版**：所有弹窗统一为「顶部居中大图标 → 居中标题 → 居中副标题 → 主体 →（可选）底部主按钮」，
> 面板在窗口内**水平 + 垂直居中**（`modal_layer` 的 `flex items_center justify_center`），右上角只留一个 `×`。

- 结构：**遮罩**（全屏 `scrim()`，`fade_in`）→ **面板**（`r_xl()=14` 圆角，`surface()` 白底，`line()` 1px 描边，`elev_3()` 投影，`occlude()`）：
  - **头部 `dialog_head(glyph, title, sub)`**（居中版式）：顶部居中 `dialog_icon_tile()=56` 的圆角方块（`r_lg()` 圆角、`primary_soft()` 底、居中 `dialog_icon_glyph()=26` 的 Lucide 线性图标 `primary()`）→ 居中标题 `type_dialog_title()=18 BOLD text()`（`text_center` 整宽）→ 居中副标题 `fs_xs() muted()`；整块 `px(dialog_pad()) pt(26)`、`gap(10)`，**无底色、无分隔线**，直接浮在面板白底上。
  - **右上角唯一关闭入口 `modal_close(layer, cx)`**：`absolute().top(10).right(10)`、28×28、`r_sm()`、悬停在 `hover()` 底、按下 `opacity(.7)`、`focus_visible` 加 `ring()`；图标 `ic::CANCEL` 14px `muted()`；`id="modal-x"`、`role(Button)`、`aria_label("关闭弹窗")`、`tab_index(0)`、`occlude()`；**按 `layer` 派发**：`Layer::Modal → close_modal`、`Layer::Help → close_help`（名词解释目录与词条共用它，旧版「名词解释右上角 × 不可用」即因为派发错了处理函数）。
  - **底栏右下角的「关闭 / 完成」按钮已全部去掉**（不再有 `opt-done` 之类）；底栏只在真的需要操作时出现（主操作按钮在右侧 `foot(...)` 里，`pt(dialog_gap()) pb(dialog_pad()) px(dialog_pad())`、`border_t_1 line_soft()` 上边线、白底 `surface()`，不再用 `surface2()` 灰底）。
  - 没有底栏的弹窗把提示挂到主体末尾 `foot_note(text)`（`foot_hint` 同名样式：11px `INFO` 图标 + `fs_xs muted` 一行）。
  - **主体**：`id="modal-body"`、`flex_1 min_h_0 overflow_y_scroll`、`px(dialog_pad()) pt(dialog_gap()+6) pb(dialog_gap()+4)`，内容再多也只在主体内滚动。
- **圆角不得被直角裁掉（重要，2026-12-25 修复）**：面板**不挂 `overflow_hidden`**——GPUI 0.3 的 `ContentMask` 只有矩形、没有圆角，给圆角容器挂 `overflow_hidden` 会把子节点背景按直角裁，四个角出现「白色切角 / 锯齿」。正确做法：不给子节点铺满圆角处的异色底（头部无底色、底栏白底或各自用 `rounded_t/rb` 贴合），滚动裁剪只放在**直角**的 `modal-body` 上。
- **高度封顶**：`panel_sized` 末尾统一 `.max_h(gpui::relative(0.9))`（窗口高度的 90%）。**没有固定高度**的弹窗（关于本程序、选项、查看密钥…）内容再多也不会超出窗口被上下裁切，超出部分落到 `modal-body` 滚动区。实机依据：加此封顶前「关于本程序」白区 y=1..1139 顶边/圆角全被裁掉，加后为 58..1081 居中、四角完整、可滚动。
- **宽度三档**（`dialog_w()=420 / dialog_w_wide()=520 / dialog_w_xl()=760`，均随缩放 `sc()`；高度可给 `Some(h)` 固定，或 `None` 自适应 + 上限封顶）：
  选项 420；生成/查看密钥、工具、关于 520；名词解释词条 420、目录 520。**P3 起密钥库 / 审计 / 日志不再是弹窗**（`Modal::{Vault,Audit,Log}` 已删除，改为主面板常驻视图，见 §3.20），`dialog_w_xl()` 暂无调用点、保留为令牌。
  **P1 守卫语义化（`modal_widths_use_dialog_tokens` 改写）**：`panel_sized(...)` 的首参必须是 `dialog_w()` / `dialog_w_wide()` / `dialog_w_xl()` 三个令牌之一（守卫跳过 `fn panel_sized(` 定义行本身），不再只认「三档」字面；**结果抽屉**不是弹窗，宽度走新增的 `drawer_w()`（`render_drawer/drawer_panel`，见 §3.17），由 `sidebar_and_drawer_widths_follow_tokens` 与 `drawer_panel` 内的 `drawer_w()` 断言共同守住。旧 `Modal::Result` / `modal_result` 已删除，`advanced_params_are_disclosed_by_default` 守卫断言 `views.rs` 不再出现 `modal_result`。
- 入场：遮罩 `fade_in(scrim, …, dur_normal())` + 面板 **`dialog_in(key, panel)`（`dur_normal()` 现 160ms，只淡入、不位移）**；每个模态独立动画键（`panel-modal-settings` …），切换弹窗重播。
- **离场**：关闭时状态立刻清空（`app.modal = None`），旧 `Modal` 快照进 `motion::Leaving<Modal>`，`views::render_modal` 画 `dur_exit()`（现 90ms）的幽灵（`wrap_still` 只淡出不位移、`occlude()` 期间不接鼠标），到点由 `on_tick` 回收。
- 关闭：右上 `×`（`id="modal-x"`）+ `Esc`（逐层：引导 → 名词解释 → 弹窗 → 结果抽屉 → 右键菜单 → 下拉菜单）。`on_escape` 的弹窗分支走 `set_modal(None)`（含 `snapshot_modal()`）。**P3 起 `set_modal(None)` 不再复位 `nav`**——密钥库 / 审计 / 日志已是主面板常驻视图（不是弹窗），关弹窗不应改写侧栏选中态；旧 P1「弹窗已关、侧栏仍高亮日志」的缺陷随弹窗化导航一起消失。
- 无障碍（已实现）：`panel_sized` 返回 `Stateful<Div>`，带 `.id("dialog-{标题}-{副标题}")` + `role(Dialog)` + `aria_label(标题)` + `aria_description(副标题)`，`motion::panel_in` 以泛型接受它（`Div` 与 `Stateful<Div>` 均可）；`modal_panel_for` 末尾 `.track_focus(&app.modal_focus)` 供 Tab 困在弹窗内（`modal_focus` 只注册焦点句柄、不上 Tab 停靠点）。密钥库行 `vk-{id}` 另带 `Role::Row` + `aria_label` + `aria_description(类型/更新时间)` + `aria_selected` + 集合位置 + `track_focus(&key_handles[ki])`；审计 / 日志列表带 `Role::List` + `aria_label(条数)`，每行 `Role::Row` + 合并标签 + 集合位置。
- **关于本程序细化**（`render_about`）：居中小图标 + 标题下逐行 `about_row`：应用 / 版本（`v{version}`，桌面端与核心库同版本号）/ 开源协议（MIT）/ **更新**（RUI6：`about_update_row` 状态行 + `btn-about-update`「获取更新」，`Available` 时 `btn-about-release`「查看 Release」）/ GitHub（`https://github.com/wwwergf/lfem`，正式私有仓库）/ 界面 / 对称 / 非对称 / 混合 / 完整性 / 信任根 / 隐私（本机运行；仅获取更新时联网访问 GitHub）/ **开源项目**（Rust 标准库、GPUI 0.3、RustCrypto 系列、serde、flate2、base64、hex、rand、tempfile、windows-sys）/ **图标**（Lucide `lucide-static` v1.96.0，ISC License）；末尾 `foot_note`。无底栏。

### 3.11 下拉菜单（`render_open_menu / render_menu`）

- 触发器：顶栏 5 个纯文字菜单（文件 / 密钥 / 工具 / 查看 / 帮助），**P3 起 `h24`、行高 18**（随 32px 顶栏降高），`r_tight()`，`FS_SM 13`，`TOPBAR_FG`；hover `TOPBAR_HOVER`，展开 `TOPBAR_OPEN` + `SEMIBOLD`；`role(Menu)` + `aria_label` + `aria_expanded` + `.tab_index(0)`。触发器宽度 `MENU_W=[68,72,72,72,72]`、左起点 `MENU_X0=138`（按新品牌块 pl14+Logo20+gap8+LFEM@13+LOCAL 徽标+分隔线推算，**待实机截图复核**；RUI4 起 20px 徽标为图片 Logo，占位不变）。
- **锚点对齐（2026-12-25 实机修正）**：`menu_anchor(id) = MENU_X0 + Σ(MENU_W + MENU_GAP)`，其中 `MENU_X0 = 150.`（逻辑像素）是**实测**的「文件(F)」触发器左缘，由品牌区（`pl14 + 徽标 24 + gap8 + "LFEM" + gap5 + LOCAL 胶囊`）的字体实际度量决定——手算常量会随字体/徽标漂移；实机 1612×1151 截图里高亮块左缘在物理 x=236 → `(236−11)/1.5 = 150`。改品牌区后必须重测此值。实机改前 `menu_x(0)=109` 面板比触发器左偏 41 逻辑 px，改后 `v2_menu.png` 面板左边框物理 x=236 与触发器对齐。
- 浮层：外层 `absolute().top(TOPBAR_H + 4).left(menu_anchor(id)).occlude()` 负责锚定；内层面板 `render_menu_body` 返回 `Stateful<Div>`，带 `.id("menu-panel-{anchor}")` + `role(Menu)` + `aria_label("菜单")`，`min_w(menu_w()=216)`、`p5`，**P1 起统一走 popover surface 令牌**：`rounded(popover_radius())`（= `r_lg()` 10）、`border popover_border()`（= `line()`）、`bg(popover_bg())`（= `surface()`）、`shadow(elev_surface())`（守卫 `popovers_share_surface_tokens` 强制这四个令牌）；菜单项走 **`widgets::menu_row(id, label, shortcut)`**（`h(menu_row_h()=30)`、`px(10)`、`r_sm()`、`role(MenuItem)`、五态 + `focus_visible` `ring()`、`.tab_index(0)`、有快捷键时写 `aria_keyshortcuts(shortcut)`）；分隔项用 `widgets::menu_sep()`。
- 入场：**`menu_in(id, dd, …)` 只淡入、不位移**（`dur_menu()` 现 60ms 的 `anim_menu()`）；**注意**：锚点定位仍由外层 `absolute()` 负责。
- **离场**：收起时 `MenuId` 快照进 `Leaving<MenuId>`，`render_open_menu` 用 `wrap_still` 画 `dur_exit()`（90ms）淡出幽灵，期间外层已 `occlude()` 不接鼠标。
- 无障碍：面板 `role(Menu)` + `aria_label("菜单")`；项 `role(MenuItem)` + `aria_label(菜单文字)` + `aria_keyshortcuts(快捷键)`（仅当该项有快捷键时写，gpui 0.3 的 `aria_keyshortcuts` 对应 accesskit `KeyShortcuts`）。

### 3.12 浮层：名词解释（`render_help`）与首次引导（`render_guide`，P1 单屏）

- 名词解释浮层：遮罩 `SCRIM` 淡入 + 面板 `panel_in(key, panel, motion_rise())`，**与弹窗同一套居中版式**（顶部居中大图标 + 居中标题 + 居中副标题 + 可滚动主体 + 可选底栏），右上角 `modal_close(Layer::Help, cx)` 是唯一关闭入口（**必须传 `Layer::Help`**，否则点了会去关弹窗层的 `close_modal` 而看似「× 不可用」）；单条词条宽 `dialog_w()`、目录宽 `dialog_w_wide()`。目录词条容器 `term-chips` 带 `role(List) + aria_label("名词解释目录，共 N 条")`；词条 chip 为白底 `SURFACE` + `LINE` 描边 + `NEUTRAL` 字，`px12 py6 r_sm()`，悬停 `PRIMARY` 描边 + `PRIMARY_SOFT` 底 + `PRIMARY_DARK` 字，按下 `PRIMARY_BORDER` 底，`focus_visible` `PRIMARY` 描边 + `shadow_focus()`，`.tab_index(0)`；`role(Button) + aria_label(词条名) + aria_position_in_set(i+1) + aria_size_of_set(TERMS.len())`。面板容器 `.track_focus(&app.help_focus)` 供 Tab 困在浮层内。实机：目录（778×808 物理）右上角 × 可关；点第一个词条进词条（778×547 物理），词条右上角 × 位于物理 (1083,332) 可关（旧 bug 回归通过）。
- **首次引导（P1 起为单屏，`GUIDE_STEPS = 1`）**：遮罩 `SCRIM_STRONG` 淡入（`fade_in("guide-scrim", …, dur_normal())`）+ 卡片 `panel_in("guide-card", card, motion_page()=18)`。卡片**宽 620 逻辑像素**、`r_xl()`、`surface()` 底、**`line_soft()` 描边**、`elev_3()`；
  - **头部** `px(s_6) py(s_4)`、`paper_warm()` 底 + 底边 `line_soft()`，左起：40×40 品牌 Logo 图片（`logo(40.)`，RUI4 起为图片 Logo；RUI5 起亮色用透明底原色 `assets/logo.png`、暗色自动切提亮变体 `assets/logo_dark.png`；替换原墨色 `action()` 方块白字「LF」徽标）→ 标题 `fs_md() 15 SEMIBOLD text()`（`ui.guide.title`「快速上手」）+ 副标题 `fs_xs() muted()`（`ui.guide.sub`「离线运行 · 文件不上传」）→ 弹性空白 → 右侧中性 `soft_chip(ui.guide.s0.chip「一次说清」, Tone::Neutral)`（旧的「第 n / 4 步」`Tone::Busy` 胶囊已删）；
  - **主体** `px(s_6) py(s_5)`：`#guide-heading`（`role(Heading) + aria_label + aria_level(2)`、`type_page_title()=22 SEMIBOLD text()`，「文件只留在这台电脑」）+ 一行引导 `fs_sm() muted()`（「选择方式，拖入文件即可开始」）；**视觉示意**（`surface2()` 底 + `line_soft()` 描边 + `r_lg()` 的不可交互 mock：方式分段 口令 / 公钥 / 混合 + 格式分段 LFEM 容器 / OpenPGP + 口令 / 确认口令两个 132px 假输入框 + 右侧 `action()` 底「加密」示意块，全部用真实令牌与真实文案，但不带交互与 `tab_index`）；**一句话承诺**（`paper_warm()` 底 + `line_soft()` 描边 + `r_md()`，左 `icon(ic::LOCK, icon_sm(), primary())` + `fs_sm() text()`「文件只留在这台电脑上处理，不联网、不上传；同名输出自动加序号，不覆盖。」）。旧版的 3 张特性卡（`ui.guide.s0.f0..f2.*` 词条仍在词库，界面不再渲染）与 4 段进度条已删；
  - **底部** `px(s_6) py(s_3)`、`surface2()` 底 + `border_t_1 line_soft()`、`rounded_b(r_xl())`：左 `btn_sm("guide-skip", ui.guide.skip「跳过」, BtnKind::Ghost)` + `fs_xs() muted()`「Esc 跳过」；右**唯一 `Action`**：`btn_icon("guide-next", ic::ACCEPT, ui.guide.start「开始使用」, BtnKind::Action)`，`on_click(cx.listener(LfemApp::guide_next))`（`keybindings_keep_tab_escape_and_never_bind_enter` 守卫断言 views 必须含这一行）；
  - 不挂 `overflow_hidden`（`ContentMask` 无圆角）；根 `#guide-root` `occlude()` + `track_focus(guide_focus)`，Tab 困在引导层内；`app.rs::GUIDE_STEPS = 1`，`guide_next` 直接走完成分支写 `onboarding.json`；实机确认单屏 `p1_guide.png`（1612×1151 物理）：卡片 x 341–1270（≈620 逻辑宽），头部与承诺条 `#f7f5f1`、主体 `#ffffff`，点「开始使用」后关闭并写 `{"seen":true,"version":1,"at":…}`。

### 3.13 空状态与拖放区（`render_file_pane`，RUI2 居中无框版 + P3 拖放全程反馈）

- 空态挂在文件面板（`id="file-pane"`、`relative()`、`r_lg()` + **2px `line_soft()` 描边（RUI2 主界面外框加宽 1px）** + `surface()` 底，返回 `Stateful<Div>`）内部：**在主内容面板中左右居中**（`empty` 容器 `items_center().justify_center().px(24.)`、垂直居中），内容为**最大 560 宽**的无框卡片（`items_center()`、`px(s_6) py(s_6)`，**无边框、无底色、无圆角**——RUI2 去除拖拽区域的框；标题 / 说明 `text_center()`、按钮随卡片居中）；守卫 `empty_state_and_guide_stay_minimal` 禁止空态出现 `border_dashed()` / `border_1()` / `border_2()` / `paper_warm()` / `drop_bg()`（暖纸面只留给引导承诺条，`dropzone_uses_surface_and_guide_keeps_warm_paper`）；内容自上而下：标题 `type_page_title()=22 SEMIBOLD text()`（`ui.empty.title`「把文件或文件夹拖进窗口」）→ 说明 `fs_sm() muted()`（`ui.empty.desc`，含 Ctrl+V 粘贴提示）→ 状态提示行（仅悬停 / 无效拖入时出现）→ `btn_icon("btn-empty-add", ic::ADD, ui.add_files, BtnKind::Normal)` 描边次级按钮（同屏唯一 `Action` 留给页签条的「开始加密」，守卫 `each_surface_has_a_single_action_button` 要求 `render_file_pane` 含 0 处 `BtnKind::Action`；`empty_state_and_guide_stay_minimal` 禁 `ic::FOLDER` / 40px 品牌块 / `ui.empty.note` / `ui.empty.tip`）。
- **拖放全程反馈（P3，参照 react-dropzone / Uppy Dashboard 的 dropzone 惯例；GPUI 0.3 API 已探针验证）**：
  - 系统文件拖放被 gpui 翻译成内部 `ExternalPaths` 活动拖拽（`window.rs` 把 `FileDropEvent::Entered/Pending` 转成 `MouseMove`，`Submit` 转成 `MouseUp`）；**队列区容器（`file-pane`）挂 `.on_drag_move::<ExternalPaths>(cx.listener(LfemApp::on_file_drag_move))`**，根节点只挂 `.on_file_drop_exit(Self::on_file_drag_exit)` + `.on_drop(Self::on_file_drop)`。
  - `DragMoveEvent.bounds` 是**监听挂载元素自身的 bounds**（gpui `div.rs` 派发时填 `hitbox.bounds`），且鼠标移动事件的 Capture 阶段遍历**全窗**监听器（指针在哪都收得到）——所以监听必须挂在队列区：`on_file_drag_move` 用 `e.bounds.contains(&e.event.position)` 判定指针是否真在队列上方（移到侧栏 / 参数区即清空），是则记 `drag_hover = Some(inspect_drop_paths(&e.paths))`；若挂在根节点，bounds 是整窗、判定恒真（守卫 `dropzone_hover_listener_lives_on_the_queue_pane` 钉死这一落点）。`drag_hover: Option<DragHover>`（`DragHover { count: usize, reason: Option<&'static str> }`）是四态提示的数据源。
  - 队列区 `.drag_over::<ExternalPaths>(move |…| …)`（TypeId 匹配 + hitbox hovered 时 refine 样式）：**RUI2 起不再画虚线框**，只把主面板描边（常态 2px `line_soft()`）换色——有效拖入 `primary()` / 无效 `warn()`，底色恒为 `surface()`；`inspect_drop_paths` 检视路径元数据，命中不存在 / 不可访问（`ui.drop.reason.missing`）或单文件超过 `MAX_DROP_FILE_BYTES = 4 GiB`（`ui.drop.reason.size`）时 `reason = Some(...)`。**拖拽三态（RUI2）**：默认（拖放区无框，仅面板描边）/ 悬停高亮（主色提示行 + 面板描边主色）/ 无效告警（警示色提示行 + 原因 + 面板描边警示色）；队列非空时顶部无框窄条（`ui.drop.compact`）表达同一套状态。
  - **空态**：无框无底色（继承 `surface()`），标题 / 说明 / 提示行 / 按钮全部居中；**原有标题（`ui.empty.title`）、说明（`ui.empty.desc`，含 Ctrl+V 粘贴提示）、添加按钮在所有状态下不变**；状态反馈为说明与按钮之间额外一行居中提示——悬停主色 `ic::ADD` + `t("ui.drop.hint", {n})`「松开以添加 {n} 个文件」，无效警示色 `ic::WARN` + `"{ui.drop.invalid} · {原因}"`（`ui.drop.invalid` =「不支持该内容 / Unsupported content」），默认不渲染。
  - **非空态**：`absolute().inset_0()` 居中浮一枚提示胶囊（`surface()` 底 + `primary_border()` / `warn()` 描边 + `elev_surface()` + `ic::ADD` / `ic::WARN` 20 + `ui.drop.hint` 或「`ui.drop.invalid` · 原因」15 SEMIBOLD），不挤占列表行、不 occlude、不挂监听——drop 照常派发到根节点；队列顶部窄条（RUI2 去框：无边框、无底色、无圆角）默认 `ui.drop.compact`，悬停 / 无效时在同一行切换为 `ui.drop.hint` / `ui.drop.invalid · 原因`。队列筛选 `FileFilter::{All,Pending,Running,Done,Failed}`（`seg-filter-0..4`）按状态过滤行。
  - 落下：`on_file_drop` 先清 `drag_hover` 再 `add_paths`；引导期间拒绝；**从密钥库 / 审计 / 日志视图拖入（或对话框添加）文件时 `goto_page(Nav::Work)`**，让新行立即可见。离开窗口未落下：`on_file_drop_exit` 撤高亮。
- 旧的 60×60 主色方块 + `rounded(18.)` 专用圆角 + `soft_gradient()` 已全部移除；RUI 起空态卡片不再铺 `#f7f5f1` 暖底，RUI2 起进一步去框并左右居中（`r5_light.png` / `r5_dark.png`：白底 / 暗底无框居中，侧栏亮 `#f9f9f9` / 暗 `#0f0f0f`，表单卡与队列区 2px 描边），描述性文字对比度仍按 `muted()` on `surface()` 达标。**真实系统拖拽的悬停 / 无效两态仍待人工实机复核**（需真实系统拖拽会话，截图工具无法模拟），逻辑与文案由 `dropzone_filter_and_statusbar_match_remediation_plan` / `empty_state_and_guide_stay_minimal` 守卫钉死。

### 3.14 进度条（`bar / bar_live`）

- 轨道：`track()` 底、`r_pill()`、高 6；填充：`r_pill()`、宽度 `relative(frac.clamp(0,1))`。
- 填充色随状态变化：等待 `LINE_STRONG`，运行 `PRIMARY`，成功 `SUCCESS`，失败 `ERROR`。
- 运行中 `bar_live(id, frac, h, bg, fg)` / `bar_live_a11y(…)`：在填充段内叠加一条 **22px 宽、`rgba(255,255,255,.30)`（`0xffffff4d`）的柔光胶囊**，走 `motion::looping(id, …, BAR_LIVE_PERIOD_MS = 1600, |el, t| el.left(px(-24. + t * 260.)))`（线性、`repeat_synced`，1600ms 一个周期）；填充段 `relative().overflow_hidden()` 把胶囊裁在填充范围内。**只在 `ItemStatus::Running` 挂 `bar_live_a11y`**，其它状态用静态 `bar_a11y`。减少动态时 `t=0.0` → 胶囊停在 `-24`（完全在填充段外、不可见），填充宽度仍实时反映进度。

### 3.15 状态栏（`render_statusbar`）

- 高 26，`statusbar()` 底，顶边 1px `line()`，`px14`，`FS_XS 12`，`MUTED`；三段：左「状态点 + 状态文本」、中「自动编号提示 `?`」、右「计数统计 + 隐私声明」。
- 状态点 7×7 圆：就绪 `SUCCESS`（**静态**）；运行中 `PRIMARY` + `motion::breath_dot("sb-dot", dot_el)`（`anim_breath()` 1400ms / 30fps 上限，透明度 `0.45 + 0.55t`），只在 `busy` 分支挂载（守卫 `looping_animations_only_mount_for_long_tasks`）。

### 3.16 其他原子

- `kbd(text)`：快捷键胶囊，`px5 py1`、圆角 4、1px 描边 `LINE_STRONG` + `SURFACE` 底、`MONO_FONT` 10px 行高 15、`MUTED` 字。
- `help_dot(id, term, cx)`：16×16 圆形 `?` 帮助点，1px `LINE_STRONG` 描边 + `SURFACE` 底 + `PRIMARY` 10px `BOLD` 字；悬停 `PRIMARY` 边 + `PRIMARY_SOFT` 底 + `PRIMARY_DARK` 字；按下 `PRIMARY_BORDER` 底；`focus_visible` `PRIMARY` 边 + `PRIMARY_SOFT` 底 + `ring()`；`.tab_index(0)`；`role(Button)` + `aria_label("查看名词解释：{词条标题}")`（`term` 经 `help::TERMS.get(term)` 取 `title`），点击 `stop_propagation` 后 `open_term(term)`。
- `win_button(id, WinBtn::{Min, Max, Restore, Close})`：**36×24（P3 随 32px 顶栏降高，原 36×28）**、`r_tight()`、`.occlude()`、`cursor_pointer`、`.tab_index(0)`、`role(Button)` + `aria_label("最小化/最大化/还原/关闭窗口")`，挂 `WindowControlArea::{Min, Max, Close}`；图标为 **Lucide 线性 SVG 掩码**（`icons::win_ic::{MIN, MAX, RESTORE, CLOSE}`，`ic_svg_thin!` 线宽 1.8：min＝一条横线 `M5 12h14`、max＝单方框、restore＝两叠方框、close＝斜叉，尺寸 13/12/12/12，颜色随按钮前景：非 hover `topbar_fg()`、Close hover 反白）；悬停 `TOPBAR_HOVER`；**Close 悬停 `TOPBAR_CLOSE #c42b1e` 红底**（旧版图标写死反白 → 白底上「白对白」看不见，已改随 hover 取色）；按下 Close `opacity .85`、其余 `TOPBAR_OPEN`；`focus_visible` `ring()`。实机像素确认：min 横线、max 方框、restore 两叠方框、close 斜叉；最大化 `IsZoomed=True`、还原回 `IsZoomed=False`、最小化 `IsIconic=True` 均可。
- 顶栏右侧**只剩一个图标按钮**（P1）：`top-help`「名词解释目录」＝ Lucide `BOOK_OPEN` 书本（`icon_sm()=16`，**32×24 热区，P3 降高**）；旧 `top-log`「操作日志」卷轴入口已从顶栏移除——日志改由**左侧栏入口**与「查看 → 日志…」进入（`guards::advanced_params_are_disclosed_by_default` 断言 `render_topbar` 不得再含 `top-log`；`top-help` 与窗口按钮之间保留 `w(1) h(16) mx(4) bg(line())` 竖分隔线）。`top_icon(...)` 生成的热区带 `.occlude()` + `hover` `topbar_hover()` 底 + `cursor_pointer` + `.id()` + `role(Button)` + `aria_label` + `aria_description` + `.tab_index(0)` + `focus_visible` `ring()` + `bg(topbar_hover())`。
- **窗口拖拽只认顶栏（RUI3，2026-12-26）**：不再铺覆盖整窗的 `#window-drag-surface` 拖拽命中层（整窗 Drag 属系统非客户区 HTCAPTION，会吞掉主界面空白处的所有点击：菜单点外部收不起、空白处不能命中根节点事件，且任意位置按住左键都在拖动窗口）；即使引导期间也不再需要额外的拖拽层开关。现在只有**顶栏品牌块**（`pl(14)` Logo 图片 20 + `LFEM` 标题）与**顶栏中部空白条**（菜单触发器与右侧图标之间）标 `WindowControlArea::Drag` —— 标题栏语义：按住左键拖动窗口 / 双击最大化。实机：主内容空白 `(900,950)` 左键拖 `(+120,+60)` 窗口原点不变；顶栏空白 `(1000,22)` 同样拖 `(+120,+60)` 原点正好位移 `(+120,+60)`。
- **点菜单外部收起（RUI3）**：顶栏下拉菜单或文件行右键菜单打开时，根节点在状态栏之后、菜单面板之前插入 `views::render_menu_backdrop`（`#menu-backdrop`、`absolute().top(TOPBAR_H).left_0().right_0().bottom_0()`、`.occlude()`，左 / 右键 `on_mouse_down` → `LfemApp::dismiss_menu_backdrop`：右键菜单走 `dismiss_file_menu`，顶栏菜单走 `snapshot_menu` + `restore_menu_focus`）。遮罩覆盖顶栏以下整窗：点主界面任意处（空白、按钮、行、输入框、侧栏）都收起菜单并消费这次点击（与系统菜单一致）；顶栏不被遮 → 菜单触发器可切换 / 收起、帮助与窗口按钮照常响应。实机：`r6_menu_open.png` 后点主区空白 → `r6_menu_closed_blank.png` 与初始画面像素零差异；点侧栏「解密」只收起菜单（不切页，仅余悬停态）；点另一触发器「工具」直接切到工具菜单 `r6_menu_switch.png`；空白处右键同样收起（`r6_menu_closed_right.png` 与初始零差异）。
### 3.17 左侧窄侧栏（P1 两栏骨架 + P3 折叠 / 设置入口 + RUI2 一级选项：`render_sidebar / nav_item / nav_view_item / side_icon_btn`）

- **位置与尺寸**：`app.rs::Render` 的 `body` 为 `flex_row`：左 `render_sidebar`，右主内容面板（`flex_1 min_w(0) min_h(0)`，按 `nav` 分派工作区或 `page_*` 常驻视图）。侧栏展开 `w(px(sidebar_w()=232))`、收起 `w(px(sidebar_collapsed_w()=56))`、`h_full()`、`gap(2)`、`pt(s_3)`、`px(s_2)`、`bg(rgb(sidebar()))`（**RUI2：亮 `#f9f9f9` / 暗 `#0f0f0f`**）、`border_r_1 line_soft()`（亮 `#e4e8ec` / 暗 `#24282e`）。
- **宽度令牌**：`sidebar_w()` 首选 232、`sidebar_w_min()` 220、`sidebar_w_max()` 260、**`sidebar_collapsed_w()=56`**（32px 图标按钮 + 两侧 12px 留白；均 `sc()`，不随密度变）。`guards::sidebar_and_drawer_widths_follow_tokens` 遍历 密度 × 缩放 断言 `sidebar_w_min() <= sidebar_w() <= sidebar_w_max()`、scale=100 时 `sidebar_w() ∈ [220, 260]`、`drawer_w() > sidebar_w()`，并断言 `sidebar()` 亮 `0xf9f9f9` / 暗 `0x0f0f0f`，结尾复位 `set_density(Standard)` / `set_scale(100)` / `set_mode(Light)`。
- **结构（RUI2）**：**加密 / 解密为一级选项**（`nav_view_item(app, View::Encrypt|Decrypt, ic::LOCK|UNLOCK, ui.tab.encrypt|decrypt)`：与 `nav_item` 同款 `h(h_ctl()=32)`、`px(s_3)`、`icon_sm()`、`aria_selected(active)`，点击 `this.switch_view(v, cx)` 与菜单同源并回到工作区；**不再有「加解密」组标题 `nav_group_heading`、缩进子项 `nav_sub_item` 与分组导轨**，也不渲染 `ui.nav.work`）→ 1px `line_soft` 分隔 → **密钥库 / 审计 / 日志**三个常驻视图入口（`nav_item`，`Nav::{Vault,Audit,Log}`，图标 `ic::{KEY, CHECK_SHIELD, SCROLL_TEXT}`）→ 弹性空白 → 底部右下角 **`side-settings` 设置图标**（`ic::SETTINGS` → `Modal::Settings`）+ **`side-collapse` 收起/展开开关**（`CHEV_LEFT/CHEV_RIGHT`，`aria_label` 取 `ui.sidebar.collapse/expand`，点击 `LfemApp::toggle_sidebar`）。
- **折叠态（P3/RUI2）**：`sidebar_collapsed: bool` 持久化到 `appearance.json`（`Appearance.sidebar_collapsed`，`toggle_sidebar` 翻转即 `save_appearance`）；收起时全部五个一级入口（加密 / 解密 / 密钥库 / 审计 / 日志）只画**居中图标**（`justify_center().px(0)`，`aria_label` 保留完整名称供读屏），底部两按钮改竖排居中。Shift+F10 右键菜单锚点随实际侧栏宽度走（`sidebar_collapsed_w()/sidebar_w() + 48`）。
- **`nav_item(app, n, glyph, key, active, cx)`**：`id=format!("nav-{key}")`、`role(Button)`、`aria_label(label)`、`.tab_index(0)`、`.occlude()`、`.on_click(cx.listener(move |this, …| this.nav_to(n, w, cx)))`；`h(h_ctl()=32)`、`px(s_3)`、`r_md()`、`fs_sm()`、`lh_sm()`；
  - **选中态常显**（不依赖 hover）：`bg(primary_soft())` 浅靛底 + 左侧 `absolute().left(0).top(7).bottom(7).w(2)` 的 `primary()` 2px 指示条（`rounded_full`）+ `primary()` 图标 + `text()` `SEMIBOLD` 字；
  - 未选：`neutral()` 字 `MEDIUM` + `muted()` 图标，`hover` 切 `hover()` 底 + `text()` 字；按下 `opacity(0.8)`；`focus_visible` 切 `hover()` 底 + `ring()`。
- **与主面板同步（P3，`app.rs`）**：`nav_to(Nav::Vault|Audit|Log)` 分别调 `open_vault / open_audit / open_log`（签名只收 `cx`，与菜单动作共用同一套加载 / 刷新逻辑），末尾统一走 **`goto_page(n, cx)`**：收菜单 / 右键 / 幽灵、`menu_focus=None`、若有 modal 则 `set_modal(None)`、`nav=n`、`need_root_focus=true`。`switch_view` 同样回工作区（`nav=Nav::Work`）并归零轻闪世代。**`set_modal(None)` 不再复位 `nav`**（三个视图不是弹窗）；引导显示期间 `nav_to` 直接返回不响应。
- 侧栏选中态的**底色 + 指示条 + 图标 + 字重**四重暗示，不靠单一颜色；守卫 `selected_states_do_not_use_primary_fill` 只管 `SegItem` / 页签，不限制侧栏浅靛底。P1 实机（`p1_light_100.png`）：侧栏底 `#ffffff`、右边 1px `#e4e8ec`（物理 x=358），选中项 `primary_soft #eef2fd`，2px 指示条 `#1f4bd0`。**P3 子项 / 折叠 / 设置入口待实机复核**。

### 3.18 主任务区：方向标题 / 渐进披露参数卡 / 结果抽屉

**方向标题（`render_header`，P3 起方向分段移除）**：方向切换在左侧栏一级选项（加密 / 解密，`nav_view_item` → `switch_view`，与菜单同源）；页签条左侧只留**当前方向标题**（`type_card_heading()=15 SEMIBOLD text()`，`ui.tab.encrypt/decrypt`）+ 队列胶囊；右侧只有在 `total > 0` 时才显示 `btn-add-files`（`BtnKind::Normal`），紧跟 `btn-start`（`BtnKind::Action`，运行中换成 `btn-cancel-task` `BtnKind::Danger`）。空队列时右侧只剩「开始加密」一枚——`btn-empty-add` 由空态卡片承担（Normal）。队列胶囊恒 `Tone::Neutral` + 前置 6px 墨点（`selected > 0` 时墨点 `text()`，否则 `line()`）。

**参数卡（`render_params` + `params_encrypt / params_decrypt`）**：`mx(20) mb(20) px(18) py(14) rounded(r_md()) border_2() line_soft() bg(surface()) gap(s_3())`（RUI2 主界面外框 1px → 2px），`max_h(PARAMS_MAX_H=320)` 卡内滚动。
- **渐进披露（`params_encrypt`）**：基本区（`rfind("if app.adv_open {")` 之前）只含——
  - 行 1：`加密方式`（`label_with_dot` + `seg_track` 3 项 口令 / 公钥 / 混合，`seg-mode-{i}`）+ `加密格式`（`label_with_dot` + `seg_track` 2 项 LFEM 容器 / OpenPGP，`seg-main-fmt-{i}`，走 `set_format` 联动）+ 弹性空白 + 折叠链接 `link("lnk-adv", app.adv_open ? ui.adv.close「收起高级」 : ui.adv.open「高级选项…」, false).on_click(cx.listener(LfemApp::toggle_adv))`；
  - 行 2：按方式显示 `口令`（`param_field` 200 宽 + `q-pass` `?`）与 `确认口令`（180 宽，`dot = None`，不再重复挂 `?`）+ 若 `uses_keys()` 则 `收件人公钥` 行（`label_with_dot` + 输入 + `btn-pick-recips`「选择…」`Ghost` 小按钮 + 提示）；`混合` 方式时收件人单独一行；
  - 末尾一行 `icon(ic::INFO, 11, faint())` + `fs_xs() muted()` 的 hint（按 格式 × 方式 取 `ui.hint.enc.*`）。
- **高级折叠区（`if app.adv_open {`）**：`pt(s_2) border_t_1 line_soft()` + `adv_label(ui.adv.advanced)`（10px SEMIBOLD muted 微标签）+ `对称算法`（`seg-alg-{i}` AES-256/192/128，Container 用 `T_AES_GCM` / OpenPGP 用 `T_PGP_SYM`）；随后按 `app.enc_format` 二选一：
  - **LFEM 容器**（`if app.enc_format == EncFormat::Container {`）：`KDF 档位`（`seg-kdf-{i}` default/fast/paranoid/compat）+ `分块大小`（`seg-chunk-{i}` 64 KB / 256 KB / 1 MB / 4 MB）+ `switch_row("adv-compress", "adv-compress", ui.settings.compress, app.compress)`（开关整行可点，`on_click` 直接取反；P2 起无「只动刚点的开关」压暗）+ `help_dot("q-compress", T_COMPRESS)` + `tip(ui.settings.container_tip)`；
  - **OpenPGP**（`else {`）：只有 `switch_row("adv-armor", …)` + `help_dot("q-armor")` 与 `switch_row("adv-pgpzip", …)` + `help_dot("q-pgpzip")` + `tip(ui.settings.pgp_tip)`——**KDF / 分块 / deflate 压缩这些 LFEM 专有参数在 OpenPGP 下整组隐藏**（渐进披露按格式过滤，不是整块静默灰显）。
  - 守卫 `advanced_params_are_disclosed_by_default` 用 `rfind` + `braces_balanced_from`（花括号配平）切出基本区 / 高级区 / Container 分支 / else 分支四个片段逐一断言上述归属；同时断言 `render_topbar` 无 `top-log`、`views.rs` 无 `modal_result`。
- **高级折叠开关**是链接语义（`link()` 12px MEDIUM 主色文字、无底无边、hover `primary_soft` + `primary_dark`），**不占 `Action` 名额**；`app.adv_open` 是普通 `bool`（默认 `false`），不持久化。
- **解密页（`params_decrypt`）** 无高级折叠：`口令 / 私钥口令`（220 + `q-decpass`）+ `私钥文件`（`label_with_dot` + 输入 + `btn-pick-deckey`「选择…」Ghost + `q-dec-auto` `?` + 自动识别提示）+ info hint 行。

### 3.19 结果抽屉（P1 结果就地呈现：`render_drawer / drawer_panel`）

- **数据与状态**（`app.rs`）：`ResultDrawer { title: String, text: String }`；字段 `drawer: Option<ResultDrawer>` + `leaving_drawer: Option<Leaving<ResultDrawer>>`；`show_result(title, text, cx)` 展开（同时 `leaving_drawer = None`，再次展开替换旧内容并重新入场）；`snapshot_drawer()` 收起并进入 `Leaving` 幽灵；`close_drawer` 是右上 × 的回调；`on_escape` 的逐层顺序为 **引导 → 名词解释 → 弹窗 → 结果抽屉 → 下拉菜单**。旧的 `Modal::Result` 枚举变体与 `views::modal_result` 已删除（批处理结果 / 工具运行结果 / 「开始加密」校验失败等一律走这里）。
- **渲染**：`render_drawer` 在 `main.child(render_file_pane(…))` 之后作为主任务区最后一个 `flex_none` 子节点（**在队列下方**，不跨侧栏、不盖住队列），外层 `flex().flex_none().justify_center().mx(s_6()).mb(s_5())`；入场 `motion::panel_in("drawer-panel", panel, motion_rise())`（淡入 + 上浮 3px），离场 `ghost.wrap_still("drawer-ghost", panel)`（90ms 淡出 + `occlude()`）。
- **面板 `drawer_panel`**：`id="result-drawer"`、`.occlude()`、`w_full()`、**`.max_w(px(drawer_w()))`（= `sc(760.)`，随缩放走；窗口变窄时跟随主任务区自动收窄，不溢出）**、`gap(s_3())`、`p(s_4())`、`rounded(popover_radius())`、`border_1 popover_border()`、`bg(popover_bg())`、`shadow(elev_surface())`——与下拉菜单共用**同一组 popover surface 令牌**（守卫 `popovers_share_surface_tokens`）。
  - 头部：`icon(ic::PAGE_LIST, icon_sm(), primary())` + `#drawer-title`（`role(Heading) + aria_level(2)`、`type_card_heading()=15 SEMIBOLD text()`）+ `#drawer-x`（28×28、`r_sm()`、`icon(ic::CANCEL, 14, muted())`、`role(Button)`、`aria_label(ui.common.close)`、`tab_index(0)`、hover `hover()` 底）；
  - 输出：深色 `LOG_*` 面板 `r_md()` + `log_border()` + `log_bg()`，标题条 `log_head()` + `border_b_1 log_border()` + `icon(ic::PAGE_LIST, 11, log_title())` + `fs_xs SEMIBOLD log_title()`（`ui.result.output`）；正文 `#drawer-output` `id`、`p(s_3())`、`max_h(168)`、`overflow_y_scroll()`、`MONO_FONT` + `fs_xs()` + `log_text()` + 行高 20（`lines(text)` 逐行拆 div）；
  - 底栏：`foot_hint(ui.result.foot「同时记入「查看 → 日志」」)` + `btn_icon("res-copy", ic::COPY, ui.common.copy「复制」, BtnKind::Normal)`（写剪贴板 + `push_log(Level::Info, ui.result.copied)`）。
- 抽屉**没有 `Action` 按钮**（复制是 `Normal`），保证同屏唯一强色仍是页签条的「开始加密 / 开始解密」。实机 `p1_drawer.png`：面板白底、边框 `#d2d8de`（物理 x=410 / 1549，宽≈1140 物理 ≈ 760 逻辑，`drawer_w()` 生效）、深色输出面板 `#1d2637 / #131a26`（物理 y=864–979）；Esc 关闭后 `p1_drawer_closed.png` 恢复空态。

### 3.20 主面板常驻视图（P3 去弹窗化：`page_vault / page_audit / page_log`）

- **分派**：`Render` 的主内容面板按 `self.nav` 分派——`Nav::Work` → `render_header + render_params + render_file_pane`；`Nav::Vault/Audit/Log` → `crate::views::page_vault/page_audit/page_log(self, cx)`（`pub(crate)`）。结果抽屉 `render_drawer` 在所有视图之后追加（就地展现，不盖队列）。
- **页壳**：`page_shell(head, body)` = `flex_1 min_h_0 mx(20) mb(12) r_lg() border_1 line_soft() bg(surface())` + `id="page-body"` 的 `overflow_y_scroll` 主体（`px20 pb16`）——与文件面板同一套容器语言，占满主面板剩余高度。
- **页头**：`page_head(glyph, title, sub, tools)` = 28×28 `primary_soft()` 图标块（15px `primary()` 图标）+ `Role::Heading` 标题（`type_card_heading()=15 SEMIBOLD`，`id="page-head-title"`）+ `fs_xs muted` 说明 + 右侧可选工具行。**原弹窗 footer 的动作按钮全部上移到页头 tools**：审计「刷新（Normal）+ 校验链（Action）」、日志「导出（Normal）+ 清空（Danger → `request_clear_log` 统一确认路径）」；密钥库无页头工具（解锁 / 锁定等在主体内）。
- **逻辑零丢失**：三个 `page_*` 由 `modal_vault/modal_audit/modal_log` 原样迁移（状态卡 / 解锁行 / `vault_error` 轻闪 / Wa 卡片 / 密钥列表 / 审计链校验 / 日志过滤与列表全部保留）；`do_audit_verify` 不再 `set_modal(None)`（结果直接落抽屉）；`Modal` 枚举只剩 `Settings/Keygen/KeyInspect/Tool/About/Confirm`。
- **守卫同步**：`each_surface_has_a_single_action_button` 的落点标记改 `fn page_vault` / `fn page_audit`；`passphrase_errors_flash_the_right_field_once` 改 `block_from(&v, "fn page_vault(")`；`destructive_actions_are_graded…` 的清空日志断言移到 `request_clear_log` 并补「`m_clear_log` 与 `page_log` 都复用统一确认入口」。

---

## 4. 排版与布局（Typography & Layout）

### 4.1 字体

| 角色 | 字体 | 说明 |
| --- | --- | --- |
| 界面 | `Microsoft YaHei UI` | Windows 自带，中英文覆盖 |
| 等宽 | `Consolas` | 日志、输出、指纹、哈希、快捷键 |
| 图标 | **Lucide 线性图标，内联 SVG 掩码**（无字体）；**P1 三档尺寸** `icon_sm()=16`（菜单 / 侧栏 / 按钮内小图标）/ `icon_md()=20`（控件内图标，已登记暂未用）/ `icon_lg()=24`（空状态 / 引导大图标） | 全部为 `icons.rs` 的 `ic` / `win_ic` 常量：路径取自 **Lucide**（`lucide-static` v1.96.0，**ISC License**，https://lucide.dev，可商用、需保留署名——署名写在「关于本程序 → 图标」）；`ic_svg!`（24×24、`stroke-width=2`、圆头圆角）/ `ic_svg_thin!`（1.8，窗口按钮用）；GPUI `Svg` 按 alpha 掩码着色，颜色必须显式 `text_color`；已彻底移除 `Segoe MDL2 Assets` 图标字体。加密 / 解密方向页签已去图标（纯文字 `tab_at`），图标只保留在顶栏 `top-help`（`BOOK_OPEN`）、侧栏四项（`FOLDER / KEY / CHECK_SHIELD / SCROLL_TEXT`）、空态（`FOLDER` + `ADD`）、引导（`LOCK` / `ACCEPT`）与按钮内 |

### 4.2 字阶（P1 统一为一套：22 · 15 · 13 · 12 · 10）

> P1 起按《整改 UI 建议》§4.3 把两套并行字阶收敛成**一套五档语义角色**（页面标题 22 · 区块标题 15 · 正文 13 · 辅助 12 · 微标签 10）；旧 `fs_md 16 / fs_lg 20 / type_dialog_title 18 / type_page_title 24 / type_card_heading 14 / type_body 14 / type_mono 13` 的重复档全部合并（`theme.rs` 里 `fs_md()` 现 = 15、`fs_lg()` 现 = 22，`type_*()` 全部指向这五档之一，旧名保留为别名，不再产生中间档）。字重差：`SEMIBOLD 600`（页面 / 区块标题与关键标签）/ `MEDIUM 500`（控件文字）/ `REGULAR 400`（正文与说明）。

| 令牌（函数） | 值（×缩放） | 行高 | 字重 | 用途 |
| --- | --- | --- | --- | --- |
| `type_page_title()` = `fs_lg()` | **22** | 26（页面标题）/ `+4`（空状态标题） | `SEMIBOLD` | 页面标题：单屏引导 `#guide-heading`、空状态标题、**弹窗居中标题**（`type_dialog_title()` 现同为 22，与页面标题同档，靠 `BOLD` 字重与居中区分）、窗口标题 |
| `type_card_heading()` = `fs_md()` | **15** | 20–22 | `SEMIBOLD` / `BOLD` | 区块标题、结果抽屉标题、顶栏菜单触发器与品牌 `LFEM`（`type_card_heading()`）、密钥库行标题等 |
| `type_body()` = `fs_sm()` | **13** | `lh_sm()=21`（正文约 1.6 倍） | `REGULAR / MEDIUM / SEMIBOLD` | 正文、按钮（标准）、页签、侧栏入口、文件名、输入框 |
| `type_caption()` = `fs_xs()` | **12** | `lh_xs()=18`（1.5 倍） | `REGULAR / MEDIUM / SEMIBOLD` | 辅助说明、标签、胶囊、表头、状态栏、弹窗副标题、hint 行、结果抽屉输出正文（等宽 `type_mono()`＝12） |
| `fs_2xs()` | **10** | 14–15 | `BOLD` / `SEMIBOLD` | **微标签**：`LOCAL` 徽章、`help_dot` 的 `?`、`kbd`、勾选 `✓`、高级折叠区分组标签 `adv_label`（`line_height 14`） |
| 等宽正文 | 12 | 20 | `REGULAR` | 日志 / 输出面板（`MONO_FONT`）；哈希 / 指纹 / 密钥 ID 同用等宽 |
| 排版角色 | `type_page_title() 22 · type_window_title() 22 · type_dialog_title() 22 · type_card_heading() 15 · type_body() 13 · type_caption() 12 · type_mono() 12` | — | — | 全部归并到上表五档；新界面优先用角色函数 |

- 字重常量 `theme::fw::{REGULAR 400, MEDIUM 500, SEMIBOLD 600, BOLD 700}`；GPUI 处直接写 `FontWeight::SEMIBOLD` 等，数值一致。
- 正文行高 ≥ 1.5 倍（`lh_sm()` 21/13 ≈ 1.6、`lh_xs()` 18/12 = 1.5、`lh_body()` 21）；页面标题行高 26/22 ≈ 1.18–1.3（收紧）。
- 字号随缩放走（`sc()`），不随密度变——密度的差异交给高度 / 间距。

### 4.3 间距（4px 基准，8 级；P1 起按「关系」分组）

`s_1() 4 · s_2() 8 · s_3() 12 · s_4() 16 · s_5() 20 · s_6() 24 · s_7() 32 · s_8() 48`
（函数值 = `基础值 × 缩放 × 密度系数`；密度 Compact 0.8 / Standard 1.0 / Comfortable 1.25）

- **按关系取档（P1）**：同一控件内部（图标 + 文字、标签 + 控件）`s_1()=4`（P1 新代码统一用 `s_1()`，旧代码有 5–6 的历史值）；紧密相关控件组（按钮组、分段轨道内）`s_2()=8`；同一内容组（一组表单字段、参数卡内行距、卡片内边距）`s_3()=12`–`s_4()=16`；不同组（参数卡 ↔ 文件队列、抽屉 ↔ 队列）`s_5()=20`–`s_6()=24`；主要区域边界（侧栏 ↔ 主任务区、页面左右留白）侧栏 `border_r_1` 1px 分隔 + 主区 `mx(s_6())=24` / 顶栏与参数卡 `px(20)` 留白。
- 常用：参数卡 `px18 py14 gap(s_3()=12)`、`mx20 mb20`（`render_params`）；文件面板 `mx20 mb12`、空态卡片 `pl48 pr40 py24`、内部 `px(s_6) py(s_6) gap(s_2())`；结果抽屉 `p(s_4())=16 gap(s_3())=12`，外层 `mx(s_6()) mb(s_5())`；单屏引导卡片头 `px(s_6) py(s_4)`、主体 `px(s_6) py(s_5) gap(s_4)`、底 `px(s_6) py(s_3)`；弹窗主体 `dialog_pad()=20` / `dialog_gap()=12`。
- 布局块间距：页面分区之间 12–20；卡片之间 8–12；列表行内 8。

### 4.4 圆角

**差异化分级（大容器圆角大、小控件与列表圆角小或直角，禁止全部圆角一致）**：
`r_none() 0`（直角：表头 / 行内分隔）· `r_tight() 2`（微件：勾选框、快捷键胶囊、菜单触发器、顶栏图标热区、**窗口按钮**）· `r_sm() 4`（小按钮、菜单项、`tip`、`check_item`、分段项、弹窗右上角关闭按钮、结果抽屉右上 ×、词条 chip）· `r_md() 6`（标准按钮、输入框、分段**轨道**、页签、行图标块、**P1 参数卡** `render_params`、空态图标块、抽屉内输出面板）· `r_lg() 10`（卡片、**下拉菜单面板 / 结果抽屉（`popover_radius()`）**、`inset_panel`、文件面板 `render_file_pane`、空态卡片、单屏引导示意区、弹窗 56×56 图标块）· `r_xl() 14`（**所有弹窗面板**、名词解释浮层面板、单屏引导卡片）· `r_pill() 999`（胶囊、进度条、开关轨道、圆形帮助点、侧栏 2px 指示条）· `rounded_full` 用于圆点 / 进度条。

> **弹窗圆角规范（2026-12-25）**：弹窗外层统一 `r_xl()`；**禁止给弹窗面板挂 `overflow_hidden`**（GPUI `ContentMask` 无圆角 → 直角裁出白色切角），四角靠「头部无底色 + 底栏白底（或 `rounded_b(r_xl)`）+ 边框在面板外层」保持完整。单屏引导卡片同样不挂 `overflow_hidden`，头 `rounded_t(r_xl())`、底 `rounded_b(r_xl())`。实机校验：关于 / 查看密钥 / 选项 / 单屏引导四角字符图均无白角溢出。
> 旧版空态 60×60 主色方块的一次性 `rounded(18.)` 已随 P1 空态重做移除（改为 40×40 `r_md()` 的 `action()` 方块）；当前**没有**任何专用裸圆角，全部走 `r_*()` 令牌。

**恒等式（Arke 的核心几何不变量）**：外角 − 内距 = 内角 → `segment_radius() = r_md() − seg_pad() = 6 − 2 = 4`；`guards::geometry_identity_holds` 断言。
`checkbox_radius()=3`、`kbd` 用 `checkbox_radius()`（原「局部圆角」一律收成令牌，`guards::font_sizes_and_radii_use_tokens` 守卫生效后不再允许裸数字）。

### 4.5 投影与层级（Elevation）

> **按需投影，减少阴影滥用。** 页面 / 卡片 / 列表 / 表头一律不投影，层级主要由「描边 + 底色差 + 留白」建立；
> 只有真正浮在内容之上的元素才给投影。P1 起 `views.rs` 里实际调用：`elev_3()` 2 处（弹窗面板 `panel_sized`、单屏引导卡片）、`elev_surface()` 2 处（下拉菜单面板 `render_menu_body`、结果抽屉 `drawer_panel`），`elev_menu()` 与 `elev_2()` 保留为兼容令牌；其余 55+ 处是 `ring()` 焦点环。

| 层级 | 令牌函数 | 规格（亮色，暗色在 `theme.rs` 有 `DK_*` 分支） | 实际用途 |
| --- | --- | --- | --- |
| 0 平面 | 无 | — | 页面底、卡片 / 参数卡 / 文件面板（`shadow_card()` 返回空，靠 `line_soft()` 描边 + 底色差）、侧栏、状态栏、表头、文件行 |
| 1 | `elev_1()` | 1 层极轻投影（blur 2） | 仅开关拇指等微型浮起件 |
| 2 | `elev_2()` | 硬边轮廓 + 短投影 | `shadow_pop()` 兼容转发；当前 `views.rs` 无直接调用点（引导卡片改用 `elev_3()`） |
| 3 浮层大件 | `elev_3()` | 深扩散投影 | 弹窗面板 `panel_sized`、单屏引导卡片（`views.rs` 2 处） |
| **表面浮层（P1）** | `elev_surface()` | 1px 轮廓 + 短投影（比 `elev_menu()` 更轻；亮 `0x0a0f1912` 轮廓 / `0x0a0f1926` 投影，暗 `0x000000cc` / `0x00000080`） | **统一 popover surface**：下拉菜单面板 `render_menu_body`、结果抽屉 `drawer_panel`（`views.rs` 2 处） |
| 菜单（兼容） | `elev_menu()` | 贴合锚点的短投影 | 保留令牌；HEAD 版 `views.rs` 由下拉菜单面板（`render_menu_body`）调用 1 处，P1 改 `elev_surface()` 后 `views.rs` 0 调用，`elev_menu()` 保留兼容 |
| 强调 | `elev_accent()` | **现返回空**（主按钮 / 页签改为纯色 + 深色硬描边，不再投影） | `shadow_accent()` 兼容转发 |
| 焦点环 | `focus_ring()`（`ring()` = 单元素 vec） | `0 0 0 2px` 文字色 inset（`(text()<<8)|0xb3`） | **全部控件** `focus_visible` 统一走它（亮暗自动切换） |
| 输入框光晕 | `input_focus_ring()` | 2px 外扩硬环（`input_focus_glow()`，低模糊） | `text_input` 聚焦态 |

> 兼容旧名：`shadow_card()`（返回空）、`shadow_pop()=elev_2()`、`shadow_accent()=elev_accent()`（空）、`shadow_focus()=vec![focus_ring()]`、`shadow_focus_ring()=vec![focus_ring()]`。
> 守卫：`src/guards.rs::shadows_are_built_from_elevation_tokens` 禁止 `theme.rs` 之外出现 `BoxShadow::new`；`popovers_share_surface_tokens` 要求 `render_menu_body` / `drawer_panel` 各含 `popover_bg() / popover_border() / popover_radius() / elev_surface()`。

层级顺序（自底向上）：页面内容（侧栏 | 主区：页签条 → 参数卡 → 文件面板 → 结果抽屉）→ 顶栏 → 菜单遮罩（`#menu-backdrop`，顶栏以下整窗，仅在菜单打开时）→ 下拉菜单 / 右键菜单 → 弹窗（遮罩 + 面板）→ 名词解释浮层 → 首次引导浮层。

### 4.6 窗口与断点

- 窗口初始 1060×760 逻辑像素居中，最小 920×640，可拉伸；150% 缩放对应 1590×1140 物理像素。无系统原生标题栏（`appears_transparent: true`，自绘 **32px 顶栏（`TOPBAR_H`，P3 由 40 降高）**承担标题栏 + 菜单栏）。
- **两栏骨架下的宽度预算**：侧栏展开 `sidebar_w()=232` 逻辑像素（`sc()` 后 125% 档 290、150% 档 348）、**收起 `sidebar_collapsed_w()=56`（P3，纯图标窄栏，状态持久化）**，主任务区吃掉剩余宽度（`flex_1 min_w(0)`）；主区内部页签条 / 参数卡 / 文件面板都 `mx(20)`，结果抽屉额外 `mx(s_6())` + `max_w(drawer_w()=760)`（窄窗时跟随主区收窄，不溢出）。**窗口最小 920×640 时**主区仍有 688 逻辑像素可用；实机 960×700 物理窗口（125% 档）下顶栏 5 菜单 + 右侧按钮、侧栏 4 项、参数卡两行、高级区 KDF/分块/压缩、空态卡片、状态栏全部可见、无溢出（`p1_narrow_125.png`）。
- **窗口拖拽只认顶栏（RUI3）**：见 §3.16 末尾——仅顶栏品牌块与顶栏中部空白条标 `WindowControlArea::Drag`（标题栏语义：按住左键拖动 / 双击最大化）；主界面不再有整窗拖拽层，任意位置左键点击 / 拖动不会移动窗口。主界面空白处点击正常命中根节点，菜单外部点击由 `#menu-backdrop` 遮罩收起并消费；弹窗 / 帮助 / 引导等顶层遮罩打开时同样不可拖。
- 主界面不横向滚动；弹窗主体内部滚动；文件队列区 `flex_1` 自适应，表头固定。
- 弹窗最大高度 = 窗口高度 × 90%（`max_h(gpui::relative(0.9))`），所有弹窗在内容区水平 + 垂直居中（实机居中偏差 ≤ 1 物理像素）。

### 4.7 产品词表（文案用词，2026-12-25 文案整改 P0）

入口与对象用名词，命令用动词，状态用形容词 / 短语；按钮写具体结果，不写「确认」「是」「确定吗」。
词表与 `crates/lfem-i18n` 词条同源维护：改词先改词条，再回写本表（守卫见 §7）。

| 对象（名词） | 命令（动词） | 状态（短语） |
| --- | --- | --- |
| 文件 / 文件队列 | 添加文件…（Ctrl+O）/ 移除 / 清空列表 | 待处理 / 处理中 / 已完成 / 失败 / 已取消 |
| 加密方式（口令 · 公钥 · 混合） | 开始加密 | 就绪 / 运行中（跑 N 项） |
| 加密格式（LFEM 容器 · OpenPGP） | 开始解密 | 已加密 / 已解密 |
| 加密选项（格式 / KDF / 分块 / 压缩） | 运行（工具） | 已校验 / 校验失败 |
| 口令（确认口令） | 解锁 / 创建（密钥库） | 已锁定 / 已解锁 |
| 收件人公钥 / 私钥文件 | 锁定 | 已选中 / 已新增 / 已轮换 / 已吊销 |
| 密钥（OpenPGP RSA · ECDH P-256） | 生成密钥 | 已注册 / 已绑定 / 已移除（硬件密钥） |
| 密钥库（主口令 · OS KEK · 硬件密钥） | 追加 OS KEK 封套 / 轮换所选 / 吊销所选 / 导出所选材料 | 空闲自动锁定 |
| 审计日志 / 审计链 | 校验整链 / 刷新 / 审计锚定 | 通过 / 有篡改 |
| 日志 | 导出日志 / 清空 | 信息 / 成功 / 警告 / 错误 |
| 名词解释（? 词条） | 打开目录 / 查看目录 | — |
| 快速上手（首次引导，1 屏） | 开始使用 / 跳过 | 首次启动自动显示 |
| 选项（设置） | — | 立即生效（外观持久化） |
| 关于 LFEM | — | — |

**写法规则**（`crates/lfem-i18n` 的 `ui_copy_stays_in_product_language` 守卫把下列禁忌钉在词条上）

1. **不写实现信息**：渲染后端、线程模型、`%APPDATA%` 之类的磁盘路径、内存上限、控制台窗口、是否已实现 ——
   这些都留在仓库 README 与「?」名词解释里（`help.*` 词条豁免，按需展开）。
2. **不用包装词**：「操作日志」→ **日志**；「批处理」→ 直接说「完成 N / M 项」；「欢迎使用」→ 说事实
   （「文件只留在这台电脑」）；「本地文件加密管理器」这类长产品名在界面里统一写 **LFEM**。
3. **不用礼貌填充**：「请先填写…」「请等待完成或先取消」「请核对…」→ 直接陈述事实或下一步
   （「需要口令」「两次口令不一致」「有任务在运行，等它结束或取消后再试」）。
4. **结果先行、异常才展开**：批处理结束只报「完成 N / M 项 · 用时」，失败或取消时才追加
   「（失败 N · 取消 M）」并逐项展开；结果弹窗在全部成功时只给一行汇总。
5. **第一人称自称用「这台电脑」**（不写「本机」「本进程」「本程序」）；文件选择器称「选择文件」，
   不写「系统文件对话框」。
6. **按钮说结果**：确认为动作本身（「清空」「解锁 / 创建」「移除硬件密钥」），不用「确认」「是」。
   当前桌面端无通用确认弹窗，破坏性动作（清空日志、吊销密钥、移除硬件密钥）直接执行并写日志 / 审计。

---

## 5. 动效系统（Motion）

> 实现：`src/motion.rs`（曲线、包装函数与**声明式槽位** `Slot / cue / select / breath_dot / looping`）+ `theme.rs` 的 `dur_*() / motion_*()` 函数。所有动效走 GPUI `with_animation`，
> 自动尊重 `cx.reduce_motion()`：一次性动画直接呈现终态（t=1.0），循环动画取 t=0.0 且不排帧。
> **P2 约束**：动画键与交互状态只写在 `motion.rs`（`Slot::new(槽位名, 状态)`），`views.rs / widgets.rs / app.rs` 不得直接出现 `with_animation(` 或 `AnimationExt`（守卫 `motion_is_declarative_and_views_do_not_scatter_animation_keys`）。

### 5.1 时长

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `dur_fast()` | 90ms | 微交互基准（`motion::select` 选中指示 / `Slot::cue` 一次性轻闪 / `anim_fast` 用）；hover / active 为即时切换，不走动画 |
| `dur_menu()` | 60ms | **菜单入场**（`anim_menu` / `menu_in`）：短到「不觉得等」，长到能看见淡入 |
| `dur_normal()` | 160ms | 标准进场：弹窗遮罩与面板、帮助浮层、单屏引导、结果抽屉（`panel_in` / `Slot::enter_rise` 用） |
| `dur_exit()` | 90ms | **离场**：`Leaving<T>` 幽灵淡出（`with_ttl` 默认值 = `dur_exit()`，比进场更快；心跳 120ms 内必到点回收） |
| `dur_slow()` | 380ms | 大块内容：页面级过渡（`anim_enter_slow`） |
| `dur_spin()` | 1200ms | 循环 / 加载类基准周期 |
| `anim_breath` | 1400ms | 状态点呼吸周期，`max_fps 30` |
| `bar_live` | 1600ms | 进度条流光扫过一次的周期 |

> **时长全部是函数**（`theme::dur_*()`），随亮暗/密度/缩放的语义走；`motion.rs` re-export 同名函数，调用方写 `dur_normal()` 即可。
> **有调用点的包装（P2 实核）**：`fade_in`（遮罩：`modal-scrim` / `guide-scrim` / `help-scrim`）、`dialog_in`（弹窗面板，**只淡入不位移**，走 `dur_normal()`）、`menu_in`（菜单，走 `dur_menu()` 只淡入）、`panel_in`（帮助面板 / 单屏引导卡片）、`Leaving::wrap / wrap_still`（离场幽灵）、`Slot::enter_rise`（结果抽屉 `drawer-panel:{n}`、侧栏参数 `params-enter:{view}`、帮助面板）、`Slot::cue`（口令框 `cue-field:{seq}`、密钥库主口令框 `cue-vault:{seq}`）、`motion::select`（分段 `seg-sel:…` / 页签选中指示层）、`motion::breath_dot`（状态栏 `sb-dot`，仅 busy）、`motion::looping`（`bar_live_a11y` 流光，widgets.rs）。
> **预留未用**：`anim_in / anim_enter_slow / enter_slide_x / fade_stagger / pulse / Slot::enter_fast / Slot::enter_slide_x / Slot::fade_in`、`anim_exit`、`spring_*` 以及 `motion_shadow_lift()`。
> **已删**（P2）：`mark_toggle / is_last_toggle / toggle_cue`（开关改即时切换，`Switch` 不再压暗 `0.85`）。

### 5.2 曲线（`motion::ease_*`）

| 曲线 | 公式 | 语义 | 使用场景 |
| --- | --- | --- | --- |
| `ease_out_cubic` | `1-(1-t)^3` | 起手快、落点稳 | 默认进场（`fade_in / menu_in` 及预留的 `anim_in / anim_fast`） |
| `ease_out_quint` | `1-(1-t)^5` | 更强的刹停感 | 弹窗面板 / 引导卡片（`panel_in / enter_rise`） |
| `ease_standard` | Material 标准出入（`t<0.5 ? 4t³ : 1-(-2t+2)³/2`） | 位置移动 | 需要对称出入的位移（预留） |
| `ease_in_quad` | `t²` | 加速退场 | 收起 / 退场（预留） |
| `ease_out_back` | `1 + 2.20158(t-1)³ + 1.20158(t-1)²`，实测过冲 5.30% | 轻微回弹 | 选中指示、徽标出现（克制使用，当前预留） |
| `ease_breath` | `sin²(πt)` | 0→1→0 平滑 | 呼吸循环 |
| `ease_linear` | `t` | 线性相位 | 循环位移（流光） |

### 5.3 位移量

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `motion_rise()` | `sc(3.)` | 轻上浮：名词解释面板、**结果抽屉 `drawer-panel:{n}`**（每次替换重播）、**侧栏参数 `params-enter:{view}`**（切加密 ↔ 解密重播）（淡入 + 上浮 3px） |
| `motion_slide()` | `sc(6.)` | 预留下拉滑入距离；`menu_in` 当前忽略该位移参数（菜单只淡入），调用处仍传 `motion_slide()` 保持签名 |
| `motion_page()` | `sc(18.)` | 单屏引导卡片 `panel_in("guide-card", card, motion_page())`（大块淡入 + 上浮 18px） |
| `motion_shadow_lift()` | `sc(8.)` | 保留字段，无调用点 |

> 以上均为函数（`theme::motion_*()`）；GPUI 0.3 无 `transform / scale`：位移一律用 `relative().top() / left()` 或 `absolute().left()`，缩放不实现，用透明度 + 位移 + 投影表达「浮起」。

### 5.4 动效清单与实现要点

| 场景 | 动效 | 实现 | 备注 |
| --- | --- | --- | --- |
| 弹窗进场 | 遮罩淡入 `fade_in("modal-scrim", …, dur_normal())` + 面板 **`dialog_in("panel-{key}", panel)`（160ms 只淡入、不位移）** | `views::render_modal → modal_layer` | 每个模态独立动画键；切换弹窗重播；对话框不位移（位移只给内容块，弹窗只淡入） |
| 弹窗离场 | **`Leaving<Modal>`**：状态立刻清空，旧 `Modal` 快照画 90ms 淡出幽灵（`wrap_still` + `occlude()`） | `app::set_modal` / `snapshot_modal`；`views::render_modal`；`on_tick` 到点回收 | 幽灵期间鼠标点不到（gpui 0.3 无 `inert`，用 `occlude()` 顶） |
| 下拉菜单进场 | **60ms 只淡入**（不位移） | `views::render_menu` 外层 `absolute().top(TOPBAR_H+4).left(anchor).occlude()`，内层 `motion::menu_in(id, dd, motion_slide())` | **坑**：`with_animation` 闭包里对 `absolute()` 元素调 `.relative().top()` 会改掉定位方式 → 必须「外层绝对定位负责锚点，内层只做相对位移」；`menu_in` 现忽略位移参数。**可打断**：`toggle_menu` 打开另一菜单时清 `leaving_menu`、`switch_view` 清 `open_menu/leaving_menu`（旧幽灵立即让位，不排队不叠加） |
| 下拉菜单离场 | **`Leaving<MenuId>`**：`wrap_still` 淡出 + `occlude()` | `app::toggle_menu / on_root_click / 菜单动作`；`views::render_open_menu` | 同上，90ms |
| 开关拨动 | **即时切换**（无动画：拇指 `left` 直接换位，不压暗；`Switch::thumb_x(on)` 纯函数） | `widgets::switch` / `switch_row` + 调用方 `on_click` 直接改状态 | P2 删掉 `mark_toggle / is_last_toggle / toggle_cue` 与 7 处 `mark_toggle` 调用（原「只动刚点的那个」压暗属多余装饰） |
| 分段 / 页签选中指示 | active 项的白色指示层短促淡入 `anim_fast()`（90ms） | `widgets::SegItem::build` / `tab_build`：`.relative()` + 绝对定位选中层 + `motion::select(&id, 1, true, fill)` | 只给 active 项挂（未选项原样返回）；键 = `seg-sel:{group}:{value}`（换选项重播一次） |
| 口令错误轻闪 | `cue()`：透明度 `1 → 0.65 → 1`（半程正弦下探，90ms 一次性） | `views::param_field` 的 `Slot::new("cue-field", cue_seq).cue(boxed)`（`pass_cue / pass2_cue / dec_cue` 三个世代号，只在 `seq != 0` 时挂）；`page_vault` 的 `Slot::new("cue-vault", app.vault_fail_seq).cue(pass_box)` | 世代号只在对应失败时递增（空口令 → `pass_cue`；两次不一致 → `pass2_cue`；解密 `Code::Crypto|Auth|Key` → `dec_cue`；密钥库 `Code::Auth` → `vault_fail_seq`）；`switch_view` 归零三个 cue、`open_vault / vault_lock / vault_reload / 解锁成功` 清零 `vault_fail_seq`（切页签 / 重开不重播旧闪）；失败原因同时写到结果抽屉（`show_result`）、文件行 `message`、密钥库解锁行下方错误行 |
| 单屏引导 | 遮罩 `fade_in("guide-scrim", SCRIM_STRONG, dur_normal())` + 卡片 `panel_in("guide-card", card, motion_page())` | `views::render_guide` | P1 起单屏（`GUIDE_STEPS = 1`），固定动画键 `guide-card`，不再按步号重播 |
| 结果抽屉 | 入场 `Slot::new("drawer-panel", app.drawer_seq).enter_rise(panel, motion_rise())`（160ms 淡入 + 上浮 3px）；离场 `Leaving<ResultDrawer>` 的 `ghost.wrap_still("drawer-ghost", panel)`（90ms 淡出 + `occlude()`） | `views::render_drawer`；`app::show_result` 每次 `drawer_seq += 1`、`snapshot_drawer / close_drawer`；`on_escape` 第 4 层 | P1 新增；**P2 改声明式槽位**：再展开替换旧内容 → 世代号变 → 重播入场（旧键动画随旧键卸载，不叠加） |
| 侧栏参数切换 | 切「加密 ↔ 解密」时参数主体淡入 + 上浮 3px | `views::render_params`：`Slot::new("params-enter", view_key).enter_rise(body, motion_rise())`，`view_key = "encrypt" | "decrypt"` | 键随视图变 → 切页签重播一次；同视图内重绘不重播 |
| 名词解释浮层 | 遮罩 `fade_in("help-scrim", …, dur_normal())` + 面板 `panel_in("help-panel-{i|index}", panel, motion_rise())` | `views::render_help` | 单条词条 `help-panel-{i}` 与目录 `help-panel-index` 各有键；面板上浮 3px |
| 运行中状态点 | 透明度 `0.45 + 0.55·t`（`sin²(πt)` 呼吸），`anim_breath()`（1400ms，30fps） | `views::render_statusbar`：`if busy { motion::breath_dot("sb-dot", dot_el) } else { dot_el }` | **仅 `busy` 分支挂载**（就绪为静态 `SUCCESS` 点；`reduce_motion` 下静止在 0.45 且不排帧） |
| 运行中进度条 | 填充段内 22px 柔光胶囊 `rgba(255,255,255,.30)` 从 `-24` 到 `236` 循环扫过 | `widgets::bar_live / bar_live_a11y` → `motion::looping(id, anim_loop(BAR_LIVE_PERIOD_MS), …)` | 仅 `ItemStatus::Running` 用 `bar_live_a11y`，其余用静态 `bar_a11y` |
| 节庆/强调 | 不实现 | — | 克制原则 |

**动效原则（评审用）**：
1. 动效只服务于「状态变化可感知」，不服务于装饰；单次进场 ≤ 380ms（常规 160ms、菜单 60ms、离场 90ms）。
2. 同类型元素用同一曲线与同一时长档（弹窗/浮层统一 `panel_in`，菜单统一 `menu_in`，循环统一 `anim_loop / anim_breath`）。
3. 只动 `opacity` 与 `left/top`，不做每帧重排（`relative()` 位移不参与布局流）。
4. 高频循环限制帧率（`with_max_fps(30)`）或加大周期（1600ms），避免持续占 GPU。
5. 一切动效必须经 `with_animation` 挂载（自动处理 `reduce_motion`），禁止自行起定时器改状态来制造动画。
6. 动效键必须稳定且在生命周期内唯一；列表行用业务 id 拼键（`live-{id}`、`help-panel-{key}`）。
7. **声明式**：动画键与交互状态绑定在 `motion.rs`（`Slot::new(槽位名, 状态)` / `cue` / `select` / `breath_dot` / `looping`），视图层不散落 `with_animation` 字符串键（`AnimationExt` 只在 `motion.rs` 导入）。
8. **可打断**：连续点击不同菜单 / 页签 / 结果替换时，旧离场幽灵立即被丢弃（`leaving_menu = None` / `leaving_drawer = None`），新入场直接接手，不排队、不叠加遮罩；`Leaving<T>` 仍保留 90ms 离场与 `occlude()`。

---

## 6. 可访问性（Accessibility，WCAG 2.1 AA）

### 6.1 对比度实测表（WCAG 2.1 相对亮度公式，Python 计算）

| 前景 / 背景 | 对比度 | 等级 | 用途 |
| --- | --- | --- | --- |
| `TEXT #161b21` / `SURFACE #ffffff` | 17.31 | AAA | 标题 / 主信息（页面底也是白，数值相同） |
| `NEUTRAL #3d454f` / `SURFACE` | 9.71 | AAA | 正文 / 标签 |
| `NEUTRAL` / `SURFACE2 #f7f8f9` | 9.13 | AAA | 表头、底栏文字 |
| `MUTED #56606c` / `SURFACE` | 6.39 | AA | 辅助说明 |
| `MUTED` / `SURFACE2` | 6.01 | AA | 状态栏、底栏说明 |
| `MUTED` / `SURFACE3 #e1e5e9` | 5.05 | AA | 弱底上的说明 |
| `PLACEHOLDER #626c78` / `SURFACE` | 5.34 | AA | 占位符 |
| `FAINT #8a939e` / `SURFACE` | 3.11 | 仅装饰 | 图标 / 分隔 / 序号（不承载信息） |
| `PRIMARY #1f4bd0` / `SURFACE` | 7.06 | AAA | 链接、主色文字 |
| `PRIMARY` / `PRIMARY_SOFT #eef2fd` | 6.30 | AA | 菜单 hover、主色浅底文字 |
| `PRIMARY_DARK #173aa8` / `SURFACE` | 9.51 | AAA | 主色悬停文字 |
| 白 / `ACTION #272e36` | 13.72 | AAA | **主执行按钮**（`BtnKind::Action`，去蓝化后主按钮不再用 PRIMARY 铺底；暗色为 `DK_GROUND` on `DK_INK #e8ebef` = 15.43） |
| 白 / `ACTION_HOVER #161b21` | 17.31 | AAA | 主执行按钮悬停（暗色 `DK_GROUND` on `#d8dee6` = 13.63） |
| `TEXT` / `PAPER_WARM #f7f5f1` | 15.90 | AAA | 暖纸面（空态卡 / 引导头部）标题正文 |
| `NEUTRAL` / `PAPER_WARM` | 8.92 | AAA | 暖纸面上的标签 |
| `MUTED` / `PAPER_WARM` | 5.87 | AA | 暖纸面上的辅助说明 |
| `TEXT` / `PRIMARY_SOFT #eef2fd` | 15.46 | AAA | 侧栏选中项文字（选中态 = 浅靛底 + 2px PRIMARY 指示条 + 深墨字） |
| 白 / `ERROR #c0271a` | 5.92 | AA | 危险按钮 |
| 白 / `TOPBAR_CLOSE #c42b1e` | 5.66 | AA | 关闭按钮悬停 |
| `SUCCESS #0a6b3d` / `SURFACE` | 6.60 | AA | 成功文字 / 图标 |
| `SUCCESS` / `SUCCESS_SOFT #e4f5ec` | 5.83 | AA | 成功胶囊 |
| `SUCCESS_DARK #08542f` / `SUCCESS_SOFT` | 8.01 | AAA | 成功胶囊深字 |
| `WARN #8f4a00` / `SURFACE` | 6.67 | AA | 警告文字 |
| `WARN` / `WARN_SOFT #fdf1e0` | 5.98 | AA | 警告胶囊 |
| `WARN_DARK #743c00` / `WARN_SOFT` | 7.88 | AAA | 警告胶囊深字 |
| `ERROR #c0271a` / `SURFACE` | 5.92 | AA | 错误文字 |
| `ERROR` / `ERROR_SOFT #fbebe9` | 5.12 | AA | 错误胶囊 |
| `ERROR_DARK #9c1f14` / `ERROR_SOFT` | 6.93 | AA | 错误胶囊深字 |
| `ACCENT #b03a0a` / `SURFACE` | 6.08 | AA | 焦橙强调文字 |
| `ACCENT` / `ACCENT_SOFT #fbeee4` | 5.34 | AA | 焦橙图标块 |
| `TOPBAR_FG #1a1f25` / `TOPBAR` | 16.58 | AAA | 顶栏菜单 |
| `TOPBAR_FG` / `TOPBAR_HOVER #e3e7ec` | 13.35 | AAA | 菜单悬停 |
| `TOPBAR_FG` / `TOPBAR_OPEN #d6dce3` | 12.00 | AAA | 菜单展开 |
| `LOG_TEXT #dfe7f5` / `LOG_BG #0d1526` | 14.65 | AAA | 日志正文 |
| `LOG_TITLE #8ea2c8` / `LOG_HEAD #121c31` | 6.59 | AA | 日志标题 |
| `LOG_DIM #7f8ea8` / `LOG_BG` | 5.50 | AA | 日志弱化信息 |
| `LOG_OK_TEXT #9fe8c2` / `LOG_BG` | 12.84 | AAA | 成功日志文本 |
| `LOG_WARN_TEXT #ffd28a` / `LOG_BG` | 12.88 | AAA | 警告日志文本 |
| `LOG_ERR_TEXT #ffb3ac` / `LOG_BG` | 10.67 | AAA | 错误日志文本 |
| `LOG_INFO_TEXT #c7d3e8` / `LOG_BG` | 12.07 | AAA | 信息日志文本 |
| `LOG_OK #3ecf8e` / `LOG_BG` | 9.13 | AAA | 成功级别标记 |
| `LOG_WARN #f5a623` / `LOG_BG` | 8.99 | AAA | 警告级别标记 |
| `LOG_ERR #f97066` / `LOG_BG` | 6.54 | AA | 错误级别标记 |
| `LOG_TS #64748b` / `LOG_BG` | 3.83 | UI 图形 | 时间戳（装饰性弱化，可选读） |
| `PRIMARY` / `LINE_STRONG #b4bcc5` | 3.68 | UI 图形 ≥ 3:1 | 输入框聚焦描边与边框的区分 |
| `DK_INK #e8ebef` / `DK_SURFACE #191c20` | 14.30 | AAA | 暗色一级文字 |
| `DK_NEUTRAL #c7ced6` / `DK_SURFACE` | 10.77 | AAA | 暗色二级文字 |
| `DK_MUTED #9aa4af` / `DK_SURFACE` | 6.76 | AA | 暗色辅助说明 |
| `DK_INK` / `DK_WARM #1e1c19` | 14.22 | AAA | 暗色暖纸面标题正文 |
| `DK_NEUTRAL` / `DK_WARM` | 10.71 | AAA | 暗色暖纸面标签 |
| `DK_MUTED` / `DK_WARM` | 6.72 | AA | 暗色暖纸面辅助说明 |
| `DK_SIGNAL #5b86f5` / `DK_SURFACE` | 5.03 | AA | 暗色主色文字 / 链接（亮色同一语义为 7.06） |
| `DK_INK` / `DK_SIGNAL_SOFT #1a2440` | 12.82 | AAA | 暗色侧栏选中项文字 |
| `DK_INK` / `DK_GROUND #121417`（侧栏底） | 15.43 | AAA | 暗色侧栏一级文字 |
| `DK_SIGNAL` / `DK_SIGNAL_SOFT` | 4.51 | AA | 暗色侧栏选中图标（贴近阈值，仍 ≥ 4.5） |

**结论**：亮暗两套下全部信息文字 ≥ 5.0:1（AA），主要文字 ≥ 9.1:1（AAA）；`FAINT` 与 `LOG_TS` 仅用于装饰性图形，不承载唯一信息。**暖纸面 `paper_warm()`** 是 P1 新增的唯一非白/非灰底：亮色 `#f7f5f1` 上 `TEXT / NEUTRAL / MUTED` = 15.90 / 8.92 / 5.87，暗色 `#1e1c19` 上 `DK_INK / DK_NEUTRAL / DK_MUTED` = 14.22 / 10.71 / 6.72，全部 ≥ 4.5:1（守卫 `warm_paper_meets_contrast_in_both_modes`）。（数值为 2026-12-25 灰阶色板重算结果。）

### 6.2 语义与读屏（accesskit）

> **gpui 0.3 的硬性前提**（`element.rs:436-478` / `div.rs:2006-2012`）：一个元素要进入无障碍树，必须
> ① 有 `.id(...)`（`global_id`）**且** ② 显式 `.role(...)` 且角色不是 `Role::GenericContainer`（`GenericContainer` 被过滤）。
> 没有 `id` 或没有 `role` 的节点完全不进树。下表「代码现状」逐项在 `widgets.rs / views.rs / text_input.rs` 中核对；
> 缺口列在 §6.3 末尾。

| 元素 | role | aria / 辅助属性 | 位置 |
| --- | --- | --- | --- |
| 按钮（四类）/ 图标按钮 / 链接 | `Role::Button` | `aria_label(文案)` + `tab_index(0)` | `widgets::Btn::build` / `IconBtn::build` / `link` |
| 复选项 | `Role::CheckBox` | `aria_label(文案)` + `aria_toggled(bool\|Mixed)` + `accessibility_id(id)` + `tab_index(0)` | `widgets::check_item_state` |
| 开关行 | `Role::CheckBox` | `aria_label(文案)` + `aria_toggled(bool)` + `tab_index(0)` | `widgets::switch_row` |
| 文件行复选框 / 表头全选 | `Role::CheckBox` | `aria_label("选择 X"/"取消选择 X"、"全选"/"取消全选")` + `aria_toggled(bool)`；行内勾选框挂显式焦点句柄 `tab_stop(true)`，`chk-all` 走 `tab_index(0)` | `views::file_row` / `render_file_pane` |
| 分段项 | `Role::RadioButton` | `aria_label(选项文字)` + `aria_selected(bool)` + **`aria_position_in_set(pos)` / `aria_size_of_set(size)`**（`seg_item_at` 写）+ `tab_index(0)` | `widgets::SegItem::build` / `seg_item_at` |
| 页签 | `Role::Tab` | `aria_label(文字)` + `aria_selected(bool)` + **集合位置与总数**（`tab_at` / `tab_icon_at` 写）+ `tab_index(0)` | `widgets::tab_build` |
| 顶栏菜单触发器 | `Role::Menu` | `aria_label(名称)` + `aria_expanded(open)` + `tab_index(0)` | `views::render_topbar` |
| 顶栏图标按钮（仅帮助，P1：`top-log` 已移除） | `Role::Button` | `aria_label` + `aria_description("打开名词解释目录")` + `tab_index(0)` | `views::render_topbar` |
| 左侧栏入口（P1：`nav-*` 4 项） | `Role::Button` | `aria_label(入口名)` + `tab_index(0)` + `occlude()`；选中项 `primary_soft()` 底 + 2px `primary()` 指示条 + `primary()` 图标 + `text()` SEMIBOLD | `views::render_sidebar / nav_item` |
| 结果抽屉（P1） | `#result-drawer` 容器；`#drawer-title` `Role::Heading` + `aria_level(2)`；`#drawer-x` `Role::Button` + `aria_label(关闭)` + `tab_index(0)` | 复制按钮 `res-copy` 走 `IconBtn`（`Role::Button` + `aria_label`） | `views::render_drawer / drawer_panel` |
| 下拉菜单面板 | `Role::Menu` | `aria_label("菜单")` + `id="menu-panel-{anchor}"` | `views::render_menu_body` |
| 菜单项 | `Role::MenuItem` | `aria_label(菜单文字)` + `aria_keyshortcuts(快捷键)`（有快捷键时）+ `tab_index(0)` | `widgets::MenuRow::build` |
| 文件行 | `Role::Row` | `aria_label("文件名，状态，百分比")` + `aria_description(详情)` + `aria_selected(bool)` + `aria_position_in_set(ix+1)` + `aria_size_of_set(total)` | `views::file_row` |
| 文件队列列表 | `Role::List` | `aria_label("文件队列，共 N 项")` + `track_scroll(&app.file_scroll)` | `views::render_file_pane` |
| 密钥库行 | `Role::Row` | `aria_label("密钥 id 名称 状态")` + `aria_description("类型 … · 更新 …")` + `aria_selected(bool)` + 集合位置 + `track_focus(&key_handles[ki])` | `views::page_vault` |
| 审计 / 操作日志列表 | `Role::List` + 行 `Role::Row` | 容器 `aria_label("审计记录，共 N 条" / "操作日志，显示 N 条")`；行 `aria_label` 合并「序号/时间/事件/操作者/详情」或「时间/级别/文本」+ 集合位置 | `views::page_audit` / `page_log` |
| 弹窗面板 | `Role::Dialog` | `aria_label(标题)` + `aria_description(副标题)`，`id="dialog-{标题}-{副标题}"`，`track_focus(&app.modal_focus)` | `views::panel_sized` / `modal_panel_for` |
| 弹窗关闭按钮 | `Role::Button` | `aria_label("关闭弹窗")` + `tab_index(0)` | `views::modal_head` |
| 区块标题 | `Role::Heading` | `aria_label(标题)` + `aria_level(level)`（设置弹窗「外观」`sec-appearance`、单屏引导 `#guide-heading`、结果抽屉 `#drawer-title`） | `widgets::section_heading` / `views::render_guide` / `views::drawer_panel` |
| 进度条 | `Role::ProgressIndicator` | `aria_label("{文件名} 进度")` + `aria_numeric_value(0–100)` + `aria_min_numeric_value(0)` + `aria_max_numeric_value(100)` | `widgets::bar_a11y` / `bar_live_a11y`（`views::file_row`） |
| 输入框 | `Role::PasswordInput`（`masked`）/ `Role::TextInput` | `aria_label` 与 `aria_placeholder` 均取占位提示文案；`id=("text-input", entity_id)`；`key_context("TextInput")`；`track_focus(&handle)`，句柄 `tab_stop(true)` | `text_input::TextInput::render` / `new` |
| 名词解释词条 chip | `Role::Button` | `aria_label(词条名)` + 集合位置 + `tab_index(0)`；容器 `term-chips` 为 `Role::List` | `views::render_help` |
| 帮助点 `?` | `Role::Button` | `aria_label("查看名词解释：{词条标题}")` + `tab_index(0)` | `widgets::help_dot` |
| 装饰图标 | 无独立节点 | 由所在控件提供 `aria_label`；GPUI 0.3 `Div` 未暴露 `aria_hidden` | `widgets::icon` |

**未实现（如实记录，属于 GPUI 0.3 / accesskit 0.24 的能力边界）**：
- `aria_invalid`（输入框校验失败不向读屏播报）—— gpui 0.3 的 `AriaProperties` / `Div` 无此写入方法；
- `aria_modal`（`Role::Dialog` 的模态标记）—— gpui 0.3 未暴露 `aria_modal`；**焦点陷阱已在应用层实现**（见 §6.3，不再缺）；
- `aria_hidden`（纯装饰图标 / 装饰性图形从无障碍树隐藏）—— gpui 0.3 未暴露，改为「装饰图形不写 id/role，天然不进树」。

### 6.3 焦点与键盘

**一、Tab 序列（P1-8）**

- **两种进 Tab 序列的方式**：
  1. 可点控件工厂统一 `.tab_index(0)`（`widgets.rs` 的 `Btn::build / IconBtn::build / link / switch_row / check_item_state / SegItem::build / tab_build / win_button / help_dot / MenuRow::build`，以及 `views.rs` 里手写的 `modal-x`、菜单触发器、`top-help`、侧栏 `nav-*`、文件行勾选框、`chk-all`、词条 chip）—— gpui 在 `request_layout` 时由 element-state 生成句柄并写入 `tracked_focus_handle`，该节点因此既进 Tab 序列、也满足内建 Enter/Space 激活的 `is_focused` 前提；
  2. 需要**跨帧稳定句柄**的控件（`TextInput`、文件行勾选框 `chk-{id}`、密钥库行 `vk-{id}`）用显式 **`cx.focus_handle().tab_stop(true)`** + `.track_focus(&handle)`。`LfemApp::row_focus: RefCell<Vec<FocusHandle>>` 与 `vault_row_focus: RefCell<Vec<FocusHandle>>` 按下标复用句柄（首次按需创建，`tab_stop(true)`）。
  - 只写 `.track_focus(&h)` 而不给句柄 `tab_stop(true)` 时，gpui 不会把它当停靠点（Tab 会跳过它）；`track_focus(&self.modal_focus / help_focus / guide_focus)` 这几个**层容器**就是刻意不设 `tab_stop(true)` 的（只作 `contains_focused` 判定边界，不多占一个 Tab 停靠点）。
- **Tab / Shift+Tab 绑定**（`main.rs`）：`tab → TabNext`、`shift-tab → TabPrev` 各有 `None`（全局）与 `Some("TextInput")` 两条；处理函数 `LfemApp::on_tab_next / on_tab_prev → move_tab(forward, w, cx)`。
  - 主界面（`active_layer_focus() == None`）：直接 `w.focus_next(cx)` / `w.focus_prev(cx)`（gpui 自带首尾循环）；
  - 有浮层（引导 > 名词解释 > 弹窗）时：焦点被**困在浮层内**（gpui 0.3 无内建层内困住，用层容器 `FocusHandle::contains_focused` 自行实现）。正向：`focus(scope)` → `focus_next` → 若仍不在层内回退聚焦容器；反向：从容器正向扫一遍层内停靠点（上限 64），记住最后一个再聚焦过去。
- **初始焦点落位**：`LfemApp::on_tick`（120ms 心跳）在 `need_root_focus` 或窗口无焦点时，把焦点拉回 `active_layer_focus()` 对应的层容器（引导 / 名词解释 / 弹窗 / 根节点 `root_focus`），打开浮层与卸载浮层后都有明确落点。
- **文件行滚动追随**：`move_tab` 末尾调 `scroll_focused_row_into_view`，在 `row_focus` 里找到当前聚焦的行下标 → `app.file_scroll.scroll_to_item(ix)`（`file-rows` 容器挂了 `track_scroll(&app.file_scroll)`）。
- **焦点可见样式**：统一 `ring()`（= `vec![focus_ring()]`，文字色 inset 2px 环，亮暗自适应）。`focus_visible` 只在「元素持有焦点句柄且最近输入为键盘」时生效。
- **浮层关闭后焦点回到触发控件（P2-E）**：
  - 两个记录点：`menu_focus: Option<FocusHandle>`（`toggle_menu` 打开瞬间取 `w.focused(cx)`——鼠标按下已把焦点移到触发器，键盘 Enter 激活亦然；菜单项点击后自身会卸载，不能等到那时再取）与 `focus_return: Vec<FocusHandle>`（`open_modal / open_term / m_help / view_result` 调 `take_return(w, cx)`：优先 `menu_focus`，否则 `w.focused(cx)`）；
  - `pop_return(w, cx)`：弹栈并只聚焦 `h.is_rendered(w)` 为真的句柄（控件已卸载就继续弹），否则回落 `root_focus`；同时清 `need_root_focus`，避免 `on_tick` 心跳下一拍把焦点抢回根；
  - 接入的关闭入口：`close_modal`（先 `std::mem::take(&mut self.focus_return)` 保存，因 `set_modal(None)` 会清栈）、`on_escape` 的名词解释 / 弹窗 / 结果抽屉分支、`close_help`、`close_drawer`、`dismiss_menu` 与 `toggle_menu` 关闭分支（`restore_menu_focus`）、`on_root_click` 点空白收菜单；
  - `set_modal(None)` 清 `focus_return` / `menu_focus`（自动关闭路径如 `do_keygen / run_tool / vault_export / do_audit_verify` 走清栈 + 心跳落根本节点）；`open_help_index`（词条 → 目录）只切 `help` 视图、保留最初返回焦点；`switch_view` 清 `open_menu / leaving_menu / menu_focus` 且**不**恢复旧触发器焦点（新页签自己会被聚焦）；
  - 实机验证：工具菜单 Esc 后按 Enter 重新打开（`p2_f2_menu_closed.png` → `p2_f3_enter_reopen.png`）；名词解释 Esc 后 Enter 重开同一词条（`p2_en_help_closed.png` → `p2_en_help_enter.png`）；密钥库弹窗 Esc 后 Enter 重开（`p2_en_vault_esc.png` → `p2_en_vault_enter.png`）。
- **选中 / 打开态常显（P2-E）**：拥有下拉菜单的顶栏触发器在 `open` 时底色恒为 `topbar_open()`——`.hover(move |s| s.bg(rgb(if open { topbar_open() } else { topbar_hover() })))`、`.focus_visible(move |s| s.bg(rgb(if open { topbar_open() } else { topbar_hover() })).shadow(ring()))`，不依赖 hover；密钥库列表行 `.hover(move |s| if selected { s } else { … })`（hover 不压选中态）。

**二、Enter / Space 键盘激活（P1-9）**

- **gpui 0.3 内建**（`div.rs:3137-3202` `paint_mouse_listeners`）：元素处于 `is_focused`（`tracked_focus_handle.is_focused(window)`）时，Enter / Space 的 keydown 记 `pending_keyboard_down`，keyup 匹配则合成 `ClickEvent::Keyboard` 调到该元素的 `click_listeners` —— 即 **有 `on_click` 的聚焦节点天然可用 Enter/Space 激活**，不需要自写 `on_key_down`。
- **关键约束**：任何 `enter` / `space` 的 keymap 绑定都会在 `dispatch_action_on_node` 阶段抢先匹配（动作处理器默认 `propagate_event=false`），把事件吞掉，导致聚焦按钮按 Enter 无反应。**因此 `main.rs` 不绑定 `enter` / `space`**（原先的全局 `enter → GuideNextAction` 已删除，由 `guards::keybindings_keep_tab_escape_and_never_bind_enter` 守卫）。
- 引导内的键盘（P1 单屏）：`GUIDE_STEPS = 1`，界面上只有 `guide-next`「开始使用」（`BtnKind::Action`，Tab 停靠点 + Enter 触发 `guide_next`）与 `guide-skip`「跳过」链接（`link()`，Tab 停靠点）；`Guide` key context 下的 `→ GuideNextAction` / `← GuidePrevAction` 绑定仍保留在 `main.rs`（单屏时 `→` 等同完成、`←` 无操作），`Esc` 跳过引导（全局 `escape → Escape`）。

**三、其余全局键位**

- `Ctrl+O` 添加文件（`OpenPicker`）；`Esc` 逐层关闭（引导 → 名词解释 → **弹窗** → **结果抽屉** → 菜单，`Escape` 的 `None` + `Some("TextInput")` 两条）；输入框内 `Backspace / Delete / ← / → / Shift+←→ / Home / End / Ctrl+A/C/V/X`（`TextInput` key context，macOS 另绑 `cmd-*`）。

**四、已知缺口（仅剩 GPUI 0.3 能力边界）**

1. 输入框 `aria_invalid`（gpui 0.3 `AriaProperties` 无此字段）；
2. 弹窗 `aria_modal`（gpui 0.3 无此属性；**焦点陷阱已实现**，见上文）。

> 已解决（此前列为缺口）：① 非输入控件 Tab 遍历与 Enter/Space 激活 → `tab_index(0)` + gpui 内建键盘激活；② 初始焦点落位 → `on_tick` 层内落位；③ 菜单项快捷键 → `aria_keyshortcuts`。

### 6.4 减少动态效果（Reduce Motion）

- GPUI `App::reduce_motion()` 由 `with_animation` 自动处理：一次性动画取终态 `t=1.0`；循环动画取 `t=0.0` 且不再请求帧。
- 因此「状态点呼吸」在减少动态下为静止 0.45 透明度的主色点仍可辨识；「进度条流光」静止不可见，但填充宽度仍实时反映进度；「弹窗 / 菜单 / 引导 / 帮助」直接呈现终态，无闪烁；**P2 的 `cue()` 轻闪（t=1.0 → `cue_opacity(1)=1.0`）、`Slot::enter_rise`、`motion::select` 同样直接呈现终态**；`Leaving<T>` 幽灵在减少动态下 `t=1.0` → 透明度 0（首帧即消失，不排帧淡出）。
- **实机验证（P2）**：英文 + `reduce_motion=true`（`p2-en-home/appearance.json`）启动，空闲态连续 6 帧整窗 `PrintWindow` 抓图逐像素比对 **0 差异像素**（不排帧）；打开工具菜单后 Esc，面板区域 12 次 12ms 间隔采样首帧即回到基线（无残影淡出）。
- 组件层不自行判断 `reduce_motion`，只通过 `motion.rs` 的包装挂动画，保证开关一处生效。
- **设置入口**：设置弹窗「外观」区有「减少动效」开关，点它写 `App::set_reduce_motion(bool)`（`cx.set_reduce_motion`），并持久化到 `%APPDATA%\LFEM\appearance.json` 的 `reduce_motion`；下次启动在 `LfemApp::new` 里恢复。

---

## 7. 验收清单（Checklist）

**视觉**
- [x] 新增颜色只来自 `theme.rs` 语义令牌（`guards::colors_only_live_in_theme` 守卫，`theme.rs` 外 0 处 0x 色值）。
- [x] 每个交互控件覆盖 默认 / 悬停 / 按下 / 焦点可见 / 禁用 五态；`focus_visible` 走统一 `ring()`，可点控件统一 `.tab_index(0)`（显式句柄控件 `tab_stop(true)`）。
- [x] 一屏只有一个主执行 `Action` 按钮（旧称 `Primary`；P1 起 `views.rs` 不得再出现 `BtnKind::Primary`，`guards::each_surface_has_a_single_action_button` 断言参数卡 / 文件队列 / 空态 / `render_file_pane` 不出现 Action，唯一 Action 是页签条 `btn-start`）；状态色未用于装饰。
- [x] 文字颜色符合 §2.2 档位：信息文字 ≥ `MUTED`；`FAINT` 只用于图标 / 分隔 / 序号；占位符用 `PLACEHOLDER`。
- [x] 图标全部为 `icons.rs` 自绘 SVG 掩码（无图标字体、无渐变：`guards::icons_are_hand_drawn_svgs_not_an_icon_font` / `no_gradient_api_in_ui` 守卫）。
- [x] 卡片 / 浮层投影取自电平令牌（`elev_1()` 开关拇指、`elev_3()` 弹窗与单屏引导卡片、**`elev_surface()` popover 下拉菜单与结果抽屉**；`elev_2() / elev_menu() / elev_accent()` 保留兼容、`views.rs` 0 调用），**未自写 `BoxShadow::new`**（`guards::shadows_are_built_from_elevation_tokens` 守卫；输入框光晕走 `theme::input_focus_ring()`）。
- [x] **无卡片套卡片**：主界面只有「参数卡 / 文件面板 / 空态卡 / 结果抽屉」四个平级表面；空态卡是文件面板内的唯一内容块，抽屉内部只有输出面板（深色日志块，非卡片），不出现「卡里再套卡」。
- [x] **P1 骨架**：两栏（`sidebar_w()` 侧栏 + `flex_1 min_w(0)` 主任务区）；参数默认只露「加密方式」+「加密格式」，其余收进「高级选项…」折叠区且按格式过滤（`guards::advanced_params_are_disclosed_by_default`）；结果就地进底部抽屉。
- [x] **暖纸面 `paper_warm()` 限用**：只在单屏引导头部 / 承诺条（`guards::dropzone_uses_surface_and_guide_keeps_warm_paper`：`render_guide` 必含 `paper_warm()`，`render_topbar` / `render_params` 不得含；拖拽区底色与主面板一致，空态分支不得出现 `paper_warm()` / `drop_bg()`）。
- [x] **popover 表面统一**：下拉菜单与结果抽屉共用 `popover_bg() / popover_border() / popover_radius() / elev_surface()`（`guards::popovers_share_surface_tokens`）。

**排版与布局**
- [x] 字号走 `fs_2xs()/fs_xs()/fs_sm()/fs_md()/fs_lg()` 令牌，排版角色走 `type_page_title()=fs_lg() / type_card_heading()=fs_md() / type_body()=fs_sm() / type_caption()=fs_xs()`（P1 统一为一套 22 · 15 · 13 · 12 · 10；`guards::font_sizes_and_radii_use_tokens` 守卫，裸 `text_size(px(<数字>))` 0 处）。
- [x] 圆角走 `r_none()/r_tight()/r_sm()/r_md()/r_lg()/r_xl()/r_pill()` 令牌，裸 `.rounded(px(<数字>))` 0 处；分段控件满足恒等式 `segment_radius()+seg_pad()==r_md()`（`guards::geometry_identity_holds`）。
- [x] 新弹窗宽度只用 `dialog_w()/dialog_w_wide()/dialog_w_xl()` 三档（`guards::modal_widths_use_dialog_tokens` 守卫；P1 语义化：跳过 `fn panel_sized(` 定义行、结果抽屉宽度由 `drawer_w()` 单独归属）；侧栏 / 抽屉宽度由 `sidebar_w*()` 与 `drawer_w()` 校验（`guards::sidebar_and_drawer_widths_follow_tokens`）。
- [x] 亮暗双模下 `warm_paper()` / `text()` / `neutral()` / `muted()` 对比度 ≥ 4.5:1（`guards::warm_paper_meets_contrast_in_both_modes`）。

**动效**
- [x] 新增进场只经 `motion.rs` 包装（`dialog_in / fade_in / menu_in / panel_in / cue / Leaving`）。
- [x] **P2 声明式槽位**：视图层不得散落 `with_animation(` / `AnimationExt`，一律走 `Slot::new(槽位名, 状态)`（`drawer-panel:{drawer_seq}`、`params-enter:{view}`、`cue-field:{seq}`、`cue-vault:{vault_fail_seq}`）（`guards::motion_is_declarative_and_views_do_not_scatter_animation_keys`）。
- [x] **P2 有限启用**：`enter_rise()` 只用于侧栏结果抽屉替换与侧栏参数页切换（`motion_rise()` 10px）；`cue()` 只用于口令错误一次性轻闪（1.0 → 0.65 → 1.0，`dur_fast`）；`anim_fast` 只用于分段 / 页签选中指示（`motion::select`）；**不给所有组件默认装动画**（`Switch` 已改即时切换，无压暗 / 指示位移动画）。
- [x] **P2 循环只在长任务**：`anim_breath`（1400ms / 30fps）只在状态栏 `busy` 时挂 `motion::breath_dot("sb-dot", …)`；`bar_live`（1600ms，`BAR_LIVE_PERIOD_MS`）只在 `ItemStatus::Running` 用 `bar_live_a11y`；空闲态为静态就绪点 / 静态 `bar_a11y`（`guards::looping_animations_only_mount_for_long_tasks`）。
- [x] **P2 可打断**：连续点击不同菜单 / 页签时旧离场幽灵立即让位给新入场（`Leaving<T>` + `occlude()`，`toggle_menu` / `switch_view` 清 `leaving_menu`），不排队、不叠加遮罩。
- [x] 单次动效 ≤ 380ms（菜单 60 / 离场 90 / 常规进场 160 / 页面级 `dur_slow` 380 仅 `anim_enter_slow` 预留）；循环动画带 `with_max_fps(30)` 或 ≥ 1400ms 周期。
- [x] 下拉菜单等绝对定位面板的动画只作用于**内层**，外层 `absolute()` 定位不被 `relative()` 覆盖。
- [x] 动效键稳定且唯一（列表用业务 id 拼键）。
- [x] 在「减少动态效果」开启下不排帧（一次性动画显示终态 `t=1.0`，循环取 `t=0.0` 且不请求帧；`Leaving<T>` 首帧即消失）。
- [x] **P2 后续菜单动效**：文件行右键菜单与顶栏下拉共用 `popover` 四令牌、`motion::menu_in` 与 `Leaving` 幽灵；右键换目标换键重播入场，旧幽灵立即让位，焦点回触发行。

**无障碍（P1-9）**
- [x] 可点击元素带 `role` + `aria_label`；状态类带 `aria_*` 布尔属性（`CheckState::Mixed` 走 `Toggled::Mixed`）；`switch_row` 同款补齐。
- [x] 焦点可见样式存在（统一 `ring()`）；`Esc` 关闭路径未被破坏（逐层：引导 → 名词解释 → 弹窗 → **结果抽屉** → 菜单，弹窗 / 抽屉关闭后走离场幽灵；Esc 关弹窗走 `set_modal(None)`，侧栏高亮同步回「加解密」）。
- [x] 集合控件带 `aria_position_in_set + aria_size_of_set`（分段 16 处 `seg_item_at`、页签 `tab_icon_at`、文件行、密钥库行、审计 / 日志行、词条 chip）。
- [x] 进度语义：`bar_a11y` / `bar_live_a11y` 暴露 `Role::ProgressIndicator + aria_numeric_value(0–100) + min/max`。
- [x] 结构语义：`Role::List`（文件队列 / 审计 / 日志 / 词条目录）、`Role::Heading + aria_level`（设置「外观」/ 单屏引导 `#guide-heading` / 结果抽屉 `#drawer-title`）、`Role::Menu`（菜单面板）；侧栏 `nav-*` 4 项为 `Role::Button` + `aria_label` + `tab_index(0)` + `occlude()`。
- [x] 键盘：Tab / Shift+Tab 遍历与浮层内困住（`move_tab` + `contains_focused`）；初始焦点落位（`on_tick`）；文件行滚动追随（`scroll_to_item`）；Enter/Space 内建键盘激活（gpui 0.3 `ClickEvent::Keyboard`，不再全局绑定 `enter`）。
- [x] **P2 浮层关闭后焦点回到触发控件**：`menu_focus`（打开菜单瞬间 `w.focused(cx)`）+ `focus_return` 栈；`pop_return` 只聚焦 `h.is_rendered(w)` 为真的句柄，否则回落 `root_focus`；`toggle_menu / dismiss_menu / close_modal / close_help / close_drawer / on_escape / on_root_click / switch_view` 全入口接上（`guards::overlays_return_focus_to_their_trigger`）。
- [x] **P2 选中 / 打开态常显**：拥有下拉菜单的顶栏触发器打开时保持 `topbar_open()`（hover 不覆盖：`if open { topbar_open() } else { topbar_hover() }`）；密钥库列表行选中行 hover 不改底色（`if selected { s } else { … }`）；分段 / 页签选中走 `motion::select`，不依赖 hover。
- [x] **P2 失败原因就近呈现**：口令错误在对应输入框一次性轻闪（提示 1 → 0.65 → 1，`CueField::{Pass, Pass2, DecPass}` + `vault_fail_seq`；后台作业 `JobFailure.code` 为 `Crypto/Auth/Key` 且批为 `decrypt` 时回闪解密口令框）；密钥库解锁失败在解锁行下方就近显示 `app.err.vault_bad_pass`（成功 / 锁定 / 刷新即清）；（`guards::passphrase_errors_flash_the_right_field_once`）。
- [x] **P2 后续右键菜单与键盘路径**：文件行右键 `ContextMenu` 给作用于当前文件的命令，`Shift+F10` 键盘直达（优先选中行）；行内只留主操作 + 可逆移除，复制 / 定位 / 源文件定位进右键菜单；同一命令在菜单与行内共用 `LfemApp` 方法，动词、启用状态与结果一致（`guards::file_rows_have_context_menu_and_restrained_inline_actions`）。
- [x] **P2 后续破坏性分级**：清空列表 / 移除单项 / 移除已完成项直接执行并提供「撤销」入口（含清空到空态）；吊销密钥 / 清空日志弹确认，文案指名具体 `{id}` / `{n}` 与后果，按钮动词说结果，取消 / 执行后回来源弹窗（`guards::destructive_actions_are_graded_and_reversible_ones_offer_undo`）。
- [x] **P2 后续空态与引导**：空队列只给一句「拖入文件或点添加」与一个明确入口（去 40px 品牌块与长段说明），单屏引导承诺去重复句（`guards::empty_state_and_guide_stay_minimal`）。
- [x] 新配色通过 §6.1 对比度校验（正文 ≥ 4.5:1，UI 图形 / 大字 ≥ 3:1；`text_roles_meet_contrast_targets_in_both_modes` 守卫）。
- [ ] 已知缺口（仅 GPUI 0.3 能力边界）：输入框 `aria_invalid`、弹窗 `aria_modal`。

**源码守卫（`cargo test -p lfem-desktop guards`，39 条 = 设计 37 + 词条 2）**

设计守卫（`guards.rs` 的 `source_checks` 模块 37 条）：
- [x] `colors_only_live_in_theme`：`theme.rs` 外无 6/8 位十六进制色值。
- [x] `font_sizes_and_radii_use_tokens`：无裸 `text_size(px(<数字>))` / `rounded(px(<数字>))`。
- [x] `shadows_are_built_from_elevation_tokens`：无手搓 `BoxShadow::new`。
- [x] `modal_widths_use_dialog_tokens`：弹窗宽度只用三档 `dialog_w*`（P1 语义化：跳过 `fn panel_sized(` 定义行，结果抽屉宽度归 `drawer_w()`，`Modal::Result`/`modal_result` 已删并有断言）。
- [x] `geometry_identity_holds` / `switch_geometry_is_consistent`：圆角恒等式与开关几何自洽。
- [x] `text_roles_meet_contrast_targets_in_both_modes` / `primary_button_text_is_readable_in_both_modes`：亮/暗两套下正文 ≥ 4.5:1、主按钮字 ≥ 4.5:1。
- [x] `action_button_text_is_readable_in_both_modes`（去蓝化 2026-12-25）：`on_action()` on `action()` / `action_hover()` 亮暗均 ≥ 4.5:1，且 `action() != primary()`（主执行强色与靛蓝分离）。
- [x] `selected_states_do_not_use_primary_fill`（去蓝化 2026-12-25）：`SegItem` / `tab_build` 不得含 `bg(rgb(primary()))` / `rgb(primary_dark())`；`render_header` 不得用 `Tone::Busy`；`render_topbar` 品牌块须挂 `logo(20.)` 且不得含 `bg(gpui::rgb(primary()))` / `bg(rgb(action()))`（RUI4）。
- [x] `brand_logo_uses_provided_image_asset`（RUI4 2026-12-26，RUI5 扩充）：`views.rs` 内嵌 `../assets/logo.png` 与 `../assets/logo_dark.png`（`include_bytes!`），`logo()` 走 `Image::from_bytes(ImageFormat::Png, …)` + `img(src)` + `object_fit(ObjectFit::Contain)` + `mode()` / `LOGO_DARK_PNG` 按主题选图；`render_topbar` 挂 `logo(20.)`、`render_guide` 挂 `logo(40.)`，两处均不得残留 `.child("LF")`；两张 PNG 均须 256×256、颜色类型 6（RGBA 透明底）、魔数 `89 50 4E 47`。
- [x] `exe_icon_is_embedded_from_provided_asset`（RUI5 2026-12-26）：`Cargo.toml` 含 `[build-dependencies] embed-resource`；`build.rs` 含 `cargo:rerun-if-changed=icon.rc` / `assets/icon.ico`、`embed_resource::compile("icon.rc", embed_resource::NONE)`、`.manifest_optional()` 与 `CARGO_CFG_TARGET_OS` 守卫；`icon.rc` 以资源 ID 1 引用 `assets/icon.ico`；`assets/icon.ico` 头为 `00 00 01 00`、帧数 ≥ 5 且含 16 / 32 / 48 / 256 帧。
- [x] `icons_are_hand_drawn_svgs_not_an_icon_font`：图标全部 `ic_svg! / ic_svg_thin!`，带 `xmlns` / `viewBox` / `</svg>`，无图标字体残留。
- [x] `no_gradient_api_in_ui`：界面无 `linear_gradient / linear_color_stop / background_image`。
- [x] `keybindings_keep_tab_escape_and_never_bind_enter`：保留 `tab / shift-tab / escape / ctrl-o`，**禁止** `enter / space` 绑定；引导按钮有 `on_click`；`TextInput` 焦点句柄 `tab_stop(true)`。
- [x] `interactive_controls_are_tab_stops`：10 个可点控件工厂与视图层手写按钮均带 `tab_index(0)` / `track_focus`。
- [x] `a11y_set_and_progress_semantics_are_wired`：分段 / 页签写集合位置；进度条 `ProgressIndicator + 数值范围`；视图层不再用无位置的 `seg_item / tab_icon / tab`；9 类角色齐全；禁止 `Role::GenericContainer`。
- [x] `each_surface_has_a_single_action_button`（P1 2026-12-25）：主任务区页签条 / 密钥库 / 单屏引导 / 生成密钥 / 查看密钥 / 审计 / 工具 7 处 `BtnKind::Action` 恰为 1；`render_file_pane` 0 处 Action；`render_header` 的「添加文件」为 `Normal`；`views.rs` 不得出现 `BtnKind::Primary`。
- [x] `dropzone_uses_surface_and_guide_keeps_warm_paper`（P1，RUI 改写）：`render_guide` 必含 `paper_warm()`，`render_topbar` / `render_params` 不得含；空态不得铺暖纸面（由 `empty_state_and_guide_stay_minimal` 负向断言 `paper_warm()` / `drop_bg()`）。
- [x] `popovers_share_surface_tokens`（P1）：`render_menu_body` 与 `drawer_panel` 都必须用 `popover_bg() / popover_border() / popover_radius() / elev_surface()` 四令牌。
- [x] `sidebar_and_drawer_widths_follow_tokens`（P1）：遍历 密度 × 缩放 断言 `sidebar_w_min() <= sidebar_w() <= sidebar_w_max()`、scale=100 时 `sidebar_w() ∈ [220,260]`、`drawer_w() > sidebar_w()`，结尾复位 `set_density/set_scale`。
- [x] `warm_paper_meets_contrast_in_both_modes`（P1）：`paper_warm()` 上 `text / neutral / muted` 亮暗均 ≥ 4.5:1（亮 15.90 / 8.92 / 5.87，暗 14.22 / 10.71 / 6.72），且 `paper_warm() != surface()`。
- [x] `advanced_params_are_disclosed_by_default`（P1，R02 同步）：用 `rfind("if app.adv_open {")` + 花括号配平切片，断言基本区只含方式 / 主格式（`seg-mode-*` / `seg-main-fmt-*` / `btn-adv`），算法 / KDF / 分块 / 压缩必在高级区，Armor / PGP ZIP 只在 `else`（OpenPGP）分支；另断言 `render_topbar` 无 `top-log`、`views.rs` 无 `modal_result`。
- [x] `motion_is_declarative_and_views_do_not_scatter_animation_keys`（P2）：除 `motion.rs` 外全部源文件不得出现 `with_animation(` / `AnimationExt` / `mark_toggle` / `is_last_toggle` / `toggle_cue`；`impl Switch` 不含 `.opacity(`（无压暗）；`impl SegItem` 与 `fn tab_build` 必含 `motion::select(`；`views.rs` 必含 `Slot::new("drawer-panel", app.drawer_seq)`、`Slot::new("params-enter"`、`Slot::new("cue-field", cue_seq).cue(`、`Slot::new("cue-vault", app.vault_fail_seq).cue(`，`show_result` 含 `self.drawer_seq += 1`，`render_params` 含 `Slot::new("params-enter", view_key)` 与 `enter_rise(body, motion_rise())`。
- [x] `looping_animations_only_mount_for_long_tasks`（P2）：`views.rs` 中 `motion::breath_dot(` 恰 1 次且位于 `render_statusbar` 的 `if busy {` 花括号块内，不含 `motion::pulse(` / `motion::looping(`；`bar_live_a11y(` 恰 1 次且在 `if it.status == ItemStatus::Running` 分支（`else` 之前），`bar_a11y(` 在 `else` 之后；`widgets.rs` 的 `bar_live_a11y` 含 `motion::looping(` 与 `BAR_LIVE_PERIOD_MS`，`bar_a11y` 不含 `looping` / `bar_live`。
- [x] `overlays_return_focus_to_their_trigger`（P2）：`take_return` / `pop_return` / `restore_menu_focus` 存在，后两者含 `is_rendered(`；`pop_return` 含 `w.focus(&h, cx)`、`w.focus(&self.root_focus, cx)`、`self.need_root_focus = false`；`toggle_menu` 含 `w.focused(cx)`、`self.menu_focus =`、`self.restore_menu_focus(w, cx)`、`self.leaving_menu = None`；`close_modal` 含 `std::mem::take(&mut self.focus_return)` 与 `self.pop_return(w, cx)`；`close_help` / `close_drawer` 含 `self.pop_return(w, cx)`；`on_escape` 中 `self.pop_return(w, cx)` ≥ 3 次且含 `self.restore_menu_focus(w, cx)`；`dismiss_menu` 含 `self.restore_menu_focus(w, cx)`；`set_modal(` 含 `self.focus_return.clear()` 与 `self.menu_focus = None`；`switch_view` 含 `self.leaving_menu = None` 及三个 `*_cue = 0`；`open_help_index` 不含 `take_return` / `focus_return.clear()`；`views.rs` 含顶栏与密钥库行「选中常显」的 hover 表达式；`widgets.rs` 的 `help_dot` 含 `this.open_term(term, w, cx)`。
- [x] `passphrase_errors_flash_the_right_field_once`（P2）：`confirm_pass` 含 `CueField::Pass` / `CueField::Pass2`，`build_tasks` 含 `CueField::DecPass`，`start_tasks` 按 `Some(CueField::Pass) => self.pass_cue += 1` / `Pass2` / `DecPass` 分派；`struct JobFailure` 含 `code: Code` 且 `impl From<AppError> for JobFailure` 带 `code: e.code`；`app.rs` 的 `Done { id: Option<u64>, result: Result<String, JobFailure>` 且 `map_err(JobFailure::from)` ≥ 2；`handle_msg` 含 `matches!(e.code, Code::Crypto | Code::Auth | Code::Key)`、`self.dec_cue += 1`、`it.message = e.text.clone()`；`vault_unlock_or_create` 含 `e.code == Code::Auth`、`app.err.vault_bad_pass`、`self.vault_fail_seq += 1`、`self.vault_error = None`、`self.vault_fail_seq = 0`；`app.rs` 中 `self.vault_fail_seq = 0;` ≥ 4 次；`param_field` 含 `Slot::new("cue-field", cue_seq).cue(` 与 `if cue_seq == 0`；`page_vault` 含 `app.vault_error.clone()` 与 `app.vault_fail_seq == 0`；`views.rs` 传 `app.pass_cue, cx` / `app.pass2_cue, cx` / `app.dec_cue, cx`。
- [x] `major_commands_have_menu_or_shortcut_paths`（P2）：`menu_rows` 覆盖 23 个 `LfemApp::m_*` 处理函数（文件 4 / 密钥 4 / 工具 7 / 查看 3 / 帮助 3）且 `app.rs` 各自 `fn <h>(` 存在；含 `"Ctrl+O"`，`main.rs` 含 `KeyBinding::new("ctrl-o"`，`views.rs` 含 `this.switch_view(` 与 `this.nav_to(`。
- [x] `file_rows_have_context_menu_and_restrained_inline_actions`（P2 后续）：`app.rs` 含 `FileMenuAnchor / clamp_file_menu / open_file_menu / dismiss_file_menu / on_open_file_menu / file_menu_rows / fm_*`；`main.rs` 含 `KeyBinding::new("shift-f10", OpenFileMenu, None)`；`Render` 挂 `OpenFileMenu` 与 `render_open_context_menu`；右键菜单按状态给取消 / 重试 / 结果 / 复制 / 定位 / 源文件定位 / 移除且 `fm_*` 复用行内同一批 `LfemApp` 命令；`render_open_context_menu` 用 popover 四令牌 + `motion::menu_in` / `wrap_still` / `occlude()`；`file_row` 绑 `.on_mouse_down(MouseButton::Right,` 并先聚焦行，行内不含 `act-copy-`。
- [x] `destructive_actions_are_graded_and_reversible_ones_offer_undo`（P2 后续）：`app.rs` 含 `QueueUndo`（`Clear / Remove / RemoveDone`）、`undo_queue`、`apply_queue_undo`（按原下标降序插回）、`undo_queue_action`，新文件入队 / 开始任务使旧撤销失效；`render_file_pane` 在空态与非空态均渲染 `lnk-undo` 撤销条；`m_clear_log` / `vault_revoke` 不直接执行而先开 `Modal::Confirm(ConfirmModal { kind, back })`，`confirm_execute` 按 `ConfirmKind` 分派 `do_vault_revoke` / `do_clear_log` 并回来源弹窗（`confirm_back`），确认文案带具体 `{id}` / `{n}` 且无泛化「确定吗」。
- [x] `empty_state_and_guide_stay_minimal`（P2 后续，RUI 改写）：`render_file_pane` 的空态分支含 `border_dashed()`、`ui.empty.title`、`ui.empty.desc`、`btn-empty-add`，不含 `paper_warm()` / `drop_bg()` / `ui.empty.note` / `ui.empty.tip` / `ic::FOLDER` / `w(px(40.))`；`render_guide` 保留标题 + 承诺；队列快捷条含 `ui.queue.hint` 右键提示。
- [x] `dropzone_hover_listener_lives_on_the_queue_pane`（P3）：`render_file_pane` 含 `drag_over::<ExternalPaths>` 与 `.on_drag_move::<ExternalPaths>(cx.listener(LfemApp::on_file_drag_move))` 并消费 `app.drag_hover`；`app.rs` 不得再挂 `.on_drag_move::<ExternalPaths>`（根节点 bounds 是整窗、落点判定恒真）；`on_file_drag_move` 含 `e.bounds.contains(&e.event.position)`；根节点保留 `.on_drop(Self::on_file_drop)`（整窗可落）与 `.on_file_drop_exit(Self::on_file_drag_exit)`（离窗撤高亮）。
- [x] `passphrase_strength_and_param_tradeoffs_are_visible`（R03/R04）：`passphrase_strength` 五组输入断言弱/中/强与具体原因键、`weak_kdf_pass_combo` 只在 `fast + 短口令` 为真；`params_encrypt` 含 `pass_strength_row(` / `ui.pass.no_disk` / `app.err.pass_mismatch` / `ui.adv.weak_combo` / `kdf_desc(app.kdf_idx)` / `ui.adv.chunk_desc` / `ui.adv.compress_desc` / `btn-adv-reset` / `ic::CHEV_DOWN` / `ic::CHEV_UP`。
- [x] `appearance_settings_are_separated_from_task_parameters`（R08/R09）：`modal_settings` 含 `preview_appearance` / `btn-settings-apply|cancel|reset` / `ui.settings.scale_hint`，且不含 `seg-fmt-` / `seg-kdf-` / `seg-chunk-` / `app.enc_format` / `app.kdf_idx` / `app.compress`；`app.rs` 含 `settings_orig` 与草稿预览 / 应用 / 取消 / 恢复默认方法，`ConfirmKind` 含 `ResetAppearance` / `ResetParams` 二次确认。
- [x] `dropzone_filter_and_statusbar_match_remediation_plan`（R05/R06/R07）：`app.rs` 含 `DragHover` / `inspect_drop_paths` / 不可访问与超限原因键 / `FileFilter`；`render_file_pane` 含 `DragHover` / `ui.drop.invalid` / `ui.drop.compact` / `seg-filter-` / `invalid_hover`；`render_statusbar` 右侧 `ui.sb.offline` 用 `primary_dark()` 常驻、不含 `ui.sb.unique`。
- [x] `about_page_and_clickable_affordances_are_unified`（R10/R11，RUI6 扩充）：`modal_about` 含 `ui.about.details` / `btn-about-details|home|copy|license` / `lnk-about-home` / `about_open_home` / `about_copy_ver` / `Modal::License` / `about_update_row(`，`views.rs` 含 `fn modal_license(` 且 `link(` 恰 1 处（仅项目主页外链）；RUI6：`about_update_row` 含 `ui.about.update_label` / `ui.about.update_btn` / `btn-about-update` / `about_check_update` / `ui.about.update_view` / `btn-about-release` / `about_open_release`，`app.rs` 含 `fn about_check_update` / `fn apply_update` / `lfem_platform::update::latest_release` / `update_rx` / `LFEM_UPDATE_REPO` / `LFEM_GITHUB_TOKEN` / `cx.open_url(&url)`，`crates/lfem-platform/src/update.rs` 含 `api.github.com` / `/releases/latest` / `DEFAULT_REPO` / `MAX_BODY` / `WINHTTP_FLAG_SECURE` / `version_is_newer` / `https://github.com/`。

词条层守卫（同在 `guards.rs` 内，2 条，随 `cargo test -p lfem-desktop guards` 一起跑）：
- [x] `ui_strings_go_through_the_catalog`：`views.rs` 不直接写中文字面量，界面文案一律走词条目录。
- [x] `every_catalog_key_used_in_desktop_exists_in_both_languages`：桌面端引用的每个词条键在 `zh-CN.txt` / `en-US.txt` 中都存在（各 857 条，P3 新增 4 键、界面整改 R 系列新增 47 键、RUI6 新增 10 键）。

> 当前合计：`cargo test -p lfem-desktop` **73 passed**（app 7 + dialog 1 + files 3 + jobs 7 + motion 7 + webauthn 9 + **guards 39** = 设计 37 + 词条 2），`cargo test --workspace` **207 passed**（含 2026-12-24 安全审计 H-01/M-01/M-02/M-03 修复回归、P2 8 条新守卫、P3 拖放落点守卫、R 系列 4 条整改守卫、RUI / RUI2 的 `form_scrolls_inside_and_sidebar_top_level_options`、RUI4 新增 `brand_logo_uses_provided_image_asset`（RUI5 扩充为双变体透明底）、RUI5 新增 `exe_icon_is_embedded_from_provided_asset` 与 RUI6 扩充的 `about_page_and_clickable_affordances_are_unified`；平台 15 = 原 10 + `update::tests` 5）。
>
> i18n 层测试（`cargo test -p lfem-i18n`，7 项）：Key 集合 / 占位符集合一致、en 无残留汉字、菜单助记符唯一、检测优先级、插值回退，以及
> - [x] `ui_copy_stays_in_product_language`（文案整改 P0，2026-12-25）：界面词条（`ui.* / app.* / files.* / job.* / wa.*`）不得出现实现信息 / 包装词 / 礼貌填充（渲染后端、线程、磁盘路径、内存上限、控制台、「操作日志」「批处理」「欢迎使用」「请」及其英文对应）；豁免 `help.*`（按需展开的名词解释）与 `ui.about.oss_value` / `ui.about.icon_value`（许可披露）。
> - 注：`ui.guide.s0.f0..f2.*`、`ui.guide.step/prev/next/s1..s3.*`、`ui.log.*` 等旧词条仍保留在词库（计数含它们），界面不再渲染。

**「无 AI 感」人工评审清单（整改 UI 建议 §9；每次改主界面 / 引导 / 弹窗后逐条过）**

1. **新人测试**：把「关于」弹窗与主界面截图（明 / 暗各一张）给没看过源码的人——能否说出「这是干什么的」和「下一步点哪里」，而不会问「DirectX 11 是什么」「AES-256-GCM 是什么」这类实现问题？（实现细节只留在按需展开的名词解释里。）
2. **品牌一致性**：遮住左上品牌 Logo（`assets/logo.png`），能否一眼认出与其它屏是同一产品？——同一套留白节奏（`s_1..s_8`）、同一种强调（一屏仅一个 `Action` 墨色实心按钮 + 靛蓝只做焦点 / 链接 / 选中指示）、同一张固定词表（§4.7）。
3. **单重心**：任意一屏是否存在两个以上视觉重心抢注意？（顶栏、侧栏、参数卡、文件面板、抽屉、状态栏里，同一时刻只允许一处大面积强色。）
4. **按钮只描述结果**：所有按钮文案是否都描述「动作结果」（开始加密 / 添加文件… / 选择… / 复制 / 解锁 / 创建 / 导出日志），而不是控件手势（点这里、立即点击）或礼貌用语（请、欢迎使用、确定操作）？
5. **不靠 hover、不靠颜色单独表达**：所有状态（选中 / 焦点 / 禁用 / 运行中 / 错误 / 只读）是否不看悬停、不辨颜色也能读出来？——选中态 = 底色 + 指示条 + 图标色 + 字重四重暗示（侧栏）；焦点 = 2px 内描边环；运行中 = 状态点呼吸 + 进度条；错误 = 文案 + 级别色双写。

**实机验证（本机 150% 缩放，PrintWindow 截图 + 像素采样）**
- [x] 主界面：顶栏纯白、页面底 `BG`、参数白卡、空队列拖放区、底部状态栏与绿色状态点。
- [x] 页签切换加密 ↔ 解密：画面变化正确，切回与基线 diff 为空。
- [x] 下拉菜单：面板 232 逻辑宽、锚定在触发器下方（x175–521 / y78–360 物理）、悬停行 `PRIMARY_SOFT`、普通行白底。
- [x] 名词解释浮层：780×540 逻辑居中、`SCRIM` 遮罩、header 58 图标块 `PRIMARY_SOFT`；`Esc` 关闭后与主界面一致。
- [x] 操作日志 / 关于弹窗：遮罩 + 面板入场，header / footer 色彩正确。
- [x] 首次引导：`SCRIM_STRONG` 遮罩、卡片与步进按钮正常；换步内容更新；`Esc` 关闭后与主界面一致。
- [x] 真实加密（3 文件 / 24MB / 220MB / 1.1GB）：结果弹窗深色 `LOG_*` 面板正常；运行中进度条填充推进；流光柔光胶囊位置在连续帧间移动；状态栏主色状态点亮度随呼吸变化；批处理结束审计追加 `file.encrypt {ok,fail,canceled,total}`。
- [x] 补齐读屏语义后 release 重构建复验：主界面基线不变（顶栏纯白、页底 `BG`、主按钮纯色主色、空状态纯色浅底、状态栏底色）；操作日志 / 名词解释浮层 header 图标块 `PRIMARY_SOFT` + 图标 `PRIMARY` + 描边 `PRIMARY_BORDER`，`Esc` 后与主界面 diff 为空；文件菜单面板 232 逻辑宽、悬停行 `PRIMARY_SOFT`（`0xeef2ff`）；帮助菜单正常展开。
- [x] **2026-12-25 UI 批量整改（11 项）实机复核**（release，150% 缩放，窗口内容 1590×1140 物理，截图坐标＝点击坐标+11）：
  - 弹窗 Arke 式居中窄卡：全部弹窗 `cx_off = −0.5` 物理像素（居中），宽度＝令牌×1.5−采集取整（选项 420→628、密钥/工具/关于 520→778、密钥库/审计/日志 760→1138）；顶部居中 56 图标块 + 居中标题 + 右上角唯一 ×；底栏右下角「关闭/完成」按钮已全部移除。
  - 倒角：关于 / 查看密钥 / 选项四角字符图无白角；面板不挂 `overflow_hidden`（`ContentMask` 无圆角）。关于弹窗加 `max_h(relative(0.9))` 后 58..1081 居中、可滚动（修复前 y=1..1139 被上下裁切）。
  - 顶部右侧图标：书本（`BOOK_OPEN`，物理 x≈1296-1350）/ 卷轴（`SCROLL_TEXT`，≈1352-1420）；窗口按钮 min 横线 / max 方框 / restore 两叠方框 / close 斜叉（像素确认），hover 底色 `TOPBAR_HOVER`、Close `TOPBAR_CLOSE (196,43,30)`。
  - 顶栏高 40（原 48）。整体白底：页面底 255 白、卡片 255 白（无「中间白外边灰」）。
  - 加密/解密页签图标：`LOCK`（闭锁 keyhole）/ `UNLOCK`（开锁，锁梁抬起）。
  - 弹窗菜单锚点：`MENU_X0 = 150.`，面板左边框物理 x=236 与「文件(F)」高亮块 236..352 对齐（改前 174 左偏 41 逻辑 px）。
  - 窗口拖动：主界面空白 (700,500→760,540) moved (60,40)、空队列 (900,900→940,920) moved (40,20)、页签上按下拖动 moved (0,0)；**首次引导 4 步中**遮罩/卡片/标题区多次拖动均 moved (0,0)（不可拖）；点完「开始使用」写 `home_fresh/onboarding.json {"seen":true,"version":1,"at":…}` 后拖动恢复 moved (60,40)。
  - 名词解释：顶栏书本打开目录 778×808 → 点词条进 778×547 → 词条右上角 ×（物理 1083,332）关闭成功；目录 ×（1158,202）关闭成功（旧 bug「× 不可用」已修）。
  - 窗口按钮：最大化 `IsZoomed=True`、还原 `IsZoomed=False`、最小化 `IsIconic=True` 均生效。
  - 回归：`cargo test -p lfem-desktop` 41 passed（13 条守卫全绿）、`cargo test --workspace` 147 passed、`cargo check --workspace --all-targets` 零警告。
- [x] **2026-12-25 多语言（zh-CN / en-US）实机复核**（release，`LFEM_HOME=E:/lfem-build/uiwork/i18n-home`，OCR 判读截图）：
  - `LFEM_LANG=en-US` 启动 → 窗口标题 `LFEM · Local File Encryption Manager`；顶栏 File(F)/Key(K)/Tools(T)/View(V)/Help(H)、页签 Encrypt/Decrypt、参数区 Mode/Cipher/Format、空状态、状态栏全英文，无中文残留。
  - 设置弹窗「Language」三段 = System / 简体中文 / English（**语言自称不翻译**）；点 English → `appearance.json.language="en-US"`；点 System → `"system"`（本机系统 UI 为英文，故标题仍英文）；点简体中文 → **标题即时变 `LFEM · 本地文件加密管理器`**，同一弹窗内标签变「界面语言 / 跟随系统 / 简体中文 / English」「界面密度 / 减少动效 / 缩放」，关闭后主界面菜单、页签、参数、占位提示全中文 → **切换无需重启，即时生效**。
  - 原生文件对话框标题随语言：zh `选择要添加的文件（可多选）` / en `Choose files to add (multi-select)`。
  - 英文加密作业实跑：`demo.txt` → `demo.txt.lfem`（406 B），结果区 `Start encryption · result` + `Batch finished: 1 item(s) total, 1 succeeded, 0 failed, 0 canceled, took 0.1s`，输出路径被 `parse_output_path` 正确解析并显示（语言无关解析生效）。
  - 修复：`LFEM_HOME` 安全提示原由 `lfem-platform` 直接返回中文串 → 新增语言无关的 `paths::config_dir_override()`，桌面改用 `app.warn.lfem_home` 词条（CLI 仍用中文 `config_dir_notice()`）。
  - 回归：`cargo test --workspace` **173 passed**、`cargo check --workspace --all-targets` 零警告；release 重编 31s。
  - 实机脚本注意：**切语言后弹窗高度会变**（中文字形紧凑，同一设置弹窗英文 h=1024 / 中文更矮），固定坐标须重测；`drive.py` 窗口查找已由精确中文标题改为 `LFEM · ` 前缀枚举。
- [x] **2026-12-25 顶部区域去蓝化实机复核**（release，150% 缩放，`shots/blue_main.png`、`shots/blue_dark.png`、`shots/blue_dark_settings.png` 1612×1151）：
  - 亮色首屏：整屏「明显偏蓝」像素（`B−R>55∧B>140∧R<180`）连成分量后**最大分量 225 px / 36×16**（是「格式：LFEM 容器 · 更多选项…」链接文字），无任何 ≥10px 高的蓝色实心矩形；最长水平蓝游程 **22 px**（链接字形内），全部落在字形/链接/`?` 帮助点/小图标量级。精确 `#1f4bd0` 像素 536（集中在同一处链接文字与 4 个 `?` 图标），顶栏精确 `#1f4bd0` 为 **0**（当时 LF 徽标为墨色 `#272e36`；RUI4 起改为图片 Logo，见 §3.16 / §7 RUI4）。
  - 方向切换段：`seg_track` 轨道 `surface3 #e1e5e9`（y82–84 / y124–126 满宽），选中段白底 `#ffffff` + `line_strong #b4bcc5` 1px 描边（内 3×1 像素线）+ `text #161b21` SEMIBOLD；未选段透明底落进轨道（`#e1e5e9`）+ `line #d2d8de` 边 + `neutral` 字。OCR：加密 (80,105) / 解密 (156,105) / 队列 (306,105) —— 方向段总宽由改造前约 234px 收到约 152px（物理），变窄约 35%。
  - 队列胶囊恒中性：`Tone::Neutral`（白底 + `line` 边 + `muted` 字），点 OCR 与像素确认前置 6px 墨点存在；`已选 0` 时点为 `line()` 灰，有色值仅一处「开始加密」主按钮为 `action #272e36` 实底（右侧 x≈1440–1560 行采样为灰 136 底 + 白字笔画，无 `#1f4bd0`）。
  - 参数区三行分段（加密方式 / 对称算法 / KDF）选中项：选中段白底 + 强描边可读，「口令 / 公钥 / 混合」「AES-256 / AES-192 / AES-128」「default / fast / paranoid / compat」选中状态可辨认（选中块 255 白 vs 未选块 225 灰）。
  - 暗色模式（`appearance.json dark_mode=1`）：页面底 `DK_GROUND #121417 (25,28,32)`、顶栏 `#17191d`、LF 徽标（当时 `DK_INK #e8ebef (232,235,239)` + 深字；RUI4 起为图片 Logo 的白色圆角底块 + 蓝色图形）、选中段 `DK_SURFACE #191c20` + `DK_LINE_STRONG #454d57 (69,77,87)` 边 + 亮墨 `#e8ebef` 字；`seg_track` 轨道 `DK_SURFACE3 #282d34 (40,45,52)`；最长水平蓝游程 **23 px**（同为链接字形），无蓝底块。开始加密在暗色下为浅墨实底（`#e8ebef`）配深字，与方案 §2.1 一致。
  - 暗色设置弹窗：加密格式 / KDF / 分块大小 / 主题 / 密度 / 语言 / 缩放 全部走同一套选中语言（选中项亮墨字 + 强描边），弹窗头部图标块仍为 `primary_soft` 浅靛底（属于品牌标识，保留）。
  - 文案残留（属方案二 P0，未在本轮改）：首屏可见「格式：LFEM 容器 · 更多选项…」中「格式 / 容器」为正常产品词，其余实现信息文案（如容器提示、关于弹窗）留待 P0 文案重写。
  - 回归：`cargo test --workspace` **176 passed**（桌面 47 = 守卫 17；i18n 7）、`cargo check --workspace --all-targets` 零警告；release 重编 28s。
- [x] **2026-12-25 整改 UI 建议 P0（文案与信息层级）实机复核**（release 26.13s，`LFEM_HOME=E:/lfem-build/uiwork/p0-home`，150% 缩放，`shots/p0_*.png` + `i18nocr.py` OCR）：
  - 窗口标题 `LFEM · 本地文件加密`；引导首屏「快速上手」/「离线运行 · 文件不上传」/「第 1 / 4 步」/「文件只留在这台电脑」/「选择方式，拖入文件即可开始」/ 底部「跳过」「Esc 跳过」「下一步」。
  - 主界面：方向「加密 / 解密」；参数行「加密方式 ?」口令 / 公钥 / 混合、「对称算法」AES-256/192/128、「格式：LFEM 容器 · 更多选项…」；输入「口令（不写入磁盘）」「确认口令 / 再次输入口令」；拖放区「把文件或文件夹拖进窗口」「或点下面的按钮选择文件（可多选）」「添加文件…」「也可以按 Ctrl+O 添加」；状态栏「本机离线运算 · 文件不上传」。
  - 帮助菜单「名词解释…」「快速上手…」「关于 LFEM…」；文件 / 密钥 / 工具 / 查看菜单同义改写（日志族统一「日志」：`日志…` / `导出日志` / `清空日志`）。
  - 关于弹窗：「关于 LFEM」/「版本、算法与许可」/「应用 LFEM · 桌面端」/「版本 v0.3.0」/「开源协议 MIT License · 可自由使用、修改、分发，保留版权与许可声明」/「运行 本机运行，不联网」/「保护方式 口令、Windows Hello 与本地密钥保护；空闲自动锁定与防篡改审计」/「隐私 加解密、密钥与日志只在这台电脑上，不上传任何数据。」/ 开源清单一行 + 图标行 + 脚注「输出文件已存在时不覆盖：自动在文件名后加序号 (1) (2) …」。
  - 日志弹窗：「日志」/「时间 · 级别 · 内容；可筛选、导出、清空」/「级别：全部级别（点击切换）」/「共 4 条，当前显示 4 条（最新在前）」/ 新日志文案（`快速上手已关闭：…「帮助 → 快速上手…」重新打开。`、`首次启动：已打开快速上手（点「跳过」或按 Esc 关闭，之后不再自动弹出）。`）/ 脚注「本次运行」/「导出日志」「清空」。
  - 设置弹窗（标题「选项」「加密选项与外观；解密自动识别格式与算法」）：`ui.settings.container_tip`「本机加密，改动任一处都会被发现。」、`ui.settings.foot`「外观设置会保存，重启后沿用；加密选项只对本次运行有效。」、减少动效「（关闭菜单 / 弹窗 / 页签的过渡动画）」；「本机离线运算 · 文件不上传」状态栏同步。
  - 审计弹窗：「审计日志」/「SHA-256 哈希链 · 逐行追加 · 锚点可写入密钥库」/「0 条记录（最新在前，最多显示 200 条）· 链头 0000000000000000...」/ 空态「尚无记录」/ 脚注「每条记录含上一条哈希，改字段 / 删行 / 换序都会校验失败」/「刷新」「校验整链」。
  - 密钥库弹窗：「密钥库」、路径行、解封方式「密钥库主口令」/「解锁 / 创建」「锁定」/「用 Windows 凭据管理器 KEK 解锁」、提示行（无「线程」词）、底栏「密钥库还不存在：在上方输入主口令后点「解锁 / 创建」」「追加 OS KEK 封套」「切换自动锁定时间」「审计锚定」「从磁盘刷新」、脚注「更改即时生效并记入审计」。
  - 英文界面（`appearance.json language="en-US"`）：主界面 Encrypt / Decrypt / Passphrase / Public key / Hybrid / Cipher / Format: LFEM container - More options… / Passphrase (not written to disk) / Confirm passphrase / Enter the passphrase again / Drag files or folders into the window / Or use the button below to pick files (multi-select) / Add files… / You can also press Ctrl+O / Ready / Local offline processing - files are never uploaded；帮助菜单 Glossary… / Quick start… / About LFEM…；关于弹窗 About LFEM / Version, algorithms and license / LFEM - Desktop / Runs locally; never connects to the network — 无中文残留。
  - 已确认 0 处引战后端 / 线程 / `%APPDATA%` / 「核心库已实现」暴露；0 处「管理 / 系统 / 操作」包装词与泛化「确认操作」（词条层守卫 `ui_copy_stays_in_product_language` 常驻拦截）。
  - 已知可继续收敛（P1 视觉令牌/文案再简）：空态说明仍两行含 `files.unique_rule`；密钥库副标题仍为「信封加密 · 自动锁定 · 轮换 / 吊销 · OS KEK / 硬件密钥封套 · 审计锚点」；引导仍 4 步（**已随 P1 压成单屏**，见下条 P1 实机复核）。
- [x] **2026-12-25 整改 UI 建议 P1（主界面骨架 + 视觉令牌）实机复核**（release，`LFEM_HOME=E:/lfem-build/uiwork/p1-up-home`，150% 缩放，窗口内容 1612×1151 物理，`shots/p1_*.png` + `i18nocr.py` OCR）：
  - **亮色首屏 `p1_light_100.png`**：两栏骨架就位——左侧 232 逻辑 px 侧栏（`#ffffff` 底 + 右 1px `#e4e8ec` 边，物理 x=358），4 个持久入口「加解密 / 密钥库 / 审计 / 日志」；选中项 `#eef2fd`（物理 x 26–345，y 78–125）+ 左侧 2px `#1f4bd0` 指示条（x 23–25）。主任务区：页签条「加密 / 解密」+ 队列胶囊 + 「开始加密」；参数卡（`r_md()` + `line_soft()` 白底）默认只露「加密方式」口令 / 公钥 / 混合、「加密格式」LFEM 容器 / OpenPGP、口令 + 确认口令、`高级选项…` 链接；空态卡片（虚线 `line_soft()` + 暖纸面 `#f7f5f1`）「把文件或文件夹拖进窗口」「或点下面的按钮选择文件（可多选）」「+ 添加文件…」（Normal 描边按钮）；状态栏「本机离线运算 · 文件不上传」。
  - **渐进披露 `p1_adv_open.png`**：点 `高级选项…` 展开——「收起高级」、「高级选项」微标签、`对称算法` AES-256/192/128、`KDF 档位` default / fast / paranoid / compat、`分块大小` 64 KB / 256 KB / 1 MB / 4 MB、开关「加密前压缩明文（文本类更小）」+ `?`、「本机加密，改动任一处都会被发现。」。**`p1_adv_pgp.png`**：切 OpenPGP 后高级区只剩「对称算法」+「ASCII Armor 用文本包裹（体积更大，可复制粘贴）」+「ZIP 压缩后再加密（通用归档格式）」+ `OpenPGP格式…` 提示——KDF / 分块 / deflate 压缩整组隐藏（按格式过滤，非灰显）。
  - **结果抽屉 `p1_drawer.png`**：空队列点「开始加密」→ 页签条下方不弹窗，主任务区底部出现抽屉：「无法开始加密」`#drawer-title` + 右上 ×；深色输出面板（`#1d2637` 标题条 / `#131a26` 正文，物理 y=864–979）里「输出」「文件列表为空：点「添加文件」选择文件，或把文件／文件夹拖进窗口」；底栏「同时记入「查看 → 日志」」+「复制」Normal 按钮；面板白底、边框 `#d2d8de` @ 物理 x=410 / 1549（≈1140 物理 = 760 逻辑 px，`drawer_w()` 生效）、`elev_surface()` 投影。`p1_drawer_closed.png`：Esc 关闭恢复空态；`p1_after_esc.png` / `p1_esc_fixed.png`：**Esc 关弹窗后侧栏高亮回「加解密」（y 78–125）**——修掉了实机发现的「`on_escape` 弹窗分支直接 `snapshot_modal()` 导致侧栏仍高亮刚才入口」的 bug（改走 `set_modal(None)`，见 §3.10 / §3.17）。
  - **暗色 `p1_dark.png`**：侧栏 `#121417`、主区 / 参数卡 `#191c20`、边界 `#24282e`、空态暖纸面 `#1e1c19`、侧栏选中 `#1a2440`；无白块残留。
  - **单屏引导 `p1_guide.png`**：`GUIDE_STEPS = 1`，卡片宽 620 逻辑（物理 x 341–1270）、圆角 `r_xl()`、`elev_3()`；头部与承诺条 `#f7f5f1`、主体 `#ffffff`；OCR：「快速上手」「离线运行 · 文件不上传」「一次说清」「文件只留在这台电脑」「选择方式，拖入文件即可开始」+ 不可交互示意（分段 + 假输入框 + 「加密」块）+ 承诺条「文件只留在这台电脑上处理，不联网、不上传；同名输出自动加序号，不覆盖。」+ 底栏「跳过」「Esc 跳过」「开始使用」（唯一 Action）。`p1_after_guide.png`：完成后写入 `onboarding.json {"seen":true,"version":1,"at":1798181032}`；`p1_guide_replay_125.png`：帮助菜单「快速上手…」可重看。
  - **英文 `p1_en_light.png` / `p1_en_adv2.png`**：Encrypt & decrypt / Vault / Audit log / Log / Advanced options... → Hide advanced / Cipher / KDF profile / Chunk size / Compress the plaintext before encrypting (smaller for text) / Encrypted on this machine; any change anywhere is detected. —— 无中文残留。
  - **缩放与窄窗**：`p1_scale125.png` / `p1_scale125_adv.png` / `p1_dec_125.png`（125% 档切解密页：开始解密、口令／私钥口令、私钥文件、自动识别 .lfem 容器／OpenPGP 报文、hint、空态）；`p1_narrow_125.png`（960×700 物理窗，客户区实得 1402×971）全部控件可见、无横向溢出。
  - **菜单与弹窗回归**：`p1_menu_tools.png` → `p1_tool_dialog.png`（工具弹窗正常）、`p1_key_menu.png` / `p1_vault_menu.png`（密钥库弹窗正常）、`p1_side_log2.png`（侧栏「日志」→ 日志弹窗）、`p1_back.png` 恢复 1612×1151。`p1_with_file.png` 队列仍为空——**队列非空态（`btn-add-files` 出现、文件行、抽屉紧邻队列）本轮未实拍**（原生打开对话框自动化定位不到文件名字段），留待 P2 实机补拍。
  - **可见控件数（整改建议 §9 验收口径，如实复算，不虚报）**：
    - 口径 A「主任务区（页签条 + 参数卡 + 空态）」：HEAD 4 + 13 + 1 = **18** → 新 3 + 11 + 1 = **15（−16.7%）**；
    - 口径 B「整窗全部可见交互控件（顶栏 + 窗口按钮 + 主任务区）」：HEAD 10 + 4 + 13 + 1 = **28** → 新 9 + 4（侧栏）+ 3 + 11 + 1 = **28（0%）**；不含窗口按钮 25 → 25。侧栏 4 项持久导航与顶栏去 `top-log`、`btn-add-files` 入队条件、参数 13→11 互相抵消；
    - 口径 C「参数维度」：HEAD 首屏可见 3（方式 / 算法 / 格式链接）+ 其余须进设置弹窗 → 新首屏可见 **2**（方式 / 格式），算法 / KDF / 分块 / 压缩 / Armor / ZIP 共 6+ 项收进折叠区且按格式过滤、默认不占屏；
    - **结论：按最朴素的整窗计数，「默认主界面可见控件数减少 ≥ 40%」尚未达成（口径 A −16.7%，口径 B 0%）；已达成的是「同屏唯一主执行按钮、无卡片套卡片、参数默认只露 2 维、4 步引导压成单屏」。剩余收敛留给 P2（侧栏可折叠 / 二级入口再合并、参数卡合并为一行、引导与空态继续减字），不在本条目里宣称达标。**
  - **回归**：`cargo test --workspace` **182 passed**（桌面 53 = app 5 + dialog 1 + files 3 + jobs 7 + motion 5 + webauthn 9 + **guards 23** = 设计 21 + 词条 2；i18n 7；core 94；CLI 11；互操作 4；fuzz 3；platform 10）、`cargo check --workspace --all-targets` 零警告；release 构建通过。
- [x] **2026-12-25 整改 UI 建议 P2 首批（动效与原生手感）实机复核**（release 34.79s，150% 缩放，窗口物理 1612×1151，`shots/p2_*.png` + `i18nocr.py` OCR + `p2_fast.py` BitBlt 8ms 采样）：
  - 环境：中文 `LFEM_HOME=E:/lfem-build/uiwork/p2-home`（已建 `vault.json` / `audit.jsonl`）；英文 + `reduce_motion` `p2-en-home`（`appearance.json = {"dark_mode":0,"density_idx":1,"scale_idx":1,"reduce_motion":true,"language":"en-US"}`）；样本 `p2-files/demo.txt`（`Ctrl+O` 入队）与 `demo.lfem`（CLI `lfem encrypt demo.txt -o demo.lfem --passphrase "RightPass#2026"`，408 B）。
  - **可打断、不叠加**：工具菜单开 `p2_menu_tools.png`（面板区 (600,120)=(255,255,255)）→ 直接点「文件」`p2_menu_file_after_tools.png`：旧工具菜单区回背景 `(210,216,222)`、文件菜单展开（OCR「添加文件… ctrl+O / 移除已完成项 / 清空文件列表 / 退出」）→ 再点「工具」`p2_menu_tools_again.png` 无叠加；Esc 后 `p2_after_menu_esc.png` 背景恢复。页签 加密 ↔ 解密 `p2_enc_tab.png` ↔ `p2_dec_tab.png`（OCR：口令 / 私钥口令、私钥文件、自动识别 .lfem、开始解密）无残影。
  - **焦点回触发控件**：工具菜单打开时触发器像素 `(214,220,227)`（`topbar_open`），Esc 后 `(227,231,236)`（`topbar_hover`，`p2_f2_menu_closed.png`），Enter 直接重开 `p2_f3_enter_reopen.png` 触发器回 `(214,220,227)`；英文 `p2_en_menu_open.png` → `p2_en_menu_reopen.png`（«Encryption options... / Detached sign...»）；密钥库 Esc → Enter 重开 `p2_en_vault_esc.png`（侧栏 Vault 高亮）→ `p2_en_vault_enter.png`（«Locked»）；`?` 名词解释 Esc → Enter 重开同一词条 `p2_en_help_closed.png`（无 Glossary）→ `p2_en_help_enter.png`（«Symmetric encryption / Glossary / Index»）。
  - **口令错误一次性轻闪（BitBlt 区域采样：基线均值 → 峰值 → 回落）**：加密页空口令 `enc_pass`：244.53 → 248.17（t≈76ms）→ 244.53（t≈127ms）；两次不一致 `pass2`（区域 (888,224,276,52)）：238.53 → 250.49（t≈74ms）→ 238.53（t≈133ms），同期 `enc_pass` 保持 248.52 不动（只闪错的那个）；密钥库错口令 `vault_pass`：237.27 → 248.73（t≈76ms）→ 245.42（t≈129ms），`p2_vault_flash_0.png` 主口令框上边框 `(195,201,209)` vs 基线 `(180,188,197)`；解密错口令 `dec_pass`（后台批处理 ~200ms 后失败触发 `dec_cue`）：242.08 → 246.57（t≈237ms）→ 242.08（t≈301ms）。慢速 PrintWindow 亦见 `p2_burst_2.png` 边框 `(206,211,217)`。
  - **失败原因就近呈现**：解密错口令 `p2_dec_failed.png` / `p2_dec_err_final.png`：文件行状态「失败」+ 行内消息 `[E_CRYPTO] 第 0 块…`，底部抽屉「开始解密 · 结果」「完成 0 ／ 1 项·0.2s (失败 1·取消 0)」「✘ demo.lfem」「[E_CRYPTO] 第0块认证失败：密文被改、块序被调整或口令/密钥不匹配」；两次不一致抽屉「两次口令不一致」（`p2_pass2_err_final.png`）。密钥库错口令 `p2_vault_flash_7.png`（OCR @593,598）「主口令不正确：核对后重新输入，或勾选「用 Windows 凭据管理器 KEK 解锁」」；英文 `p2_en_vault_badpass.png`（@750,598）«Wrong master passphrase: check it and try again, or check Unlock with the Windows Credential Manager KEK»。
  - **密钥库错误行生命周期**：`vault.json` 不存在时输错口令 → 解锁行下出现「密钥库还不存在：输入主口令后点「解锁／创建」」（`p2_vault_err_c.png` @483,598）；Esc 关闭重开 `p2_vault_reopen.png` 错误行消失（OS KEK 行回 y≈604）；`VaultPass#2026` 点「解锁／创建」成功（`p2_vault_created.png`：已解锁 id `2f390465041ac63a` · 第 0 代 · 自动锁定 900 秒）；锁定后错口令 → 错误行 + 轻闪；英文 `p2-en-home` 同流程（id `9193f3ca97a4cec5`）。
  - **`reduce_motion` 不排帧**：`p2_en_reduce_boot.png` 全英文界面；空闲态连续 6 帧整窗抓图（间隔 0.22s）逐像素差 **0**（5 次对比均 0 diff pixels）；打开工具菜单后 Esc，面板区 (540,60,240,460) 12 次 12ms 采样首帧（t=0）即回基线 245.94（`Leaving` 幽灵首帧即消失）。
  - **队列非空态（补 P1 遗留）**：英文 `p2_en_added.png` 经 `Ctrl+O`（原生对话框标题 «Choose files to add»）加入 `demo.txt` → «Start encryption (1)» «Add files...»、表头 Name / Size / Status / ETA / Progress / Actions、快捷条 Invert；中文解密页 `p2_dec_added.png` 入队 `demo.lfem`。
  - **回归**：`cargo test --workspace` **189 passed**（桌面 60 = app 5 + dialog 1 + files 3 + jobs 7 + motion **7** + webauthn 9 + **guards 28** = 设计 26[含 P2 5 条] + 词条 2；i18n 7；core 94；CLI 11；互操作 4；fuzz 3；platform 10）、`cargo check --workspace --all-targets` 零警告；词库 `zh-CN.txt` / `en-US.txt` 各 **781** 条。
- [x] **2026-12-25 整改 UI 建议 P2 后续（右键菜单 / 破坏性分级 / 空态精简）实机复核**（release 26.94s，150% 缩放 1612×1151，`shots/p2c_*.png` + `i18nocr.py` OCR）：
  - 环境：`LFEM_HOME=E:/lfem-build/uiwork/p2c-home`（zh，已建 `vault.json` / `onboarding.json`）与 `p2c-en-home`（en-US），样本 `p2-files/demo.txt` + `demo.lfem`（`Ctrl+O` 原生对话框加入）。
  - **空态精简 `p2c_empty.png`**：OCR 仅「把文件或文件夹拖进窗口」「或点下面的按钮选择文件（可多选）」「+ 添加文件...」，旧 40px 品牌块与 `ui.empty.note` 长段（含 `.lfem（容器）` / 序号规则）已消失；英文 `p2c_en_undo.png` 同样只剩「Drag files or folders into the window / + Add files...」。
  - **文件行右键菜单**：Pending 行右键 `p2c_ctx.png` 见「在文件夹中显示源文件 / 移除」，菜单边框 `(700,505)–(919,610)` 精确锚定点击点、popover 白底 + `#d2d8de` 边；`Esc` 关闭后焦点回该行，`Shift+F10` 重开同一菜单（`p2c_ctx_shiftf10.png`，OCR「在文件夹中显示源文件」@544,543，锚点取 `sidebar_w()+48` 并夹取到窗口内）；英文 `p2c_en_ctx2.png` 见 «Show source in folder / Remove»。行内动作只留「移除」（x≈1525），不再堆 3 个链接。
  - **队列撤销**：右键菜单点「移除」→ 撤销条「已移除 demo.txt / 撤销」（`p2c_undo_bar.png`），点撤销后两行按原顺序恢复（`p2c_undone.png`）；点「清空列表」→ 空态下撤销条仍可见「已清空 2 项 / 撤销」（`p2c_clear_undo2.png`，修掉「空态提前 return 导致撤销条不渲染」的实机缺陷），点撤销两行恢复（`p2c_clear_undone.png`）；英文 `p2c_en_undo.png` 见 «Removed demo.txt / Undo»，撤销后恢复 `demo.txt`。
  - **不可逆确认**：查看 → 清空日志 → `p2c_confirm_log.png`「清空日志 / 清空后无法恢复 / 清空本次运行的 6 条日志；清空后界面里无法找回。/ 取消 / 清空 6 条」，执行后关闭；英文 `p2c_en_confirm_log.png` «Clear log / Clearing cannot be undone / Clear 5 log entries from this run… / Clear 5 entries»。密钥库选中 `k-e746b63dccfb` → 「吊销所选」→ `p2c_confirm_revoke.png`「吊销密钥 / 吊销后无法恢复 / 吊销密钥 k-e746b63dccfb 后，用它加密的内容将无法再解封；该密钥不会恢复。/ 取消 / 吊销 k-e746b63dccfb」；取消后回到密钥库且选中态保留（`p2c_vault_after_cancel.png`），执行后 `vault.json` `revoked: true`、行内状态 `revoked` 且仍回密钥库（`p2c_vault_revoked_final.png`）——修掉确认弹窗关闭后把来源密钥库一起关掉的缺陷（`ConfirmModal.back`）。
  - **回归**：`cargo test --workspace` **194 passed**（桌面 65 = app 7 + dialog 1 + files 3 + jobs 7 + motion **7** + webauthn 9 + **guards 31** = 设计 29[含 P2 首批 5 条 + P2 后续 3 条] + 词条 2；i18n 7；core 94；CLI 11；互操作 4；fuzz 3；platform 10）、`cargo check --workspace --all-targets` 零警告；词库 `zh-CN.txt` / `en-US.txt` 各 **796** 条。
- [ ] **2026-12-25 P3 导航与落点改版（用户清单 8 项）——代码与守卫已完成，实机复核待人工**：
  - 已落地：侧栏「加解密」父项 + 加密/解密子项（主区方向分段移除）；密钥库/审计/日志去弹窗化为主面板常驻视图（`page_vault/page_audit/page_log`，页头工具行承接原 footer 动作）；侧栏可收起为 56px 纯图标窄栏（持久化）+ 右下角设置图标；顶栏 40→32px、菜单触发器 h24 / fs_sm、窗口按钮 36×24；拖放全程反馈（`drag_hover` + `drag_over::<ExternalPaths>` 2px 主色虚线 + 「松开以添加 N 个文件」，空态文案互换 / 非空态居中胶囊）；清空日志统一 `request_clear_log` 确认路径；词库 **800×2**。
  - **回归**：`cargo test --workspace` **195 passed**（桌面 66、i18n 7、core 94、CLI 11、互操作 4、fuzz 3、platform 10；守卫 32 条 = 3 条落点标记同步改写 + 新增 `dropzone_hover_listener_lives_on_the_queue_pane`）、`cargo check --workspace` 零警告、release 构建成功。
  - **收尾修正**：拖拽移动监听初版挂在根节点，`DragMoveEvent.bounds` 因而是整窗、`contains` 判定恒真（侧栏 / 参数区也会误亮）；已改挂队列区容器 `file-pane`（Capture 阶段整窗收事件、bounds 为本区），并补守卫钉死落点。
  - **待人工实机复核**：① `MENU_X0=138` 下拉左缘与触发器对齐（新品牌块字体度量推算值）；② 折叠态 56px 窄栏图标居中 / 底部按钮竖排 / 持久化重启恢复；③ 真实系统拖拽会话的悬停高亮与「松开以添加 N」提示（截图工具无法模拟系统拖放）；④ 三个主面板视图的滚动 / 工具行 / 确认弹窗回焦点；⑤ 暗色与 125%/150% 缩放档。
- [x] **2026-12-25 界面整改方案 v0.3.0（R01–R12）代码完成 + release 实机截图复核**（`E:/lfem-build/uiwork/r3_*.png`，`LFEM_HOME=E:/lfem-build/uiwork/r3-home`）：
  - **口令与参数（R02/R03/R04）**：`r3_pass.png` 弱口令红条 +「弱 长度不足 8 位，容易被猜出」+ 固定「口令不写入磁盘，只用于本次加解密」+ 二次确认不一致就近报错；`r3_adv.png`「高级加密参数」箭头按钮展开，KDF / 分块 / 压缩 / 认证加密取舍说明与「恢复加密默认值 / 完成」齐备；`r3_weak.png` `fast` + 短口令显示浅色弱组合提示（不拦截）。
  - **配置生命周期与保存语义（R08/R09）**：`r3_settings.png` 设置弹窗只剩外观与语言，底部「恢复默认 / 取消 / 应用」；`r3_dark_preview.png` 暗色草稿即时预览、`r3_after_cancel.png` 取消后恢复亮色，`appearance.json` 终态 `dark_mode:0`。
  - **关于页与可点击性（R10/R11）**：`r3_about.png` 两列只读字段 + 项目主页蓝色外链 + 算法与实现细节默认折叠 + 底部「打开项目主页 / 复制版本信息 / 查看许可证全文」；`r3_about_details.png` 展开细节；`r3_license.png` MIT License 全文弹窗。文件行本地操作与引导跳过均已改按钮形态。
  - **拖拽/队列/状态栏（R05/R06/R07）**：逻辑与守卫已完成，真实系统拖拽悬停四态仍需人工确认（沿 P3 待复核③）；RUI 起拖拽区去暖底并加状态反馈行（见下条）。
  - **回归**：`cargo test --workspace` **199 passed**（桌面 70、i18n 7、core 94、CLI 11、互操作 4、fuzz 3、platform 10；守卫 36 条 = 设计 34 + 词条 2，新增 R 系列 4 条）、`cargo check --workspace --all-targets` 零警告、`cargo build --release -p lfem-desktop` 成功（35.21s）；词库 **847×2**。
- [x] **2026-12-25 RUI 局部修改（7 项）代码完成 + release 实机截图复核**（`E:/lfem-build/uiwork/r4_*.png`，`LFEM_HOME=E:/lfem-build/uiwork/r3-home`）：
  - **拖拽区去暖底（RUI-1）**：空态卡片不再铺 `paper_warm()` / 悬停 `drop_bg()`，与 `file-pane` 的 `surface()` 一致，仅保留 1px 虚线边框（默认 `line_strong()` → 悬停 2px `primary()` → 无效 2px `warn()`）；`paper_warm()` 仅保留给 `render_guide` 承诺条（守卫 `dropzone_uses_surface_and_guide_keeps_warm_paper`）。`r4_home.png` 白底卡片 + 细虚线，与面板同色无 `#F7F5F1` 色块。
  - **拖拽状态反馈（RUI-4）**：空态卡片在说明与「添加文件」之间新增提示行——悬停 `ic::ADD` + `ui.drop.hint`（「松开以添加 N 个文件」`primary_dark()`）、无效 `ic::WARN` + `ui.drop.invalid · <原因>`（`warn_dark()`）、默认不渲染；`ui.drop.invalid` 词条由「不支持该内容，原因见提示 / Unsupported content; see reason below」精简为「不支持该内容 / Unsupported content」。非空窄条共用同一分支（`compact_text` / 图标切换），原说明与 Ctrl+V 粘贴提示未改。
  - **侧栏「加解密」分组（RUI-2，已被 RUI2 取代）**：`nav_group_heading("ui.nav.work")` + 缩进子项 `nav_sub_item(Encrypt/Decrypt)` + 1px 竖向导轨；RUI2 起改为加密 / 解密一级选项（见下条 RUI2）。
  - **高级参数卡内滚动（RUI-7）**：`PARAMS_MAX_H=320` 限高 + `.id("params-scroll").overflow_y_scroll().track_scroll(&app.params_scroll)`，右缘自绘 4px 圆角拇指（`thumb_h = max(24, viewport² / (viewport + max_y))`、`thumb_top = (viewport - thumb_h) × scrolled / max_y`）；`toggle_adv` / `switch_view` 回到顶部并 `on_next_frame` 补一帧重算；`params_wheel_relay` 窗口级 Capture 监听解决 GPUI `occlude()` 控件遮挡滚轮命中（指针停在分段 / 开关 / 输入框 / 按钮上仍可滚）。`r4_adv.png` 展开态视口 277 物理像素、`max_y=193`、拇指 4px 贴右缘；`r4_state_bottom.png` 滚到底可见 KDF/分块/压缩说明与「恢复加密默认值 / 完成」，`r4_after_done.png` 点「完成」收起回顶。
  - **拖拽区保底（RUI-7）**：`FILE_PANE_MIN_H=232`（初版 200 实机裁切空态卡片底部，调至 232 后完整），展开高级参数时 `file-pane` 始终留在表单下方、视口内（`r4_adv.png` / `r4_state_bottom.png`）。
  - **未改项（RUI-3/5/6）**：高级参数折叠逻辑、控件排布、原有文案 / 按钮 / 算法选项 / 安全说明与功能区域顺序均未改动；`params_encrypt` / `params_decrypt` 零改动，未新增弹窗。
  - **回归**：`cargo test --workspace` **200 passed**（桌面 71 = app 7 + dialog 1 + files 3 + jobs 7 + motion 7 + webauthn 9 + guards **37** = 设计 35 + 词条 2；i18n 7、core 94、CLI 11、互操作 4、fuzz 3、platform 10）、`cargo check --workspace --all-targets` 零警告、`cargo build --release -p lfem-desktop` 成功（27.43s）；词库 **847×2**（`ui.drop.invalid` 文案精简，条数不变）。
- [x] **2026-12-25 RUI2 局部修改（第二轮，4 项）代码完成 + release 实机截图复核**（`E:/lfem-build/uiwork/r5_*.png`，`LFEM_HOME=E:/lfem-build/uiwork/r3-home`）：
  - **侧栏底色**：`theme::sidebar()` 亮 `#F9F9F9` / 暗 `#0F0F0F`（`r5_light.png` 采样 `(249,249,249)`、`r5_dark.png` 采样 `(15,15,15)`；主面板亮 `#ffffff`、暗 `#191c20` 不变）。
  - **侧栏层级**：删除 `nav_group_heading` / `nav_sub_item` 与分组导轨、`ui.nav.work` 入口；新增 `nav_view_item`（与 `nav_item` 同款一级样式：`h(px(h_ctl()))`、`px(px(s_3()))`、`icon_sm()`、无 `s_6()` 缩进），展开 / 收起态均为一级的「加密 / 解密 / 密钥库 / 审计 / 日志」；`ui.nav.work` 词条保留在词库但界面不再渲染。
  - **拖放区居中无框**：空态分支 `empty` 容器 `items_center().justify_center().px(24.)`、卡片 `items_center()`、标题 / 说明 `text_center()`；移除卡片 `border_1()` / `border_dashed()` / `border_color()` / `when(hovering, border_2())` 与非空窄条边框 / 底色；`drag_over` 只改 `border_color`（`primary()` / `warn()`），不再切 `border_dashed()`。`r5_light.png` 实测标题 + 按钮中心 x≈973 vs 主面板中心 980.5（视觉居中）；`r5_dark_adv.png` 展开高级参数后拖放区仍居中位于表单下方。
  - **主界面外框加宽 1px**：`render_params` 表单卡、`render_file_pane` 队列区、`page_shell` 页面壳 `border_1()` → `border_2()`（150% 缩放实采 3 物理像素描边 `(228,232,236)`）。
  - **守卫**：`form_scrolls_inside_and_sidebar_groups_directions` 更名并改写为 `form_scrolls_inside_and_sidebar_top_level_options`（断言一级入口、无 `nav_group_heading` / `nav_sub_item` / `ui.nav.work`、`border_2()`）；`empty_state_and_guide_stay_minimal` 改为断言居中 + 禁框线；`dropzone_filter_and_statusbar_match_remediation_plan` 补 `!pane.contains("border_dashed()")`；`sidebar_and_drawer_widths_follow_tokens` 增两模式底色断言。
  - **回归**：`cargo test --workspace` **200 passed**（桌面 71 含 guards 37）、`cargo check --workspace --all-targets` 零警告、`cargo build --release -p lfem-desktop` 成功（25.33s）；词库仍 **847×2** 未改词条。
- [x] **2026-12-26 RUI3 局部修复（第三轮，2 项）代码完成 + release 实机复核**（`E:/lfem-build/uiwork/r6_*.png`，`LFEM_HOME=E:/lfem-build/uiwork/r3-home`）：
  - **点菜单外部收起**：新增 `views::render_menu_backdrop`（`#menu-backdrop`）+ `LfemApp::dismiss_menu_backdrop`；根节点在 `open_menu` / `file_menu` 打开且无弹窗 / 帮助 / 引导时、状态栏之后、菜单面板之前插遮罩（`top(TOPBAR_H)` 以下整窗、`.occlude()`、左 / 右键 `on_mouse_down`）。实机：开「文件」菜单点主区空白后画面与初始零差异；点侧栏只收起不切页；点「工具」触发器切换菜单；空白右键收起。
  - **窗口拖拽只认顶栏**：删除根节点 `#window-drag-surface` 整窗拖拽层（顶栏品牌块与中部空白条的 `WindowControlArea::Drag` 保留），`app.rs` 不再引入 `WindowControlArea`。实机：主内容空白 `(900,950)` 左键拖 `(+120,+60)` 原点不变；顶栏空白 `(1000,22)` 拖动原点正好 `(+120,+60)`。
  - **回归**：`cargo test --workspace` **200 passed**（桌面 71 含 guards 37，`overlays_return_focus_to_their_trigger` 追加 RUI3 断言）；`cargo check --workspace --all-targets` 零警告；`cargo build --release -p lfem-desktop` 成功（27.47s）；词库 **847×2** 未改。

- [x] **2026-12-26 RUI4 品牌 Logo（第四轮，1 项）代码完成 + release 实机复核**（`E:/lfem-build/uiwork/r7_*.png`，`LFEM_HOME=E:/lfem-build/uiwork/r3-home` 亮 / 暗各一张、`r4guide-home` 首次引导态）：
  - **资源**：`apps/desktop/assets/logo.png`（用户提供 `UI区域名称.png` 2048×2048 RGBA → 裁去透明留白 → 256×256 LANCZOS，42 KB，PNG 透明底 + 白色圆角底块 + 蓝色文件/挂锁图形 `#043369`）。
  - **渲染**：`views.rs` 新增 `LOGO_PNG` + `logo(size)`（`gpui::img(Arc<Image>)`，`OnceLock` 复用句柄，GPUI 按字节 id 缓存解码）；顶栏品牌块改为 `.child(logo(20.))`（占位 20×20 与旧「LF」方块一致，`MENU_X0` 锚点不动）、首次引导头部改为 `.child(logo(40.))`；两处不再有「LF」文字徽标与 `action()` 实底。
  - **实机**：`r7_light.png`（顶栏白底上蓝色图形清晰，`r7_brand_zoom.png` 放大确认）、`r7_dark.png`（暗色顶栏显示白色圆角底块图片，`r7_dark_brand_zoom.png`）、`r7_guide.png`（引导头部 40×40 图片 Logo 与标题并排）。窗口任务栏图标未改（GPUI 0.3 的 `WindowOptions.icon` 仅 X11 生效；任务栏 / exe 图标已由 RUI5 接入，见下条）。
  - **守卫**：新增 `brand_logo_uses_provided_image_asset`，改写 `selected_states_do_not_use_primary_fill` 的品牌断言；守卫总数 37 → **38**（设计 36 + 词条 2）。
  - **回归**：`cargo test --workspace` **201 passed**（桌面 72 = app 7 + dialog 1 + files 3 + jobs 7 + motion 7 + webauthn 9 + guards 38；i18n 7、core 94、CLI 11、互操作 4、fuzz 3、platform 10）、`cargo check --workspace --all-targets` 零警告、`cargo build --release -p lfem-desktop` 成功（25.91s）；词库仍 **847×2** 未改。
- [x] **2026-12-26 RUI5 应用内图标 + exe / 任务栏图标（第五轮，2 项）代码完成 + release 实机复核**（`E:/lfem-build/uiwork/r8_light.png` / `r8_dark.png` / `r8_guide.png` / `r8_light_brand_zoom.png` / `r8_dark_brand_zoom.png` / `r8/desktop_full.png` / `r8/exe_big.png` / `r8/exe_small.png`，`LFEM_HOME` 分别 `r8-light-home` / `r8-dark-home` / `r8guide-home`）：
  - **应用内图标（透明底）**：源 `白色区域转透明底.png`（1536×1536 RGBA）的边沿是白底混合残留（半透明白像素），按白底混合模型（基色取不透明像素众数 `#0b3f79`）重算覆盖度 alpha → 去掉白边；内容 bbox 626×680 → 居中放入 680×680 方形透明画布 → 256×256 LANCZOS。`assets/logo.png`（原色深蓝，22.3 KB）+ `assets/logo_dark.png`（暗色主题提亮到 `DK_SIGNAL #5b86f5`，26.4 KB），均为 RGBA PNG。`views.rs`：`LOGO_PNG` + `LOGO_DARK_PNG`，`logo(size)` 按 `theme::mode()` 取图（两个 `OnceLock` 句柄）。
  - **实机（应用内）**：`r8_light.png` 亮色顶栏 20px 透明底深蓝图形在白底清晰（`r8_light_brand_zoom.png` 放大无白边残留）；`r8_dark.png` 暗色顶栏自动换亮蓝变体（`r8_dark_brand_zoom.png`），深蓝原图在该底色上不可读故暗色必须换色；`r8_guide.png` 首次引导头部 40px 透明底图形正常。
  - **exe / 任务栏图标**：源 `UI区域名称.png`（2048×2048 RGBA）裁圆角方块（alpha≥128 主体 bbox 1220×1279 + 6px 抗锯齿边，去掉底部淡影与右下角残留）→ 方形画布 → 7 帧 `assets/icon.ico`（16/24/32/48/64/128/256，72.9 KB）。`build.rs` + `icon.rc`（`1 ICON "assets/icon.ico"`）+ `Cargo.toml` 的 `[build-dependencies] embed-resource = "3"`；本机 GNU 工具链经 PATH 的 `windres` 编译出 `libicon.a` 并 `cargo:rustc-link-arg-bins` 链接进 exe。
  - **实机（exe / 任务栏）**：`ExtractIconExW(exe, -1)` = 1 个图标组，big / small 均可取出（`r8/exe_big.png` / `exe_small.png` 渲染为白底圆角方块 + 蓝锁）；运行中窗口类图标 `GCLP_HICON` 非零（GPUI `load_icon()` 的 `LoadImageW(module, 1, …)` 命中本资源）；桌面截图任务栏按钮显示该图标（`r8/desktop_full.png` 裁剪 `r8/taskbar_zoom*.png`）。
  - **守卫**：`brand_logo_uses_provided_image_asset` 扩充（双变体、256×256、RGBA 颜色类型 6、`mode()` / `LOGO_DARK_PNG`）；新增 `exe_icon_is_embedded_from_provided_asset`；守卫总数 38 → **39**（设计 37 + 词条 2）。
  - **回归**：`cargo test --workspace` **202 passed**（桌面 73 = app 7 + dialog 1 + files 3 + jobs 7 + motion 7 + webauthn 9 + guards 39；i18n 7、core 94、CLI 11、互操作 4、fuzz 3、platform 10）、`cargo check --workspace --all-targets` 零警告、`cargo build --release -p lfem-desktop` 成功（28.26s）；词库仍 **847×2** 未改。

- [x] **2026-12-26 RUI6 关于页「获取更新」（第六轮，1 项）代码完成 + release 实机复核**（`E:/lfem-build/uiwork/r10_about_idle.png` / `r10_checking.png` / `r10_private.png` / `r10b_available.png` / `r10c_latest.png` / `r10en_about_idle.png` / `r10en_private.png`，`LFEM_HOME=E:/lfem-build/uiwork/r8-light-home`）：
  - **关于页**：版本行之后插入 `about_update_row`（84px 标签列 `ui.about.update_label`「更新」+ 状态文案 + 常驻 `btn-about-update`「获取更新」`BtnKind::Normal`，`Available` 时追加 `btn-about-release`「查看 Release」），`modal_about` 在开源协议行前挂载。
  - **状态机**：`UpdateState { Idle, Checking, UpToDate{tag}, Available{tag,url}, Failed{kind,detail} }`、`UpdateFail::{Auth,Parse,Other}`；点击 `about_check_update` 起工作线程 `lfem-update` 调 `lfem_platform::update::latest_release`，`update_rx` 由 120ms `on_tick` 轮询回填 `apply_update` 并写操作日志；`about_open_release` 只对 `https://github.com/` 前缀 URL 调 `cx.open_url`。
  - **平台层（唯一网络出口）**：新增 `crates/lfem-platform/src/update.rs`（约 460 行，5 条单测）：WinHTTP `WinHttpOpen` 自动代理或 `HTTPS_PROXY` 命名代理、`WINHTTP_FLAG_SECURE`、超时 5/8/8/15s、`MAX_BODY` 512 KiB、GET `api.github.com/repos/{repo}/releases/latest`；`DEFAULT_REPO = "wwwergf/lfem"`（`LFEM_UPDATE_REPO` 覆盖）；只读 Token 取 `LFEM_GITHUB_TOKEN` / `GITHUB_TOKEN`（仅请求头、不落盘不进日志；可见 ASCII ≤512 且禁 CR/LF/`;`）；`parse_release_json` 校验 `tag_name` 必填 ≤128 无控制字符、`name` 截 256、`html_url` 仅 `https://github.com/` 前缀且 ≤512（否则 `page_url` 回退仓库 releases 页）；`status_error` 把 401/403/404 归为 `Code::Auth` 并附 GitHub `message` 截 200；`version_is_newer` 忽略 `v` 前缀与 `+build`、预发布低于同核心版本、任一侧不可解析返回 false。根 `Cargo.toml` 的 `windows-sys` features 增 `Win32_Networking_WinHttp`。
  - **实机（中文 / 英文）**：默认私有仓库 `wwwergf/lfem` 匿名请求返回 HTTP 404 → `获取失败（HTTP 404 Not Found）：仓库为私有、不存在或访问受限；可在环境变量 LFEM_GITHUB_TOKEN 中设置只读 Token`（`r10_private.png` / 英文 `r10en_private.png`）；中间态「正在获取 GitHub 最新 Release…」（`r10_checking.png`）；`LFEM_UPDATE_REPO=cli/cli` → `发现新版本：v2.108.0（当前 v0.3.0）` + 「查看 Release」（`r10b_available.png`）；`LFEM_UPDATE_REPO=jqlang/jq` → `已是最新版本（jq-1.8.2）`（`r10c_latest.png`）；空闲态 `r10_about_idle.png` / `r10en_about_idle.png`。私有仓库匿名 404 属 GitHub 行为（不暴露私有仓库存在性），界面已给出 Token 指引。
  - **回归**：`cargo test --workspace` **207 passed**（平台 15 = 原 10 + `update::tests` 5；桌面 73 含 guards 39；i18n 7、core 94、CLI 11、互操作 4、fuzz 3）、`cargo check --workspace --all-targets` 零警告、`cargo build --release -p lfem-desktop` 成功（38.86s）；词库 **857×2**，守卫总数仍 **39**。

---

## 8. 维护约定

1. **改色只改 `theme.rs`**，语义令牌名不变；`DESIGN_SYSTEM.md §2` 同步数值。
2. **新增动效先加 `motion.rs` 包装**：在 `motion.rs` 里把动画句柄与交互状态绑定（`Slot::new(槽位名, 状态)` + `enter_rise / cue / select / breath_dot / looping`），不在 `views.rs` 里直接写 `Animation::new` / `with_animation(`（`guards::motion_is_declarative_and_views_do_not_scatter_animation_keys` 常驻拦截）；新浮层复用 `popover` 四令牌与 `menu_in` / `Leaving`，右键菜单命令与行内链接共用同一批 `LfemApp` 方法。
3. **新增控件先加 `widgets.rs`**，必须带 `id / role / aria_label / hover / active / focus_visible`，并在本文件 §3 登记。
4. **新增弹窗**：走 `panel_sized` + `render_modal` 的 `key` 表（独立动画键），并登记到 §3.10 宽度表与 README 弹窗表。**新增常驻页面**（P3 起）：走 `page_shell / page_head` + `Nav` 分派（§3.20），页头工具行承接动作按钮，不再新增弹窗。
5. 章节号 §3（组件）/ §5（动效）/ §6（对比度）被代码注释引用，重排章节须同步全文引用。
