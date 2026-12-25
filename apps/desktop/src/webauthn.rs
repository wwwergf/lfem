//! 桌面端 WebAuthn 集成：凭证记录（`webauthn.json`）+ 后台工作线程调用 + 结果回传。
//!
//! 流程（与 `dialog.rs` 的工作线程模式一致，避免在点击回调里同步调模态 DLL 重入消息泵）：
//! 1. 界面线程生成 32 字节随机挑战、组装 `WsJob`，起一个 `lfem-webauthn` 线程调用
//!    `lfem_platform::webauthn::webauthn_register / webauthn_get_assertion`（内部 `webauthn.dll` 模态弹窗），
//!    结果经 channel 发送 `WsOutcome`；
//! 2. `LfemApp::on_tick` 轮询 `ws_rx` 收到 `WsOutcome` 后，在界面线程完成**全部密码学校验**：
//!    注册 → `verify_registration`（rpIdHash / UP / UV / P-256 公钥 / PRF 输出）；
//!    断言 → `verify_assertion`（clientDataJSON type/challenge/origin、rpIdHash、验签、signCount、PRF）；
//! 3. PRF 输出经 `derive_kek_from_prf` 派生出 32 字节 KEK：
//!    注册 → `Vault::add_kek_wrap("webauthn-prf", &kek)`；
//!    解锁 → `Vault::unlock_with_kek_wrap(wrap_id, &kek)`。
//!
//! 凭证记录文件 `%APPDATA%\LFEM\webauthn.json` 只保存公开信息（凭证 ID、COSE 公钥、签名计数器、AAGUID），
//! 与 `vault.json` 同目录；`vault.json` 里对应的 `raw` 封套标签为 `webauthn-prf`。
//!
//! 安全（M-03）：记录内容整体经 DPAPI 加密落盘（绑定当前 Windows 用户 + 机器，
//! entropy 绑定本文件域串）——DPAPI blob 自带完整性校验，本地篡改任何字节都会解密失败，
//! signCount 无法被悄悄重置来绕过克隆检测；写入走随机临时文件 + 原子 rename；
//! 解析严格化（sign_count 必填），损坏文件报错而非静默当作「未注册」。

use crate::i18n::{t, ts};
use lfem_core::util::{b64_decode, b64_encode, b64url_encode, hex_encode, random_array, random_bytes};
use lfem_core::webauthn as core_wa;
use lfem_core::vault::Vault;
use lfem_core::{AppError, Code, Result};
use lfem_platform::webauthn::{self as plat, WebauthnOpRequest};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Vault 里 WebAuthn PRF 封套的固定标签（与 CLI 测试 / 文档一致）
pub const WRAP_LABEL: &str = "webauthn-prf";
/// 本程序固定的 RP ID（与核心库测试、审计文档一致；Windows 原生 API 按它推导 `https://<rpId>` 来源）
pub const RP_ID: &str = "lfem.local";
pub const RP_NAME: &str = "LFEM 本地密钥库";
pub const USER_NAME: &str = "lfem-local";
pub const USER_DISPLAY_NAME: &str = "LFEM 本地用户";
/// PRF 盐标签 → `prf_salt("webauthn-prf")`（注册与解锁必须用同一个盐，否则派生出的 KEK 不同）
pub const PRF_SALT_LABEL: &str = "webauthn-prf";
pub const TIMEOUT_MS: u32 = 60_000;

/// 受保护记录文件的明文头（后跟 base64(DPAPI blob)）；旧版明文 JSON 会被一次性迁移
const RECORD_MAGIC: &str = "LFEM-WA-REC1\n";
/// DPAPI entropy：把 blob 绑定到「WebAuthn 凭证记录」用途，防止跨用途挪用
const RECORD_ENTROPY: &[u8] = b"LFEM-WA-RECORD-V1";
/// 记录文件大小上限（正常记录 < 4 KiB；防恶意超大文件放大 base64/JSON 解析）
const MAX_RECORD_BYTES: u64 = 1 << 20;

/// 凭证记录（`webauthn.json`）
#[derive(Debug, Clone, PartialEq)]
pub struct CredRecord {
    pub version: u32,
    pub rp_id: String,
    /// 凭证 ID 原始字节（base64 存储）
    pub credential_id: Vec<u8>,
    /// COSE 公钥（base64 存储）
    pub public_key_cose: Vec<u8>,
    pub aaguid: Option<[u8; 16]>,
    pub sign_count: u32,
    pub prf_enabled: bool,
    pub created: u64,
    pub updated: u64,
    pub api_version: u32,
    /// 凭证指纹（credential_id 的 base64url 前 16 字符，仅用于界面展示）
    pub label: String,
}

impl CredRecord {
    /// 界面展示用指纹：`credential_id` 的 base64url 前 16 字符
    pub fn fingerprint(&self) -> String {
        let s = b64url_encode(&self.credential_id);
        s.chars().take(16).collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "version": self.version,
            "rp_id": self.rp_id,
            "credential_id": b64_encode(&self.credential_id),
            "public_key_cose": b64_encode(&self.public_key_cose),
            "aaguid": self.aaguid.map(|a| hex_lower(&a)),
            "sign_count": self.sign_count,
            "prf_enabled": self.prf_enabled,
            "created": self.created,
            "updated": self.updated,
            "api_version": self.api_version,
        })
    }

    /// 严格解析：任一必需字段缺失/损坏返回 None。
    /// 安全（M-03）：`sign_count` 必填——旧实现 `unwrap_or(0)` 会让「删字段/改 0」
    /// 静默绕过核心 verify_assertion 的计数器单调性检查（克隆检测失效）。
    /// 首次注册由 finish_register 显式写入认证器返回值（通常为 0）。
    pub fn from_json(v: &Value) -> Option<CredRecord> {
        let rp_id = v.get("rp_id")?.as_str()?.to_string();
        if rp_id != RP_ID {
            return None;
        }
        let credential_id = b64_decode(v.get("credential_id")?.as_str()?).ok()?;
        let public_key_cose = b64_decode(v.get("public_key_cose")?.as_str()?).ok()?;
        if credential_id.is_empty() || public_key_cose.is_empty() {
            return None;
        }
        let aaguid = v
            .get("aaguid")
            .and_then(|a| a.as_str())
            .and_then(|s| {
                let b = s.as_bytes();
                if b.len() != 32 {
                    return None;
                }
                let mut out = [0u8; 16];
                for i in 0..16 {
                    out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
                }
                Some(out)
            });
        let mut rec = CredRecord {
            version: v.get("version").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
            rp_id,
            credential_id,
            public_key_cose,
            aaguid,
            sign_count: u32::try_from(v.get("sign_count")?.as_u64()?).ok()?,
            prf_enabled: v.get("prf_enabled").and_then(|x| x.as_bool()).unwrap_or(false),
            created: v.get("created").and_then(|x| x.as_u64()).unwrap_or(0),
            updated: v.get("updated").and_then(|x| x.as_u64()).unwrap_or(0),
            api_version: v.get("api_version").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
            label: String::new(),
        };
        rec.label = rec.fingerprint();
        Some(rec)
    }
}

fn hex_lower(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

pub fn record_path() -> PathBuf {
    lfem_platform::paths::webauthn_record_path()
}

/// 严格解析明文 JSON（仅内部/测试用）；字段缺失/损坏 → None
pub fn load_record_in(text: &str) -> Option<CredRecord> {
    let v: Value = serde_json::from_str(text).ok()?;
    CredRecord::from_json(&v)
}

/// 安全（M-03）：解码受保护记录。
/// - `LFEM-WA-REC1` 头 → base64(DPAPI blob) → 解密（blob 自带完整性校验，
///   本地篡改任何字节都会失败）→ 严格 JSON 解析；
/// - 无头的旧版明文 JSON → 严格解析后由调用方一次性迁移为受保护格式；
/// - 损坏/篡改/解密失败一律 Err，绝不静默回退「未注册」。
fn decode_record(text: &str) -> Result<(CredRecord, bool)> {
    if let Some(b64) = text.strip_prefix(RECORD_MAGIC) {
        let blob = b64_decode(b64.trim())
            .map_err(|e| AppError::new(Code::Format, t("wa.err.record_b64", &[("e", &e.msg)])))?;
        let plain = lfem_platform::dpapi_unprotect(&blob, RECORD_ENTROPY).map_err(|e| {
            AppError::new(
                Code::Trust,
                t("wa.err.record_integrity", &[("e", &e.msg)]),
            )
        })?;
        let s = String::from_utf8(plain)
            .map_err(|_| AppError::new(Code::Format, ts("wa.err.record_utf8")))?;
        let rec = load_record_in(&s)
            .ok_or_else(|| AppError::new(Code::Format, ts("wa.err.record_fields")))?;
        Ok((rec, false))
    } else {
        // 旧版明文格式：严格解析（sign_count 必填），成功后由 load_record 迁移
        let rec = load_record_in(text)
            .ok_or_else(|| AppError::new(Code::Format, ts("wa.err.record_json")))?;
        Ok((rec, true))
    }
}

/// 读取凭证记录：文件不存在 → Ok(None)；损坏/篡改 → Err（浮出到 UI，不当作未注册）。
/// 旧版明文记录读取成功后立即迁移为 DPAPI 受保护格式（迁移失败仅本次不保护，下次再试）。
pub fn load_record() -> Result<Option<CredRecord>> {
    let path = record_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(AppError::new(Code::Io, t("wa.err.record_read", &[("path", &path.display().to_string()), ("e", &e.to_string())]))),
    };
    if text.len() as u64 > MAX_RECORD_BYTES {
        return Err(AppError::new(Code::Size, ts("wa.err.record_too_big")));
    }
    let (rec, legacy) = decode_record(&text)?;
    if legacy {
        // 一次性迁移：失败不阻断本次使用（记录内容已通过严格解析），下次加载再试
        let _ = save_record(&rec);
    }
    Ok(Some(rec))
}

/// 安全（M-03）：DPAPI 加密 + 随机临时文件 + 原子 rename 落盘。
/// 中途失败/进程被杀不会留下半截目标文件；旧记录要么完整保留要么被完整替换。
pub fn save_record(rec: &CredRecord) -> Result<()> {
    lfem_platform::paths::ensure_config_dir()?;
    let body = serde_json::to_string_pretty(&rec.to_json())
        .map_err(|e| AppError::new(Code::Io, t("wa.err.record_serialize", &[("e", &e.to_string())])))?;
    let blob = lfem_platform::dpapi_protect(body.as_bytes(), RECORD_ENTROPY)
        .map_err(|e| AppError::new(e.code, t("wa.err.record_dpapi", &[("e", &e.msg)])))?;
    let text = format!("{RECORD_MAGIC}{}\n", b64_encode(&blob));
    atomic_write(&record_path(), text.as_bytes())
}

/// 随机后缀临时文件 + create_new 独占创建 + sync_all + rename 原子替换（M-01 同款模式）
fn atomic_write(dest: &Path, data: &[u8]) -> Result<()> {
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&parent)?;
    let fname = dest
        .file_name()
        .ok_or_else(|| AppError::new(Code::Usage, ts("wa.err.record_no_name")))?
        .to_string_lossy()
        .to_string();
    let rnd: [u8; 8] = random_array();
    let tmp = parent.join(format!(".{fname}.lfem-tmp-{}-{}", std::process::id(), hex_encode(&rnd)));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| AppError::new(Code::Io, t("wa.err.record_tmp", &[("path", &tmp.display().to_string()), ("e", &e.to_string())])))?;
    let r = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        // std::fs::rename 本身即原子替换（Windows: MoveFileExW REPLACE_EXISTING）
        std::fs::rename(&tmp, dest)?;
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

pub fn delete_record() -> Result<()> {
    match std::fs::remove_file(record_path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(AppError::new(Code::Io, t("wa.err.record_delete", &[("e", &e.to_string())]))),
    }
}

/// 在 Vault 里找到 `webauthn-prf` 封套 id（可能有多个，按创建顺序取最后一个——重注册会替换旧的）
pub fn find_prf_wrap(v: &Vault) -> Option<String> {
    v.wraps().into_iter().filter(|w| w.label.as_deref() == Some(WRAP_LABEL)).last().map(|w| w.id)
}

// ---------------------------------------------------------------------------
// 后台工作线程
// ---------------------------------------------------------------------------

/// 交给 `lfem-webauthn` 工作线程的任务
#[derive(Debug, Clone)]
pub enum WsJob {
    Register { challenge: Vec<u8>, user_id: Vec<u8> },
    Assert { challenge: Vec<u8>, credential_id: Vec<u8> },
}

/// 工作线程回传的结果（在界面线程 `on_tick` 里做校验与状态变更）
#[derive(Debug)]
pub enum WsOutcome {
    Register { challenge: Vec<u8>, out: Result<plat::WebauthnRegisterOutput> },
    Assert { challenge: Vec<u8>, out: Result<plat::WebauthnAssertionOutput> },
}

fn base_request(owner: isize, challenge: Vec<u8>, prf_salt: Option<Vec<u8>>) -> WebauthnOpRequest {
    WebauthnOpRequest {
        hwnd: owner,
        rp_id: RP_ID.to_string(),
        rp_name: RP_NAME.to_string(),
        user_id: random_bytes(16),
        user_name: USER_NAME.to_string(),
        user_display_name: USER_DISPLAY_NAME.to_string(),
        challenge,
        allow_credential_id: None,
        prf_salt,
        timeout_ms: TIMEOUT_MS,
        require_user_verification: true,
    }
}

/// 工作线程入口：阻塞到系统认证器弹窗结束，返回原始输出（未做任何校验）
pub fn run_job(owner: isize, job: WsJob) -> WsOutcome {
    match job {
        WsJob::Register { challenge, user_id } => {
            let mut req = base_request(owner, challenge.clone(), Some(core_wa::prf_salt(PRF_SALT_LABEL).to_vec()));
            req.user_id = user_id;
            WsOutcome::Register { challenge, out: plat::webauthn_register(&req) }
        }
        WsJob::Assert { challenge, credential_id } => {
            let mut req = base_request(owner, challenge.clone(), Some(core_wa::prf_salt(PRF_SALT_LABEL).to_vec()));
            req.allow_credential_id = Some(credential_id);
            WsOutcome::Assert { challenge, out: plat::webauthn_get_assertion(&req) }
        }
    }
}

/// 从平台输出里取 PRF first：优先直接字节，其次 JSON（`clientExtensionResults` 等形态）
pub fn extract_prf_first(prf_first: &Option<Vec<u8>>, prf_json: &Option<String>) -> Option<Vec<u8>> {
    if let Some(b) = prf_first {
        if b.len() >= 16 {
            return Some(b.clone());
        }
    }
    if let Some(j) = prf_json {
        if let Ok(v) = serde_json::from_str::<Value>(j) {
            if let Some(p) = core_wa::parse_prf_json(&v) {
                if let Some(f) = p.first {
                    if f.len() >= 16 {
                        return Some(f);
                    }
                }
            }
        }
    }
    None
}

/// 校验注册阶段我们传给 DLL 的 clientDataJSON（type / challenge / origin / crossOrigin）：
/// 核心库里 `verify_registration` 只看 authenticatorData，这一层把 clientDataJSON 也钉死。
pub fn check_registration_client_data(client_data_json: &[u8], challenge: &[u8]) -> Result<()> {
    let v: Value = serde_json::from_slice(client_data_json)
        .map_err(|_| AppError::new(Code::Format, ts("wa.err.client_data_json")))?;
    let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    if ty != "webauthn.create" {
        return Err(AppError::new(Code::Trust, t("wa.err.client_data_type", &[("ty", ty)])));
    }
    let want_ch = b64url_encode(challenge);
    let got_ch = v.get("challenge").and_then(|x| x.as_str()).unwrap_or("");
    if got_ch != want_ch {
        return Err(AppError::new(Code::Trust, ts("wa.err.client_data_challenge")));
    }
    let want_origin = format!("https://{RP_ID}");
    let got_origin = v.get("origin").and_then(|x| x.as_str()).unwrap_or("");
    if got_origin != want_origin {
        return Err(AppError::new(Code::Trust, t("wa.err.client_data_origin", &[("got_origin", got_origin)])));
    }
    if v.get("crossOrigin").and_then(|x| x.as_bool()).unwrap_or(false) {
        return Err(AppError::new(Code::Trust, ts("wa.err.client_data_cross_origin")));
    }
    Ok(())
}

/// 注册成功后把结果落地：校验 + PRF→KEK + 替换 `webauthn-prf` 封套 + 保存 Vault 与凭证记录。
/// 返回 `(新记录, 封套 id, 是否替换了旧封套, PRF 字节数)`。
/// 校验失败不做任何修改。
pub fn finish_register(
    vault: &mut Vault,
    out: &plat::WebauthnRegisterOutput,
    challenge: &[u8],
    now: u64,
) -> Result<(CredRecord, String, bool, usize)> {
    check_registration_client_data(&out.client_data_json, challenge)?;
    let reg = core_wa::verify_registration(RP_ID, &out.authenticator_data, true)?;
    // 平台返回的凭证 ID 必须与 authenticatorData 里的一致
    if !out.credential_id.is_empty() && out.credential_id != reg.credential_id {
        return Err(AppError::new(Code::Trust, ts("wa.err.cred_id_mismatch")));
    }
    let Some(prf_first) = extract_prf_first(&out.prf_first, &out.prf_json) else {
        return Err(AppError::new(
            Code::Unsupported,
            t("wa.err.no_prf", &[("api", &out.api_version.to_string())]),
        ));
    };
    let kek = core_wa::derive_kek_from_prf(&prf_first)?;
    // 替换旧的 webauthn-prf 封套（先加新的再删旧的，避免中途失败导致没有 PRF 封套）
    let wrap_id = vault.add_kek_wrap(WRAP_LABEL, &kek)?;
    let old: Vec<String> = vault
        .wraps()
        .into_iter()
        .filter(|w| w.id != wrap_id && w.label.as_deref() == Some(WRAP_LABEL))
        .map(|w| w.id)
        .collect();
    let mut replaced = false;
    for id in old {
        vault.remove_wrap(&id)?;
        replaced = true;
    }
    let prf_first = Some(prf_first);
    let rec = CredRecord {
        version: 1,
        rp_id: RP_ID.to_string(),
        credential_id: reg.credential_id.clone(),
        public_key_cose: reg.cose_public_key.clone(),
        aaguid: reg.aaguid,
        sign_count: reg.sign_count,
        prf_enabled: prf_first.is_some() || out.prf_enabled,
        created: now,
        updated: now,
        api_version: out.api_version,
        label: String::new(),
    };
    let mut rec = rec;
    rec.label = rec.fingerprint();
    let n = prf_first.as_ref().map(|p| p.len()).unwrap_or(0);
    Ok((rec, wrap_id, replaced, n))
}

/// 断言结果校验通过的产物：新签名计数 + 可选 PRF 输出
pub struct VerifiedAssertion {
    pub new_sign_count: u32,
    pub prf_first: Option<Vec<u8>>,
    pub used_transport: u32,
}

/// 解锁校验：用记录里的 COSE 公钥验签 + 校验 clientDataJSON/rpId/signCount + 取 PRF
pub fn verify_assertion_with_record(rec: &CredRecord, out: &plat::WebauthnAssertionOutput, challenge: &[u8]) -> Result<VerifiedAssertion> {
    let origin = format!("https://{RP_ID}");
    let input = core_wa::AssertionInput {
        rp_id: RP_ID,
        origin: &origin,
        expected_challenge: challenge,
        credential_public_key: &rec.public_key_cose,
        stored_sign_count: rec.sign_count,
        require_user_verification: true,
        client_data_json: &out.client_data_json,
        authenticator_data: &out.authenticator_data,
        signature: &out.signature,
    };
    let res = core_wa::verify_assertion(&input)?;
    // 断言使用的凭证必须是我们记录的那一条（allowCredentials 正常会保证，这里是纵深防御）
    if !out.credential_id.is_empty() && out.credential_id != rec.credential_id {
        return Err(AppError::new(Code::Trust, ts("wa.err.assert_cred_mismatch")));
    }
    // PRF：先看核心解析（authenticatorData 扩展），再看平台直接输出 / JSON
    let prf_first = res
        .prf
        .and_then(|p| p.first)
        .or_else(|| extract_prf_first(&out.prf_first, &out.prf_json));
    Ok(VerifiedAssertion { new_sign_count: res.new_sign_count, prf_first, used_transport: out.used_transport })
}

/// 平台能力 / 可用性描述（供弹窗状态行使用；按当前语言出词条）
pub fn status_line(st: &plat::WebauthnStatus) -> (String, &'static str) {
    if st.api_version == 0 {
        return (ts("wa.status.unsupported").to_string(), "warn");
    }
    if !st.platform_uv_available {
        return (
            t("wa.status.no_platform", &[("api", &st.api_version.to_string())]),
            "warn",
        );
    }
    (t("wa.status.ok", &[("api", &st.api_version.to_string())]), "ok")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_json_roundtrip_and_tolerant_parsing() {
        let rec = CredRecord {
            version: 1,
            rp_id: RP_ID.into(),
            credential_id: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            public_key_cose: vec![0xA5, 0x01, 0x02],
            aaguid: Some([0x11; 16]),
            sign_count: 7,
            prf_enabled: true,
            created: 100,
            updated: 200,
            api_version: 9,
            label: String::new(),
        };
        let v = rec.to_json();
        let back = CredRecord::from_json(&v).unwrap();
        assert_eq!(back.credential_id, rec.credential_id);
        assert_eq!(back.public_key_cose, rec.public_key_cose);
        assert_eq!(back.aaguid, rec.aaguid);
        assert_eq!(back.sign_count, 7);
        assert!(back.prf_enabled);
        assert_eq!(back.api_version, 9);
        assert_eq!(back.fingerprint().len(), 14); // 10 字节 → base64url 14 字符（无填充）
        // RP 不符 / 缺字段 / 空凭证 → None
        let mut bad = v.clone();
        bad["rp_id"] = json!("evil.local");
        assert!(CredRecord::from_json(&bad).is_none());
        let mut bad2 = v.clone();
        bad2.as_object_mut().unwrap().remove("credential_id");
        assert!(CredRecord::from_json(&bad2).is_none());
        let mut bad3 = v.clone();
        bad3["credential_id"] = json!("");
        assert!(CredRecord::from_json(&bad3).is_none());
        assert!(load_record_in("not json").is_none());
        assert!(load_record_in("{}").is_none());
        // 安全回归（M-03）：sign_count 必填——删字段/改类型/超 u32 一律拒绝，
        // 不得回退 0 绕过克隆检测；显式 0（首次注册）仍合法
        let mut no_sc = v.clone();
        no_sc.as_object_mut().unwrap().remove("sign_count");
        assert!(CredRecord::from_json(&no_sc).is_none(), "缺 sign_count 必须拒绝");
        let mut str_sc = v.clone();
        str_sc["sign_count"] = json!("7");
        assert!(CredRecord::from_json(&str_sc).is_none(), "字符串 sign_count 必须拒绝");
        let mut big_sc = v.clone();
        big_sc["sign_count"] = json!(u64::from(u32::MAX) + 1);
        assert!(CredRecord::from_json(&big_sc).is_none(), "超 u32 必须拒绝");
        let mut zero_sc = v.clone();
        zero_sc["sign_count"] = json!(0);
        assert_eq!(CredRecord::from_json(&zero_sc).unwrap().sign_count, 0);
    }

    /// 安全回归（M-03）：受保护格式往返 + 篡改检测 + 旧版明文迁移 + 损坏报错。
    /// DPAPI 仅 Windows 可用；本测试用独占 LFEM_HOME 沙箱，结束恢复原值。
    #[test]
    #[cfg(windows)]
    fn protected_record_roundtrip_tamper_and_legacy_migration() {
        use std::sync::Mutex;
        // LFEM_HOME 是进程级环境变量：与其他可能读它的测试串行化
        static HOME_LOCK: Mutex<()> = Mutex::new(());
        let _g = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".to_string());
        let dir = PathBuf::from(base).join("wa-record-it").join(format!("{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::env::var_os("LFEM_HOME");
        std::env::set_var("LFEM_HOME", &dir);

        let rec = CredRecord {
            version: 1,
            rp_id: RP_ID.into(),
            credential_id: vec![7u8; 32],
            public_key_cose: vec![0xA5, 0x01, 0x02, 0x20, 0x01],
            aaguid: Some([0x22; 16]),
            sign_count: 5,
            prf_enabled: true,
            created: 100,
            updated: 200,
            api_version: 9,
            label: String::new(),
        };
        // 1) 不存在 → Ok(None)
        assert!(load_record().unwrap().is_none());
        // 2) 保存 → 落盘必须是受保护格式（DPAPI blob，非明文 JSON）
        save_record(&rec).unwrap();
        let raw = std::fs::read_to_string(record_path()).unwrap();
        assert!(raw.starts_with("LFEM-WA-REC1\n"), "落盘必须带受保护头");
        assert!(!raw.contains("\"sign_count\""), "明文 JSON 不得直接落盘");
        // 3) 读回一致
        let back = load_record().unwrap().unwrap();
        assert_eq!(back.sign_count, 5);
        assert_eq!(back.credential_id, rec.credential_id);
        assert_eq!(back.public_key_cose, rec.public_key_cose);
        // 4) 篡改 blob 任意字节 → 完整性校验失败（E_TRUST），不得静默 None
        let mut blob = b64_decode(raw.strip_prefix("LFEM-WA-REC1\n").unwrap().trim()).unwrap();
        let mid = blob.len() / 2;
        blob[mid] ^= 0x5A;
        std::fs::write(record_path(), format!("LFEM-WA-REC1\n{}\n", b64_encode(&blob))).unwrap();
        let e = load_record().unwrap_err();
        assert_eq!(e.code, Code::Trust, "篡改必须报 E_TRUST：{e}");
        // 5) 篡改头内 base64 → E_FORMAT
        std::fs::write(record_path(), "LFEM-WA-REC1\n!!!not-base64!!!\n").unwrap();
        assert_eq!(load_record().unwrap_err().code, Code::Format);
        // 6) 旧版明文 JSON（含 sign_count）→ 读取成功且一次性迁移为受保护格式
        let legacy = serde_json::to_string_pretty(&rec.to_json()).unwrap();
        std::fs::write(record_path(), &legacy).unwrap();
        let migrated = load_record().unwrap().unwrap();
        assert_eq!(migrated.sign_count, 5);
        let raw2 = std::fs::read_to_string(record_path()).unwrap();
        assert!(raw2.starts_with("LFEM-WA-REC1\n"), "旧版明文必须被迁移");
        // 7) 旧版明文但删 sign_count → 报错（不得回退 0），且文件不被迁移覆盖
        let mut v = rec.to_json();
        v.as_object_mut().unwrap().remove("sign_count");
        let legacy_bad = serde_json::to_string_pretty(&v).unwrap();
        std::fs::write(record_path(), &legacy_bad).unwrap();
        assert_eq!(load_record().unwrap_err().code, Code::Format);
        assert_eq!(std::fs::read_to_string(record_path()).unwrap(), legacy_bad);
        // 8) 损坏 JSON → Err 而非 None
        std::fs::write(record_path(), "{corrupted").unwrap();
        assert!(load_record().is_err());
        // 9) 原子写入：save 后无 lfem-tmp 残留；目标被换成目录时 save 报错且目录保留
        save_record(&rec).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("lfem-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不得残留临时文件");
        std::fs::remove_file(record_path()).unwrap();
        std::fs::create_dir(record_path()).unwrap();
        std::fs::write(record_path().join("inner.txt"), b"inner").unwrap();
        assert!(save_record(&rec).is_err(), "目标是目录时 rename 必须失败");
        assert!(record_path().join("inner.txt").exists(), "失败不得破坏既有目标");
        let leftovers2: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("lfem-tmp"))
            .collect();
        assert!(leftovers2.is_empty(), "失败后临时文件必须清理");
        // 恢复环境
        match old {
            Some(v) => std::env::set_var("LFEM_HOME", v),
            None => std::env::remove_var("LFEM_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prf_extraction_prefers_direct_bytes_then_json() {
        let direct = vec![0x42u8; 32];
        assert_eq!(extract_prf_first(&Some(direct.clone()), &None), Some(direct.clone()));
        // 过短字节被忽略，退回 JSON
        let b64 = b64url_encode(&direct);
        let j = json!({"clientExtensionResults": {"prf": {"results": {"first": b64}}}}).to_string();
        assert_eq!(extract_prf_first(&Some(vec![1, 2, 3]), &Some(j.clone())), Some(direct.clone()));
        assert_eq!(extract_prf_first(&None, &Some(j)), Some(direct.clone()));
        assert_eq!(extract_prf_first(&None, &Some("{}".into())), None);
    }

    #[test]
    fn status_line_is_readable() {
        let (s, tone) = status_line(&plat::WebauthnStatus { api_version: 0, platform_uv_available: false, platform_probe_hr: 0 });
        assert!(s == ts("wa.status.unsupported") && tone == "warn");
        let (s, tone) = status_line(&plat::WebauthnStatus { api_version: 9, platform_uv_available: false, platform_probe_hr: 0 });
        assert!(s.contains("Windows Hello") && tone == "warn");
        let (s, tone) = status_line(&plat::WebauthnStatus { api_version: 9, platform_uv_available: true, platform_probe_hr: 0 });
        assert!(s.contains("v9") && tone == "ok");
    }

    #[test]
    fn find_prf_wrap_returns_latest_matching_label() {
        let mut v = Vault::create(b"pw", lfem_core::crypto::kdf::KdfSpec::profile("fast").unwrap()).unwrap();
        assert!(find_prf_wrap(&v).is_none());
        let w1 = v.add_kek_wrap(WRAP_LABEL, &[1u8; 32]).unwrap();
        assert_eq!(find_prf_wrap(&v), Some(w1.clone()));
        let w2 = v.add_kek_wrap(WRAP_LABEL, &[2u8; 32]).unwrap();
        assert_eq!(find_prf_wrap(&v), Some(w2));
        let os = v.add_kek_wrap("windows-credential-manager", &[3u8; 32]).unwrap();
        assert!(os.starts_with("w-"));
        assert_ne!(find_prf_wrap(&v), Some(os));
    }

    #[test]
    fn registration_client_data_checks() {
        let ch = vec![0xAAu8; 32];
        let good = plat::build_client_data_json("webauthn.create", &ch, "https://lfem.local");
        assert!(check_registration_client_data(&good, &ch).is_ok());
        // 挑战不同 / 类型错 / 来源错 / crossOrigin=true / 非 JSON → 全部拒绝
        assert_eq!(check_registration_client_data(&good, &[0xBBu8; 32]).unwrap_err().code, Code::Trust);
        let bad_type = plat::build_client_data_json("webauthn.get", &ch, "https://lfem.local");
        assert_eq!(check_registration_client_data(&bad_type, &ch).unwrap_err().code, Code::Trust);
        let bad_origin = plat::build_client_data_json("webauthn.create", &ch, "https://evil.local");
        assert_eq!(check_registration_client_data(&bad_origin, &ch).unwrap_err().code, Code::Trust);
        let cross = br#"{"type":"webauthn.create","challenge":"qqqq","origin":"https://lfem.local","crossOrigin":true}"#;
        assert_eq!(check_registration_client_data(cross, &ch).unwrap_err().code, Code::Trust);
        assert_eq!(check_registration_client_data(b"nope", &ch).unwrap_err().code, Code::Format);
    }

    #[test]
    fn finish_register_rejects_garbage_without_touching_vault() {
        let mut v = Vault::create(b"pw", lfem_core::crypto::kdf::KdfSpec::profile("fast").unwrap()).unwrap();
        let before = v.to_json().unwrap();
        let out = plat::WebauthnRegisterOutput {
            authenticator_data: vec![0u8; 37], // flags=0 无 UP/AT
            api_version: 9,
            ..Default::default()
        };
        let e = finish_register(&mut v, &out, &[1, 2, 3], 1).unwrap_err();
        assert!(e.code == Code::Format || e.code == Code::Trust || e.code == Code::Auth);
        assert_eq!(v.to_json().unwrap(), before);
        // clientDataJSON 合法但 authenticatorData 无效（无 UP/AT）→ Auth，且不改 Vault
        let ch = vec![7u8; 32];
        let out2 = plat::WebauthnRegisterOutput {
            client_data_json: plat::build_client_data_json("webauthn.create", &ch, "https://lfem.local"),
            authenticator_data: vec![0u8; 37],
            api_version: 9,
            ..Default::default()
        };
        let e2 = finish_register(&mut v, &out2, &ch, 1).unwrap_err();
        // rpIdHash 全 0 不匹配 → Trust（或 Auth/Format，取决于校验先命中哪条）；关键是不改 Vault
        assert!(matches!(e2.code, Code::Trust | Code::Auth | Code::Format), "unexpected code {:?}", e2.code);
        assert_eq!(v.to_json().unwrap(), before);
    }

    #[test]
    fn verify_assertion_rejects_credential_mismatch_and_bad_signature() {
        let rec = CredRecord {
            version: 1,
            rp_id: RP_ID.into(),
            credential_id: vec![9u8; 16],
            public_key_cose: vec![0u8; 8],
            aaguid: None,
            sign_count: 0,
            prf_enabled: true,
            created: 0,
            updated: 0,
            api_version: 9,
            label: String::new(),
        };
        let out = plat::WebauthnAssertionOutput { client_data_json: b"not json".to_vec(), ..Default::default() };
        assert!(verify_assertion_with_record(&rec, &out, &[1, 2, 3]).is_err());
    }

    /// 断言阶段：完整验签回环由核心库单测覆盖（`assertion_verify_ok_and_prf`）；
    /// 这里验证桌面端 `verify_assertion_with_record` 的接线——challenge / type / 公钥不符必须被拒。
    #[test]
    fn assertion_client_data_challenge_must_match() {
        let rec = CredRecord {
            version: 1,
            rp_id: RP_ID.into(),
            credential_id: vec![1u8; 16],
            public_key_cose: vec![0u8; 8],
            aaguid: None,
            sign_count: 0,
            prf_enabled: true,
            created: 0,
            updated: 0,
            api_version: 9,
            label: String::new(),
        };
        let challenge = vec![0x33u8; 32];
        let out = plat::WebauthnAssertionOutput {
            client_data_json: plat::build_client_data_json("webauthn.get", &challenge, "https://lfem.local"),
            ..Default::default()
        };
        let wrong = plat::WebauthnAssertionOutput {
            client_data_json: plat::build_client_data_json("webauthn.get", &[0x44u8; 32], "https://lfem.local"),
            ..Default::default()
        };
        let bad_type = plat::WebauthnAssertionOutput {
            client_data_json: plat::build_client_data_json("webauthn.create", &challenge, "https://lfem.local"),
            ..Default::default()
        };
        assert!(verify_assertion_with_record(&rec, &out, &challenge).is_err());
        assert!(verify_assertion_with_record(&rec, &wrong, &challenge).is_err());
        assert!(verify_assertion_with_record(&rec, &bad_type, &challenge).is_err());
    }
}
