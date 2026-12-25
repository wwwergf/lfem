# LFEM 外部审计与验证指南

> 适用版本：0.3.0（Rust 版）。目标读者：独立审计者、同行评审者、想自己复现一切结论的用户。
> 配套文档：[`docs/THREAT_MODEL.md`](THREAT_MODEL.md)（资产、攻击者、残余风险）。

本文档只写**可核对的事实**：代码在哪、格式是什么、用什么命令验证、当前结果如何、哪些还没做。

---

## 1. 仓库结构与依赖方向

```text
Cargo.toml                 工作区（默认成员不含 apps/desktop，GPUI 依赖树大、按需构建）
.cargo/config.toml         target-dir=E:/lfem-build/target、GNU 自包含链接、LFEM_WORK_DIR、GPUI_SHADERS_DIR
crates/lfem-core           纯算法核心（无任何 OS 调用，可跨平台编译）
  src/error.rs             AppError + 错误码 Code::{Format,Key,Crypto,Cancel,Expired,Trust,Size,Io,Auth,Revoked,Locked,Usage,Unsupported,Internal}
  src/util.rs              base64/hex/常量时间比较/时间/随机字节
  src/crypto/              aead(AES-128/192/256-GCM + HKDF/HMAC)、cfb(OpenPGP CFB-128)、kdf(Argon2id/PBKDF2)
  src/asym.rs              OpenPGP/PEM 公私钥互转与解析、ECDH P-256 密钥对生成（容器收件人封装桥）
  src/stream.rs            CancelToken、Progress、Tracker（进度/ETA）、spawn_job（工作线程）
  src/merkle.rs            分块增量哈希 + RFC 6962 风格 Merkle 树 + 包含证明
  src/container.rs         LFEM v3 流式认证容器（口令 / 多收件人 RSA-OAEP-SHA256 + ECDH-P256-HKDF-SHA256 / 混合模式；Encryptor/ContainerReader/Decryptor）
  src/file_lock.rs         跨进程协作锁（`.{fname}.lfem-lock` + create_new + pid-random token + stale 回收）
  src/pgp/{armor,wire,key,message,policy}.rs  OpenPGP（RFC 4880 子集）+ 统一密码学策略（SHA-1/RSA 位数/过期）
  src/webauthn.rs          CBOR 编解码、COSE EC2 公钥、authenticatorData、注册/断言校验、PRF 提取与 PRF→KEK
  src/audit.rs             SHA-256 哈希链审计日志（JSONL）
  src/vault.rs             信封加密密钥库：口令/raw KEK 封套、条目加密、自动锁定、轮换/吊销、审计锚定、KDF 成本预算
  tests/pgp_gpg.rs         GnuPG 2.4 双向互操作测试（4 个）
crates/lfem-platform       系统集成：配置路径、Windows 凭据管理器、DPAPI、HKCU 右键菜单、Windows 原生 WebAuthn（webauthn.dll）、GitHub Releases 查询（WinHTTP，唯一联网出口，仅关于页手动触发）
crates/lfem-cli           命令行工具 `lfem`（7 个模块 + tests/cli.rs 7 个可执行级集成测试）
crates/lfem-fuzz           确定性变异模糊测试器 `lfem-fuzz`（见 §6）
apps/desktop               GPUI 原生桌面壳 `lfem-desktop`（见 apps/desktop/README.md）
tools/shader-precompile    无 Windows SDK 时调用 d3dcompiler_47.dll 预编译 GPUI 着色器的小工具
```

依赖方向（`cargo tree` 可验证）：`lfem-cli` / `lfem-desktop` → `lfem-core` + `lfem-platform`；`lfem-core` 不依赖 `lfem-platform`，也不依赖 `gpui`/`windows-sys`。`lfem-platform` 的 Windows API 全部集中在 `win` 子模块，非 Windows 平台退化为可编译的 `E_UNSUPPORTED`/空操作。`lfem-platform::update` 是唯一联网模块：仅用户点击「获取更新」时以 WinHTTP GET `https://api.github.com/repos/{owner}/{name}/releases/latest`（`WINHTTP_FLAG_SECURE`、超时 5/8/8/15s、响应上限 512 KiB、UTF-8/JSON 校验、仓库名与只读 Token 校验、401/403/404 → `Code::Auth`、版本比较 `version_is_newer` 为纯函数；5 条单测）。

---

## 2. 如何构建与复现

本机约束（写进 `.cargo/config.toml`，不是隐藏魔法）：

- 工具链 `stable-x86_64-pc-windows-gnu`（无 MSVC）；必须 `-C link-self-contained=yes`，否则链接 MinGW 8.1 CRT 后 exe 启动报 `STATUS_ENTRYPOINT_NOT_FOUND`。
- 所有中间产物落 **E 盘**：`target-dir = E:/lfem-build/target`；测试/互操作/fuzz 临时目录用 `LFEM_WORK_DIR=E:/lfem-build`。
- `cargo` 不在默认 PATH（`~/.cargo/bin`），bash 下先 `export PATH="/c/Users/daoke/.cargo/bin:$PATH"`。
- 本机没有 Windows SDK / `fxc.exe`：GPUI 的 16 个 D3D11 着色器由 `tools/shader-precompile` 预编译到 `E:/lfem-build/gpui-shaders`，构建脚本通过 `GPUI_SHADERS_DIR` 取用（步骤见 `apps/desktop/README.md`）。

```bash
export PATH="/c/Users/daoke/.cargo/bin:$PATH"

# 核心 + 平台 + CLI + fuzz + 着色器工具（不拉 GPUI）
cargo build                       # 产物在 E:/lfem-build/target/debug/{lfem,lfem-fuzz,…}.exe
cargo test -p lfem-core -p lfem-platform
cargo test -p lfem-cli            # 可执行级集成测试，自动定位 target/debug/lfem.exe
cargo test -p lfem-fuzz

# 桌面壳（GPUI，需先按 apps/desktop/README.md 准备 GPUI_SHADERS_DIR）
cargo build -p lfem-desktop
cargo test  -p lfem-desktop
```

GnuPG 互操作测试需要本机有 `gpg`（经 MSYS bash 包装、POSIX `GNUPGHOME`、全局互斥串行）；找不到 gpg 时测试会给出明确跳过/失败信息，不会静默通过。

---

## 3. 格式与密码学规格

### 3.1 LFEM v3 容器（`container.rs`）

```text
偏移  长度        内容
0     8           magic  "LFEM3STR"
8     4           header_len（u32 LE，1..=1 MiB）
12    header_len  header JSON（UTF-8）：
                    {version:3, alg:"aes-256-gcm", key_mode:"passphrase"|"wrapped",
                     kdf:{algo:"argon2id",m_kib,t,p} | {algo:"pbkdf2-sha256",iterations},
                     salt:b64(32B), chunk_size:4096..=16MiB, name?, mtime?, orig_size?,
                     compression:"none"|"deflate", recipients:[{fp,alg,wrapped_key}], created}
…     分块 × N    [plain_len u32 LE][ciphertext plain_len][GCM tag 16]
尾    56          footer: "LFEM3END"(8) || chunk_count(u64 LE) || content_hash(32) || stream_size(u64 LE)
```

- 密钥：`CEK = KDF(口令, salt, 32)`（wrapped 模式为 RSA-OAEP 解封收件人条目）→ `enc_key = HKDF-SHA256(CEK, salt, "LFEM3/enc/v1")`，`nonce_prefix = HKDF-SHA256(CEK, salt, "LFEM3/nonce/v1")[0..7]`。
- 每块 `nonce = prefix(7) || seq(u32 BE) || last(u8)`；`AAD = SHA-256(header_json)(32) || seq(u32 BE) || last(u8)`。
- 结构不变式：非末块 `plain_len == chunk_size`；末块 `last=1`；`footer.chunk_count == N`；`footer.stream_size == Σ plain_len`；footer 之后不得有多余字节；`content_hash = SHA-256(magic || u32le(header_len) || header_json || 对每块依次吸收 u32le(plain_len) || ciphertext || tag)`（加密侧 `Encryptor::write_plain` 与解密侧 `Decryptor::next_chunk` 的 `hasher`，两者逐字节一致）。
- `compression:"deflate"` 时 AEAD 保护的是压缩后字节流；解压器在流结束后强制排空底层容器，若压缩流之后还有多余明文则拒绝（`decrypt_to_writer`）。
- 头部来自不可信输入：`Header::validate` 先校验字段与范围，`KdfSpec::validate` 校验 KDF 参数上下界，`read_header` 限制 header ≤ 1 MiB。
- **「不兼容」与「损坏」的错误码区分**：`Header::validate` 中「字面合法但本程序这一代不支持」的项（`version != 3`、`alg` 不在三种 AES-GCM、`key_mode` 未知、`recipients[].alg` 未知、`compression` 不在 `none|deflate`）返回 `E_UNSUPPORTED`；结构/范围非法（JSON 解析失败、`chunk_size` 越界、`salt` 长度、`name` 过长、`fp` 非法等）仍返回 `E_FORMAT`。`read_header` 读到形如 `LFEM<digit>STR` 且代际 ≠ 3 的旧魔数时也返回 `E_UNSUPPORTED`（提示升级），其余魔数不匹配仍为 `E_FORMAT`。上层据此可把「需要升级程序」与「文件损坏/被篡改」分开处理。

### 3.2 Merkle / 增量哈希（`merkle.rs`）

- 叶子 `SHA256(0x00 || u64le(len) || leaf)`，默认叶 1 MiB（可配 1 B..=64 MiB）；内部节点 `SHA256(0x01 || left || right)`，奇数节点上提不复制；空输入根为 `SHA256("LFEM-MERKLE-V1/EMPTY")`。
- `MerkleStream` 栈式上卷，内存 O(log N)；`merkle_reader` 可选记录某叶的包含证明；`verify_inclusion` 独立校验，并拒绝 `leaf_size == 0`、`leaf_size > MAX_LEAF_SIZE`、`steps.len() > MAX_PROOF_STEPS(64)`（L-01）。
- CLI：`lfem merkle <文件> [--leaf-size N] [--witness i] [--json]`、`lfem proof-verify --root … --leaf … --proof …`（失败退出码 5 / `E_TRUST`）。

### 3.3 OpenPGP 子集（`pgp/`）

| 层 | 支持 | 代码 |
| --- | --- | --- |
| Armor | 整块 `armor_decode` + 流式 `ArmorReader`/`ArmorEncoder`，CRC-24 校验，头字段，前置说明文本；单行 ≤1024B、累计 b64 ≤16MiB（L-08） | `armor.rs` |
| 包 | 旧/新长度头、部分长度（流式 `BodyReader`）、MPI、S2K（simple/salted/iterated+salted + 可选 SHA-1 摘要）、v4 签名包解析与子包 | `wire.rs` |
| 密钥 | RSA 公钥包(6)/私钥包(5，含传输密钥块加锁/解锁)、User ID(13)、自签名(0x13)与子密钥绑定(0x18)验证、吊销与密钥标志、密钥生成（2048/3072/4096，单一主密钥 0x0F）；导入侧强制 RSA ≥2048 位、拒绝 SHA-1 自签/绑定、强制过期时间（L-02/L-03/L-06） | `key.rs` |
| 报文 | PKESK v3（RSA PKCS#1 v1.5）、SKESK v4、SEIPD v1（AES-128/192/256 + CFB-128 + MDC）、字面量、ZIP 压缩（raw deflate）、分离签名 v4（RSA + SHA-256/384/512）；SEIPD 前缀失败与 MDC 失败统一 `E_CRYPTO`（L-13） | `message.rs` |
| 策略 | `PgpPolicy{allow_legacy_sha1, allow_weak_rsa, enforce_expiration}`，默认全收紧；CLI 提供 `--allow-legacy-sha1` / `--allow-weak-rsa` / `--allow-expired` 显式兼容开关并在 stderr 留痕 | `policy.rs` |

互操作实测（`tests/pgp_gpg.rs`，GnuPG 2.4.9）：① GnuPG 导出的密钥能被解析并用其公钥加密、GnuPG 能解开；② LFEM 生成的密钥导入 GnuPG 后 GnuPG 加密、LFEM 解开；③ 对称口令双向加解密；④ 分离签名双向验证。**不含** ECC/EdDSA、AEAD 包、v5/v6 密钥。

### 3.4 Vault（`vault.rs`）

- `VaultFile{version:1, vault_id, created, updated, generation, auto_lock_secs, wraps[], keys[], audit_anchor?}`，JSON 落盘（`%APPDATA%\LFEM\vault.json` 或 `LFEM_HOME` / `-f` 指定）。
- 封套 `KeyWrap{id, kind:"passphrase"|"raw", label?, kdf?, salt, nonce, sealed}`：`sealed = AES-256-GCM(KEK, nonce, AAD, MK)`，AAD = `"LFEM-VAULT-V1|wrap|vault_id|wrap_id|kind|label"`（见 `aad_for_wrap`）。
- 条目 `StoredKey{id, name, kind, created, updated, rotated_from?, replaced_by?, revoked, revoked_at?, revoke_reason?, nonce, sealed}`：`sealed` 为对 `JSON(material)` 做 AES-256-GCM（密钥 `MK`）所得密文+tag 的 base64；AAD = `"LFEM-VAULT-V1|key|vault_id|id|name|kind|created|updated|rotated_from|replaced_by|revoked|revoked_at|revoke_reason"`（缺省字段以空串占位，见 `aad_for_key`）。改名、轮换、吊销等元数据都与密文绑定，由 Vault API 用新 AAD 重新封装。条目状态不是独立字段：`revoked == true` 即已吊销，`replaced_by.is_some()` 即已轮换。
- 操作：`create`、`unlock_with_passphrase`（按封套顺序尝试，任一成功；最多 4 次且累计 KDF 成本 ≤2048，超限 `E_SIZE`，L-12）、`unlock_with_kek`（尝试所有 `raw` 封套）、`unlock_with_kek_wrap(wrap_id, &[u8;32])`（只解指定 `raw` 封套；封套不存在/非 raw → `E_USAGE`，解不开 → `E_AUTH`）、`add_passphrase_wrap`、`add_kek_wrap(label, &[u8;32])`（OS 凭据管理器/DPAPI/PRF 派生 KEK 都走这里，生成的封套 `kind="raw"`、id 随机 `w-<8hex>`）、`remove_wrap`、`add_key / get_key_material / rename_key / rotate_key / revoke_key`、`tick(now)` 空闲自动锁、`set_audit_anchor`（只增不减）、`save/save_default`。
- 并发与内存安全（L-04/L-10）：`save` 持 `FileLock`（`file_lock.rs`）并比对 `saved_generation` 与磁盘 `vault_id`/generation，检测其他进程写入即 `E_TRUST` 拒绝覆盖；`VaultFile::validate` 对称校验 `k.name` 控制字符；`derive_kek_passphrase` 与 KEK 链路中间值均用 `Zeroizing` 清零。
- 状态语义：`rotated` 旧条目仍可读（审计追溯），`revoked` 条目任何读取返回 `E_REVOKED`；`generation` 每次修改递增。
- **错误码区分**：`VaultFile::validate` 中 `version != VAULT_VERSION` 与未知的 `KeyWrap.kind`（非 `passphrase`/`raw`）返回 `E_UNSUPPORTED`（视为「未来版本新增的类型」→ 需升级）；`vault_id` 非法、`wraps` 为空/过多、`id` 重复、`kdf` 缺失、`salt/nonce/sealed` 非法、`sealed` 长度不对等结构问题仍是 `E_FORMAT`。

### 3.5 审计日志（`audit.rs`）

- JSONL，每行 `AuditEntry{schema, seq, time, event, actor?, details, prev_hash, hash}`；`hash = SHA-256("LFEM-AUDIT-V1" || 依次对 [seq, time, event, actor或空串, canonical_details(details), prev_hash] 各写入 u64le(len)||bytes)`，长度前缀杜绝字段拼接歧义（`audit.rs::compute_hash`）；首条 `prev_hash` 为创世常量。
- **schema 版本字段**：`schema`（当前 `AUDIT_SCHEMA_VERSION = 1`，`#[serde(default = "default_schema_version")]`）。v1 旧日志没有该字段，读入时默认补 1，**且它不参与哈希**（`compute_hash` 仍只覆盖上面 6 段），所以既有日志链原样通过校验。`verify_entries` 对待 `schema`：`== 0` → `E_FORMAT`（非法值）；`> AUDIT_SCHEMA_VERSION` → `E_UNSUPPORTED`（未来版本日志，提示升级 LFEM）；`<= 1` 正常校验。新增字段请放 `details`（自由 JSON），若必须新增顶层字段也要 `#[serde(default)]` 且不纳入哈希，才能保持向后/向前兼容。
- `AuditLog::from_jsonl` 逐行反序列化 + `verify_entries` 校验整条链；`verify_file` 为流式 O(1) 内存校验（M-02 三级限长：条数 ≤2_000_000、单行 ≤64KiB、文件 ≤`MAX_FILE_BYTES`）；`append_at` 持 `FileLock` 并校验磁盘尾部链头与 `prev_hash` 一致（L-04）；`anchor()` 产出 `{entries, head_hash}` 写入 Vault 的 `audit_anchor`。
- 保证与不保证见 `THREAT_MODEL.md` §3.4。

### 3.6 WebAuthn（`crates/lfem-core/src/webauthn.rs` + `crates/lfem-platform/src/webauthn.rs` + `apps/desktop/src/webauthn.rs`）

**核心库（纯算法，无 OS 调用）**

- `cbor_decode_exact`（有深度/长度上限的确定性子集解码器）、`cbor_encode`。
- `CoseEc2Key::from_cose`（kty=2, crv=1, alg∈{缺省,-7}, x/y 各 32B，并校验点在 P-256 上）、`sec1_uncompressed`、`to_cose`、`verifying_key`。
- `AuthData::parse`：rpIdHash(32) + flags + signCount(4) [+ AT: aaguid(16) + credIdLen(2) + credId + 自定界 COSE 公钥] [+ ED: 扩展 CBOR]；尾部多余字节报错。
- `verify_registration(rp_id, authenticator_data, require_user_verification) -> RegistrationResult{credential_id, cose_public_key, aaguid, sign_count, user_present, user_verified, prf, key}`：RP ID 哈希、UP、UV 策略、AT 位、凭证 ID 非空且与 COSE 公钥绑定、签名计数器、PRF 扩展提取。
- `verify_assertion(AssertionInput)`：RP ID 哈希、UP/UV 策略、签名计数器单调（不回退）、clientDataJSON 类型/challenge/origin、ES256 验签、PRF 输出。
- PRF：`prf_salt(label) = SHA-256("LFEM-WEBAUTHN-PRF-SALT-V1|" || label)`；`extract_prf` / `parse_prf_json` 兼容 Windows 直接返回字节与 `clientExtensionResults` JSON 两种形态；`derive_kek_from_prf(prf_output)` = HKDF-SHA256（含域分离信息）→ 32B KEK。

**平台层（Windows 原生 API，`webauthn.dll`，`windows-sys 0.59`）**

- 公开接口：`webauthn_status() -> WebauthnStatus{api_version, platform_uv_available, platform_probe_hr}`、`webauthn_register(WebauthnOpRequest) -> WebauthnRegisterOutput`、`webauthn_get_assertion(WebauthnOpRequest) -> WebauthnAssertionOutput`、`webauthn_delete_platform_credential(credential_id)`；纯函数 `build_client_data_json`、`hr_u32`、`describe_error`、`check_api_for_register`、`check_api_for_prf_eval`。
- **结构体版本**：`windows-sys 0.59` 的 `WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS` 只到 V7（19 字段）、`GET_ASSERTION_OPTIONS` 只到 V7（20 字段），而本机 `WebAuthNGetApiVersionNumber() == 9`；平台层自带完整 V9 `#[repr(C)]` 结构体（`MakeCredentialOptions` 27 字段、`GetAssertionOptions` V9 补齐 `pwszRemoteWebOrigin`、`cbPublicKeyCredentialRequestOptionsJSON`、`pbPublicKeyCredentialRequestOptionsJSON`、`cbAuthenticatorId`、`pbAuthenticatorId`）并强转为 `windows_sys` 类型传入；`dwVersion` 按 API 版本降级（注册 9/8/6/5/3，断言 9/8/6/4），低版本时清零高版本字段。`CREDENTIAL_ATTESTATION` 按 `dwVersion 1..=8` 读取、`ASSERTION` 按 `1..=6` 读取。
- **PRF 参数**：`WEBAUTHN_HMAC_SECRET_SALT{cbFirst,pbFirst,cbSecond,pbSecond}` 传入 32 字节原始盐（第二个盐不传），`dwFlags` 置 `WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG = 0x0010_0000`——表示传入的是原始 Hmac-Secret SALT 而非 PRF eval 输入；仅 `api_version >= 8` 且 `pPRFGlobalEval` 可用时启用。
- **线程与 owner**：`register()`/`get_assertion()` 先 `StaGuard::enter()`（`CoInitializeEx(NULL, COINIT_APARTMENTTHREADED)`，`Drop` 配对 `CoUninitialize`）——模态系统弹窗需要 STA 线程；父窗口句柄 `resolve_owner(req.hwnd)`：`hwnd != 0` 直接用，否则兜底 `GetForegroundWindow → GetShellWindow → GetDesktopWindow`。**`hwnd = 0` 会让 `WebAuthNAuthenticatorMakeCredential` 立刻返回 `NTE_INVALID_PARAMETER(0x80090027)`→`NotSupportedError`**（本机实测踩到并修复的根因，与 PRF 参数无关）。
- **错误映射**：`describe_error(error_name, hr)` 把 `WebAuthNGetErrorName` 结果映射成中文提示 + 错误码：`NotAllowedError`（用户取消 / 未配置 Hello / 超时；本机取消弹窗实测 `0x800704C7`）、`InvalidStateError`（凭证已存在）、`ConstraintError`、`NotSupportedError`（提示最常见原因是缺有效 owner HWND）、`SecurityError`、`TimeoutError`、`AbortError`、`UnknownError`。
- 辅助示例：`crates/lfem-platform/examples/webauthn_probe.rs`（传 `hwnd=0` 验证 `resolve_owner` 兜底；打印 `webauthn_status`、注册并调用核心 `verify_registration`、再断言并调用 `verify_assertion`）。

**桌面端衔接（`apps/desktop/src/webauthn.rs`，9 个单测）**

- `CredRecord{credential_id, cose_public_key, aaguid, sign_count, prf_enabled, api_version, transports, created, updated}`，`%APPDATA%\LFEM\webauthn.json` 只存公开信息（不含 PRF 输出、不含 KEK）；`fingerprint()` = b64url(凭证 ID) 前 16 字符。**安全（M-03，2026-12-24）**：记录内容整体 DPAPI 加密落盘（`LFEM-WA-REC1\n` + base64(blob)，entropy=`LFEM-WA-RECORD-V1`，绑定当前 Windows 用户+机器，blob 自带完整性校验）；写入走随机临时文件 + `create_new` + `sync_all` + rename 原子替换；`sign_count` 必填（缺失/损坏拒绝，不回退 0）；`load_record` 返回 `Result<Option<_>>`，损坏/篡改报错浮出 UI（启动与密钥库弹窗两处），旧版明文 JSON 一次性自动迁移。
- `WsJob{Register{challenge,user_id}, Assert{challenge,credential_id}}`；`base_request(owner, challenge, prf_salt)` 固定 `rp_id="lfem.local"`、`rp_name="LFEM 本地密钥库"`、`user_name="lfem-local"`、`user_display_name="LFEM 本地用户"`、`require_user_verification=true`、`timeout_ms=60_000`、PRF 盐 = `prf_salt("webauthn-prf")`。
- `finish_register(vault, &out, challenge, now)`：校验 `clientDataJSON`（`webauthn.create`、challenge、`origin="https://lfem.local"`、`crossOrigin != true`）→ `verify_registration` → 凭证 ID 一致性 → 取 PRF first → `derive_kek_from_prf` → `Vault::add_kek_wrap("webauthn-prf", &kek)` → 删掉其它旧的 `webauthn-prf` 封套 → 返回 `(CredRecord, wrap_id, replaced, prf_len)`。
- `verify_assertion_with_record`：校验 `clientDataJSON`（`webauthn.get`、challenge、origin）→ `verify_assertion` → 平台返回的凭证 ID 必须等于记录 ID → 返回 `VerifiedAssertion{new_sign_count, prf_first, used_transport}`。
- 解锁：`derive_kek_from_prf` → `Vault::unlock_with_kek_wrap(wrap_id, &kek)`（只解指定的 `webauthn-prf` 封套）；成功后把 `sign_count`/`updated` 写回 `webauthn.json`。`find_prf_wrap` 定位 `label == "webauthn-prf"` 的 `raw` 封套。
- 线程与回收：界面线程只生成挑战并起 `lfem-webauthn` 线程跑模态 DLL，owner 取 `dialog::active_owner()`（`GetActiveWindow()`），结果经 `mpsc` 在 120ms 心跳 `on_tick` 里应用（与 `dialog.rs` 相同的防重入模式，所有 Vault 写与审计都在界面线程做）。

**真机实测（2026-12-24，本机 API 版本 9、平台认证器可用，`transport=16` internal、AAGUID `08987058cadc4b81b6e130de50dcbe96`）**

本轮在真机上走通了**注册、断言、换盐对照、删除**与**桌面端完整回环**（注册 → 重启 → 用硬件密钥解锁）。系统 Hello 弹窗在独立输入桌面（`SetCursorPos` 返回 0、UIA 枚举不到按钮、SendInput/PostMessage 注入无效），自动化脚本无法代替人工，弹窗由用户在会话内人工点「继续」并输入 PIN 完成（PIN 不写入任何文件/日志）。

*探针（`crates/lfem-platform/examples/webauthn_probe.rs`，`register | assert | delete`，`--alt-salt`，`--hwnd N`，`PROBE_TIMEOUT_MS` 默认 180000；状态存 `%LFEM_WORK_DIR%/webauthn_probe_state.json`）*

| 步骤 | 结果（日志原文要点） |
| --- | --- |
| 注册 | `register OK: fmt=none api=9 used_transport=16 prf_enabled=true prf_first=len=32 head=0ccc7a6621288e54 prf_json=None`；cred_id 32B `7786dbb7…50f87d`；`authenticator_data` 164B（AT 含 COSE 77B）；`verify_registration OK: … sign_count=0 up=true uv=true prf=None` —— **PRF 来自平台结构 `CREDENTIAL_ATTESTATION.pHmacSecret`，authenticatorData 的扩展区在这些认证器上为空** |
| 断言 #1 | `api=9 used_transport=16 cred_id 一致`；`authenticator_data` 37B（signCount=1）、签名 71B；`verify_assertion OK: new_sign_count=1 (stored 0) up=true uv=true`；**平台 `ASSERTION.pHmacSecret` len=32 head=`0ccc7a6621288e54`，与注册时同一指纹** |
| 断言 #2 | `new_sign_count=2 (stored 1)`；PRF 指纹仍为 `0ccc7a6621288e54`；`kek(assert)=len=32 head=7593a29ff978bb3d`（`derive_kek_from_prf` 稳定） |
| 换盐对照 | 改传 `prf_salt("lfem-probe-alt")`：`new_sign_count=3 (stored 2)`，`prf_plat len=32 head=175f7d83b704734d`（完整 `175f7d83b704734d1271ee631074627c66d41d544a528de1caebc7c2b62d2765`），`kek head=4c8df127d61fe720` —— **换盐即换 PRF**，证明 `GET_ASSERTION_OPTIONS` V9 版本字段与 `dwFlags=HMAC_SECRET_VALUES_FLAG`（原始 32 字节盐，非 PRF eval 输入）在真实断言阶段生效 |
| 删除 | `delete OK removed cred_id_len=32`（平台凭证已清理） |

*桌面端（release `lfem-desktop.exe`，`LFEM_HOME=E:/lfem-build/wa-ui-home`）*

- 主口令解锁 Vault → 点「注册硬件密钥…」→ 人工过 Hello → 落盘 `webauthn.json`（`sign_count: 0`、`prf_enabled: true`、`api_version: 9`、`aaguid` 同上）与 `vault.json` 新封套 `w-a3a74e74[raw]:webauthn-prf`（`vault.json` 仅 1 条 passphrase 封套 `w-1` + 此条）；审计写入 `vault.wrap.add {"label":"webauthn-prf","via":"webauthn-prf","replaced":false,"credential":"EB_2DYcc2tm38h8v"}` 与 `vault.webauthn.register {"api_version":9,"prf_enabled":true,"prf_output_len":32,"aaguid":"08987058…","used_transport":16}`。
- 重启应用（卡片显示「已绑定凭证 EB_2DYcc2tm38h8v… · 签名计数 0 · PRF 已启用 · API v9」，密钥库已锁定）→ 点「用硬件密钥解锁」→ 人工过 Hello → 审计 `vault.unlock {"via":"webauthn-prf","credential":"EB_2DYcc2tm38h8v","sign_count":1,"transport":16}`，`webauthn.json` 的 `sign_count` 0→1、`updated` 刷新，Vault 解锁成功。**完整回环真机走通。**
- 取消路径仍成立：在 Hello 弹窗 `PostMessage(WM_SYSCOMMAND/SC_CLOSE)` → `NotAllowedError`（注册取消 `0x800704C7`；另见断言取消 `0x80090036`）→ 界面可读错误 + `vault.unlock.fail {via:"webauthn-prf", error:"…"}`，Vault 保持锁定。
- **观察（未定位）**：桌面端在注册/断言**成功后进程退出**（`webauthn.json`/`vault.json`/`audit.jsonl` 均已完整落盘、审计链完整、`%TEMP%\lfem-desktop-panic.log` 无新记录、事件日志无崩溃条目、退出码 0）。两次退出分别在成功时刻后约 8–9 分钟（启动后约 10.5 / 12 分钟）。**对照实验**：① 取消路径实例（独立启动，14:28 起）存活 40+ 分钟；② 后台启动、不做任何 WebAuthn 操作的空闲实例存活 14+ 分钟 → 「后台子进程被回收」与「启动后固定时长退出」两个猜测均不成立；**退出只与 WebAuthn 成功路径相关**，触发源尚未定位（全仓仅 `m_quit` 与标题栏关闭按钮两处退出，均未被调用；gpui 的 `PostQuitMessage` 仅见于 `quit()`/`restart()`/`handle_end_session`）。已记入 §8 待查项。

---

## 4. 平台层与信任根（`crates/lfem-platform`）

| 能力 | 实现 | 说明 |
| --- | --- | --- |
| 路径 | `paths::{config_dir, vault_path, audit_path, config_file, ensure_config_dir, config_dir_override, config_dir_notice}` | 优先 `LFEM_HOME`，否则 `%APPDATA%\LFEM`，否则当前目录 `.lfem`；检测到 `LFEM_HOME` 时 `config_dir_override()` 返回被覆盖目录（**语言无关事实**，桌面用 `app.warn.lfem_home` 词条组装提示），`config_dir_notice()` 为其中文文本、**仅 CLI stderr 用**（L-09） |
| 凭据管理器 | `keystore_store/load/delete(name)`、`keystore_kek(name)` | 目标名 `LFEM/<name>`，`CRED_TYPE_GENERIC`，`CRED_PERSIST_LOCAL_MACHINE`（仅当前用户可读）；`keystore_kek` 首次生成随机 32B 并保存，之后复用；返回 `Zeroizing<[u8;32]>`（L-10） |
| DPAPI | `dpapi_protect/unprotect(data, entropy?)` | `CryptProtectData/CryptUnprotectData`，绑定当前用户+机器，可选第二因素 entropy；flags 含 `CRYPTPROTECT_UI_FORBIDDEN`（L-13） |
| 右键菜单 | `install_context_menu(_in)` / `uninstall_context_menu(_in)` / `context_menu_status(_in)` | 默认根 `HKCU\Software\Classes`；动词：`*`→「用 LFEM 加密…」`encrypt "%1"`，`.lfem`→「用 LFEM 解密…」`decrypt "%1"`，`Directory`/`Directory\Background`→「在 LFEM 中打开」；安装记录 exe 绝对路径，可完整卸载；`_in(root)` 变体用于测试隔离 |
| 原生 WebAuthn | `webauthn::{webauthn_status, webauthn_register, webauthn_get_assertion, webauthn_delete_platform_credential}`（`webauthn.dll`，feature `Win32_Networking_WindowsWebServices` + `Win32_UI_WindowsAndMessaging`） | Windows Hello 平台认证器与 FIDO2 安全密钥的注册/断言/删除；V5–V9 结构体、PRF 原始盐（`HMAC_SECRET_VALUES_FLAG`）、STA（`CoInitializeEx`）、owner 句柄兜底、错误名映射；单测 5 个 + `resolve_owner` 1 个；非 Windows 退化为 `E_UNSUPPORTED` |

CLI 对应：`lfem vault … --os-kek`（用 `keystore_kek` 加 raw 封套）、`lfem menu install [--exe] / uninstall / status`。

WebAuthn 探针示例（真机实测用；会弹系统 Hello 窗口，弹窗需人工操作，`WM_SYSCOMMAND/SC_CLOSE` 可取消）：
`cargo run -p lfem-platform --example webauthn_probe -- <register|assert|delete> [--hwnd N] [--alt-salt]`（环境变量 `PROBE_TIMEOUT_MS` 默认 180000）。`register` 打印 `api/used_transport/prf_enabled/prf_first/prf_json`、`verify_registration` 结果，并把凭证状态（cred_id、`cose_public_key`、`kek_reg`、`prf_reg`、`sign_count`）写入 `%LFEM_WORK_DIR%/webauthn_probe_state.json`；`assert` 用同一凭证（`allow_credential_id`）断言并对比 `prf_assert` 与 `prf_reg`/`kek_reg`，`--alt-salt` 改传 `prf_salt("lfem-probe-alt")` 作换盐对照；`delete` 调用 `webauthn_delete_platform_credential` 清理平台凭证。

---

## 5. CLI 与桌面壳

### 5.1 `lfem`（`crates/lfem-cli`）

- 子命令：`encrypt / decrypt / inspect / check / open`、`hash / merkle / proof-verify`、`pgp keygen|inspect|encrypt|decrypt|sign|verify`、`vault create|status|list|add-key|get-key|rotate|revoke|rename|add-passphrase|add-kek|remove-wrap|autolock|anchor|help`、`audit verify|show|log [--actor] [--details]`、`menu install|uninstall|status`、`--help/--version`。完整帮助见 `lfem --help`、`lfem vault help`、`lfem audit help`。
- 安全策略（L-02/L-03/L-05/L-06/L-07/L-09）：PGP 默认拒绝 SHA-1 签名、<2048 位 RSA 与过期密钥，可用 `--allow-legacy-sha1` / `--allow-weak-rsa` / `--allow-expired` 显式放宽（stderr 留 `[安全警告]`）；`--passphrase <明文值>` 与 `LFEM_HOME` 覆盖均触发 stderr 警告；`vault get-key <id>` 默认拒绝明文 stdout，需 `--out <文件>`（Unix 0600，强制审计 `vault.key.export`）或 `--stdout` 显式确认。
- 口令来源：`--passphrase` / `--passphrase-file` / `--passphrase-env` / 环境变量 `LFEM_PASSPHRASE`（返回 `Zeroizing<Vec<u8>>`）。
- 输出：`AtomicOut`/`OutFile` 同目录临时文件 + `sync_all` + `rename`，失败 `Drop` 清理；目标已存在且无 `--force` 报 Usage；`--json` 机器可读；进度只在 stderr 为终端时绘制。
- 退出码：0 成功；2 用法；3 认证/密钥错误；4 已锁定；5 吊销/信任失败；130 取消；1 其余。

### 5.2 `lfem-desktop`（`apps/desktop`，GPUI 0.3）

- 原生 GPU 渲染窗口（gpui 0.3 + gpui_platform 0.3，D3D11 后端），无 WebView、无 JS 运行时；默认 1060×760 逻辑像素居中（最小 920×640，`window_min_size`）。**自绘标题栏**：`TitlebarOptions { appears_transparent: true }` 隐藏系统标题栏，`views::render_titlebar` 用 GPUI 绘制品牌徽标 / 应用名 / 离线标签与最小化、最大化·还原、关闭三个按钮（`widgets::win_button`，图标为元素自绘，按钮带 `WindowControlArea::{Min,Max,Close}` 并由 `on_click` 调 `window.{minimize_window,zoom_window,remove_window}`；空白拖拽区标 `WindowControlArea::Drag`，双击最大化/右键系统菜单由系统处理）。**首次引导**：首次启动显示 4 步卡片（欢迎/添加文件/加密参数/解密·密钥·工具，→ Enter ← 与 Esc 可用），关闭后写 `%LFEM_HOME%\onboarding.json`（`seen:true`），之后不再自动显示，`帮助 → 使用引导…` 可重看。**无控制台窗口**：`windows_subsystem = "windows"`（测试构建保留控制台），panic 追加写 `%TEMP%\lfem-desktop-panic.log`；release 进程可见顶层窗口仅主窗口一个。
- **极简主界面 + 弹窗**：主界面只有菜单栏（文件/密钥/工具/查看/帮助 五个真实下拉 + 右侧状态徽标）→ 加密/解密页签 + `添加文件…` + 主按钮 → 一行参数（加密方式/对称算法分段 + `?` 名词解释点 + 口令/确认口令或收件人公钥；`格式 … · 更多选项…`）→ 文件队列（空状态或表格行：勾选、文件名/识别类型、大小、状态胶囊、进度条+%、ETA、操作 结果/复制/定位/移除 或 取消/重试）→ 状态栏（自动编号提示 `?`、计数、离线说明）。其余全部进弹窗：加密选项（格式 LFEM/OpenPGP、KDF 档位、分块 64 KB–4 MB、deflate、Armor/ZIP）、生成密钥（OpenPGP RSA 2048/3072/4096 或 ECDH P-256 PEM）、查看密钥、密钥库（解锁/创建/锁定/OS KEK/新增/轮换/吊销/导出/自动锁定/审计锚定/刷新）、审计日志（刷新/校验整链）、操作日志（级别筛选/导出/清空）、工具（分离签名/验签/SHA-256/Merkle 证明/容器检查/容器信息）、处理结果、关于本程序。
- **名词解释 `?`**：主界面参数行与弹窗字段旁的内联 15px 小问号，点击弹出词条浮层（正文 + `目录`/`知道了`），`目录` 列出 30 个词条（`help.rs`，含 `T_WEBAUTHN` 词条）；浮层独立于弹窗层可叠加，`Esc` 逐层关闭（名词解释 → 弹窗 → 菜单）。
- **加密 / 解密算法**：对称 AES-256/192/128-GCM（LFEM 分块 AEAD）与 OpenPGP AES-256/192/128（SKESK/SEIPD+MDC）；非对称封装按收件人公钥类型自动识别——RSA-OAEP-SHA256（OpenPGP RSA 公钥 `.asc` 或 PEM 公钥）与 ECDH-P256+HKDF-SHA256（PEM 公钥），支持多收件人；混合模式同一随机 CEK 既用口令（Argon2id KDF）封装又按各收件人公钥封装。解密页按魔数自动识别 `.lfem` 容器 / OpenPGP 报文，容器按 `key_mode` 自动尝试口令通道与私钥通道，**口令通道解锁 KEK 后首块认证失败（口令错）会回退私钥通道**（`decrypt_attempt` 完整认证后才算成功）。
- **不覆盖、自动编号**：`files::unique_path` 在已存在时于扩展名前插 ` (n)`（`report.txt.lfem` → `report.txt (1).lfem`、`report.txt` → `report (1).txt`、`note.sig.asc` → `note.sig (1).asc`），1..9999 仍冲突退回时间戳；解密还原报文内嵌文件名时用 `unique_path_avoiding` 避免把自己算成占用而跳号。
- **Windows 原生文件对话框**（`dialog.rs`，comdlg32 `GetOpenFileNameW`/`GetSaveFileNameW`）：添加文件、选择收件人公钥（多选）、私钥/密钥/工具文件（单选）、生成密钥的公/私钥输出（另存为）。弹框放在独立线程 `lfem-dialog`（`CoInitializeEx(STA)`，owner 取主线程 `GetActiveWindow()`），结果经 `mpsc` 由 120ms 心跳 `on_tick` 应用——避免在 GPUI 点击回调（持有 `App` 可变借用）中重入模态消息循环触发 `RefCell already borrowed`。
- **任务队列与后台作业**：`jobs.rs` 是不依赖 GPUI 的纯函数层（可单测）；拖放（`ExternalPaths`）或对话框入队，文件夹递归收集（上限 3000）去重；勾选后主按钮批量执行（`build_tasks` 按格式/方式/算法生成任务，顺序逐项在 `lfem-batch` 线程执行），每行显示状态/进度/速率/ETA/操作；`CancelToken` 取消、`OutFile` 失败自动清理；单任务（生成密钥/查看密钥/工具）走 `lfem-job` 线程并直接以结果弹窗呈现。
- **焦点兜底**：根节点 `.track_focus(&root_focus)`，`set_modal/set_help` 标记 `need_root_focus`，心跳里回收焦点，保证弹窗切换（旧输入框卸载）后 `Esc`、`Ctrl+O` 仍有效。
- **硬件密钥（WebAuthn / PRF 封套）**：密钥 → 密钥库… → 「硬件密钥（WebAuthn）」卡片（`views::modal_vault` 的 `wa_card`，按钮 `vault-webauthn-register / -unlock / -remove`，`?` → `T_WEBAUTHN`）。状态 `wa_cred/wa_status/wa_busy/wa_msg/ws_rx`；三条流程在 `lfem-webauthn` 线程调平台 DLL、经 120ms 心跳回界面线程：**注册**（校验 clientData → `verify_registration` → 取 PRF → `derive_kek_from_prf` → `add_kek_wrap("webauthn-prf")` → 写 `webauthn.json` 与 `vault.json`）、**解锁**（`verify_assertion_with_record` → 派生 KEK → `unlock_with_kek_wrap(wrap_id, &kek)` → 写回 `sign_count`）、**移除**（删全部 `webauthn-prf` 封套 + 删记录 + 尽力删平台凭证）。`webauthn.json` 只存公开信息（凭证 ID、COSE 公钥、AAGUID、签名计数器、`prf_enabled`、API 版本、传输方式），不含 PRF 输出与 KEK。**审计事件**：`vault.wrap.add`（`via:"webauthn-prf"`、`replaced`、`credential`）、`vault.webauthn.register` / `.register.fail`、`vault.webauthn.remove` / `.remove.fail`、`vault.unlock`（`via:"webauthn-prf"`、`credential`、`sign_count`、`transport`）/ `vault.unlock.fail`（含 `"no-prf-output"`）。认证器不返回 PRF 时明确报错且不改 Vault。**真机实测边界**见 §3.6 末段与 §8 第 1 条。
- 代码结构：`app.rs`（状态/动作/骨架）、`views.rs`（渲染：菜单/页签/参数/队列/状态栏/全部弹窗/名词解释）、`widgets.rs`、`help.rs`、`dialog.rs`、`files.rs`、`jobs.rs`、`theme.rs`、`text_input.rs`、`webauthn.rs`（凭据记录/校验/衔接，9 个单测）、`main.rs`。旧的 `picker.rs`（应用内选择器）已删除。
- 构建/运行/已知限制见 [`apps/desktop/README.md`](../apps/desktop/README.md)。

---

## 6. 模糊测试（`crates/lfem-fuzz`）

### 6.1 设计

- 无 nightly 依赖的确定性变异模糊器：`Rng` 为 xorshift64*，每个目标用 `seed ^ FNV1a(target)` 派生独立变异流，同一 `--seed` 产生同一串变异序列（语料本身由随机 API 生成，每次运行会快照到 `<work>/fuzz/corpus/`）。
- 语料由**合法 API 现场构造**：Argon2id-fast 口令容器（压缩/不压缩、4 KiB 分块 12 KB 明文）、Armor 块（含头字段、带前置文本、随机文本）、OpenPGP 二进制包（SKESK/SEIPD、PKESK+SEIPD、公私钥包、UID+公钥混合）、Armor/裸包报文、临时 RSA-2048 种子密钥（口令 `pw`，仅用于本次测试）、Vault JSON（口令封套 + raw KEK 封套 + 两个条目）、3 条审计 JSONL、CBOR 各类主类型/40 层嵌套/不定长/超大声明长度、COSE P-256 生成元点、4 种标志组合的 authenticatorData。
- 变异算子（1–4 轮）：位翻转、有趣字节替换、插入/删除/复制段、与语料池其它种子拼接、截断、填充 `00/FF`、改写 32 位长度字段（BE/LE × {0,1,2,0x7fffffff,0xffffffff,0xffff,0xffff0000,0x10000,随机}）、随机覆盖、多比特翻转、字节交换；输入上限 128 KiB。
- 预算闸门：容器与 Vault 的 KDF 参数来自不可信输入，fuzz 在调用解锁前检查（Argon2id `m_kib≤32768, t≤2, p≤2`；PBKDF2 `≤200000`），超出直接跳过，避免变异出 1 GiB Argon2 拖死测试；解密输出用 `CapSink` 限流（PGP 1 MiB，容器 4 MiB）。
- 每个样本 `catch_unwind`；panic 静默 hook，样本与复现命令写 `<work>/fuzz/crashes/<target>-seed<hex>-iter<n>.bin/.txt`，每目标最多留 8 个；摘要写 `<work>/fuzz/last-run.json`。
- 目标与入口：

| 目标 | 调用入口 | 迭代上限（`--iters` 大于时） |
| --- | --- | --- |
| `container` | `read_header` → KDF 预算 → `ContainerReader::open` → `unlock_passphrase` → `read_plain`×N → `finish`；再走一次 `unlock_content_key(&[0;32])` | 不限 |
| `armor` | `armor_decode` + 回编码；`ArmorReader::new` → `read` 至 256 KiB | 不限 |
| `pgp-packets` | `read_packet_header` + `BodyReader` 读尽至多 64 包 / 1 MiB | 不限 |
| `pgp-message` | `decrypt_message(…, &[], Some("pw"), …)`（Armor/二进制、SKESK/PKESK、S2K、CFB、解压、MDC） | 1200 |
| `pgp-key` | `parse_public_key_bytes` 与 `parse_secret_key_bytes_lenient(…, Some("pw"))` 双入口 + 全部访问器 | 3000 |
| `vault` | `Vault::from_bytes` → 预算检查 → `unlock_with_passphrase("pw")` → `to_json`/`keys`/`get_key_material` → `unlock_with_kek` → `tick` | 不限 |
| `audit` | `AuditLog::from_jsonl`（反序列化 + 哈希链校验） | 不限 |
| `cbor` | `cbor_decode_exact` + `cbor_to_vec` + 深度遍历 | 不限 |
| `cose` | `CoseEc2Key::from_cose` + `sec1_uncompressed`/`to_cose`/`verifying_key` | 不限 |
| `authdata` | `AuthData::parse` + 内嵌 COSE 公钥/扩展解析 | 不限 |

- 用法：`lfem-fuzz [--iters N] [--seed N] [--target NAME]… [--max-seconds N] [--work DIR]`；回放 `lfem-fuzz --target <NAME> --replay <样本.bin>`（复现 panic 退出码 1，安全处理 0，参数错误 2）；`--list` 列出目标。`LFEM_FUZZ_TRACE=1` 可打印 `container` 目标内部阶段（调试用）。

### 6.2 本轮发现并修复的缺陷

| # | 目标 | 现象 | 根因 | 修复 |
| --- | --- | --- | --- | --- |
| F-1 | `armor`（迭代 262、1028，默认种子） | `panic: assertion failed: self.is_char_boundary(end)` | `pgp/armor.rs` `ArmorReader::feed_line` 把整行（任意 UTF-8）追加到 `b64buf` 后按 `len/4*4` 字节 `drain(..take)`；多字节字符使 `take` 落在字符中间。畸形 Armor 文本即可触发拒绝服务（桌面壳/CLI 都会崩） | 数据行先检查 `line.is_ascii()`，非 ASCII 直接返回 `E_FORMAT`（base64 字母表本就只含 ASCII），并加 `debug_assert!(is_char_boundary)`；回归测试 `pgp::armor::tests::armor_reader_rejects_non_ascii_body_without_panic`（含整块 `armor_decode` 路径与跨 4 字节分组边界的用例）。修复后 `--replay` 两个样本均返回 0 |

同时顺带完成的加固：为密钥解析新增字节级入口 `parse_public_key_bytes` / `parse_secret_key_bytes_lenient`（裸二进制密钥包不再经 `from_utf8_lossy` 往返而被替换字符破坏），文本入口行为不变；fuzz 的 `pgp-key` 目标因此从「几乎只测 Armor 错误路径」变为真正深入包/MPI/S2K/自签名校验（吞吐从 ~30 万次/秒降到 ~1.4 千次/秒，说明确实在做解析工作）。

### 6.3 运行结果（`E:/lfem-build/fuzz/`）

| 批次 | 种子 | `--iters` | 执行次数 | 崩溃 | 用时 | 摘要文件 |
| --- | --- | --- | --- | --- | --- | --- |
| 修复前 | `0x4c46454d` | 1500 | 13 200 | **2**（F-1，均为 `armor`） | 17.98s | 已被后续覆盖 |
| 修复后 A | `0x4c46454d` | 4000 | 36 200 | 0 | 45.52s（release 二进制） | `run-seed4c46454d.json`（= `last-run.json`） |
| 修复后 B | `0x5eed0002` | 5000 | 44 200 | 0 | 52.49s（debug 二进制） | `run-seed5eed0002.json` |
| 修复后 C | `0xc0ffee` | 5000 | 44 200 | 0 | 52.59s（debug 二进制） | `run-seedc0ffee.json` |

- 修复后三轮合计 **124 600 次执行，0 崩溃**；`lfem-fuzz --replay` 对 F-1 两个样本均判为「未复现」。
- 瓶颈如实说明：`container` 约 120 次/秒（每次有效样本要做一次 16 MiB Argon2id），`pgp-message` 约 160 次/秒（SKESK 的 16M 字节 S2K 哈希），其余目标 1k–3M 次/秒。时间上限 `--max-seconds` 可约束单目标时长。
- `E:/lfem-build/fuzz/crashes/` 当前为空（已修复样本已清理）；`E:/lfem-build/fuzz/corpus/` 保存最近一次运行的语料快照。
- `E:/lfem-build/fuzz/last-run.json` 记录最近一次运行的完整 JSON 摘要（每目标 `iters/execs/crashes/elapsed_secs/per_sec/first_crash`、总计、崩溃样本路径）。

---

## 7. 测试矩阵

| 层 | 文件 | 数量 | 覆盖点 | 结果 |
| --- | --- | --- | --- | --- |
| core 单元 | `crates/lfem-core/src/**`（`#[cfg(test)]`） | 94 | crypto 7（aead 3、cfb 2、kdf 2）、stream 3、util 3、merkle 8（含 L-01 leaf_size=0 / steps=10_000 拒绝）、container 14（含 AES-128/192/256 口令 / RSA-OAEP + ECDH-P256 收件人 / 混合封装回环与篡改检测 / 旧代际魔数 `E_UNSUPPORTED` / H-01 路径穿越 name 拒绝 ×2）、`file_lock` 2（L-04 串行化与 stale 回收）、asym 4（含 L-06 RSA-1024 PEM 拒绝）、pgp 24（armor 7 含 L-08 超长行/总量、wire 4、key 6 含 L-02/L-03/L-06、message 6 含 L-02/L-03/L-13、policy 1）、webauthn 8（含 L-11 PRF 严格 32B）、audit 9（schema 兼容 + M-02 流式限长 ×3 + L-04 链头并发检测）、vault 12（含 `unlock_with_kek_wrap`、L-04 generation 并发拒绝、L-12 KDF 预算、L-04 控制字符 name） | 94 passed |
| 互操作 | `crates/lfem-core/tests/pgp_gpg.rs` | 4 | GnuPG 2.4.9：GPG 密钥→LFEM 解析/加密；LFEM 密钥→GPG 导入/加密→LFEM 解密；对称口令双向；分离签名双向 | 4 passed（5.84s） |
| 平台 | `crates/lfem-platform/src/{lib.rs, webauthn.rs, update.rs}` | 15 | `LFEM_HOME` 覆盖、凭据保存/读取/删除、DPAPI 往返与错误密文、HKCU 隔离根下菜单安装/状态/卸载（5）；WebAuthn：clientDataJSON 构造、HRESULT/错误名映射与中文提示、API 版本门槛（注册/PRF eval）、`resolve_owner` 兜底非 0 窗口（5）；获取更新：Release JSON 解析与畸形载荷拒绝、仓库名/Token 输入校验、401/403/404 状态码到 `Code::Auth` 并携带 GitHub message、版本比较（`v` 前缀、`+build`、预发布低于正式版、非语义化 tag 不误报）（5） | 15 passed |
| CLI 可执行级 | `crates/lfem-cli/tests/cli.rs` | 7 | 容器往返/篡改/不残留/拒绝覆盖；hash+merkle+包含证明；PGP 密钥生成/公钥与对称加解密/签名验签；Vault 生命周期（OS KEK、第二口令封套、轮换、吊销、重命名、自动锁）+ 审计链篡改与删行检测；隔离注册表根右键菜单；帮助/版本/用法退出码；低危加固（`--passphrase` 明文警告、`LFEM_HOME` 提示、`vault get-key` 默认拒 stdout / `--out` 落盘与强制审计） | 7 passed（2.01s） |
| CLI 单元 | `crates/lfem-cli/src/{cmd_container.rs, cli_util.rs}` | 4 | H-01 默认解密输出不逃出输入目录（1）；M-01 `AtomicOut` 独占创建拒绝占位不截断 / 随机 tmp 唯一 + 原子替换 + 失败清理 / 8 线程并发写同一目标无半截文件（3） | 4 passed |
| 桌面作业层 | `apps/desktop/src/jobs.rs` | 7 | 容器加解密/篡改/无残留/Merkle 证明与自动编号；对称/公钥/混合容器回环（含口令错回退私钥通道）；PGP 生成/加解密/签名验签 + 审计链；M-01 `OutFile` 独占创建/原子替换/失败清理 + 并发写无半截文件（2）；H-01 解密输出不越界；**en-US 回环**（英文模板加密/自动编号/解密/缺凭据错误/签名验签，切回 zh-CN 后旧英文消息仍可解析） | 7 passed |
| 桌面界面纯逻辑 | `apps/desktop/src/files.rs` | 3 | 输出后缀规则、路径拆分、结果文案解析输出路径（**语言无关**：全语言签名前缀 + 全/半角括注截断 + 纯数字自动编号不误截，含英文样例）；ETA/速率格式化；同名自动编号（含 `unique_path_avoiding` 不跳号） | 3 passed |
| 桌面原生对话框 | `apps/desktop/src/dialog.rs` | 1 | Windows 多选缓冲解析（单文件 / `目录\0文件1\0文件2\0\0`） | 1 passed |
| 桌面 WebAuthn 集成 | `apps/desktop/src/webauthn.rs` | 9 | 凭据记录 JSON 往返与严格解析（M-03：sign_count 必填，缺失/类型错/超 u32 拒绝）、`fingerprint`、`base_request` 字段（rp_id/UV/PRF 盐/超时）、`finish_register`（clientData 校验、PRF→KEK→`add_kek_wrap`、旧封套替换、PRF 缺失报错）、`verify_assertion_with_record`（challenge/origin/签名计数/凭证 ID 一致）、`find_prf_wrap`、`status_line`；M-03 受保护记录往返/篡改 E_TRUST/坏 base64 E_FORMAT/旧版明文迁移/损坏报错/原子写无残留（Windows-only，DPAPI） | 9 passed |
| 桌面应用纯逻辑 | `apps/desktop/src/app.rs`（`#[cfg(test)]`） | 7 | 引导标记解析/路径（`onboarding.json` 只认 `seen:true`）；`appearance` 宽容解析（缺字段/损坏/越界回退默认）与路径；**界面语言**缺字段/损坏/未知标签回退 `system`、合法标签原样保留；右键菜单锚点夹取；队列撤销纯逻辑；口令强度与弱组合评估（R 系列） | 7 passed |
| 桌面动效纯逻辑 | `apps/desktop/src/motion.rs` | 7 | 缓动端点/单调性、滑动重定向、离场幽灵过期与进度、轻闪 `cue` 1→0.65→1、声明式槽位 `Slot` 键随状态变化且同态稳定、可打断幽灵替换（新幽灵立即顶替旧幽灵） | 7 passed |
| 桌面设计与词条守卫 | `apps/desktop/src/guards.rs` | 39 | 设计守卫 37 条（P2 新增 5 条：`motion_is_declarative_and_views_do_not_scatter_animation_keys` / `looping_animations_only_mount_for_long_tasks` / `overlays_return_focus_to_their_trigger` / `passphrase_errors_flash_the_right_field_once` / `major_commands_have_menu_or_shortcut_paths`）+ P2 后续 3 条（`file_rows_have_context_menu_and_restrained_inline_actions` / `destructive_actions_are_graded_and_reversible_ones_offer_undo` / `empty_state_and_guide_stay_minimal`）+ 原有（`colors_only_live_in_theme` / `font_sizes_and_radii_use_tokens` / `shadows_are_built_from_elevation_tokens` / `modal_widths_use_dialog_tokens` / `each_surface_has_a_single_action_button` / `dropzone_uses_surface_and_guide_keeps_warm_paper`（RUI 改写，原 `empty_state_and_guide_use_warm_paper`） / `popovers_share_surface_tokens` / `sidebar_and_drawer_widths_follow_tokens` / `warm_paper_meets_contrast_in_both_modes` / `advanced_params_are_disclosed_by_default` / `dropzone_hover_listener_lives_on_the_queue_pane`（P3 拖放落点）/ 几何恒等 / 对比度 / 去蓝化 / 图标与无渐变 / 键位 / a11y 等 + R 系列 4 条：`passphrase_strength_and_param_tradeoffs_are_visible` / `appearance_settings_are_separated_from_task_parameters` / `dropzone_filter_and_statusbar_match_remediation_plan` / `about_page_and_clickable_affordances_are_unified`（RUI6 扩展：关于页更新行 / 按钮与 `lfem-platform/src/update.rs` 断言） + RUI / RUI2 1 条：`form_scrolls_inside_and_sidebar_top_level_options`（表单卡限高 + 卡内滚动条 + 侧栏一级选项 + 主界面 2px 外框）+ RUI4 扩充 1 条：`brand_logo_uses_provided_image_asset`（透明底双变体 Logo 资源、按主题选图与两处挂载）+ RUI5 新增 1 条：`exe_icon_is_embedded_from_provided_asset`（`build.rs` / `icon.rc` / 多尺寸 `.ico` 资源）+ 词条守卫 2 条（呈现层运行期不得硬编码中文、`ts/t` 引用的词条 key 双语齐全） | 39 passed |
| 词条库一致性 | `crates/lfem-i18n`（`#[cfg(test)]`） | 7 | zh/en key 集合一致（857×2）、占位符集合一致、en 无残留汉字、菜单助记符唯一、`detect` 优先级、插值与回退链、界面文案守卫 `ui_copy_stays_in_product_language`（界面词条 0 处实现信息 / 包装词 / 礼貌填充，豁免 `help.*` 与许可披露） | 7 passed |

> 桌面端 `cargo test -p lfem-desktop` 合计 73 个：`jobs.rs` 7 + `files.rs` 3 + `dialog.rs` 1 + `app.rs` 7（含右键菜单锚点夹取、队列撤销纯逻辑、口令强度与弱组合评估）+ `webauthn.rs` 9 + `motion.rs` 7 + `guards.rs` 39（设计守卫 37 条[含去蓝化 2 条 + P1 6 条：每屏单一 Action、暖纸面限用、popover 共享令牌、侧栏/抽屉宽度令牌、暖纸面对比度、参数渐进披露 + P2 首批 5 条：声明式槽位、循环只在长任务、焦点回触发控件、口令轻闪与就近报错、命令入口可达 + P2 后续 3 条：文件行右键菜单与 Shift+F10、破坏性分级与撤销、空态与引导精简 + P3 1 条：拖放悬停监听落点 + R 系列 4 条：口令强度与参数取舍、外观与任务参数分离、拖拽四态与筛选及状态栏、关于页与可点击性统一 + RUI / RUI2 1 条：表单卡内滚动与侧栏一级选项 + RUI4/RUI5 2 条：品牌透明底 Logo 双变体与内嵌、exe 图标资源] + 2 条词条守卫，见 `docs/DESIGN_SYSTEM.md` §7 与 `docs/I18N.md`）。
| fuzz 自检 | `crates/lfem-fuzz/src/main.rs` | 3 | RNG/变异确定性、超长截断、Armor/CBOR/authenticatorData 变异不 panic、KDF 预算闸门、F-1 回归形态 | 3 passed（0.01s） |
| 模糊测试 | `crates/lfem-fuzz`（非 cargo test） | — | 10 个解析目标，见 §6.3 | 修复后 124 600 次 0 崩溃 |

合计 **207 个自动化测试全绿**（`cargo test --workspace` 全量运行：CLI 集成 4 + CLI 单元 7 + core 94 + 互操作 4 + 桌面 73 + i18n 7 + fuzz 自检 3 + 平台 15 + 其余 crate 0，`cargo check --workspace --all-targets` 零警告；`cargo test -p lfem-fuzz` 的 3 个自检未计入 §6.3 的模糊测试执行次数）。2026-12-24 安全审计后共修复 17 项发现并新增 29 个回归测试：H-01 路径穿越 ×4、M-02 审计流式限长 ×3、M-01 临时文件竞态 ×5、M-03 凭证记录完整性 ×1、L-01/L-02/L-03/L-06/L-08/L-11/L-12/L-13 核心策略与边界 ×11、L-04 文件锁与并发一致性 ×4、L-05/L-07/L-09 CLI 加固 ×1（含多项断言；详见 `docs/SECURITY_AUDIT_2026-12-24.md` 各条目「修复状态」）。CLI 集成测试把 `LFEM_WORK_DIR` 指向 `E:/lfem-build/cli-it/`；桌面作业测试用 `E:/lfem-build/desktop-it/`；键值测试用临时 `LFEM_HOME`。

> 本轮顺带修复一个被工作区构建暴露的缺陷：`lfem-core::audit::canonical_details` 原先直接 `serde_json::to_string(details)`，依赖 `serde_json::Map` 的迭代顺序；单独 `cargo test -p lfem-core` 时是 BTreeMap（键有序）所以通过，而 `cargo test --workspace` 里其它 crate 打开了 `preserve_order`（feature 统一后 Map 变为插入序），`{"b":1,"a":2}` 与 `{"a":2,"b":1}` 算出不同哈希，`audit::tests::chain_appends_and_verifies` 失败。现在改为显式递归规范化（对象键按字典序排序后紧凑输出），与默认 serde_json 输出逐字节一致，并已在全量测试下验证通过。

---

## 8. 已知缺口 / 建议审计关注点

按优先级列出，审计者可直接把它们当检查清单：

1. **WebAuthn 完整回环已真机走通（2026-12-24），余下为待查/未覆盖项**：核心库（CBOR/COSE/注册与断言校验/PRF 派生）、平台层（`webauthn.dll` 原生 API，V5–V9 结构体、PRF 原始盐标志、STA、owner 兜底）与桌面端（`webauthn.rs` 记录/校验/衔接、`modal_vault` 硬件密钥卡片、三条流程、审计）均已实现并有单测（core 7 + 平台 5 + 桌面 8）。本机（API v9、平台认证器 `transport=16`、AAGUID `08987058…`）真机证据见 §3.6：探针 `register` → `assert` ×2 → `--alt-salt` 对照 → `delete`；桌面端「主口令解锁 → 注册硬件密钥 → 重启 → 用硬件密钥解锁」全通，`webauthn.json` `sign_count` 0→1、`vault.json` 出现 `w-a3a74e74[raw]:webauthn-prf`、审计 4 条（`vault.unlock`(passphrase) / `vault.wrap.add` / `vault.webauthn.register` / `vault.unlock`(webauthn-prf, sign_count 1, transport 16)）；取消路径（`NotAllowedError` + `vault.*.fail` 审计、Vault 保持锁定）亦成立。**未覆盖 / 待查**：① **桌面端在 WebAuthn 成功后进程退出**（`exit=0`，落盘完整、无 panic 日志、无事件日志条目；对照实验：取消路径实例存活 40+ 分钟、后台空闲实例存活 14+ 分钟 ⇒ 与后台/时长无关，**只与 WebAuthn 成功路径相关**，触发源未定位，见 §3.6 末段）；② 系统 Hello 弹窗无法脚本注入（独立输入桌面、`SetCursorPos` 返回 0、UIA 枚举不到按钮），真机验证依赖人工输入 PIN，自动化回归不可行；③ 移除流程（`vault_webauthn_remove`）只由单测与失败路径覆盖，未在真机走成功样本。审计关注点：① `apps/desktop/src/webauthn.rs::finish_register` 的 clientData 校验与「先加新封套再删旧封套」顺序；② `unlock_with_kek_wrap` 只解指定 `raw` 封套、失败不改状态；③ 若 Windows Hello 断言不返回 PRF，界面应提示改用主口令/OS KEK 并写 `vault.unlock.fail`（`no-prf-output`），此时不应留下半解锁状态；④ 在普通交互式启动下确认桌面端成功后的进程生命周期（是否为应用缺陷）。
2. **桌面壳无自动化 UI 测试**：`app.rs`（约 3321 行）、`views.rs`（约 3185 行）、`widgets.rs`（约 1213 行）、`dialog.rs`（约 310 行原生对话框 FFI/线程）与 `text_input.rs`（约 657 行自实现输入控件）没有测试覆盖，只有 `files.rs` 的 3 个纯逻辑单测、`jobs.rs` 的 7 个作业单测、`dialog.rs` 的 1 个缓冲解析单测、`app.rs` 引导标记解析/路径/外观/语言 5 个单测、`motion.rs` 5 个单测、`webauthn.rs` 的 9 个单测与 `guards.rs` 的 39 条源码守卫；已验证的是「编译链接成功 + 真实桌面启动（debug/release 均仅主窗口无控制台）+ 原生文件对话框 + 脚本驱动走查截图」：自绘窗口按钮（最小化 / 最大化 / 还原 / 关闭）、首次引导 4 步点击与 `onboarding.json` 落盘、二次启动不弹引导、帮助菜单重看引导、引导内 `→`/`Enter` 推进与 `Esc` 跳过（根节点 `Guide` key context，release 版实测 `→`×3 + `Enter` 完成）、原生多选添加（含子目录）、口令（含中文）加解密、同名自动编号 `(1)`、OpenPGP 公钥/口令加解密、RSA+P-256 双收件人加密并以 P-256 私钥解密、混合模式口令加解密、RSA/P-256 密钥生成与查看、签名/验签/摘要/Merkle/容器检查/容器信息、密钥库创建/新增/轮换/吊销/导出/OS KEK/自动锁定切换/审计锚定/锁定/解锁、硬件密钥卡片（未解锁/未绑定/注册取消/移除失败提示与审计）、审计整链校验、操作日志筛选/导出/复制、`?` 词条与目录、菜单动作、点外部收菜单、`Esc` 逐层关闭。建议审计输入法/选区/UTF-16 索引换算、剪贴板粘贴与焦点兜底（`root_focus`/`need_root_focus`）、原生对话框/WebAuthn 工作线程与 GPUI 借用边界、以及队列状态机（取消/重试/移除与批处理并发的边界）。
3. **没有发布工程**：无安装包/MSI、无代码签名、无自动更新（仅关于页手动「获取更新」查询 GitHub 最新 Release 版本号并提供 Release 页面入口，不下载也不安装）、无 SBOM/`cargo audit` 归档。`cargo build --release -p lfem-cli -p lfem-fuzz -p lfem-desktop` 已实测成功（产物 `E:/lfem-build/target/release/{lfem,lfem-fuzz}.exe` 约 2.0/1.7 MB、`lfem-desktop.exe` **15,481,856 字节（约 14.8 MiB）**；release 桌面端实测仅出现主窗口、无 Console、标题正确，原生文件对话框/Esc/加密流程正常）；未做的是可分发形态与签名。
4. **审计链单机锚定**：见 THREAT_MODEL §3.4；外部见证流程未实现。
5. **Vault 并发写**：无跨进程文件锁。
6. **OpenPGP 子集边界**：仅 RSA + AES + SHA-2 + CFB/MDC；解析器对「合法但未支持」的特性应返回 `E_UNSUPPORTED`，审计时可重点看 `message.rs` 的算法/包类型白名单。
7. **fuzz 非覆盖率引导**：见 THREAT_MODEL §7.9；`crates/lfem-fuzz` 目录下尚未添加 `cargo-fuzz`/libFuzzer 目标（Cargo 描述里提到的 `fuzz/` 目录是后续可选项，目前没有）。

---

## 9. 术语与错误码

- 退出码/错误码映射：`Usage→2`、`Auth|Key→3`、`Locked→4`、`Revoked|Trust→5`、`Cancel→130`、其余 `1`（`crates/lfem-cli/src/main.rs::exit_code`）。
- `E_REVOKED`：密钥已吊销；`E_LOCKED`：Vault 已锁定/未解锁；`E_AUTH`：口令错误或封套认证失败；`E_TRUST`：包含证明/签名/锚点等信任校验失败；`E_FORMAT`：结构非法；`E_CRYPTO`：AEAD/MDC/哈希校验失败。
- `E_UNSUPPORTED`：**本程序这一代不支持的合法输入**——容器 `version != 3`、未知 `alg` / `key_mode` / `recipients[].alg`、`compression` 非 `none|deflate`、旧代际容器魔数（`LFEM<digit>STR` 且 digit ≠ 3）、Vault `version != 1` 与未知 `KeyWrap.kind`、审计 `schema > 1`、OpenPGP 中合法但未支持的特性（v5/v6 密钥、ECC/EdDSA、AEAD 包、旧式 SED 等）、平台层缺失的 Windows API。**`E_FORMAT` 专指「结构损坏 / 被篡改 / 字段越界」**，两类不混用。

---

## 10. 版本代际与兼容性矩阵

LFEM 存在多套**彼此独立**的版本号（容器代际、Vault schema、各域串 v1、程序版本），它们不是同一个数字，含义也不同：

| 位置 | 当前值 | 含义 | 不匹配时的行为 |
| --- | --- | --- | --- |
| Cargo workspace 版本 | `0.3.0` | 程序发布版本（`lfem version` / 桌面标题栏） | 无（仅展示/打包） |
| 容器魔数 | `LFEM3STR` / `LFEM3END` | **容器格式代际：第 3 代** | 形如 `LFEM<digit>STR` 且 digit ≠ 3 → `E_UNSUPPORTED`；其余不匹配 → `E_FORMAT` |
| 容器头 `Header.version` | `3` | 容器头字段布局代际（与魔数同步） | `!= 3` → `E_UNSUPPORTED` |
| 容器域分离串 | `LFEM3/enc/v1`、`LFEM3/nonce/v1`、`LFEM3/ecdh-wrap/v1`、`LFEM3/ecdh/wrap` | HKDF info / AAD 域串（不进文件头，只在代码里） | 不存在兼容问题；改串=换密码学域 |
| Vault `VaultFile.version` | `1`（`VAULT_VERSION`） | Vault JSON schema 版本 | `!= 1` → `E_UNSUPPORTED` |
| Vault AAD 前缀 | `LFEM-VAULT-V1\|wrap` / `LFEM-VAULT-V1\|key` | 封套/条目认证域串 | 仅代码常量 |
| 审计 schema | `1`（`AUDIT_SCHEMA_VERSION`，`AuditEntry.schema`，不参与哈希） | 审计条目字段布局代际 | `0` → `E_FORMAT`；`> 1` → `E_UNSUPPORTED` |
| 审计哈希域串 | `LFEM-AUDIT-V1` | 链哈希域分离（进哈希） | 改串会让全部旧链校验失败 |
| Merkle 域串 | `LFEM-MERKLE-V1/EMPTY` | 空根哈希域分离 | 仅代码常量 |
| WebAuthn PRF 域串 | `LFEM-WEBAUTHN-PRF-SALT-V1\|`、`LFEM-WEBAUTHN-KEK-V1` | 盐派生 / KEK 派生域分离 | 仅代码常量 |

**判读规则**：`LFEM3` / `Header.version=3` 是「容器文件格式第 3 代」；`VAULT_VERSION=1` 与 `*_V1` 域串是各自子系统**从 1 开始独立计数**的 schema/域版本；`0.3.0` 才是程序版本。**字段级前向兼容**依赖：所有结构体都是标准 serde（无 `deny_unknown_fields`）→ 旧程序读新文件时**忽略未知字段**；新增字段须带 `#[serde(default)]`（或 `Option`），且**不参与哈希**（审计）；而未知的枚举式字符串（`alg` / `key_mode` / `compression` / `KeyWrap.kind` / `recipients[].alg`）会被**明确拒绝并报 `E_UNSUPPORTED`**——这是有意的安全拒绝（避免误解析或降级），不是「兼容性弱」的缺陷。
