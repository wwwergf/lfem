# LFEM — 本地文件加密管理器（Rust 版）

用 **Rust 全栈**实现：流式认证加密容器、可与 GnuPG 互通的 OpenPGP、信封加密密钥库（Vault）+ OS 信任根、哈希链审计日志，以及命令行 `lfem` 与 **GPUI** 原生桌面端 `lfem-desktop`。

> 安全边界、攻击者模型、残余风险：见 [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md)
> 格式规格、测试矩阵、模糊测试与外部审计指引：见 [`docs/AUDIT.md`](docs/AUDIT.md)
> 桌面端界面设计规范系统（色彩 / 组件 / 排版 / 动效 / 可访问性 / 验收清单）：见 [`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md)
> 多语言（zh-CN / en-US）方案与词条规范：见 [`docs/I18N.md`](docs/I18N.md)
> 桌面端构建（GPUI 着色器预编译）：见 [`apps/desktop/README.md`](apps/desktop/README.md)

---

## 组成

| 路径 | 产物 | 说明 |
| --- | --- | --- |
| `crates/lfem-core` | 库 | 纯算法：LFEM v3 容器（Argon2id + 分块 AES-256-GCM + footer 内容哈希）、流式/可取消、分块 Merkle 哈希与包含证明、OpenPGP 子集（Armor/包/S2K/密钥/PKESK/SKESK/SEIPD+MDC/分离签名）、Vault、审计链、WebAuthn 校验与 PRF 派生 |
| `crates/lfem-platform` | 库 | Windows 凭据管理器、DPAPI、HKCU 右键菜单、配置路径（`%APPDATA%\LFEM`，可用 `LFEM_HOME` 覆盖）、Windows 原生 WebAuthn API（`webauthn.dll`：注册 / 断言 / PRF / 删除平台凭证） |
| `crates/lfem-i18n` | 库 | 零依赖词条库（仅 std）：zh-CN / en-US 各 847 条，`include_str!` 编译期内嵌、`Locale` / `detect` / `ts` / `t` 插值与回退链；桌面端已全量接入，CLI 待接入 |
| `crates/lfem-cli` | `lfem.exe` | 容器 / 完整性 / OpenPGP / Vault / 审计 / 右键菜单 全部子命令 |
| `crates/lfem-fuzz` | `lfem-fuzz.exe` | 确定性变异模糊测试器（10 个解析目标，语料/崩溃/摘要写 `E:/lfem-build/fuzz`） |
| `apps/desktop` | `lfem-desktop.exe` | GPUI 0.3 + D3D11 原生桌面壳（**P1 两栏骨架**：合并顶栏（品牌 Logo 图片 + `LFEM`、五个纯黑文字菜单、右侧只剩 Lucide 书本图标＝名词解释目录、最右 Lucide 线性窗口按钮、窗口拖拽只认顶栏（RUI3：删整窗拖拽层，引导期间禁拖））+ 左侧 `232px` 窄侧栏（加解密 / 密钥库 / 审计 / 日志 4 个持久入口）+ 主任务区（方向分段 → 参数卡默认只露「加密方式 / 加密格式」、其余收进「高级选项…」且按格式过滤 → 文件队列 → 底部可关闭**结果抽屉**）+ 状态栏；**单屏引导**（`GUIDE_STEPS = 1`，写 `onboarding.json`，仅首次自动显示）；整体白底（暖纸面 `paper_warm()` 只用于空态卡与引导承诺条）、弹窗居中窄卡（顶部居中大图标 + 居中标题 + 右上角唯一 ×、圆角完整、四角无白角）；同名输出自动加序号；任务队列含进度/ETA/取消/重试/定位；密钥库（口令 / OS KEK / **硬件密钥 WebAuthn PRF 封套**）/审计日志/日志/工具弹窗；后台作业线程、无控制台窗口） |
| `tools/shader-precompile` | 小工具 | 无 Windows SDK 时调用 `d3dcompiler_47.dll` 预编译 GPUI 着色器 |

所有编译产物、测试临时目录、fuzz 语料都放在 **E 盘** `E:/lfem-build`（见 `.cargo/config.toml`）。

---

## 快速开始

```bash
export PATH="/c/Users/daoke/.cargo/bin:$PATH"      # 本机 cargo 不在默认 PATH
cargo build                                        # 核心 + CLI + fuzz + 着色器工具
E:/lfem-build/target/debug/lfem.exe --help
```

```bash
# 1) 口令加密 / 解密（流式，无尺寸上限）
lfem encrypt report.docx --passphrase-file pw.txt          # → report.docx.lfem
lfem inspect report.docx.lfem --json
lfem decrypt report.docx.lfem --passphrase-file pw.txt

# 2) 完整性：流式 SHA-256、分块 Merkle 根与包含证明
lfem merkle big.iso --leaf-size 1048576 --witness 3 --json > proof.json
lfem proof-verify --root <hex> --leaf <第3叶文件> --proof proof.json

# 3) OpenPGP（与 GnuPG 2.x 互相收发）
lfem pgp keygen --uid "王同学 <wang@example.com>" --passphrase s3cret \
     --out-public wang.pub.asc --out-secret wang.sec.asc
lfem pgp encrypt note.txt --to wang.pub.asc -o note.txt.asc
lfem pgp decrypt note.txt.asc --key wang.sec.asc --passphrase s3cret
lfem pgp sign note.txt --key wang.sec.asc --passphrase s3cret --sig note.txt.sig
lfem pgp verify note.txt --sig note.txt.sig --key wang.pub.asc

# 4) Vault（信封加密密钥库）：口令封套 + OS 凭据管理器 KEK 封套
lfem vault create --passphrase-file pw.txt
lfem vault add-kek --os --label "Windows 凭据管理器" --passphrase-file pw.txt
lfem vault add-key "部署签名密钥" --material wang.sec.asc --passphrase-file pw.txt
lfem vault list
lfem vault anchor --passphrase-file pw.txt      # 把审计链头写入 Vault 锚点
lfem audit verify

# 5) Windows 右键菜单（HKCU，无需管理员；可完整卸载）
lfem menu install
lfem menu status
lfem menu uninstall
```

退出码：`0` 成功；`2` 用法错误；`3` 认证/口令错误；`4` 已锁定；`5` 吊销/信任失败；`130` 取消；`1` 其他。

桌面端（GUI 子系统，启动不弹控制台）：

```bash
# 首次需按 apps/desktop/README.md 预编译 GPUI 着色器到 E:/lfem-build/gpui-shaders
cargo build -p lfem-desktop
E:/lfem-build/target/debug/lfem-desktop.exe

# release
cargo build --release -p lfem-cli -p lfem-fuzz -p lfem-desktop
E:/lfem-build/target/release/lfem-desktop.exe
```

桌面端要点：**P1 两栏骨架 + 视觉令牌收敛**（2026-12-25《整改 UI 建议》P1 全量）——**合并 40px 顶栏**（`TOPBAR_H = 40`，`appears_transparent: true` 隐藏系统标题栏，白底 + 1px 底边线，由 `views::render_topbar` 绘制：左侧品牌 Logo 图片（RUI4 起为 `assets/logo.png` 20×20）+ `LFEM`；五个纯黑文字菜单「文件(F) / 密钥(K) / 工具(T) / 查看(V) / 帮助(H)」平铺无底色块、悬停浅灰圆角底、点击向下展开面板；右侧**只剩一个** Lucide `BOOK_OPEN` 书本图标「名词解释目录」（旧「操作日志」卷轴入口已移除，日志改由侧栏第 4 项与「查看 → 日志…」进入）；最右 Lucide 线性窗口按钮，关闭悬停 `TOPBAR_CLOSE #c42b1e` 红底白图标；RUI3 起窗口拖拽只认顶栏品牌块与中部空白条〔`WindowControlArea::Drag`〕，不再铺整窗 `#window-drag-surface`）。**左侧窄侧栏** `render_sidebar`（`sidebar_w()=232` 逻辑 px，宽 `220–260`，白底 + 右 `line_soft()` 边；4 个持久入口「加解密 / 密钥库 / 审计 / 日志」= `Nav::{Work, Vault, Audit, Log}`，选中态常显：浅靛 `primary_soft()` 底 + 2px `primary()` 指示条 + `primary()` 图标 + `text()` SEMIBOLD，不铺主色实底；点 Vault/Audit/Log 与菜单动作共用同一套加载逻辑并弹出对应弹窗，关弹窗或 Esc 后高亮复位「加解密」）。**主任务区**：页签条（`seg_track` 合并「加密 / 解密」无图标页签 + 中性队列胶囊 + 空队列时只有一枚 `BtnKind::Action`「开始加密」，运行中换 `Danger`「取消任务」，`btn-add-files` 仅队列非空时出现在右侧）+ **参数卡渐进披露**（默认只露「加密方式」口令/公钥/混合、「加密格式」LFEM 容器/OpenPGP、口令 + 确认口令、`高级选项…` 链接；展开后按格式过滤：LFEM 容器 = 对称算法 + KDF 档位 + 分块大小 + 压缩开关，OpenPGP = 对称算法 + ASCII Armor + ZIP 压缩；解密页无折叠）+ 文件队列（空态暖纸面卡片：虚线 `line_soft()` 边 + `bg(paper_warm())` + 40×40 墨色 `action()` 方块 `icon_lg()` + `type_page_title()=22` 标题 + `fs_sm` 说明 + `Normal`「添加文件…」）+ **底部结果抽屉** `render_drawer`（`ResultDrawer { title, text }`，宽 `drawer_w()=760` 随缩放、`popover_bg()/popover_border()/popover_radius()/elev_surface()`、`#result-drawer`、`#drawer-title` `Role::Heading` + `#drawer-x` 关闭、深色 `LOG_*` 输出面板、底栏「复制」`Normal`；Esc 逐层顺序 引导 → 名词解释 → 弹窗 → 结果抽屉 → 菜单；旧 `Modal::Result` / `modal_result` 已删）+ 状态栏。**单屏引导** `render_guide`（`GUIDE_STEPS = 1`，宽 620、`paper_warm()` 头部 + 承诺条、`#guide-heading` `type_page_title()`、mock 示意、唯一 `Action`「开始使用」+「跳过」链接；完成后写 `%LFEM_HOME%\onboarding.json`，可在「帮助 → 快速上手…」重看）。弹窗族（加密选项 / 生成密钥 / 查看密钥 / 密钥库 / 审计日志 / 日志 / 工具 / 关于 / 名词解释）仍是居中窄卡；添加文件/选密钥用 Windows 自带文件对话框（comdlg32，多选）；加密可选 AES-256/192/128-GCM 与口令 / 公钥（RSA-OAEP-SHA256 或 ECDH-P256，可多收件人）/ 混合，以及 OpenPGP（AES-256/192/128，RSA 公钥或口令）；解密自动识别容器/报文并自动尝试口令与私钥通道；输出已存在时在扩展名前自动加 ` (1)`、` (2)`，不覆盖。详见 [`apps/desktop/README.md`](apps/desktop/README.md)。

---

## 测试与模糊测试

```bash
cargo test -p lfem-core -p lfem-platform    # 核心 94 + GnuPG 互操作 4 + 平台 10
cargo test -p lfem-cli                      # 7 个可执行级集成测试 + 4 个单元（H-01/M-01 回归）
cargo test -p lfem-desktop                  # 73 个：后台作业 7（含 en-US 回环）+ 纯逻辑 3 + 原生对话框多选解析 1 + 引导/外观/语言/撤销解析 7 + WebAuthn 桌面集成 9 + 动效 7 + 守卫 39（设计 37[含去蓝化 2 条 + P1 6 条 + P2 首批 5 条 + P2 后续 3 条 + P3 拖放落点 1 条 + R 系列 4 条 + RUI/RUI2 1 条 + RUI4 1 条 + RUI5 1 条] + 词条 2）
cargo test -p lfem-i18n                     # 7 个：双语 key/占位符一致、无残留汉字、助记符唯一、检测优先级、插值回退、界面文案守卫
cargo test -p lfem-fuzz                     # 3 个模糊器自检

E:/lfem-build/target/debug/lfem-fuzz.exe --list
E:/lfem-build/target/debug/lfem-fuzz.exe --iters 1500                 # 全目标，默认种子
E:/lfem-build/target/debug/lfem-fuzz.exe --target armor --iters 4000
E:/lfem-build/target/debug/lfem-fuzz.exe --target armor --replay <样本.bin>
```

当前结果、已修复缺陷（Armor 多字节字符 panic）与每轮执行数据见 `docs/AUDIT.md` §6。

---

## 状态（如实说明）

- 已完成并测试：核心库（94 单测，含 AES-128/192/256-GCM 容器口令 / RSA-OAEP + ECDH-P256 收件人 / 混合封装回环与篡改检测、WebAuthn 注册/断言校验与 PRF→KEK 派生、OpenPGP 统一策略与跨进程协作锁）、GnuPG 2.4 双向互操作（4）、平台层（10：凭据管理器 / DPAPI / 右键菜单 / 路径 / WebAuthn 原生封装与句柄兜底）、CLI 全子命令（7 个 exe 级集成测试）、GPUI 桌面壳（**设计规范系统** `docs/DESIGN_SYSTEM.md` + 令牌化主题/动效模块/统一组件库；P1 两栏骨架（左侧 232px 窄侧栏 4 持久入口 + 主任务区；参数渐进披露默认只露方式/格式、高级折叠按格式过滤；底部结果抽屉 `drawer_w()=760`；单屏引导 `GUIDE_STEPS=1`）+ 去蓝化（主执行按钮 `ACTION` 墨色实底、PRIMARY 只做焦点/链接/选中指示）+ 合并 32px 顶栏（P3 自 40px 降高）：品牌透明底图标（RUI4/RUI5：亮色 `assets/logo.png` 原色深蓝 / 暗色 `assets/logo_dark.png` 提亮变体，按主题切换）+ 5 个纯黑文字菜单 + Lucide 书本图标（仅名词解释目录）+ Lucide 三窗口按钮 + 窗口拖拽只认顶栏（RUI3：删整窗拖拽层，引导期间禁拖）+ 整体白底 + 暖纸面引导承诺条（空态与面板同色白底虚线框，RUI） + 居中窄卡弹窗（顶部居中大图标 / 居中标题 / 右上角唯一 × / 高度封顶 / 无 overflow_hidden 圆角修复）+ 弹窗族 + Windows 原生文件对话框 + `?` 名词解释 + 自动编号 + **硬件密钥（WebAuthn）注册 / 解锁 / 移除** + **P2 首批动效与原生手感**（声明式槽位 `Slot::{enter_rise, cue, select}`、循环只在长任务、可打断幽灵让位、浮层关闭焦点回触发控件、选中/打开态常显、口令错误一次性轻闪 1→0.65→1、密钥库错口令就近报错行、`reduce_motion` 不排帧）+ **P2 后续原生交互**（文件行右键菜单 + `Shift+F10`、行内克制、队列可逆删除撤销条、吊销密钥/清空日志具体对象确认弹窗、空态一句一入口）+ **P3 导航与落点改版**（侧栏「加解密」父项 + 加密/解密子项、密钥库/审计/日志去弹窗化为主面板常驻视图 `page_vault/page_audit/page_log`、侧栏可收起为 56px 纯图标窄栏并持久化 + 右下角设置图标、顶栏 32px、拖放全程反馈 `drag_hover` + `drag_over::<ExternalPaths>` 悬停高亮与「松开以添加 N 个文件」、清空日志统一确认路径；实机复核待人工，见 DESIGN_SYSTEM §7）+ **界面整改方案 v0.3.0（R01–R12）**（高级入口箭头按钮、口令弱/中/强三档与具体原因、固定「口令不写入磁盘」说明、参数取舍与弱组合提示、拖拽四态与队列按状态筛选、状态栏右段常驻高亮「本机运行 · 文件不上传」、设置弹窗只留外观偏好并草稿预览 + 应用/取消/恢复默认、关于页两列折叠与许可证全文、本地操作统一按钮形态；release 实机截图 `r3_*.png` 已核，真实系统拖拽待人工）+ **界面局部修复（RUI / RUI2 / RUI3 / RUI4）**（RUI：拖拽区去暖底改与主面板同色 `surface()`、默认/悬停/无效三态反馈行 + Ctrl+V 提示保留且不改原文案；**RUI2：侧栏底色亮 `#F9F9F9` / 暗 `#0F0F0F`、去掉「加解密」字样而加密 / 解密为一级选项、拖放区在主内容面板左右居中且去除拖拽框、表单卡 / 队列区 / 页面壳外框加宽为 2px**；高级参数折叠不变而表单卡限高 `PARAMS_MAX_H=320` 卡内滚动 + 右缘 4px 细滚动条 + 卡内滚轮中继、`FILE_PANE_MIN_H=232` 使展开后拖拽区仍留在视口内；release 实机截图 `r4_*.png` / `r5_*.png` 已核；**RUI3（2026-12-26）：菜单打开时铺 `#menu-backdrop` 透明遮罩——点面板外任意位置（左 / 右键）收起菜单并消费该次点击，顶栏触发器仍可切换、帮助与窗口按钮照常；删除整窗 `#window-drag-surface`，窗口拖拽只认顶栏品牌块与中部空白条，任意位置左键不再拖窗**，`r6_*.png` 已核；**RUI4（2026-12-26）：顶栏与首次引导头部的「LF」文字徽标换成用户提供的图片 Logo（`views::logo(20/40)` 走 `gpui::img` 渲染，不再有「LF」文字方块与 `action()` 实底）**，`r7_*.png` 已核；**RUI5（2026-12-26）：应用内图标改用用户提供的透明底图（`白色区域转透明底.png` → `assets/logo.png` 亮 / `assets/logo_dark.png` 暗，去掉原图白边并按主题自动选图），exe / 任务栏图标改用 `UI区域名称.png`（白底圆角方块）生成的 7 帧 `assets/icon.ico`——新增 `icon.rc` + `build.rs`（`embed-resource`，资源 ID 1，仅 Windows）内嵌进 `lfem-desktop.exe`，任务栏 / Alt+Tab / 资源管理器与窗口类图标一致**，`r8_*.png` 与桌面任务栏截图已核）；debug/release 均无控制台窗口、真实出窗；实测顶栏按钮最小化/最大化/还原/关闭、各菜单下拉展开与 Esc 逐层关闭、单屏引导「开始使用」/ `→` / `Esc` 跳过 → 写 onboarding.json → 二次启动不再弹出、帮助菜单「快速上手…」重看、Esc/Tab 逐层关闭、原生多选添加、口令/公钥/混合/OpenPGP 加解密、同名自动编号、密钥生成与查看、工具（签名/验签/摘要/Merkle/容器检查/信息）、密钥库全套、审计与日志；73 个单测 = 作业层 7（含 en-US 回环）+ 纯逻辑 3 + 对话框解析 1 + 引导/外观/语言/撤销解析 7 + WebAuthn 桌面集成 9 + 动效 7（含 `Leaving` 幽灵 / 可打断 `Slide` / 轻闪 `cue` 1→0.65→1 / 声明式 `Slot` 键 / 幽灵替换）+ 守卫 39（设计 37[含去蓝化 `action` 对比度与选中态不铺主色 2 条、P1 六条：每屏单一 Action / 暖纸面限用 / popover 共享令牌 / 侧栏与抽屉宽度令牌 / 暖纸面对比度 / 参数渐进披露、P2 首批五条：声明式槽位与视图层不散落 `with_animation` / 循环只在长任务 / 浮层关闭焦点回触发控件 / 口令错误轻闪与就近报错 / 主要命令有菜单或快捷键路径、P2 后续三条：文件行右键菜单与 `Shift+F10` / 破坏性分级与撤销 / 空态与引导精简、P3 一条：拖放悬停监听落点、R 系列四条：口令强度与参数取舍 / 外观与任务参数分离 / 拖拽四态与筛选及状态栏 / 关于页与可点击性统一、RUI/RUI2 一条：表单卡内滚动与侧栏一级选项（消息随 RUI2 更名 `form_scrolls_inside_and_sidebar_top_level_options`）；RUI3 断言并入 `overlays_return_focus_to_their_trigger`（菜单外部点击遮罩 / 顶栏拖拽限定）、RUI4/RUI5 两条：`brand_logo_uses_provided_image_asset`（透明底双变体 Logo 资源、按主题选图与两处挂载）、`exe_icon_is_embedded_from_provided_asset`（`build.rs` / `icon.rc` / 多尺寸 `.ico` 资源）] + 词条 2）（色值/字号/圆角/阴影/弹窗宽度 + 圆角恒等式 + 开关几何 + 亮暗双模对比度断言 + 图标为 Lucide 线性 SVG 掩码 / 无渐变 / 键位不绑 enter·space / 控件进 Tab 序列 / 集合与进度语义 + 单屏引导 Action 唯一））、模糊测试器（3 自检；修复 1 处真实 panic 后 3 个种子 12.46 万次执行 0 崩溃）。全量 `cargo test --workspace` **202 个测试通过**（桌面端 73 个单测含 39 项守卫、`lfem-i18n` 7 项词条一致性（含界面文案守卫 `ui_copy_stays_in_product_language`）；含 2026-12-24 安全审计 H-01/M-01/M-02/M-03 与 L-01～L-13 共 17 项修复的 29 个回归测试，见 `docs/SECURITY_AUDIT_2026-12-24.md`），`cargo check --workspace --all-targets` 零警告。
- 已验证 release 构建：`cargo build --release -p lfem-cli -p lfem-fuzz -p lfem-desktop` 成功（`lfem.exe` 约 2.0 MB、`lfem-fuzz.exe` 约 1.7 MB、`lfem-desktop.exe` 约 15 MB），release 桌面端实测仅出现主窗口（无 Console），原生文件对话框、弹窗与加密流程正常。
- WebAuthn 真机验证（2026-12-24，本机 API v9、平台认证器 `transport=16`）：**完整回环已走通**——探针 `register` → `assert`×2（`sign_count` 0→1→2，PRF 指纹 `0ccc7a6621288e54` 与注册一致）→ `--alt-salt` 换盐对照（PRF 指纹变为 `175f7d83b704734d`，证明断言 V9 字段与 `dwFlags=HMAC_SECRET_VALUES_FLAG` 原始盐生效）→ `delete`；桌面端 release「主口令解锁 → 注册硬件密钥 → 重启 → 用硬件密钥解锁」（`webauthn.json` `sign_count` 0→1、`vault.json` 出现 `w-a3a74e74[raw]:webauthn-prf`、审计 `vault.unlock {"via":"webauthn-prf","sign_count":1,"transport":16}`）。取消路径、未解锁/未绑定提示照旧成立。
- 未完成 / 已知限制：系统 Windows Hello 弹窗在独立输入桌面，自动化脚本无法注入点击/PIN（`SetCursorPos` 返回 0、UIA 枚举不到按钮），真机验证依赖人工操作、无法自动回归；「移除硬件密钥」未在真机走成功样本（仅单测与失败路径）；**桌面端在 WebAuthn 成功后进程退出**原因未定（落盘与审计完整、无 panic/事件日志；取消路径实例存活 40+ 分钟、后台空闲实例存活 14+ 分钟 ⇒ 与后台/时长无关，只与成功路径相关）；桌面 UI 自动化测试、安装包/代码签名/自动更新、`cargo audit`/SBOM、`cargo-fuzz` 覆盖率引导目标。详见 `docs/AUDIT.md` §8。
