# LFEM 威胁模型（Threat Model）

> 适用版本：0.3.0（Rust 版）。
> 配套文档：[`docs/AUDIT.md`](AUDIT.md)（规格、测试矩阵、外部审计指引；**版本代际与兼容性矩阵见其 §10**）。

本文回答三个问题：**保护什么**、**防谁**、**防不住什么**。每条结论都尽量指向代码位置或测试，方便审计者核对。

---

## 1. 资产与安全目标

| 资产 | 位置 | 目标 |
| --- | --- | --- |
| 文件明文 | 用户磁盘 / 剪贴板之外的一切落盘产物 | 机密性 + 完整性 |
| 用户口令 / 对称密钥 | 只在内存中短暂存在 | 不落盘、不进日志、不进崩溃信息 |
| PGP 私钥、Vault 密钥材料 | 磁盘上的 Armor / Vault JSON；内存 | 静态加密；访问受信任根约束 |
| Vault 主密钥 | 只以「封套（wrap）密文」形式落盘 | 无信任根不能解封 |
| 审计日志 | `%APPDATA%\LFEM\audit.jsonl` | 追加式、防篡改、可检测截断（配合外部锚定） |
| 系统集成状态 | `HKCU\Software\Classes\…\shell\LFEM.*` | 仅当前用户写入、可完整卸载 |

**非目标**：不提供「终端已被攻陷后的保密」。任何需要在本机内存里解密的工具都无法对抗以同一用户身份运行、拥有调试权限的攻击者。

---

## 2. 组件与信任边界

```text
              ┌─────────────────────────── 用户 ───────────────────────────┐
              │  口令、私钥、要加密的文件；接受对话框里的明文/口令         │
              └───────────────┬───────────────────────────────┬─────────────┘
                              │                               │
                 ┌────────────▼────────────┐      ┌───────────▼───────────┐
                 │  lfem-cli（无状态）      │      │  lfem-desktop (GPUI)  │
                 │  crates/lfem-cli         │      │  apps/desktop         │
                 └────────────┬────────────┘      └───────────┬───────────┘
                              │  只依赖 core / platform       │
                              └───────────────┬───────────────┘
                                              │
                     ┌────────────────────────▼─────────────────────────┐
                     │  lfem-core：容器 / OpenPGP / Merkle / Vault /     │
                     │  审计链 / WebAuthn 校验（纯算法，无 OS 调用）      │
                     └────────────────────────┬─────────────────────────┘
                                              │
                     ┌────────────────────────▼─────────────────────────┐
                     │  lfem-platform：路径、Windows 凭据管理器、DPAPI、 │
                     │  右键菜单、原生 WebAuthn（webauthn.dll）、         │
                     │  更新查询（winhttp.dll，唯一联网出口）             │
                     │  （全部 Windows API 集中在此）                    │
                     └────────────────────────┬─────────────────────────┘
                                              │
                     OS：凭据管理器 / DPAPI / Windows Hello 平台认证器 / 用户配置文件
```

**边界假设**

1. 依赖方向严格单向：`cli/desktop → core + platform → OS`；`core` 不含任何 OS 调用（便于审计与跨平台测试）。
2. 所有**不可信输入**都穿过 `lfem-core` 的解析入口：容器头与分块、Armor 文本、OpenPGP 包/报文、密钥块、Vault JSON、审计 JSONL、CBOR / COSE / authenticatorData。它们只允许返回 `Ok` 或 `Err`，不得 panic（由 `lfem-fuzz` 持续验证，见 AUDIT.md §6）。
3. 信任根只存在于 OS 或硬件认证器：Windows 凭据管理器（当前用户登录凭据保护）、DPAPI（用户+机器绑定）、WebAuthn PRF（认证器内派生）。
4. **网络**：唯一出站连接在 `lfem-platform::update`（WinHTTP），且只在用户于「关于 → 更新 → 获取更新」点击后发起；目标固定 `https://api.github.com/repos/{repo}/releases/latest`。启动、加解密、Vault、审计、CLI 均无网络调用。

---

## 3. 信任根与密钥层次

### 3.1 LFEM v3 容器（文件加密）

```text
口令 ──Argon2id(salt)──► CEK ──HKDF(salt, "LFEM3/enc/v1")────► 分块 AES-GCM 密钥（256/192/128）
                                └─HKDF(salt, "LFEM3/nonce/v1")► 7 字节 nonce 前缀

公钥收件人（可多个）：
  CEK（随机内容密钥）── RSA-OAEP-SHA256(收件人 RSA 公钥) ──────────► 收件人封套（OpenPGP RSA .asc / PEM）
                      └─ ECDH-P256(临时私钥, 收件人 P-256 公钥) ─HKDF-SHA256─► 收件人封套（PEM SPKI）
混合模式：同一把 CEK 既用口令（Argon2id 派生 KEK）封装，又按每个收件人公钥封装；任一凭据可解。
```

- 对称算法可选 `aes-256-gcm`（默认）/ `aes-192-gcm` / `aes-128-gcm`；密钥模式 `passphrase` / `wrapped`（收件人）/ `hybrid`。收件人封套与 AEAD 均带认证；错误口令或不属于本容器的私钥在首块（或封套解封时）即失败，桌面壳在口令通道解锁 KEK 但首块认证失败时会回退私钥通道。
- 默认 KDF：Argon2id 64 MiB / t=3 / p=1；CLI 可选 `fast`（16 MiB/t=1，测试用）、`paranoid`（256 MiB/t=4/p=2）、`compat`（PBKDF2-SHA256 600k，兼容性档）。
- 每块 nonce = `前缀(7) || seq(u32 BE) || last(u8)`；AAD = `SHA-256(头部 JSON)(32) || seq || last`。块重排、截断、跨容器挪块、改头部字段都会触发认证失败。
- 文件尾 footer 携带分块数、明文流字节数与**整文件内容哈希**（SHA-256 链式吸收 `magic||len||header` 与每一块的 `len||密文||tag`），解密结束时统一校验并在之后拒绝任何多余字节。
- 头部 KDF 参数来自不可信输入，`derive_key` 先做上下界校验（Argon2id 8 MiB–1 GiB、t 1–16、p 1–8；PBKDF2 10k–20M）。

### 3.2 Vault（信封加密，存储 PGP 私钥/对称密钥）

```text
                 ┌── 封套 A：口令 ── Argon2id(salt) ──► KEK_pw ─┐
随机主密钥 MK ───┼── 封套 B：OS 凭据管理器随机 32B KEK ────────┼─► AES-256-GCM 封装 MK
（32B，仅内存）  ├── 封套 C：DPAPI 保护的 KEK ────────────────┤   （AAD 绑定 vault_id/封套 id/类型/标签）
                 └── 封套 D：WebAuthn PRF 输出 ──HKDF──► KEK_w ─┘
每个密钥条目：MK 加密（AES-256-GCM，AAD 绑定 vault_id、条目 id/名称/类别/时间/轮换与吊销标记）→ Vault JSON
```

- 封套密文或 AAD 覆盖的任一字段（`vault_id`、封套 `id`、`kind`、`label`）被改动 → 解封失败。
- 条目密文或 AAD 覆盖的元数据（`id`/`name`/`kind`/`created`/`updated`/轮换与吊销标记）被改动 → 取密钥材料时报 `E_CRYPTO`（改名、吊销、轮换标记由 Vault API 以新 AAD 重新封装）。
- **自动锁定**：`Vault::tick(now)` 在空闲超过 `auto_lock_secs`（默认 900s，0 表示禁用）时丢弃内存主密钥；桌面壳每 120ms 心跳调用，并在菜单栏右侧徽标显示倒计时。
- **吊销**：`revoke_key` 后该条目任何读取都返回 `E_REVOKED`（退出码 5），密文不再可解。
- **轮换**：`rotate_key(old, new_material)` 写入新条目（新 id），旧条目标记 `rotated` 并保留只读可追溯；`generation` 单调递增，便于外部判断新鲜度。
- **审计锚定**：`set_audit_anchor` 只接受 `entries` 不小于当前锚点的值，禁止回退。

### 3.3 WebAuthn 解封私钥（PRF）

**实现状态（2026-12-24）**：核心校验、平台原生调用、桌面端卡片与三条流程均已接入（详见 AUDIT.md §3.6）。`apps/desktop/src/webauthn.rs` 只把公开信息写入 `%APPDATA%\LFEM\webauthn.json`（凭证 ID、COSE 公钥、AAGUID、签名计数器、`prf_enabled`、API 版本、传输方式），**不存 PRF 输出、不存 KEK**；该文件自 M-03 修复（2026-12-24）起整体经 **DPAPI 加密**落盘（entropy 绑定用途域串，blob 自带完整性校验，本地篡改 signCount 会解密失败报 E_TRUST 而非静默回退 0），写入为随机临时文件 + 原子 rename，`sign_count` 解析必填，损坏文件报错浮出 UI 而非当作未注册；PRF→KEK 只在内存中经 `derive_kek_from_prf`（HKDF-SHA256，域分离）得到，作为 Vault 的 `kind="raw"`、`label="webauthn-prf"` 封套解开主密钥，解锁走 `Vault::unlock_with_kek_wrap(wrap_id, &kek)`（只解指定封套，不碰口令/OS KEK 封套）。

- **注册校验**（`webauthn::verify_registration` 与桌面端 `finish_register`）：`clientDataJSON` 的 `type=="webauthn.create"`、`challenge` 等于本次随机挑战的 base64url、`origin=="https://lfem.local"`、`crossOrigin` 不得为 true；`rpIdHash == SHA-256("lfem.local")`、UP 置位、UV 置位（策略 required）、`AT` 置位、凭证 ID 非空且与 `authenticatorData` 内嵌 COSE P-256 公钥一致（桌面端另校验平台返回的凭证 ID 等于记录值）；`prf` 输出从 `clientExtensionResults` 或平台直接返回的字节中提取，**取不到 PRF 输出时明确报错且不创建封套/不改 Vault**。
- **断言校验**（`webauthn::verify_assertion` 与桌面端 `verify_assertion_with_record`）：`rpIdHash == SHA-256(rpId)`、UP 必须置位、按策略要求 UV、`sign_count` 不得回退（防克隆重放；成功解锁后把新 `sign_count` 写回 `webauthn.json`）、`clientDataJSON` 的 `type=="webauthn.get"`、`challenge` 等于调用方给出的随机挑战、`origin` 精确匹配、COSE EC2 P-256 公钥与 ES256 签名；平台返回的凭证 ID 必须等于已注册凭证 ID。
- **PRF 盐**：`SHA-256("LFEM-WEBAUTHN-PRF-SALT-V1|" || label)`；认证器返回的 `prf.first` 经 `HKDF-SHA256(output, salt="LFEM-WEBAUTHN-KEK-V1", info="vault-master-wrap")` 得到 32 字节 KEK——**私钥从不离开认证器**。
- **平台调用安全约束**（`lfem-platform::webauthn`）：调用线程处于 STA（`CoInitializeEx`）；模态 API 必须传有效父窗口句柄（`resolve_owner` 对 0 兜底前台/外壳/桌面窗口），否则 `NTE_INVALID_PARAMETER`；PRF 盐以 `WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG` 标明「原始 32 字节 HMac-Secret 盐」、仅 API ≥ v8 启用；`dwFlags`/版本字段按 `WebAuthNGetApiVersionNumber()` 降级，避免向旧系统传高版本结构。
- **审计**：注册写 `vault.wrap.add`（`via:"webauthn-prf"`、`replaced`、`credential`）+ `vault.webauthn.register`，失败写 `vault.webauthn.register.fail`；解锁写 `vault.unlock`（`via:"webauthn-prf"`、`credential`、`sign_count`、`transport`），失败写 `vault.unlock.fail`（含 `no-prf-output`）；移除写 `vault.webauthn.remove` / `.remove.fail`。
- **局限**：PRF 依赖认证器与 Windows 实现（需 API ≥ v8；部分 Windows Hello 断言可能不返回 PRF 输出，此时界面提示改用主口令/OS KEK 解锁并写失败审计）；LFEM 无法验证认证器固件是否真的不导出私钥，只验证断言签名与签名计数器；**真机验证（2026-12-24，API v9、平台认证器）已走通完整回环**——探针注册/断言/换盐对照/删除 + 桌面端「注册 → 重启 → 用硬件密钥解锁」（PRF 32B、`w-a3a74e74[raw]:webauthn-prf` 封套创建、`sign_count` 0→1、审计 `vault.unlock {via:"webauthn-prf",sign_count:1,transport:16}`；换盐后 PRF 指纹改变，证明 V9 字段与 `dwFlags=HMAC_SECRET_VALUES_FLAG` 原始盐生效，证据见 AUDIT.md §3.6）。**限制**：系统 Hello 弹窗无法脚本注入（独立输入桌面、`SetCursorPos` 返回 0、UIA 枚举不到按钮），真机验证依赖人工 PIN，不能做自动化回归；**移除流程**未在真机走成功样本（仅单测 + 失败路径）；**桌面端在成功后的进程退出**原因未定（与取消路径/空闲时长无关，只与成功路径相关；见 AUDIT.md §3.6 末段与 §8 第 1 条）。

### 3.4 审计日志（SHA-256 哈希链）

- `%APPDATA%\LFEM\audit.jsonl`，每行一条 `AuditEntry{schema,seq,time,event,actor,details,prev_hash,hash}`；`hash = SHA-256(前序字段规范化编码 || prev_hash)`。`schema`（当前 1，缺省补 1）**不参与哈希**，只标明条目的字段布局代际：旧日志无此字段也能原样通过校验；读到 `schema > 1`（未来版本日志）返回 `E_UNSUPPORTED` 提示升级，`schema == 0` 视为非法（`E_FORMAT`）。
- `audit verify` 校验整条链：改任何字段、删除中间行、调整顺序都会被发现。
- **错误码区分**：容器 / Vault / 审计中「合法但本程序这一代不支持」的版本、算法、模式、压缩标识与旧代际魔数统一返回 `E_UNSUPPORTED`；「结构损坏、被篡改、字段越界」仍返回 `E_FORMAT`。详细矩阵见 `AUDIT.md` §10。
- **防不住的**：拥有写权限的人可以把日志**截断**（只保留前缀）或整文件删除/回滚。LFEM 的应对是「外部锚定」：`vault anchor` 把此刻的 `{entries, head_hash}` 写入 Vault（且不可回退）。审计者只要持有任意一次导出的锚点，就能发现日志比锚点短或头哈希不符。**锚点本身若只存在同一台机器上，整机回滚仍不可防**——高保证场景需把锚点抄送到外部（打印、邮件、工单、另一台机器）。

### 3.5 获取更新（唯一网络出口）

- **触发**：仅桌面端关于页「获取更新」按钮（`LfemApp::about_check_update`）；同一时刻最多一个工作线程调用 `lfem_platform::update::latest_release`，结果经 channel 回到 `on_tick` 更新状态机。CLI、核心库与桌面端其它路径均不发起网络请求。
- **请求**：`GET https://api.github.com/repos/wwwergf/lfem/releases/latest`（`LFEM_UPDATE_REPO` 可覆盖仓库名，经 `validate_repo` 限为 `owner/name` 字符集）；请求头 `Accept: application/vnd.github+json`、`X-GitHub-Api-Version: 2022-11-28`、User-Agent `LFEM-Desktop/{版本}`；可选 `Authorization: Bearer <token>`（`LFEM_GITHUB_TOKEN` 优先、其次 `GITHUB_TOKEN`，仅 ASCII 可见字符、拒绝 CR/LF 防头注入；不落盘、不进日志）。
- **传输**：WinHTTP，`WINHTTP_FLAG_SECURE` + 系统 TLS 证书校验（不关闭校验、不降级到 HTTP）；超时 5/8/8/15 s；优先 `HTTPS_PROXY` 命名代理，否则系统自动代理（`AUTOMATIC_PROXY`）。
- **响应**：视为不可信输入——上限 `MAX_BODY = 512 KiB`，UTF-8 校验，`serde_json` 解析后只取 `tag_name` / `name` / `html_url` / `published_at` / `prerelease`；`tag_name` 必填、≤128 字符且无控制字符；`html_url` 仅在 `https://github.com/` 前缀时用于「查看 Release」按钮，否则退回仓库 Releases 页（`ReleaseInfo::page_url`）；非 200 按状态码分类（401/403/404 → `Code::Auth`，其余 → `Code::Io`），任何异常只返回错误不 panic。
- **版本比较**：`version_is_newer` 只比较「主.次.修订」三元组与预发布后缀；无法解析的 tag（如 `jq-1.8.2`）视为「已是最新」，不误报可更新。
- **不做的**：不下载、不落盘、不解压、不执行任何下载物；无自动检查、无后台轮询、无遥测。

---

## 4. 攻击者模型

| 编号 | 攻击者能力 | 示例 |
| --- | --- | --- |
| A1 | 只拿到密文/磁盘镜像/备份，不知道口令与信任根 | 偷走 U 盘、云盘泄漏、旧电脑硬盘 |
| A2 | 可主动修改存储内容（容器、PGP 报文、Vault JSON、审计日志、密钥文件） | 篡改密文、替换公钥、重放旧版本、删日志尾 |
| A3 | 投喂恶意/畸形输入 | 构造的 Armor、超深 CBOR、超大长度字段、坏 MPI、带多字节字符的 Armor 文本 |
| A4 | 本机同一用户下的恶意进程/恶意软件 | 读进程内存、截屏、键盘记录、注入 |
| A5 | 设备丢失/被盗，且屏幕锁定或用户已退出 | 捡到已锁定的笔记本 |
| B1 | 恶意或失陷的收件人/发件人 | 拿到私钥的对方伪造签名、篡改再加密 |
| B2 | 供应链/构建环境 | 依赖被投毒、构建产物被替换 |
| B3 | 网络中间人 / 伪造更新响应 | 仅在获取更新时：劫持 DNS/代理、返回伪造 Release JSON 或恶意链接 |

明确不在范围内：OS 内核/固件/虚拟化层被控；针对 Rust 编译器或密码库实现的物理侧信道（功耗、缓存计时）攻击；对端 GPG 实现的漏洞；用户自愿把明文/口令贴到不安全渠道。

---

## 5. 威胁与缓解对照

| 威胁 | 场景 | 缓解 | 验证 |
| --- | --- | --- | --- |
| 离线口令爆破 | A1 拿到 `.lfem` 或 Vault JSON | Argon2id 64 MiB/t=3 默认；口令输入不落盘、零化（`Zeroizing`）；KDF 参数上界防 DoS | `container` 单测、`cli` 集成测试、`fuzz container/vault` |
| 密文篡改/块重排/截断/拼接 | A2 | 分块 AEAD + AAD 绑 `header_hash/seq/last`；footer 整文件哈希；footer 后禁止多余字节；非末块必须满块 | `container` 8 个单测、`cli container_roundtrip_tamper…` |
| 修改容器头（如降 chunk、换 KDF、改文件名） | A2 | `header_hash` 进入 AAD 与密钥派生，任何字段改动都解不开 | 同上 |
| 解压炸弹 | A3 | 明文长度受 `chunk_size` 上界约束；解码输出有界缓冲；流式写临时文件 | `container` 单测、`fuzz` 预算闸门 |
| 头部声明超大 KDF 参数 | A3 | `KdfSpec::validate` 上下界 + CLI/fuzz 的预算检查（fuzz 只放行 ≤32 MiB/t≤2/p≤2、PBKDF2 ≤200k） | `kdf` 单测、`fuzz` |
| 畸形解析输入导致崩溃/内存放大 | A3 | 所有长度字段有上限（包体 1 MiB、header 1 MiB、包数量、CBOR 深度等）；`fuzz` 持续回归 | `lfem-fuzz`，本轮发现并修复 1 处 Armor panic |
| 口令被命令行/进程表窥探 | A4 / 误用 | CLI 支持 `--passphrase-file`、`--passphrase-env`、环境变量；帮助与文档推荐文件/交互输入 | `cli` 集成测试 |
| 明文残留在失败输出 | 任何解密失败 | 输出写同目录临时文件（`AtomicOut` / `OutFile`），成功才 `rename`，失败 `Drop` 清理；PGP 解密只有 MDC 通过且返回 `Ok` 才可信 | `cli` 集成测试断言无残留 |
| 覆盖已有文件 | 误操作/诱导 | 默认拒绝覆盖，需显式 `--force`/界面确认 | `cli container_roundtrip…` |
| 私钥文件被冒用/替换 | A2 | 导入时验证自签名/子密钥绑定签名与密钥标志；加密前检查密钥未吊销、具备加密标志 | `pgp/key` 解析逻辑与单测、`pgp_gpg` 互操作 |
| 伪造 PGP 签名/篡改签名报文 | B1 | 分离签名 v4 RSA PKCS#1 v1.5 + SHA-2 系列，校验签名类型、哈希算法、签发者 key id、左 16 字节摘要；SEIPD+MDC 校验 | `pgp_gpg::detached_signature_both_directions` 等 |
| 对称 PGP 报文口令爆破 | A1 | SKESK v4 iterated+salted S2K（SHA-256，coded count 0xE0）；注意：抗内存困难性弱于 Argon2id，属于 OpenPGP 标准约束 | `pgp_gpg::symmetric_passphrase_both_directions` |
| Vault 封套/条目被替换或改元数据 | A2 | GCM AAD 绑定 `vault_id`、封套/条目 id、类型、标签、名称；`unlock_with_kek_wrap` 只解指定 `raw` 封套，解不开返回 `E_AUTH` 且不改状态 | `vault` 10 个单测、`cli vault_lifecycle…` |
| 拿到 Vault JSON 但无信任根 | A1 | 只有封套密文；无口令/KEK 无法解出主密钥 | 同上 |
| 离开工位未锁屏 | A5 / 内部 | 空闲自动锁定（默认 15 分钟）+ 界面倒计时 + 手动锁定；锁定时丢弃内存主密钥 | `vault` 单测、`cli` 集成测试 |
| 已吊销密钥继续被使用 | 内部治理 | `revoke_key` 后读取即 `E_REVOKED` | `vault`/`cli` 测试 |
| 审计日志被改/删中间行 | A2 | 哈希链；`audit verify` 报首个断点 | `audit` 单测、`cli` 测试 |
| 审计日志被截断/回滚 | A2 | 外部锚定（计入 Vault、不可回退）；锚点需外送才防整机回滚 | `vault` 锚定单测、`cli` 测试 |
| 断言重放/克隆认证器 | A4 / B1 | challenge 随机、origin 精确匹配、sign_count 不回退、UP/UV 策略；桌面端断言后校验平台返回的凭证 ID 等于记录 ID 并写回 `sign_count` | `webauthn` 7 个单测（core）+ 桌面 `webauthn.rs` 8 个单测 |
| 恶意/畸形 WebAuthn 响应（改 clientData、换凭证、PRF 缺失） | A2 / A3 | 注册与断言都先校验 clientDataJSON（type/challenge/origin/crossOrigin）再走签名校验；凭证 ID 必须一致；无 PRF 输出时报错且不改 Vault；平台层对错误名做白名单映射 | 上述单测 + `fuzz cbor/cose/authdata` |
| 获取更新被伪造 / 响应畸形 / 头注入 | B3、A3 | WinHTTP 系统 TLS 证书校验（不关闭、不降 HTTP）；只解析 JSON 元数据、不执行内容；响应 ≤512 KiB；`tag_name` 必备且限长；链接只接受 `https://github.com/` 前缀；仓库名与 Token 走白名单字符校验（拒绝 CR/LF） | `platform` update 5 个单测、实机 `r10*` 截图（404 / 新版本 / 已是最新三态） |
| 右键菜单劫持/残留 | 安装/卸载 | 只写 `HKCU\Software\Classes`，无需管理员；`menu status/uninstall` 可核对和完整删除；安装记录 exe 绝对路径 | `platform` 15 个单测（含 WebAuthn 5 个、更新检查 5 个）、`cli menu_install_status_uninstall…`（隔离注册表根） |
| 释放构建缺着色器等打包问题 | 构建 | 着色器预编译到 E 盘并由 `GPUI_SHADERS_DIR` 注入 | `apps/desktop/README.md` |

---

## 6. 元数据暴露（加密不保护的部分）

LFEM 不试图隐藏以下信息，使用时应默认它们会泄漏：

| 对象 | 明文可见字段 |
| --- | --- |
| `.lfem` 容器头 | 版本、算法、密钥模式、KDF 档位与参数、salt、分块大小、原始文件名（如提供）、mtime、原始大小、是否压缩、收件人指纹（公钥模式）、创建时间 |
| 容器长度 | 近似泄漏原文件大小（压缩后大小按块对齐） |
| OpenPGP 报文 | 收件人 KEY ID（PKESK 明文）、加密算法、是否压缩、Armor 类型；字面量文件名与时间戳在加密载荷内 |
| Armor 公钥 | User ID（姓名/邮箱/注释）、创建时间、密钥 ID/指纹、密钥标志 |
| Vault JSON | 封套列表（类型/标签/KDF 描述）、条目 id/名称/类别/创建时间/状态、`generation`、`auto_lock_secs`、审计锚点 |
| `webauthn.json` | 凭证 ID、COSE 公钥、AAGUID、签名计数器、`prf_enabled`、API 版本、传输方式、创建/更新时间（全部为公开信息，不含 PRF 输出/KEK/私钥；M-03 起整体 DPAPI 加密 + 完整性保护，篡改即解密失败） |
| 审计日志 | 时间、事件名、操作者、明细 JSON（不含口令/密钥材料，但含密钥名称、id 等业务信息） |
| 获取更新请求 | 仅在用户点击时发生：目标主机 `api.github.com`、仓库名、User-Agent（含版本号）、本机出口 IP；若配置 `LFEM_GITHUB_TOKEN` 则请求头携带该 Token（HTTPS 加密）；不发送任何本地文件、口令或密钥 |

---

## 7. 已知限制与残余风险

1. **压缩在加密之前**：`.lfem` 的 deflate 压缩作用于明文。若攻击者能控制大量明文与秘密同容器加密并观察长度，存在类似 CRIME 的长度侧信道；整文件加密场景风险低，但不要把它当「隐藏长度」的手段。
2. **OpenPGP 子集**：仅 RSA（PKCS#1 v1.5 加密 + v4 签名，SHA-256/384/512，AES-128/192/256 + CFB/MDC + iterated S2K + ZIP deflate）；不支持 ECC/EdDSA、AEAD（OCB/GCM）包、v5/v6 密钥、X.509/SMIME。互操作以 GnuPG 2.4 实测为准（`crates/lfem-core/tests/pgp_gpg.rs`）。自 L-02/L-03/L-06 修复起默认拒绝 SHA-1 签名、<2048 位 RSA 与过期密钥/签名，需兼容旧资料时可用 `--allow-legacy-sha1` / `--allow-weak-rsa` / `--allow-expired` 显式放宽（stderr 留有安全警告）。
3. **密钥生成**：生成的是单一主密钥（标志 0x0F，承担认证+签名+加密），没有独立子密钥；私钥包口令保护使用 S2K 迭代哈希，强度低于 Argon2id。长期使用建议用 GnuPG 生成的密钥导入。
4. **Vault/审计的协作锁是自愿型**：自 L-04 修复起，`Vault::save` 与 `AuditLog::append_at` 使用同目录 `.{fname}.lfem-lock` 协作锁（`create_new` 独占创建 + pid-random token + 30s stale 回收），并在持锁期间比对 `saved_generation` / 磁盘链头，可检出并拒绝其他 LFEM 实例的并发写入；但它不是强制内核锁，若外部进程直接改写文件或绕过 LFEM 删除锁文件，仍可造成回滚，整机回滚还需离线/远程锚点。
5. **锁定只是内存层面**：解锁后的主密钥/私钥存在进程内存，`zeroize` 只能尽力清零被丢弃的缓冲区，无法保证已换页/已复制到别处的副本；A4 级攻击者（同用户调试权限、休眠转储）可以读取。
6. **口令/明文可经界面、剪贴板或 argv 泄漏**：桌面壳的输入框掩码只防肩窥；复制到剪贴板的内容由 OS 剪贴板管理，LFEM 不自动清除。CLI 仍允许 `--passphrase <值>` 与 `vault get-key --stdout`（L-05/L-07 修复后均给 stderr 安全警告，get-key 默认改为 `--out <文件>` 并强制审计），同机观察者/进程审计系统可能捕获命令行与 stdout。`LFEM_HOME` 覆盖配置目录时同样提示其信任含义（L-09）。
7. **GPUI 桌面壳的成熟度**：0.3 版本上游 API 仍快速变动；当前未做 release 签名、安装包、自动更新（仅关于页手动「获取更新」查询最新 Release 版本号，不下载也不安装）；无 WebView、无 JS 运行时（因此不存在 XSS/网页沙箱面），但原生壳自身的输入控件（`text_input.rs`）是自实现的，审计时应重点看光标/选区/UTF-16 索引换算与 IME 路径。
8. **审计链没有内置远程见证**：单机锚定只能防截断后「不更新锚点」以外的简单删除；整机回滚需离线/远程锚点，LFEM 提供锚点读写原语但不替你外送。
9. **fuzz 覆盖的边界**：本轮 3 个种子、约 10 万次执行未再发现崩溃，但未使用覆盖率引导（无 Sanitizer Coverage / libFuzzer），不能证明不存在其它 panic；`crates/lfem-fuzz` 的语料与变异策略是公开的，欢迎外部用 `--replay` 扩充。
10. **依赖安全**：未做 `cargo audit`/SBOM 归档；密码学原语来自 RustCrypto（`aes-gcm`、`argon2`、`pbkdf2`、`rsa`、`p256`、`sha2` 等），其正确性是信任假设之一。
11. **WebAuthn 真机验证边界**：完整回环已于 2026-12-24 在本机（API v9、平台认证器）真机走通——探针 `register`/`assert`×2/`--alt-salt`/`delete` 与桌面端「注册 → 重启 → 用硬件密钥解锁」，含 PRF 32B → `webauthn-prf` 封套创建 → 解锁 → `sign_count` 写回（证据见 AUDIT.md §3.6）。**未覆盖/限制**：① 自动化环境无法向 Windows Hello 安全弹窗注入输入（独立输入桌面、光标锁死、UIA 枚举不到按钮），真机验证必须人工点「继续」+ PIN，无法做自动化回归；② **移除流程**未在真机走成功样本，仅单测与失败路径覆盖；③ 桌面端在 WebAuthn 成功后的进程退出原因未定（见 AUDIT.md §8 第 1 条）；④ PRF 需 Windows API ≥ v8，部分 Windows Hello 断言可能不返回 PRF 输出（此时界面提示改用主口令/OS KEK 解锁并写 `no-prf-output` 失败审计）。没有硬件密钥时可继续用口令/OS KEK 封套。
12. **获取更新是唯一的网络面**：只做一次 HTTPS GET 并解析 JSON 元数据，不下载、不安装、不自动检查；主要风险是伪造响应给出假版本号或畸形 JSON（已由系统 TLS 校验、字段白名单、512 KiB 上限与纯函数单测约束），以及可选 Token（`LFEM_GITHUB_TOKEN`，公开仓库无需）放在环境变量中可被同机同用户进程读取（属用户信任域，Token 仅需只读 Contents 权限）。

---

## 8. 安全设计要点

- 信任根：OS 凭据管理器 `LFEM/<name>`、DPAPI、真实 WebAuthn 注册/断言校验与 PRF 派生（已接入 GPUI 桌面端，机制见 §3.3；完整回环已真机走通，边界见 §7.11）。
- 大文件：分块流式加密/哈希，内存 O(1)/O(log N)，无尺寸上限。
- 私钥明文：仅在解封瞬间存在于 Rust 内存，`Zeroizing` 包装，不写日志。
- 解析面：无 WebView、无 JS 运行时；解析器为内存安全 Rust，经 `lfem-fuzz` 持续测试。
- 审计日志：独立 JSONL 文件 + 哈希链 + Vault 锚定（仍非防截断的终极方案）。
- 压缩/加密顺序：压缩后加密（残余风险见 §7.1）。
- 网络出口：唯一联网点是用户主动触发的更新查询（`lfem-platform::update`，WinHTTP + 系统 TLS）；无遥测、无自动检查、无后台轮询（见 §3.5）。
