# LFEM — 本地优先的文件加密与密钥管理工具

**简体中文** | [English](README.en.md)

**Rust 全栈 · 原生桌面 · 默认离线** —— 把「文件加密、OpenPGP 互通、硬件密钥保护的密钥库、防篡改审计」装进一个默认不联网的 Windows 原生应用；唯一的联网出口，是你在「关于 → 更新 → 获取更新」里主动点击查询 GitHub Releases 版本。

LFEM 用同一套 Rust 核心同时驱动命令行 `lfem` 与 GPUI 桌面端 `lfem-desktop`：文件只在本机加解密，不依赖账号、云服务或浏览器内核。它既适合个人与团队保护敏感文件，也提供可审计的格式规格、威胁模型与测试证据，经得起较真。

> 安全边界、攻击者模型、残余风险：[`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md)
> 格式规格、测试矩阵、模糊测试与审计指引：[`docs/AUDIT.md`](docs/AUDIT.md)
> 桌面端界面设计系统：[`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md) · 多语言方案：[`docs/I18N.md`](docs/I18N.md) · 桌面端构建说明：[`apps/desktop/README.md`](apps/desktop/README.md)

---

## 为什么是 LFEM

### 1. 本地优先，只有一个用户触发的联网出口

- 默认不联网：无账号、无云同步、无遥测、无自动更新检查；启动、加解密、密钥库、审计全程不发起任何网络请求，状态栏常驻「本机离线运算 · 文件不上传」。
- 唯一联网出口：关于页的「获取更新」按钮，由你主动点击后经系统 WinHTTP 访问 `https://api.github.com/repos/wwwergf/lfem/releases/latest`，只读取 Release 版本元数据（显示新版本号 / 已是最新 / 失败原因），**不上传任何文件、口令或密钥**。仓库已公开，匿名即可查询；若遇限流或改为私有，可在环境变量 `LFEM_GITHUB_TOKEN` 提供只读 Token（只在本次请求头中使用，不落盘、不进日志）；也可用 `LFEM_UPDATE_REPO` 指向别的仓库（便于测试或分支构建）。
- 文件、口令、密钥材料只在本机内存与磁盘间流转；配置目录默认 `%APPDATA%\LFEM`（可用 `LFEM_HOME` 覆盖）。

### 2. 全栈 Rust，原生而非网页壳

- 从密码学、文件格式到界面全部用 Rust 实现；桌面端基于 **GPUI 0.3 + DirectX 11**，**没有 WebView、Electron、Tauri 或 JS 运行时**——既没有网页沙箱逃逸面，也无需打包一整个浏览器。
- 体积克制：release 构建 `lfem-desktop.exe` 约 15 MB、`lfem.exe` 约 2 MB、`lfem-fuzz.exe` 约 1.7 MB。
- CLI 与桌面端共用同一个核心库，行为、格式与安全策略不会分叉。

### 3. 现代流式加密容器（LFEM v3）

- **Argon2id + 分块 AES-256-GCM**：默认 Argon2id 64 MiB / t=3 / p=1，可选 fast（16 MiB）、paranoid（256 MiB）与 PBKDF2-SHA256 600k 兼容档；对称算法支持 AES-256/192/128-GCM。
- **无尺寸上限、内存 O(1)**：按块流式加解密，分块大小 4 KiB–16 MiB 可配（桌面端预设 64 KB / 256 KB / 1 MB / 4 MB）；支持取消与失败自动清理，不留下半截明文或临时文件。
- **防重排、防截断、防跨容器挪块**：每块 nonce 绑定序号与末块标记，AAD 绑定整个头部哈希；文件尾 footer 携带分块数、明文字节数与整文件内容哈希，解密结束时统一校验并拒绝任何多余字节。
- **对不可信输入保持克制**：头部来自不可信数据，先做字段与 KDF 参数上下界校验（防内存炸弹）；「本代不支持」与「文件损坏/被篡改」用不同错误码区分（`E_UNSUPPORTED` vs `E_FORMAT`），方便上层提示升级而非误报损坏。
- **压缩在加密之前**（DEFLATE），且支持可选的先压缩后加密流程（长度侧信道边界见威胁模型）。

### 4. 一个文件，三种开启方式

| 加密方式 | 谁能解开 | 说明 |
| --- | --- | --- |
| 口令 | 持有口令的人 | Argon2id 派生内容密钥（CEK） |
| 公钥（可多收件人） | 持有对应私钥的人 | RSA-OAEP-SHA256（OpenPGP RSA `.asc` 或 PEM）与 ECDH-P256 + HKDF-SHA256（PEM）自动识别 |
| 混合 | 口令持有者 **或** 任一收件人 | 同一把随机 CEK 既用口令封装，又按各收件人公钥封装 |

桌面端解密按魔数自动识别 `.lfem` 容器与 OpenPGP 报文；容器按 `key_mode` 自动尝试口令与私钥通道，口令错时回退私钥通道。

### 5. 可以和 GnuPG 互相收发

内置 **OpenPGP 子集**：ASCII Armor（CRC-24、流式编解码）、新旧包格式与部分长度、S2K、v4 密钥与子包、RSA 2048/3072/4096 密钥生成、PKESK、SKESK、SEIPD v1（AES-128/192/256 + CFB-128 + MDC）、ZIP 字面量、分离签名 v4（RSA + SHA-256/384/512）。

- 与 **GnuPG 2.4.9** 的 4 项双向互操作测试全部通过：GPG 密钥 → LFEM 解析/加密；LFEM 生成密钥 → GPG 导入/加密 → LFEM 解密；对称口令双向；分离签名双向。
- 安全策略默认收紧：拒绝 SHA-1 自签/绑定、拒绝 <2048 位 RSA、强制过期检查；需要兼容旧资料时用显式开关（`--allow-legacy-sha1` / `--allow-weak-rsa` / `--allow-expired`），并在 stderr 留下安全提示。

### 6. 信封加密密钥库 Vault

Vault 不直接保存「用口令加密的私钥」，而是用一把只在解锁时存在于内存的 **32 字节随机主密钥 MK** 统一加密所有条目，再由多把 KEK 封套保护 MK：

```
封套 A：主口令 ── Argon2id ─────────────► KEK_pw ─┐
封套 B：Windows 凭据管理器随机 32B KEK ──────────┼─► AES-256-GCM 封装 MK
封套 C：DPAPI 保护的 KEK ──────────────────────┤
封套 D：WebAuthn PRF 输出 ── HKDF-SHA256 ──► KEK_w ┘
```

- **多把钥匙开同一把锁**：口令封套与 OS 凭据管理器 / DPAPI / 硬件密钥封套互为主备，任意一把即可解锁。
- **元数据也被认证**：封套与条目密文的 AAD 绑定 `vault_id`、条目 id、名称、类别、时间与轮换/吊销状态；改任何字段都会导致解封或取用失败。
- **可运营的密钥生命周期**：新增、重命名、轮换（旧条目保留为只读 `rotated` 可追溯）、吊销（立即不可读，返回 `E_REVOKED`）；`generation` 单调递增便于判断新鲜度。
- **空闲自动锁定**：默认 900 秒，桌面端每 120 ms 心跳检查并显示倒计时；锁定后内存主密钥被丢弃。
- **并发安全**：写盘持跨进程协作锁并校验代际，检测到其他实例并发写入时拒绝覆盖；临时文件使用独占随机名 + 原子替换。

### 7. 硬件密钥作为信任根（WebAuthn PRF）

- 通过 Windows 原生 `webauthn.dll` 完成注册与断言，按 API 版本自动降级兼容旧系统。
- 认证器返回的 **PRF 输出经 HKDF-SHA256 派生 KEK**，用来解封 Vault 主密钥——**硬件里的私钥从不离开认证器**。
- 校验 `rpIdHash`、UP/UV、`challenge`、`origin`、ES256 签名、凭证 ID 一致性与签名计数器单调，抵御克隆与重放；本机只保存公开信息（凭证 ID、COSE 公钥、AAGUID、sign_count 等），且整份记录经 DPAPI 加密落盘。
- 真机完整回环已验证：注册 → 重启 → 用硬件密钥解锁（`sign_count` 递增、审计记录 `via:"webauthn-prf"`），并用换盐对照确认 PRF 原始盐生效。

### 8. 防篡改的审计日志

- `audit.jsonl` 为 SHA-256 哈希链：每条记录覆盖前序哈希与规范化后的全部字段（长度前缀编码，杜绝字段拼接歧义）。改任意字段、删中间行、调整顺序都会被 `lfem audit verify` 发现。
- **Vault 锚定**：`vault anchor` 把当前 `{entries, head_hash}` 写入 Vault，且锚点只增不减；即使日志被截断或回滚，只要手里有任一次锚点就能发现。
- 覆盖密钥库生命周期、WebAuthn 注册/解锁/移除、口令与封套变更、密钥导出等关键操作；流式 JSONL 校验为 O(1) 内存，并对条数/单行/文件大小设硬上限。
- 诚实边界：单机锚点不能防「整机回滚」，高保证场景需把锚点外送（U 盘、工单、另一台机器）。

### 9. 大文件与完整性工具

- 流式 SHA-256，以及**分块 Merkle 树**（叶子默认 1 MiB，可配 1 B–64 MiB；域分离哈希，奇数节点上提，空输入固定根）。
- 内存 O(log N) 的增量上卷与**包含证明**生成/独立校验（证明深度上限 64，越界参数直接拒绝）。

### 10. 原生桌面体验

`lfem-desktop` 是从零设计的 GPUI 原生壳，而不是把命令行套壳：

- **两栏结构**：32 px 合并顶栏（图片 Logo、五个文字菜单、名词解释、窗口按钮）+ 左侧 232 px 侧栏（加密 / 解密 / 密钥库 / 审计 / 日志，可收起为 56 px 纯图标栏并持久化）+ 主任务区 + 状态栏。
- **渐进披露**：参数卡默认只露「加密方式 / 加密格式」，其余收进「高级选项…」，且按所选格式过滤（OpenPGP 下不显示 LFEM 专有参数）。
- **文件队列**：拖放或系统文件对话框添加（文件夹递归、上限 3000、自动去重）；每行显示类型、大小、状态、进度、速率、ETA；支持取消、重试、定位与按状态筛选；同名输出绝不覆盖，自动追加序号。
- **结果抽屉**：批处理结果、错误与校验信息在主面板底部抽屉呈现，可复制、可留档；Esc 按层级逐层关闭。
- **一屏上手引导**：首次启动用一屏说明核心承诺，之后可从「帮助 → 快速上手…」重看。
- **完整弹窗族**：加密选项、生成/查看密钥、工具、关于、名词解释等统一居中窄卡；密钥库、审计、日志是常驻主面板视图而非弹窗。
- **关于页「获取更新」**：点击后查询 GitHub 最新 Release，就近显示「正在获取 / 已是最新 / 发现新版本 + 查看 Release / 失败原因」；这是全应用唯一的联网操作。
- 亮 / 暗双主题、可关闭动效（`reduce_motion` 不排帧）、zh-CN / en-US 双语（857×2 词条）即时切换、自绘输入控件支持选区与 IME、文件行右键菜单与 `Shift+F10`、破坏性操作分级与可撤销删除、提示与错误就近报错。
- Windows 集成：系统原生文件对话框、凭据管理器、DPAPI、HKCU 右键菜单（免管理员安装，可完整卸载）；GUI 子系统启动**不弹黑色控制台窗口**。
- 品牌图标与 exe / 任务栏图标均已内嵌（亮/暗主题各一套透明底 Logo，多尺寸 `.ico` 资源编进 exe）。

### 11. 把工程纪律变成可执行的护栏

- **39 条源码守卫**固化设计约束：颜色/字号/圆角/阴影只能来自主题令牌，动效只能走声明式槽位，词条只能来自双语词库，浮层必须归还焦点，拖放监听必须挂在正确落点，图标资源与 exe 图标必须为指定文件……把「约定」变成编译后立刻失败的测试。
- **207 个自动化测试全绿**、`cargo check --workspace --all-targets` 零警告：核心算法 94、GnuPG 互操作 4、平台层 15（含获取更新的解析 / 校验 / 版本比较 5 条）、CLI 11、i18n 7、桌面端 73（含 39 条守卫）、模糊器自检 3。
- **确定性模糊测试器**：10 个解析目标、公开语料构造与可回放崩溃样本；系统自审后修复 1 个 Armor 多字节 panic，复测三轮累计 **124 600 次执行、0 崩溃**。
- **安全审计闭环**：2026-12-24 的系统性安全审计发现 17 项问题（4 项 High/Medium + 13 项 Low），全部修复并新增 29 个回归测试，覆盖路径穿越、临时文件竞态、审计限长、凭证记录完整性、文件锁并发、CLI 加固等。
- **文档与实现同步**：格式规格、威胁模型、安全审计、设计系统、国际化方案与测试矩阵均可独立复核。

---

## 功能一览

| 能力 | 你能做什么 |
| --- | --- |
| 文件加解密 | 口令 / 公钥（多收件人）/ 混合三种方式；AES-256/192/128-GCM 分块流式；先压缩或直接加密；自动识别格式；防篡改与截断 |
| OpenPGP | 生成 RSA 密钥；公钥/口令加解密；分离签名与验签；与 GnuPG 2.x 互通 |
| 密钥库 Vault | 主口令 / Windows 凭据管理器 / DPAPI / WebAuthn PRF 多封套保护；条目新增、轮换、吊销、导出；自动锁定 |
| 硬件密钥 | 注册 / 解锁 / 移除 WebAuthn 平台凭证；PRF 派生 KEK，不落盘、不进日志 |
| 审计 | 追加式 JSONL 哈希链 + Vault 锚定；整链校验与流式校验 |
| 完整性 | 流式 SHA-256；分块 Merkle 根与包含证明的生成/验证 |
| 自动化 | 全功能 CLI、稳定退出码、`--json` 输出、可取消任务与失败清理 |
| 桌面端 | GPUI + D3D11 原生界面、拖放四态反馈、队列进度/ETA、结果抽屉、多语言、亮暗主题、右键菜单 |
| 安全测试 | 207 个测试、39 条源码守卫、10 目标模糊器、核心库零 `unsafe`、纯 Rust 解析器 |
| 获取更新 | 关于页主动点击查询 GitHub 最新 Release；显示新版本号并可打开 Release 页面；不下载、不自动安装 |

---

## 项目结构

| 路径 | 产物 | 职责 |
| --- | --- | --- |
| `crates/lfem-core` | 库 | 纯算法：LFEM v3 容器、流式 AEAD 与 KDF、Merkle 树与证明、OpenPGP 子集、Vault、审计链、WebAuthn 校验与 PRF 派生、文件锁 |
| `crates/lfem-platform` | 库 | Windows 平台调用：凭据管理器、DPAPI、HKCU 右键菜单、配置路径、`webauthn.dll` 原生封装、`winhttp.dll` 更新查询（唯一网络出口） |
| `crates/lfem-i18n` | 库 | 零依赖词条库（仅 std）：zh-CN / en-US 各 857 条，编译期内嵌，检测/插值/回退 |
| `crates/lfem-cli` | `lfem.exe` | 容器 / 完整性 / OpenPGP / Vault / 审计 / 右键菜单 全部子命令 |
| `crates/lfem-fuzz` | `lfem-fuzz.exe` | 确定性变异模糊测试器（10 个解析目标，语料/崩溃/摘要落盘） |
| `apps/desktop` | `lfem-desktop.exe` | GPUI 0.3 + D3D11 原生桌面壳、主题/动效/组件库、守卫测试与设计系统 |
| `tools/shader-precompile` | 小工具 | 无 Windows SDK 时调用 `d3dcompiler_47.dll` 预编译 GPUI 着色器 |

依赖方向清晰：`lfem-core` 不调用操作系统 API；平台差异收敛在 `lfem-platform` 与 `apps/desktop`；CLI、桌面端、fuzzer 都只依赖核心库。

---

## 快速开始

环境要求：**Windows 10/11 x64**、Rust 稳定版工具链。仓库的 `.cargo/config.toml` 将构建产物统一放到 `E:/lfem-build`（原作者机器约定），可自行修改或删除该段以使用默认 `target/`。

```bash
# 构建核心 + CLI + fuzz + 着色器工具（默认集合不含 GPUI 桌面端）
cargo build --release

# CLI 产物
E:/lfem-build/target/release/lfem.exe --help

# 桌面端（首次请按 apps/desktop/README.md 预编译 GPUI 着色器）
cargo build --release -p lfem-desktop
E:/lfem-build/target/release/lfem-desktop.exe
```

> 桌面端 exe / 任务栏图标由 `apps/desktop/build.rs` 编译 `icon.rc` 内嵌（GNU 工具链需 PATH 中有 `windres`，MSVC 工具链需 `rc.exe`）。

### 命令行速览

```bash
# 1) 口令加密 / 检视 / 解密（流式，无尺寸上限）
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

# 4) Vault：多封套密钥库 + 审计锚定
lfem vault create --passphrase-file pw.txt
lfem vault add-kek --os --label "Windows 凭据管理器" --passphrase-file pw.txt
lfem vault add-key "部署签名密钥" --material wang.sec.asc --passphrase-file pw.txt
lfem vault list
lfem vault anchor --passphrase-file pw.txt
lfem audit verify

# 5) Windows 右键菜单（HKCU，无需管理员，可完整卸载）
lfem menu install
lfem menu status
lfem menu uninstall
```

退出码：`0` 成功；`2` 用法错误；`3` 认证/口令错误；`4` 已锁定；`5` 吊销/信任失败；`130` 取消；`1` 其他。

### 测试与模糊测试

```bash
cargo test --workspace              # 207 个测试（核心、互操作、平台、CLI、i18n、桌面、fuzz 自检）
cargo test -p lfem-desktop guards   # 39 条设计与词条源码守卫
cargo check --workspace --all-targets

lfem-fuzz --list                    # 列出 10 个解析目标
lfem-fuzz --iters 1500              # 全目标快速回归
lfem-fuzz --target armor --iters 4000
lfem-fuzz --target armor --replay <样本.bin>
```

---

## 安全设计速览

| 主题 | 做法 |
| --- | --- |
| 文件加密 | Argon2id 派生 CEK；HKDF 分离加密密钥与 nonce 前缀；每块 AES-GCM 的 nonce 与 AAD 绑定序号、末块标记与头部哈希；footer 整文件内容哈希 |
| 公钥封装 | RSA-OAEP-SHA256 / ECDH-P256 + HKDF-SHA256；多收件人各自封套；混合模式共享同一 CEK |
| 密钥库 | 随机主密钥 MK 加密条目；多 KEK 封套（口令 / 凭据管理器 / DPAPI / WebAuthn PRF）；AAD 绑定全部元数据 |
| 硬件密钥 | 私钥不出认证器；PRF → HKDF-SHA256 → KEK；签名计数器单调；仅存公开记录且经 DPAPI 加密 |
| 审计 | SHA-256 哈希链 + Vault 锚点；`schema` 版本兼容；流式校验 O(1) 内存 |
| 内存与临时文件 | 敏感中间值用 `Zeroizing` 尽早清零；临时文件独占随机名 + 原子替换 + 失败清理；解密输出默认不越出输入目录 |
| 解析面 | 无 WebView / JS 运行时；纯 Rust 解析器 + 模糊测试；KDF 参数与头部长度有硬上限 |
| 降级与政策 | 弱算法/短密钥/过期证书默认拒绝；兼容开关显式开启并留痕；未知枚举值拒绝而非猜测（`E_UNSUPPORTED`） |
| 联网与更新 | 仅「关于 → 更新 → 获取更新」用户点击时经 WinHTTP 访问 `api.github.com`；TLS 由系统校验；响应上限 512 KiB、按不可信 JSON 校验；Release 链接只接受 `https://github.com/` 前缀；Token 只从环境变量读取 |

密码学原语来自 RustCrypto（`aes-gcm`、`argon2`、`pbkdf2`、`rsa`、`p256`、`sha2`、`hmac`、`hkdf`、`zeroize` 等）。

---

## 已知边界（如实声明）

- **元数据**：容器头部可包含原始文件名、修改时间与大小（可省略）；密文长度与操作时间对旁观者可见。先压缩后加密不隐藏明文长度，存在类似 CRIME 的长度侧信道，整文件加密场景风险较低。
- **OpenPGP 是子集**：仅 RSA（PKCS#1 v1.5 加密 + v4 签名）与 AES-CFB/MDC、ZIP；不支持 ECC/EdDSA、AEAD 包、v5/v6 密钥与 X.509/SMIME。生成的密钥为单一主密钥，私钥包 S2K 强度低于 Argon2id，长期使用建议导入 GnuPG 生成的密钥。
- **锁与锚点是自愿型的**：Vault 与审计的跨进程锁能拒绝另一个 LFEM 实例的并发写入，但不是内核级强制锁；单机 Vault 锚点无法防整机回滚，高保证场景请把锚点外送。
- **内存边界**：解锁后的主密钥/私钥存在于进程内存，`zeroize` 只能尽力清零已丢弃的缓冲区，无法对抗同用户调试权限或休眠转储；剪贴板与命令行参数中的口令可能被同机观察者获取（CLI 对明文口令会给出警告）。
- **WebAuthn 依赖环境**：PRF 需要 Windows API ≥ v8，部分 Windows Hello 断言可能不返回 PRF 输出（此时会明确报错并提示改用口令或 OS KEK）；系统安全弹窗无法自动化注入，相关验证需人工完成。桌面端在 WebAuthn 成功解锁后的进程退出原因尚未定位，仍在排查。
- **交付形态**：尚无安装包、代码签名与自动更新（「获取更新」只查询并显示 GitHub 最新 Release 版本号、提供 Release 页面入口，不下载也不自动安装）；未做 `cargo audit` / SBOM 归档；模糊测试尚未使用覆盖率引导（无 libFuzzer/Sanitizer Coverage 目标）。
- **GUI 框架**：GPUI 0.3 上游 API 仍在快速演进；桌面壳自绘输入控件（光标、选区、UTF-16 索引、IME）在审计时应重点关注。

完整清单见 [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) §7 与 [`docs/AUDIT.md`](docs/AUDIT.md) §8。

---

## 文档

| 文档 | 内容 |
| --- | --- |
| [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) | 资产与安全目标、信任边界、密钥层次、攻击者模型、威胁缓解对照、残余风险 |
| [`docs/AUDIT.md`](docs/AUDIT.md) | 格式与密码学规格、平台层说明、测试矩阵、模糊测试结果、外部审计指引、版本兼容矩阵 |
| [`docs/SECURITY_AUDIT_2026-12-24.md`](docs/SECURITY_AUDIT_2026-12-24.md) | 安全审计发现、修复记录与回归测试清单 |
| [`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md) | 桌面端设计系统：色彩/排版/间距/圆角/阴影/动效令牌、组件规范、无障碍与验收清单、39 条守卫对照 |
| [`docs/I18N.md`](docs/I18N.md) | 多语言方案、词条规范、检测与回退链、词条守卫 |
| [`docs/UI_REFRESH_PLAN.md`](docs/UI_REFRESH_PLAN.md) | 界面整改与迭代记录 |
| [`apps/desktop/README.md`](apps/desktop/README.md) | 桌面端架构、构建步骤（GPUI 着色器预编译）、界面区域与交互说明 |

## 项目状态

- 版本 `0.3.0`，面向 Windows 10/11 x64；核心能力、CLI、桌面端与测试体系均已落地并通过验证。
- `cargo test --workspace` **207 passed**；`cargo test -p lfem-desktop` **73 passed**（含 39 条守卫）；`cargo check --workspace --all-targets` 零警告。
- 许可：MIT（全文见 [`LICENSE`](LICENSE)，`Cargo.toml` 的 `license` 字段同为 MIT）。
