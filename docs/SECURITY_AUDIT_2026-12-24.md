# LFEM v0.3.0 源代码安全审计报告

- 审计日期：2026-12-24
- 审计方式：**全程只读**人工审计（未修改任何业务代码；修复均以补丁形式给出，未落盘应用）
- 审计对象：`C:/Users/daoke/Desktop/2026-12-23-12-16-51`（Rust workspace，6 个成员 crate，27,284 行；Cargo.lock 共 633 个包）
- 威胁模型基准：`docs/THREAT_MODEL.md` 的 A1–A5 / B1–B2 攻击者模型（本地加密工具，非公网服务）
- 方法：攻击面圈定 → 工具可用性检测（全部不可用，降级为人工）→ 逐文件人工污点复核（污点源 / 传播链 / 汇聚点 / 可利用性四问）→ 规则扫不到的类别补查（密码学误用、TOCTOU、unsafe、信息泄露、供应链）→ 定级

---

## 一、审计概览

LFEM 是本地文件加密管理器：LFEM v3 流式容器（AES-GCM 分块 + STREAM nonce/AAD）、Vault 信封加密（随机 MK + 多凭据封套）、OpenPGP v4 RSA 子集、WebAuthn（Windows Hello / 安全密钥 + PRF→KEK）、审计哈希链。

**总体结论：核心密码学实现质量高，未发现可远程利用的高危漏洞。** 具体地：

- `lfem-core` / `lfem-cli` **零 unsafe**；AEAD/KDF/HKDF/CFB/`ct_eq`/`OsRng` 使用正确，未发现基元误用。
- 容器 STREAM 构造（`nonce = prefix(7B)||seq||last`，`AAD = header_hash||seq||last`）、footer 认证、非末块长度校验、header JSON ≤1MiB、篡改/截断/重排均有拒绝路径与回归测试。
- Vault 封套 AAD 绑定全部元数据；WebAuthn 断言校验链（challenge/origin/rpIdHash/UP/UV/拒 AT/signCount 单调/ES256）完整；OpenPGP SEIPD 以 MDC 为权威判据、错误优先级正确。
- 主要风险集中在**信任边界校验不对称**（写入侧校验、读取侧缺失）与**本地文件操作的竞态/资源边界**，与威胁模型中「恶意文件/同机低权限攻击者」场景吻合。

共确认 **17 项发现：高危 1、中危 3、低危 13**（其中 2 项标「疑似」）。未发现硬编码密钥/凭据（全仓 `.rs` 正则排查无命中）。

## 二、风险统计

| 严重度 | 数量 | 编号 |
|---|---|---|
| 严重 | 0 | — |
| 高危 | 1 | H-01 |
| 中危 | 3 | M-01, M-02, M-03 |
| 低危 | 13 | L-01 ~ L-13 |
| 合计 | 17 | |

按类别：路径/文件操作 4（H-01、M-01、L-04、L-09）；解析器资源边界 3（M-02、L-01、L-08）；密码协议策略 4（L-02、L-03、L-06、L-11）；密钥材料卫生 4（L-05、L-07、L-10、L-13）；并发/完整性 2（M-03、L-04）。

## 三、漏洞明细

### H-01【高危】容器 header.name 读取侧未净化 → 默认解密输出路径穿越（CLI 与桌面端双入口）

- **位置**：
  - 读取侧校验缺口：`crates/lfem-core/src/container.rs` `Header::validate`（只查 `name.len() > 512`）
  - 汇聚点 1：`crates/lfem-cli/src/cmd_container.rs:105-122` `default_decrypt_out`
  - 汇聚点 2：`apps/desktop/src/jobs.rs:212-229` `default_decrypt_output`（被 `container_decrypt_auto`，jobs.rs:321 调用）
- **证据**：

写入侧（`Encryptor::new`）有分隔符校验，读取侧没有——不对称：

```rust
// container.rs 写入侧（有校验）
if n.len() > 512 || n.contains(['/', '\\', '\0']) { ... }
// container.rs Header::validate（读取侧，只查长度）
if let Some(n) = &self.name {
    if n.len() > 512 { return Err(bad("name 过长".into())); }
}
```

```rust
// cmd_container.rs default_decrypt_out / jobs.rs default_decrypt_output（同构）
if let Some(n) = header_name {
    let parent = ...;
    return parent.join(n);   // ← n 未净化；绝对路径时 join 直接替换整个路径
}
```

- **触发路径（四问）**：
  1. 污点源：攻击者构造的 `.lfem` 容器（A1/A2：收到恶意文件）。header JSON 完全由攻击者控制，可携带 `name = "..\\..\\Startup\\evil.bat"` 或 `name = "C:\\Users\\<user>\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\evil.bat"`。
  2. 传播链：`ContainerReader` 解析 → `Header::validate`（放行）→ CLI `decrypt` 未指定 `--out` 且输入文件名不以 `.lfem` 结尾 / 桌面端拖入解密走 `container_decrypt_auto` → `default_decrypt_out(header.name)`。
  3. 汇聚点：`parent.join(n)` 得到容器外路径；`unique_path` 只防覆盖不防穿越；解密产物（攻击者完全可控的明文）写入该路径。
  4. 可利用性：**确认可达**。Windows 下绝对路径 `join` 会整体替换；相对 `..\` 可逃出输入目录。写入启动目录/覆盖可执行文件即本地代码执行。对照：`inspect_path` 与 PGP 解密（jobs.rs:705 `sanitize_file_name`）均已正确净化，唯独容器默认输出漏掉。
- **实际影响**：任意路径写文件（内容=攻击者选择的明文）→ 本地代码执行 / 覆盖用户文件。
- **可利用性判定**：确认可达（需用户解密该容器且不显式指定输出路径——桌面端默认流程即命中）。CWE-22（路径穿越）。
- **修复补丁**（两处都要改；纵深防御）：

```rust
// container.rs Header::validate —— 与写入侧对称
if let Some(n) = &self.name {
    if n.len() > 512 || n.contains(['/', '\\', '\0']) || n.chars().any(|c| c.is_control()) {
        return Err(bad("name 非法（含路径分隔符/控制字符或过长）".into()));
    }
}
```

```rust
// cmd_container.rs default_decrypt_out 与 jobs.rs default_decrypt_output 中：
if let Some(n) = header_name {
    if let Some(clean) = lfem_core::util::sanitize_file_name(n) {
        let parent = ...;
        return parent.join(clean);
    }
    // 净化失败则落回 input.with_file_name(format!("{fname}.dec"))
}
```

- **CI 回归规则**：新增单测——构造 `name = "..\\..\\x"` / `name = "C:\\abs\\x"` / 含 `\0` 的容器：(a) `Header::validate` 必须拒绝；(b) 即便绕过，`default_decrypt_out`/`default_decrypt_output` 结果必须仍在输入目录内且不含 `..`。fuzz 目标 `container_parse` 增加 name 字段变异字典（`../`、`..\\`、盘符、NUL）。
- **置信度**：高（代码路径已逐行确认，写入/读取不对称有直接对照）。
- **修复状态（2026-12-24 已落地）**：三处补丁均已应用——`container.rs Header::validate` 对称校验（分隔符/NUL/控制字符/长度）；`cmd_container.rs default_decrypt_out` 与 `jobs.rs default_decrypt_output` 改 `header_name.and_then(sanitize_file_name)`。新增 4 条回归测试（core 2：`header_validation_rejects_path_traversal_names`、`crafted_container_with_traversal_name_rejected_at_open`；cli 1 / desktop 1：`default_decrypt_out(output)_never_escapes_input_dir`）。`cargo test --workspace` **138 passed / 0 failed**（原 134 + 新 4），`cargo check --workspace --all-targets` 零警告。注意：读取侧拒绝会使**存量恶意/异常容器在打开阶段即报 E_FORMAT**（合法容器不受影响，写入侧本就禁止这些字符）。

### M-01【中危】AtomicOut / OutFile 临时文件名可预测 + remove-then-rename 非原子（TOCTOU/符号链接竞态）

- **位置**：`crates/lfem-cli/src/cli_util.rs:73-110`（AtomicOut）；`apps/desktop/src/jobs.rs:30-88`（OutFile）
- **证据**：

```rust
let tmp = parent.join(format!(".{fname}.lfem-tmp-{}", std::process::id())); // 仅 PID，可预测
let file = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp)?;
// commit():
std::fs::remove_file(dest)?;   // 先删目标
std::fs::rename(&tmp, dest)?;  // 再改名 → 非原子窗口
```

- **触发路径**：同机攻击者（B1/B2）在共享/可写目录（如 `%TEMP%`、公共下载目录）预创建同名 tmp 为符号链接/junction，或预占 `dest`：`create(true).truncate(true)` 会跟随链接截断任意目标文件；`remove_file(dest)` 与 `rename` 之间存在竞态窗口，`--force` 场景下可诱导删除/替换非预期文件。PID 可枚举/预测，攻击成本低。
- **实际影响**：本地任意文件截断/删除/替换（取决于目录权限）；破坏「失败不残留、成功才落盘」的原子性承诺。
- **可利用性判定**：确认可达，但需要同机写权限 + 目录竞争，故中危。CWE-377（不安全临时文件）/ CWE-367（TOCTOU）。
- **修复补丁**：

```rust
// 随机后缀 + 独占创建（create_new 拒绝已存在/链接占位）
let rnd: [u8; 8] = lfem_core::util::random_array();
let tmp = parent.join(format!(".{fname}.lfem-tmp-{}-{}", std::process::id(), hex::encode(rnd)));
let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
// commit()：直接 std::fs::rename(&tmp, dest)，不要先 remove_file(dest)。
// 勘误：Rust std 在 Windows 上的 fs::rename 底层就是 MoveFileExW(MOVEFILE_REPLACE_EXISTING)，
// Unix 上是 rename(2)，两者本身即原子替换——无需引入 windows-sys。
```

- **CI 回归规则**：单测预创建同名 tmp（普通文件/目录）时 `create` 必须报错且不截断已有内容；`commit` 后 tmp 不残留；并发两个进程写同一 dest 不产生半截文件。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`cli_util.rs AtomicOut` 与 `jobs.rs OutFile` 两处同构修复——(1) 临时名改为 `.{fname}.lfem-tmp-{pid}-{16位hex}`（`random_array::<8>()` CSPRNG 后缀，不可预测/预占，同进程同目标也不碰撞）；(2) 新增 `open_tmp_exclusive`：`create_new(true)` 独占创建，任何已存在路径（普通文件/目录/符号链接占位）一律 E_IO 拒绝，绝不截断或跟随链接；(3) `commit` 删除 remove-then-rename，直接 `std::fs::rename` 一步原子替换（原注释「Windows rename 不能覆盖」系错误认知，std 底层即 `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`；原实现 remove 成功而 rename 失败时旧目标文件直接丢失）。`sync_all` → 落盘 → Drop 清理语义不变；`force=false` 不覆盖、桌面 `files::unique_path` 编号策略不受影响。新增 5 条回归测试（cli 3：`open_tmp_exclusive_rejects_preexisting_paths_without_touching_them`、`atomic_out_unique_tmp_atomic_commit_and_cleanup`、`atomic_out_concurrent_commit_never_yields_partial_file`；desktop 2：`out_file_exclusive_tmp_atomic_commit_and_cleanup`、`out_file_concurrent_commit_never_yields_partial_file`），覆盖占位拒绝且不截断、链接占位拒绝且受害者不被写、tmp 唯一性、原子替换、commit 失败目标保留+tmp 清理、8 线程并发写同一目标产物必为完整单一 payload。`cargo test --workspace` **146 passed / 0 failed**（141 + 新 5），`cargo check --workspace --all-targets` 零警告。注：`cli_util.rs` 原无测试模块，本次新建。

### M-02【中危】AuditLog::verify_file 无条数上限 → 恶意审计文件内存放大 DoS

- **位置**：`crates/lfem-core/src/audit.rs:304-320`（verify_file）；对照 `from_jsonl`（201-262 有 `entries.len() > 2_000_000` 上限，但也是 push 之后才检查）
- **证据**：

```rust
// verify_file：逐行解析全部 push，无任何上限，之后才 verify_entries
for line in reader.lines() { ... entries.push(e); }
```

- **触发路径**：攻击者提供超大/超深 JSONL 审计文件（A2），用户执行 `lfem audit verify` 或桌面端审计校验（jobs.rs `audit_verify` 还会先 `verify_file` 再 `open`，同一文件解析两遍，放大一倍）。每条 entry 反序列化为堆对象，GB 级文件 → OOM/长时间挂起。
- **实际影响**：本地拒绝服务（进程崩溃/卡死），不泄露密钥。
- **可利用性判定**：确认可达。CWE-770（无限制资源分配）。
- **修复补丁**：

```rust
// verify_file 循环内（push 之前）：
if entries.len() >= 2_000_000 {
    return Err(AppError::new(Code::Size, "审计日志条数超出上限".into()));
}
// 并对单行长度设限（如 64KiB），from_jsonl 同样把检查移到 push 之前
```

桌面端 `audit_verify` 复用一次解析结果，避免双读。
- **CI 回归规则**：构造 2_000_001 条合法链的 JSONL，`verify_file` 必须返回 E_SIZE 而非 OOM；单行 1MiB 必须拒绝。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`audit.rs` 新增 `MAX_ENTRIES=2_000_000` / `MAX_LINE_BYTES=64KiB` / `MAX_FILE_BYTES` 三级上限；`verify_file` 重写为**流式 O(1) 内存**逐行校验（`take(64KiB+1).read_line` 限行长，不再收集 Vec），签名改为返回 `(条数, 链头)`；`open` 读取前先按文件元数据查大小；`from_jsonl` 条数检查移到 push 之前并加行长检查（错误码从 E_FORMAT 改为更准确的 E_SIZE）；`append_at` 写入侧同样限制单条大小（拒绝时内存/磁盘不前进）；`verify_entries` 与流式路径共用 `verify_one` 保证判据一致。CLI `cmd_audit.rs verify` 与桌面 `jobs.rs audit_verify` 消除二次 open 双读。新增 3 条回归测试（超长行 E_SIZE、超大 details 拒绝且不前进、流式与内存判据一致+链头返回）。`cargo test --workspace` **141 passed / 0 failed**，零警告。行为变化：>64KiB 的单条审计记录现在写入即拒（正常记录远小于此）；超大日志文件报 E_SIZE。

### M-03【中危】webauthn.json 无完整性保护且非原子写入 → signCount 可被本地重置，克隆检测失效

- **位置**：`apps/desktop/src/webauthn.rs`（`CredRecord::from_json` 的 `sign_count ... unwrap_or(0)`；`save_record` 直接 `std::fs::write`）
- **证据**：凭据记录（credential_id、公钥、sign_count、PRF 盐相关元数据）以明文 JSON 存于配置目录，无 MAC/签名；加载时 `sign_count` 缺失或损坏一律回退 0。
- **触发路径**：B1（同机恶意进程/已获用户态写权限）把 `sign_count` 改 0 或删字段 → 核心 `verify_assertion` 的单调性检查（双方为 0 时放行）被绕过 → 克隆认证器的重放断言不再被计数器检测发现。注意：PRF→KEK 仍需真实硬件密钥参与，攻击者不能凭空解锁 Vault；此缺陷削弱的是「克隆检测」这一纵深防御层，且记录文件本身可被整体替换（公钥换成攻击者自己的密钥后，配合其硬件密钥可通过验签——但 Vault 封套绑定原 credential 的 KEK，换钥无法解旧封套，影响限于新注册流程的欺骗）。
- **实际影响**：克隆/重放检测降级；凭据元数据可被篡改误导 UI。
- **可利用性判定**：确认可达（需本地写权限）。CWE-354（完整性校验缺失）/ CWE-367。
- **修复补丁**：对 `webauthn.json` 整体加 HMAC（密钥来自 OS 凭据管理器/DPAPI，与 Vault KEK 同机制）或用 DPAPI 加密存储；写入改临时文件+rename 原子替换；`sign_count` 解析失败应报错而非回退 0（首次注册显式写 0）。
- **CI 回归规则**：篡改 sign_count 字段后加载必须失败；损坏 JSON 不得静默回退；save 中途 kill 不产生半截文件。
- **置信度**：高（机制确认；实际克隆攻击还需硬件条件，故定中危）。
- **修复状态（2026-12-24 已落地）**：`apps/desktop/src/webauthn.rs` 三管齐下——(1) **DPAPI 加密存储**：`save_record` 把 JSON 整体 `dpapi_protect`（entropy=`LFEM-WA-RECORD-V1` 域串，绑定当前 Windows 用户+机器），落盘格式 `LFEM-WA-REC1\n` + base64(blob)；DPAPI blob 自带完整性校验，本地篡改任何字节 `CryptUnprotectData` 即失败（E_TRUST），signCount 无法被悄悄重置；旧版明文 JSON 读取成功后**一次性自动迁移**为受保护格式（迁移失败不阻断本次使用，下次再试）。(2) **原子写入**：`atomic_write` 随机后缀临时文件（`random_array::<8>()`）+ `create_new` 独占创建 + `sync_all` + `rename` 原子替换（M-01 同款），失败清理 tmp、不产生半截目标。(3) **严格解析**：`from_json` 的 `sign_count` 从 `unwrap_or(0)` 改为必填（缺失/类型错/超 u32 → None），首次注册由 `finish_register` 显式写入认证器返回值；`load_record` 签名 `Option` → `Result<Option<CredRecord>>`，仅「文件不存在」为 None，损坏/篡改一律 Err；`app.rs` 启动与 `m_vault` 两处调用点把错误浮出到 `wa_msg` + 操作日志（提示可移除后重新注册），不再静默当作未注册。另加 1 MiB 文件大小上限。回归：既有 `record_json_roundtrip_and_tolerant_parsing` 补 4 组 sign_count 断言；新增 `protected_record_roundtrip_tamper_and_legacy_migration`（Windows-only，9 步：不存在→None、落盘非明文、读回一致、篡改 blob→E_TRUST、坏 base64→E_FORMAT、旧版迁移、旧版缺 sign_count→E_FORMAT 且不覆盖、损坏 JSON→Err、原子写无残留+目标为目录时失败保留）。`cargo test --workspace` **147 passed / 0 failed**（146+1），`cargo check --workspace --all-targets` 零警告。行为变化：换 Windows 用户/机器后旧记录解密失败会显式报错（DPAPI 绑定特性，移除重注册即可）；非 Windows 平台 save 报 E_UNSUPPORTED（桌面端本就 Windows-only）。测试踩坑：首版篡改测试构造受保护文本时漏了魔数自带的 `\n`，导致走明文分支报 E_FORMAT——已修正测试构造，生产代码无此问题。

### L-01【低危】Merkle verify_inclusion：leaf_size=0 跳过全部长度约束，steps 数量无上限

- **位置**：`crates/lfem-core/src/merkle.rs:214-236`
- **证据**：

```rust
if proof.leaf_size as usize != 0 {   // leaf_size=0 → 整段长度约束被跳过
    if leaf.len() as u64 > proof.leaf_size || (!is_last_leaf && ...) { return Ok(false); }
}
for step in &proof.steps { ... }     // steps 无数量上限
```

- **四问**：污点源=外部提供的 inclusion proof；`leaf_size=0` 时任意长度 leaf 都参与哈希重算，只要 root 碰撞即通过——长度约束本是防「不同切分方式伪造同 root」的域分离补充，跳过它降低伪造门槛（仍需 SHA-256 碰撞，实际密码学风险低）；`steps` 无界 → 百万步 proof 造成 CPU 放大。
- **影响**：证明校验语义弱化 + 轻量 DoS。**可利用性**：疑似（root 碰撞前提强）。CWE-20。
- **修复**：`leaf_size == 0` 直接 `return Ok(false)`（或要求调用方显式传 `Option`）；`if proof.steps.len() > 64 { return Ok(false); }`（2^64 叶已远超实际）。
- **CI 回归**：leaf_size=0 的 proof 必须拒绝；steps=10_000 必须拒绝。
- **置信度**：高（代码确认；利用前提标注疑似）。
- **修复状态（2026-12-24 已落地）**：`crates/lfem-core/src/merkle.rs` 新增 `MAX_PROOF_STEPS = 64`，`verify_inclusion` 开头拒绝 `leaf_size == 0`、`leaf_size > MAX_LEAF_SIZE`、`steps.len() > MAX_PROOF_STEPS`（均返回 `Ok(false)`）。新增回归测试 `verify_inclusion_rejects_zero_leaf_size_and_unbounded_steps`（覆盖 leaf_size=0、10_000 步 proof 与合法 proof 仍通过）。

### L-02【低危】OpenPGP 接受 SHA-1 签名与 sum16 校验和

- **位置**：`crates/lfem-core/src/pgp/key.rs:358-367`（`rsa_scheme` 允许 hash_alg=2/SHA-1）、`key.rs:277-281`（usage=255 sum16）、`message.rs` `PgpHasher` 允许 SHA-1
- **四问**：攻击者构造 SHA-1 自签/绑定签名或 SHA-1 数据签名。SHA-1 已可构造碰撞（SHAttered 类）， chosen-prefix 碰撞成本持续下降；sum16 仅 16 位校验和，错误口令/损坏有 1/65536 概率误通过（随后 MPI 解析大概率失败，但非密码学保证）。
- **影响**：签名伪造理论面 + 私钥包完整性校验弱。**可利用性**：疑似（需大规模算力构造碰撞；本地场景门槛高）。CWE-327。
- **修复**：验签默认拒绝 hash_alg=2（提供 `--allow-legacy-sha1` 显式开关兼容旧钥）；导入 usage=255 私钥包时警告并建议升级为 254。
- **CI 回归**：SHA-1 签名默认拒绝；开关打开时放行并有审计记录。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：新增 `crates/lfem-core/src/pgp/policy.rs` 统一 `PgpPolicy`（默认 `allow_legacy_sha1=false`）；`build_tpk_with_policy` 跳过 SHA-1 自签/绑定/吊销签名，`verify_detached_with_policy` 拒绝 SHA-1 数据签名；CLI 提供显式 `--allow-legacy-sha1` 并在 stderr 打印 `[安全警告]`；`cmd_pgp.rs warn_weak_secret_checksum` 对 usage=255 私钥包提示 sum16 风险。新增 `sha1_self_signature_rejected_by_default_and_allowed_with_policy`、`sha1_and_expired_detached_signatures_rejected`。

### L-03【低危】OpenPGP 密钥/签名过期时间解析后从未强制

- **位置**：`crates/lfem-core/src/pgp/wire.rs:590-593` 定义了 `sig_expiration()`/`key_expiration()`，**全仓无任何调用点**（Grep 确认仅定义处命中）
- **四问**：过期密钥/过期自签仍被视为有效（`encryption_key()`/`signing_key()` 只查 revoked/binding_valid/flags）。攻击者可继续使用已过期（按密钥所有者策略应停用）的密钥加密/验签。
- **影响**：密钥生命周期策略失效（吊销仍强制，过期不强制）。**可利用性**：确认可达但影响有限（过期≠泄露）。CWE-613 类比。
- **修复**：在 `encryption_key`/`signing_key`/`verify_detached` 中比较 `created + key_expiration` 与当前时间；过期返回 None 或明确错误（可留兼容开关）。
- **CI 回归**：构造带 key_expiration=1s 且 created 为过去时间的密钥，`encryption_key()` 必须 None。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`PgpPolicy::enforce_expiration` 默认 true，`PgpKey`/`PgpSubkey` 新增 `expired` 字段；`build_tpk_with_policy` 对自签 `key_expiration`/`sig_expiration` 与子密钥绑定签名做过期判定，过期则不采信 flags；`encryption_key()`/`signing_key()` 排除过期组件，`verify_detached_with_policy` 返回 `Code::Expired`；CLI `--allow-expired` 显式兼容且 `inspect` 输出 `expired` 字段。新增 `expired_self_signature_disables_encryption_and_signing`。

### L-04【低危】Vault save / 审计 append 无跨进程锁；vault 加载不校验 name 控制字符

- **位置**：`crates/lfem-core/src/vault.rs`（`save()` 临时文件+rename 但无 fsync/无锁；`VaultFile::validate` 不查 `k.name`）、`crates/lfem-core/src/audit.rs:264-302`（`append_at` 直接 append，无文件锁）
- **四问**：两个进程同时操作同一 vault/审计文件 → 后写覆盖先写（密钥条目丢失）、审计 seq 冲突/交错行。恶意 vault 的 `k.name` 含 ANSI 转义/控制字符 → `lfem vault list` 终端输出注入（写入侧 `validate_name` 有校验，加载侧没有，与 H-01 同型不对称）。
- **影响**：数据丢失/审计链损坏/终端欺骗。**可利用性**：确认可达（并发需两进程；终端注入需恶意 vault 文件）。CWE-362 / CWE-150。
- **修复**：save/append 前用 `LockFileEx`（或锁文件 `create_new`）取独占锁；`VaultFile::validate` 对 name 增加控制字符/长度校验（复用写入侧规则）；save 后 `sync_all`。
- **CI 回归**：两线程并发 add-key 不丢条目；含 `\x1b[31m` 的 name 加载必须拒绝。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：新增 `crates/lfem-core/src/file_lock.rs`（同目录 `.{fname}.lfem-lock` + `create_new(true)` 独占创建 + `pid-random` token + 30s stale 回收 + Drop 仅删除自己的锁）；`Vault::save` 持锁并比对 `saved_generation` 与磁盘 `vault_id`/generation，检测到其他进程写入即 `Code::Trust` 拒绝覆盖；`AuditLog::append_at` 持锁并通过 `disk_head_hash` 校验磁盘尾部链头与 `prev_hash` 一致；`VaultFile::validate` 对 `k.name` 调用 `validate_name`。新增 4 条测试：`file_lock_serializes_and_releases`、`stale_lock_is_reclaimed`、`concurrent_save_refuses_to_overwrite_other_process_changes`、`append_detects_other_writer_head_change`，并在 `rejects_malformed_vault_files` 中补 `\u{001b}[31mFAKE ERROR\u{001b}[0m` 断言。

### L-05【低危】口令可经命令行参数传递（进程列表/审计可见）

- **位置**：`crates/lfem-cli/src/cli_util.rs` `secret_arg`（支持 `--passphrase <值>`）
- **四问**：同机任何用户可读进程命令行（Windows 下 `wmic process` / Process Explorer 无需管理员即可见部分信息；事件日志/EDR 会记录命令行）。口令明文出现在 argv。
- **影响**：口令泄露给同机观察者/日志系统。**可利用性**：确认可达。CWE-214。
- **修复**：保留但文档标红不推荐；检测到 `--passphrase` 直接值时 stderr 警告；优先引导 `-file`/`-env`/交互输入。
- **CI 回归**：帮助文本与警告存在性检查。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`crates/lfem-cli/src/cli_util.rs secret_arg` 检测到 `--passphrase <明文值>` 时向 stderr 输出 `[安全警告]`，引导改用 `--passphrase-file`、`--passphrase-env` 或环境变量；CLI 集成测试 `low_risk_hardening_cli_warnings_and_key_export` 覆盖警告存在性。

### L-06【低危】导入 RSA 公钥无显式最小位数策略

- **位置**：`crates/lfem-core/src/pgp/key.rs:85-88`（`PublicKey::rsa()` 仅 `RsaPublicKey::new`）、`crates/lfem-core/src/asym.rs:64-90`（PEM 导入同）
- **四问**：rsa crate 自身拒绝 <512 位等极端值，但 512/768/1024 位可导入并用于加密/验签——这些位数已被认为可分解。生成侧有 2048/3072/4096 白名单（key.rs:872），导入侧没有。
- **影响**：用户误用弱密钥得到虚假安全感。**可利用性**：疑似（需攻击者诱导导入弱钥并投入分解算力）。CWE-326。
- **修复**：`rsa()` 与 PEM 导入处统一 `if pk.size() < 256 { return Err(...) }`（2048 位），旧钥兼容走显式开关。
- **CI 回归**：1024 位公钥导入默认拒绝。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`PgpPolicy::MIN_RSA_BITS = 2048` 与 `check_rsa`/`check_rsa_bits` 统一约束；`key.rs` 的 `rsa_with_policy`/`rsa_scheme_with_policy` 与 `asym.rs` 的 OpenPGP、PKCS#1、PKCS#8 RSA 公/私钥导入均执行最小位数检查；CLI `--allow-weak-rsa` 显式兼容并留痕。新增 `rsa_import_min_bits_enforced_by_default`、`rsa_1024_pem_rejected_by_default`。

### L-07【低危】`vault get-key` 将密钥材料明文 JSON 输出到 stdout

- **位置**：`crates/lfem-cli/src/cmd_vault.rs`（帮助文本明示「导出密钥材料（明文 JSON）」，get_key 实现）
- **四问**：属设计功能，但 stdout 会被 shell 历史管道、终端录制、EDR、`>` 重定向到共享目录等旁路捕获；与「Vault 保护密钥」的产品承诺形成落差。
- **影响**：密钥材料意外扩散。**可利用性**：确认可达（设计使然，定低危提示）。CWE-532 类比。
- **修复**：默认写入 `--out` 文件（0600 语义/ACL 收紧），stdout 输出需 `--stdout` 显式确认并 stderr 警告；操作强制写审计。
- **CI 回归**：无 `--stdout` 时不得向 stdout 打印材料。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`cmd_vault.rs get_key` 参数约束改为 `opts(raw, &["id", "out"], &["force", "stdout"])`，默认拒绝明文 stdout，必须显式 `--out <文件>` 或 `--stdout`；`--out` 经 `AtomicOut` 写文件，Unix 下 `0o600`，并强制写审计 `vault.key.export`（不记录密钥材料本身）；帮助文本同步更新。新增 CLI 集成测试 `low_risk_hardening_cli_warnings_and_key_export` 覆盖默认拒绝、`--out` 落盘与审计条目。

### L-08【低危】armor_decode 整块解码内存无界、单行无界；CRC 可缺省

- **位置**：`crates/lfem-core/src/pgp/armor.rs:72-134`（`b64.push_str(line)` 无总量上限；`text.lines()` 单行可任意长）；`ArmorReader::new` 的 `read_line` 同样单行无界（行数有 4096/128 上限）
- **四问**：恶意 armor 文件（A2）→ 密钥导入/签名校验路径整块进内存，GB 级 base64 → OOM。CRC 行缺省时跳过校验（RFC 允许，但失去传输损坏检测；密码学完整性由内层签名/MDC 保证，故仅低危）。
- **影响**：本地 DoS。**可利用性**：确认可达。CWE-770。
- **修复**：`armor_decode` 累计 b64 长度上限（如 16MiB，密钥/签名场景足够）；单行长度上限 1024；`read_line` 改 `take(1024)` 包装。
- **CI 回归**：100MiB armor 输入必须 E_SIZE 快速失败。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`crates/lfem-core/src/pgp/armor.rs` 新增 `MAX_ARMOR_LINE_BYTES = 1024`、`MAX_ARMOR_B64_CHARS = 16 << 20`；`armor_decode` 对单行与累计 b64 长度做上限检查（超限 `Code::Size`）；新增 `read_line_bounded` 替代 `ArmorReader::new`/`fill` 的无界 `read_line`。新增 `armor_bounds_reject_oversized_line_and_total`。CRC 缺省保持 RFC 兼容（内层签名/MDC 负责完整性）。

### L-09【低危】LFEM_HOME 环境变量劫持配置目录

- **位置**：`crates/lfem-platform/src/lib.rs` `paths::config_dir()`（`LFEM_HOME` → `%APPDATA%\LFEM` → `./.lfem`）
- **四问**：能设置用户环境变量的攻击者（B1）把 vault/审计/webauthn.json 指到其可控目录，实施文件替换/回滚（配合 M-03）。环境变量本就是用户信任域，故低危。
- **影响**：配置/凭据文件重定向。**可利用性**：确认可达（需已有用户态控制）。CWE-426 类比。
- **修复**：文档声明 LFEM_HOME 的信任含义；检测到 LFEM_HOME 时 stderr/UI 提示；敏感文件加载校验目录 ACL（可选）。
- **CI 回归**：提示存在性。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`lfem_platform::paths::config_dir_notice()` 检测 `LFEM_HOME` 覆盖并返回信任含义提示；CLI `main()` 在解析参数前输出到 stderr，桌面 `app.rs` 启动时记 `Level::Warn` 日志；CLI 集成测试 `low_risk_hardening_cli_warnings_and_key_export` 覆盖。未做目录 ACL 强制校验（属可选增强，环境变量仍在用户信任域）。

### L-10【低危】KEK/凭据中间副本未清零

- **位置**：`crates/lfem-platform/src/lib.rs`（`cred_store` 的 `blob = secret.to_vec()` 用后未 zeroize；`keystore_kek` 返回裸 `[u8;32]`，中间 Vec 未清零）、`crates/lfem-core/src/vault.rs`（`derive_kek_passphrase` 中 `derive_key` 返回 Vec 未清零即丢弃）
- **四问**：密钥材料在堆上残留，进程内存转储/页面交换可恢复。主密钥 `master` 已用 `Zeroizing`（正确），但 KEK 链路有遗漏。威胁模型中内存取证属 B2 高能力攻击者，故低危。
- **影响**：密钥材料内存残留窗口扩大。CWE-316。
- **修复**：`keystore_kek` 返回 `Zeroizing<[u8;32]>`；cred_store 用后 `blob.zeroize()`；derive 中间 Vec 用 `Zeroizing<Vec<u8>>` 承接。
- **CI 回归**：代码审查规则（grep 非 Zeroizing 的 KEK 返回类型）+ 单测 drop 后缓冲区为 0（Zeroizing 语义）。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`derive_kek_passphrase` 与 `keystore_kek` 返回 `Zeroizing<[u8; 32]>`；`cred_store` blob、`dpapi_protect` 输入、`rand_fill` 中间 Vec、`cmd_vault` 的 `--kek-b64` 解码字节均用 `Zeroizing` 承接；`lfem_core` re-export `Zeroizing` 供 CLI 使用。

### L-11【低危】PRF 输出仅校验 ≥16B，无上限/等长要求

- **位置**：`crates/lfem-core/src/webauthn.rs`（`extract_prf` 的 `bytes.len() >= 16`；`derive_kek_from_prf` 同）
- **四问**：认证器/中间层返回异常长度 PRF（如 16B 或 1MiB）都被接受进 HKDF。HKDF 对输入长度不敏感，密码学上无直接弱点，但偏离 CTAP2 规范（32B）且给异常实现留了口子；超长输出徒增内存。
- **影响**：规范符合性/健壮性。**可利用性**：疑似（需恶意/故障认证器）。CWE-20。
- **修复**：`if bytes.len() != 32 { return Err(...) }`（兼容分支单独标注并警告）。
- **CI 回归**：16B/33B PRF 输入必须拒绝。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`crates/lfem-core/src/webauthn.rs` 新增 `PRF_OUTPUT_LEN = 32`；`extract_prf`、`parse_prf_json::bytes_at`、`derive_kek_from_prf` 全部要求精确 32 字节（否则 `Code::Format`/`Code::Key`）。新增 `prf_output_length_strictly_checked` 并扩展 `prf_json_shapes`（16B/33B 拒绝）。

### L-12【低危】unlock_with_passphrase 遍历全部口令封套逐个跑 KDF（DoS 放大）

- **位置**：`crates/lfem-core/src/vault.rs`（wraps 上限 16，每个 passphrase 封套独立 Argon2，默认 64MiB/t=3）
- **四问**：恶意 vault 带 16 个 passphrase 封套（各 paranoid 参数）→ 一次错误口令解锁触发 16 次重型 KDF（可达数秒~数十秒 + 1GiB 内存峰值）。KdfSpec 上界 1GiB/t16/p8 进一步放大。
- **影响**：解锁路径 CPU/内存放大 DoS。**可利用性**：确认可达（本地）。CWE-770。
- **修复**：解锁时按封套顺序尝试但限制总 KDF 次数（如 ≤4）或总时间预算；对加载的 vault 校验 KDF 参数不超过 default 档（paranoid 需显式创建）。
- **CI 回归**：16 封套恶意 vault 解锁耗时上限断言。
- **置信度**：高。
- **修复状态（2026-12-24 已落地）**：`vault.rs` 新增 `MAX_PASSPHRASE_KDF_ATTEMPTS = 4`、`MAX_TOTAL_KDF_COST = 2048` 与 `kdf_cost_units`（按 MiB×轮数近似，fast=16 / default=192 / paranoid=1024）；`unlock_with_passphrase` 超过尝试次数或累计成本预算即返回 `Code::Size`。新增 `unlock_with_passphrase_caps_kdf_attempts`（16 封套恶意 vault 在第 5 次前被拒）。

### L-13【低危】DPAPI 未设 CRYPTPROTECT_UI_FORBIDDEN；SEIPD 前缀快速校验构成错误区分（疑似 oracle）

- **位置**：`crates/lfem-platform/src/lib.rs`（`CryptProtectData dwFlags = 0`）；`crates/lfem-core/src/pgp/message.rs`（前缀校验先于 MDC 返回 `Code::Key`）
- **四问**：
  - DPAPI：flags=0 允许系统弹 UI（某些恢复场景），自动化流程可能被挂起；用户作用域本身正确。影响极小。
  - SEIPD：`prefix[14..16]` 快速校验在 MDC 之前返回不同错误码，与 PKESK PKCS#1 v1.5 组合理论上可区分「会话密钥错误」与「数据篡改」。但本地工具无远程 oracle 信道，攻击者需本地反复喂文件——其本就可直接读文件，无额外收益。
- **影响**：健壮性/理论侧信道。**可利用性**：疑似（本地场景实际不可利用）。CWE-203 类比。
- **修复**：DPAPI 加 `CRYPTPROTECT_UI_FORBIDDEN`（0x01）；SEIPD 前缀失败与 MDC 失败统一返回同一错误码/文案（保留内部日志区分）。
- **CI 回归**：两类失败对外错误码一致。
- **置信度**：中（oracle 可利用性判定为疑似）。
- **修复状态（2026-12-24 已落地）**：`lfem_platform` 的 `CryptProtectData`/`CryptUnprotectData` flags 均改为 `CRYPTPROTECT_UI_FORBIDDEN`（0x01）；`pgp/message.rs` 统一 `DECRYPT_AUTH_FAIL_MSG`，SEIPD 18 字节前缀校验失败与 MDC 校验失败均返回 `Code::Crypto` 与同一文案。新增 `seipd_prefix_and_mdc_failures_are_indistinguishable`（正确口令下分别篡改 SEIPD 首密文块与密文中段，断言错误码与文案完全一致）。

### 本轮验证汇总（2026-12-24）

H-01、M-01、M-02、M-03 与 L-01～L-13 共 17 项发现全部已落地修复。`cargo test --workspace` **163 passed / 0 failed**（CLI unit 4 + CLI integration 7 + core unit 94 + core integration 4 + desktop 41 + fuzz 3 + platform 10），`cargo check --workspace --all-targets` 零警告。行为变化摘要：默认拒绝 SHA-1 签名、<2048 位 RSA 与过期密钥（均有显式兼容开关）；`vault get-key` 默认需 `--out`/`--stdout`；`--passphrase` 明文与 `LFEM_HOME` 覆盖均有提示；同一 vault/审计文件的并发写入会被协作锁检出不覆盖；解锁口令封套 KDF 有 4 次/2048 成本预算。

### 其他已复核、判定为「设计使然/风险可接受」的事项（不计入发现）

1. **verify_registration 不验证 attestation 签名**：本地客户端模型无 attestation 信任锚需求，rpIdHash/UP/UV/COSE 曲线点校验已覆盖关键项；文档已声明。建议在 THREAT_MODEL 中显式记录该简化。
2. **子密钥绑定签名 issuer 缺失时仍尝试验签**（key.rs:565-569）：验签用主密钥公钥执行，密码学上仍要求主密钥签名，issuer 缺失只是少了一道快速过滤，不构成绕过。
3. **平台层 WebAuthn 结构体镜像**（lfem-platform/src/webauthn.rs）：按 `WebAuthNGetApiVersionNumber` 选版本、输出结构 `dwVersion` 上界校验（attestation ≤8 / assertion ≤6）、字段按版本门槛读取、`pcwstr_to_string` 4096 上限、`copy_bytes` 判空——边界处理正确。唯一前提「本机 webauthn.dll 可信」属系统信任域。
4. **text_input.rs**：`replace_text_in_range` 有 MAX_CHARS=8192 上限与控制字符过滤；`offset_from_utf16` 逐字符累加保证落在 UTF-8 边界；掩码映射用 `is_char_boundary` 收敛。`replace_and_mark_text_in_range`（IME 组字）不过滤控制字符且无 MAX_CHARS 检查，但输入源为本机 IME（用户信任域），判定风险可接受，建议补齐一致性校验（非漏洞）。
5. **dialog.rs**：缓冲区定长（32768/4096 u16）、`parse_multiselect` 以双 NUL 终止、`first_string` 有界——无越界。
6. **cmd_system.rs 右键菜单**：仅写 HKCU、`quote_exe` 拒绝含 `"` 路径、`reg_get_sz` 两次查询取 min 收敛——无注入/溢出。
7. **容器 structural_check 冗余表达式**（`len > chunk_size + 0 && len > chunk_size`）：代码异味，非漏洞，建议清理。
8. **硬编码密钥/敏感串**：全仓 `.rs` 正则排查（api_key/secret/password/token/PRIVATE KEY 赋值模式）**无命中**。

## 四、依赖清单（供应链面）

工具扫描不可用（`cargo audit`/`trivy` 等均未安装，未擅自安装），以下为 Cargo.lock 人工提取的**安全关键依赖精确版本**；CVE 状态**待人工核实**（建议联网后执行 `cargo audit`，本次未编造任何 CVE 编号）：

| 依赖 | 版本 | 用途 | 备注 |
|---|---|---|---|
| rsa | 0.9.10 | RSA-OAEP/PKCS#1 v1.5 | 关注 Marvin 类侧信道公告（待人工核实）；本仓库 OAEP 用于封装、v1.5 仅 OpenPGP 兼容 |
| aes-gcm | 0.10.3 | 容器/Vault AEAD | RustCrypto，常规关注点 |
| p256 | 0.13.2 | ECDH/ES256 | 同上 |
| argon2 | 0.5.3 | KDF | 参数上界由 KdfSpec::validate 控制 |
| rand | 0.8.8 **与** 0.9.5 | RNG | 双版本共存，建议统一到 0.9.x 减小审计面 |
| sha1 | 0.10.7 | OpenPGP v4 指纹/MDC（协议要求） | 协议固有，见 L-02 |
| gpui | 0.3.0 | 桌面 UI（D3D11） | 大型第三方依赖，审计覆盖有限（见边界说明） |
| windows-sys | 0.59.0 / 0.61.2 / 0.101.0 | Win32 FFI | 三版本共存，建议统一 |

供应链观察：633 个包中 gpui 引入大量传递依赖（渲染/字体/窗口），是最大供应链面；`lfem-core` 依赖链短且全部为 RustCrypto 系。无 git 直连/路径依赖混入发布路径的迹象。

## 五、整改路线（按优先级）

1. **立即（本迭代）**：H-01 双补丁 + 回归测试（路径穿越是唯一可达的高危）；M-01 临时文件随机化+独占创建。
2. **近期（1–2 迭代）**：M-02 审计条数/行长上限；M-03 webauthn.json 完整性+原子写；L-04 文件锁与 name 校验；L-08 armor 内存上限。
3. **计划内**：L-02/L-03/L-06 OpenPGP 策略收紧（SHA-1 开关、过期强制、最小位数）；L-05/L-07 口令与材料输出通道治理；L-10 密钥卫生补齐；L-11/L-12/L-13 健壮性。
4. **工程项**：统一 rand/windows-sys 版本；联网执行 `cargo audit` 并把结果并入本报告第四节；为 container/pgp/armor/cbor 四个解析器维持 fuzz 目标（仓库已有 lfem-fuzz，建议把 H-01/M-02/L-08 的恶意样本加入语料）。

## 六、覆盖边界说明

- **已全文/逐段复核**：lfem-core 的 container/vault/webauthn/audit/merkle/asym/util/crypto(kdf,aead,cfb)/pgp(key,message,armor,wire)；lfem-platform 的 lib.rs 与 webauthn.rs（含全部 unsafe 段）；lfem-cli 的 args/cli_util/cmd_container/cmd_vault/cmd_audit/cmd_system/cmd_pgp（关键段）；apps/desktop 的 jobs/files/dialog/text_input/webauthn。
- **覆盖有限**：`apps/desktop/src/app.rs`（3056 行）与 `views.rs`（2926 行）仅做定向抽查（命令执行/路径/敏感输出），未逐行复核 UI 状态机；`guards.rs`、`tools/shader-precompile`（8 处 unsafe，构建期工具，不进发布运行时）未逐行复核；gpui 等第三方依赖内部未审计。
- **工具降级**：semgrep/gitleaks/trufflehog/cargo-audit/trivy 等全部不可用，改为人工污点分析+手工正则排查，**覆盖度低于工具辅助审计**；依赖 CVE 未核实（标注「待人工核实」）。
- **动态验证缺失**：全程只读，未编译运行 PoC；H-01 等「确认可达」基于逐行代码路径推演而非运行时复现。
- **威胁模型假设**：以 THREAT_MODEL.md 的本地攻击者为基准；「同机管理员/内核级攻击者」（B2 上限）不在防护承诺内，相关内存残留类问题据此定低危。
- 报告中不含任何真实密钥/口令/内网地址；示例路径均为占位。
