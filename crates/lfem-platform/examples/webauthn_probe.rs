//! 本机 WebAuthn 实测探针：`cargo run -p lfem-platform --example webauthn_probe -- <register|assert> [--hwnd N]`
//!
//! 两条独立路径，用来在真机上把「注册 → 断言」的 V9 结构字段与 PRF 原始盐
//! （`WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG`）走通：
//! - `register`：调 `webauthn_register`（带 PRF eval 盐）→ 调 `verify_registration` 校验
//!   `authenticatorData` → 把 COSE 公钥 / AAGUID / 签名计数器 / PRF 输出指纹写到
//!   `%LFEM_WORK_DIR%/webauthn_probe_state.json`（默认 `E:/lfem-build`），供下一步 `assert` 使用。
//! - `assert`：读回上面的状态，调 `webauthn_get_assertion`（GET v9 + `pHmacSecretSaltValues` +
//!   `dwFlags=HMAC_SECRET_VALUES_FLAG`）→ 用 `verify_assertion` 校验签名与 PRF →
//!   `derive_kek_from_prf` 验证 PRF→KEK；指纹与注册时一致才算通过。
//!
//! 会弹出 Windows Hello 系统窗口；若本机没有配置 PIN / 生物识别或没有插入安全密钥，会打印可读错误。
//! 传 `--hwnd 0` 可验证平台层 `resolve_owner` 兜底（不传则用前台窗口）。
//! 成功/失败都会打印一行 `PROBE_RESULT register|assert OK|ERR …` 便于自动化检索。

use lfem_core::webauthn;
use lfem_platform::webauthn as plat;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 输出指纹：只打印前 8 字节，避免把完整 PRF 输出写进日志。
fn fp(b: &[u8]) -> String {
    if b.is_empty() {
        return "-".into();
    }
    format!("len={} head={}", b.len(), hex(&b[..b.len().min(8)]))
}

fn state_path() -> std::path::PathBuf {
    let dir = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".into());
    std::path::PathBuf::from(dir).join("webauthn_probe_state.json")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "register".into());
    let mut hwnd: isize = current_hwnd();
    let rest: Vec<String> = args.collect();
    if let Some(i) = rest.iter().position(|a| a == "--hwnd") {
        if let Some(v) = rest.get(i + 1) {
            hwnd = v.parse().unwrap_or(hwnd);
        }
    }
    let alt_salt = rest.iter().any(|a| a == "--alt-salt");
    let st = plat::webauthn_status();
    println!(
        "status: api_version={} platform_uv_available={} probe_hr=0x{:08X}",
        st.api_version, st.platform_uv_available, st.platform_probe_hr as u32
    );
    println!(
        "mode={mode} owner_hwnd=0x{hwnd:X} prf_salt_len={} alt_salt={alt_salt}",
        webauthn::prf_salt("webauthn-prf").len()
    );
    match mode.as_str() {
        "assert" => run_assert(hwnd, alt_salt),
        "delete" => run_delete(),
        _ => run_register(hwnd),
    }
}

/// 清理：删除已注册的平台凭证（调试/收尾用）。
fn run_delete() {
    let path = state_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        println!("delete: 读不到状态 {}（先跑 register）", path.display());
        return;
    };
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    let s = v.get("credential_id").and_then(|x| x.as_str()).unwrap_or("");
    let id: Vec<u8> = (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
    if id.is_empty() {
        println!("delete: 状态里没有 credential_id");
        return;
    }
    match plat::webauthn_delete_platform_credential(&id) {
        Ok(true) => println!("PROBE_RESULT delete OK removed cred_id_len={}", id.len()),
        Ok(false) => println!("PROBE_RESULT delete OK nothing-to-remove"),
        Err(e) => println!("PROBE_RESULT delete ERR {e}"),
    }
}

#[cfg(windows)]
#[allow(dead_code)]
fn current_hwnd() -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, GetForegroundWindow, GetShellWindow};
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_null() {
            return fg as isize;
        }
        let sh = GetShellWindow();
        if !sh.is_null() {
            return sh as isize;
        }
        GetDesktopWindow() as isize
    }
}

#[cfg(not(windows))]
#[allow(dead_code)]
fn current_hwnd() -> isize {
    0
}

const RP_ID: &str = "lfem.local";
const ORIGIN: &str = "https://lfem.local";
const SALT_LABEL: &str = "webauthn-prf";

fn base_req(hwnd: isize) -> plat::WebauthnOpRequest {
    plat::WebauthnOpRequest {
        hwnd,
        rp_id: RP_ID.into(),
        rp_name: "LFEM 本地密钥库".into(),
        user_id: lfem_core::util::random_bytes(16),
        user_name: "lfem-local".into(),
        user_display_name: "LFEM 本地用户".into(),
        challenge: lfem_core::util::random_bytes(32),
        allow_credential_id: None,
        prf_salt: Some(webauthn::prf_salt(SALT_LABEL).to_vec()),
        // 探针是人工交互的，给足操作时间（默认 180s；可用 PROBE_TIMEOUT_MS 覆盖）
        timeout_ms: std::env::var("PROBE_TIMEOUT_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(180_000),
        require_user_verification: true,
    }
}

fn run_register(hwnd: isize) {
    let req = base_req(hwnd);
    println!("--- register (timeout {}s) ---", req.timeout_ms / 1000);
    match plat::webauthn_register(&req) {
        Ok(o) => {
            println!(
                "register OK: fmt={} api={} used_transport={} prf_enabled={} prf_first={} prf_json={:?}",
                o.fmt, o.api_version, o.used_transport, o.prf_enabled, o.prf_first.as_ref().map(|p| fp(p)).unwrap_or_else(|| "-".into()), o.prf_json
            );
            println!("  cred_id({})={}", o.credential_id.len(), hex(&o.credential_id));
            println!("  authenticator_data({})={}", o.authenticator_data.len(), hex(&o.authenticator_data));
            println!("  client_data_json={}", String::from_utf8_lossy(&o.client_data_json));
            let reg = match webauthn::verify_registration(RP_ID, &o.authenticator_data, true) {
                Ok(r) => {
                    println!(
                        "  core verify_registration OK: cred_id_len={} cose_len={} aaguid={} sign_count={} up={} uv={} prf={:?}",
                        r.credential_id.len(),
                        r.cose_public_key.len(),
                        r.aaguid.map(|a| hex(&a)).unwrap_or_else(|| "-".into()),
                        r.sign_count,
                        r.user_present,
                        r.user_verified,
                        r.prf.as_ref().and_then(|p| p.first.as_ref()).map(|b| fp(b))
                    );
                    r
                }
                Err(e) => {
                    println!("  core verify_registration ERR: {e}");
                    println!("PROBE_RESULT register ERR verify_registration: {e}");
                    return;
                }
            };
            // PRF 输出来源：Windows 平台把 CREDENTIAL_ATTESTATION.pHmacSecret 单独返回在 `o.prf_first`，
            // 而 authenticatorData 的扩展区（`reg.prf`）在平台认证器上通常为空；两者都取，平台优先。
            let prf_core = reg.prf.as_ref().and_then(|p| p.first.clone());
            let prf_platform = o.prf_first.clone();
            if let (Some(a), Some(b)) = (&prf_platform, &prf_core) {
                println!("  prf_first(reg, platform) == prf_first(core): {}", a == b);
            }
            let prf_reg = prf_platform.or(prf_core);
            let mut kek_fp = "-".to_string();
            let mut kek_hex = String::new();
            if let Some(p) = &prf_reg {
                match webauthn::derive_kek_from_prf(p) {
                    Ok(k) => {
                        kek_fp = fp(&k);
                        kek_hex = hex(&k);
                    }
                    Err(e) => println!("  derive_kek_from_prf(reg) ERR: {e}"),
                }
            }
            let state = serde_json::json!({
                "rp_id": RP_ID,
                "credential_id": hex(&o.credential_id),
                "cose_public_key": hex(&reg.cose_public_key),
                "aaguid": reg.aaguid.map(|a| hex(&a)),
                "sign_count": reg.sign_count,
                "api_version": o.api_version,
                "prf_reg": prf_reg.as_ref().map(|p| hex(p)),
                "prf_reg_fp": prf_reg.as_ref().map(|p| fp(p)),
                "kek_reg_fp": kek_fp,
                "kek_reg": if kek_hex.is_empty() { None } else { Some(kek_hex) },
            });
            let path = state_path();
            match serde_json::to_string_pretty(&state).map_err(|e| e.to_string()).and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string())) {
                Ok(()) => println!("  state saved: {}", path.display()),
                Err(e) => println!("  state save ERR: {e}"),
            }
            println!(
                "PROBE_RESULT register OK api={} transport={} reg_sign_count={} prf_reg_present={}",
                o.api_version,
                o.used_transport,
                reg.sign_count,
                prf_reg.is_some()
            );
        }
        Err(e) => {
            println!("register ERR: {e}");
            println!("PROBE_RESULT register ERR {e}");
        }
    }
}

fn run_assert(hwnd: isize, alt_salt: bool) {
    let path = state_path();
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            println!("assert: 读不到注册状态 {}：{e}（先跑 register）", path.display());
            println!("PROBE_RESULT assert ERR no-state");
            return;
        }
    };
    let v: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            println!("assert: 状态 JSON 解析失败：{e}");
            println!("PROBE_RESULT assert ERR bad-state");
            return;
        }
    };
    let unhex = |key: &str| -> Vec<u8> {
        let s = v.get(key).and_then(|x| x.as_str()).unwrap_or("");
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect()
    };
    let cred_id = unhex("credential_id");
    let cose_pk = unhex("cose_public_key");
    let stored_sign_count = v.get("sign_count").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    let prf_reg = v.get("prf_reg").and_then(|x| x.as_str()).map(unhex).filter(|b| !b.is_empty());
    let kek_reg = v.get("kek_reg").and_then(|x| x.as_str()).map(unhex).filter(|b| !b.is_empty());
    let api_reg = v.get("api_version").and_then(|x| x.as_u64()).unwrap_or(0);
    println!(
        "assert: loaded state cred_id_len={} cose_len={} stored_sign_count={} api_reg={} prf_reg={}",
        cred_id.len(),
        cose_pk.len(),
        stored_sign_count,
        api_reg,
        prf_reg.as_ref().map(|p| fp(p)).unwrap_or_else(|| "-".into())
    );
    if cred_id.is_empty() || cose_pk.is_empty() {
        println!("PROBE_RESULT assert ERR bad-state");
        return;
    }
    let mut req = base_req(hwnd);
    req.allow_credential_id = Some(cred_id.clone());
    if alt_salt {
        // 对照：换一个盐（不同 label）——若原始盐标志真的生效，PRF 输出必须不同
        req.prf_salt = Some(webauthn::prf_salt("lfem-probe-alt").to_vec());
        println!("  [alt-salt] prf_salt = prf_salt(\"lfem-probe-alt\")（不同盐对照）");
    }
    println!("--- get_assertion (timeout {}s) ---", req.timeout_ms / 1000);
    match plat::webauthn_get_assertion(&req) {
        Ok(a) => {
            let prf_plat = a.prf_first.clone().or_else(|| {
                a.prf_json
                    .as_ref()
                    .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                    .and_then(|jv| webauthn::parse_prf_json(&jv))
                    .and_then(|p| p.first)
            });
            println!(
                "assert OK: api={} used_transport={} cred_id({})={} prf_plat={} prf_json={:?}",
                a.api_version,
                a.used_transport,
                a.credential_id.len(),
                hex(&a.credential_id),
                prf_plat.as_ref().map(|p| fp(p)).unwrap_or_else(|| "-".into()),
                a.prf_json
            );
            println!("  authenticator_data({})={}", a.authenticator_data.len(), hex(&a.authenticator_data));
            println!("  signature({})={}", a.signature.len(), hex(&a.signature));
            println!("  client_data_json={}", String::from_utf8_lossy(&a.client_data_json));
            println!("  allowCredential_id == returned_credential_id: {}", a.credential_id == cred_id);
            let input = webauthn::AssertionInput {
                rp_id: RP_ID,
                origin: ORIGIN,
                expected_challenge: &req.challenge,
                credential_public_key: &cose_pk,
                stored_sign_count,
                require_user_verification: true,
                client_data_json: &a.client_data_json,
                authenticator_data: &a.authenticator_data,
                signature: &a.signature,
            };
            match webauthn::verify_assertion(&input) {
                Ok(res) => {
                    let prf_core = res.prf.as_ref().and_then(|p| p.first.clone());
                    println!(
                        "  core verify_assertion OK: new_sign_count={} (stored {}) up={} uv={} prf={}",
                        res.new_sign_count,
                        stored_sign_count,
                        res.user_present,
                        res.user_verified,
                        prf_core.as_ref().map(|p| fp(p)).unwrap_or_else(|| "-".into())
                    );
                    // 断言 PRF：核心从 authenticatorData 扩展读的（通常为空）+ 平台从 ASSERTION.pHmacSecret 读的
                    let prf_assert = prf_core.clone().or_else(|| prf_plat.clone());
                    let mut kek_fp = "-".to_string();
                    let mut kek_assert = Vec::new();
                    if let Some(p) = &prf_assert {
                        match webauthn::derive_kek_from_prf(p) {
                            Ok(k) => {
                                kek_fp = fp(&k);
                                kek_assert = k.to_vec();
                            }
                            Err(e) => println!("  derive_kek_from_prf(assert) ERR: {e}"),
                        }
                    }
                    let same_reg = match (&prf_reg, &prf_assert) {
                        (Some(r), Some(c)) => Some(r == c),
                        _ => None,
                    };
                    let same_kek = match (&kek_reg, if kek_assert.is_empty() { None } else { Some(&kek_assert) }) {
                        (Some(r), Some(c)) => Some(r == c),
                        _ => None,
                    };
                    println!(
                        "  PRF: core_first==platform_first={:?}  reg==assert={:?}  kek(reg)==kek(assert)={:?}  kek(assert)={}",
                        match (&prf_core, &prf_plat) {
                            (Some(c), Some(p)) => Some(c == p),
                            _ => None,
                        },
                        same_reg,
                        same_kek,
                        kek_fp
                    );
                    // 写回新的 sign_count 与断言 PRF（供下一次断言 / 对照），供后续使用
                    let mut st2 = v.clone();
                    st2["sign_count"] = serde_json::json!(res.new_sign_count);
                    if let Some(k) = st2.as_object_mut() {
                        k.insert("last_assert".into(), serde_json::json!({"sign_count": res.new_sign_count, "transport": a.used_transport, "prf_fp": prf_assert.as_ref().map(|p| fp(p)), "kek_fp": kek_fp, "kek_equal_reg": same_kek}));
                        if let Some(p) = &prf_assert {
                            k.insert("prf_assert".into(), serde_json::json!(hex(p)));
                        }
                    }
                    let _ = std::fs::write(&path, serde_json::to_string_pretty(&st2).unwrap_or_default());
                    println!(
                        "PROBE_RESULT assert OK api={} transport={} sign_count={} prf_assert_present={} prf_equal_reg={:?} kek_equal_reg={:?}",
                        a.api_version,
                        a.used_transport,
                        res.new_sign_count,
                        prf_assert.is_some(),
                        same_reg,
                        same_kek
                    );
                }
                Err(e) => {
                    println!("  core verify_assertion ERR: {e}");
                    println!("PROBE_RESULT assert ERR verify_assertion: {e}");
                }
            }
        }
        Err(e) => {
            println!("assert ERR: {e}");
            println!("PROBE_RESULT assert ERR {e}");
        }
    }
}
