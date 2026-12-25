//! OpenPGP 子命令：密钥生成/查看、公钥/对称加密、解密、分离签名与验签。

use crate::args::{parse_usize, usage, Args};
use crate::cli_util::{progress_printer, secret_arg, AtomicOut};
use lfem_core::pgp::{
    decrypt_message, encrypt_symmetric, encrypt_to_keys, generate_rsa_key, parse_public_key_text_with_policy,
    parse_secret_key_text_lenient_with_policy, parse_secret_key_text_with_policy, sign_detached, verify_detached_with_policy,
    EncryptOptions as PgpEncryptOptions, KeyGenOptions, PgpKey, PgpPolicy, SignOptions,
};
use lfem_core::stream::CancelToken;
use lfem_core::util::{format_rfc3339, human_bytes, sanitize_file_name};
use lfem_core::{AppError, Code, Result};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

fn to_json(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".to_string())
}

fn read_text(path: &Path) -> Result<String> {
    let b = std::fs::read(path)
        .map_err(|e| AppError::new(Code::Io, format!("无法读取 {}: {e}", path.display())))?;
    if b.len() > (16 << 20) {
        return Err(AppError::new(Code::Size, "密钥文件过大（上限 16 MiB）"));
    }
    Ok(String::from_utf8_lossy(&b).to_string())
}

fn is_secret_armor(text: &str) -> bool {
    text.contains("PRIVATE KEY BLOCK") || text.contains("SECRET KEY BLOCK")
}

/// 从命令行显式开关构造 OpenPGP 兼容策略；任何放宽都在 stderr 留痕（审计记录）。
fn policy_from_args(a: &Args) -> PgpPolicy {
    let p = PgpPolicy {
        allow_legacy_sha1: a.has("allow-legacy-sha1"),
        allow_weak_rsa: a.has("allow-weak-rsa"),
        enforce_expiration: !a.has("allow-expired"),
    };
    let mut relaxed = Vec::new();
    if p.allow_legacy_sha1 {
        relaxed.push("--allow-legacy-sha1（接受 SHA-1 签名）");
    }
    if p.allow_weak_rsa {
        relaxed.push("--allow-weak-rsa（接受 <2048 位 RSA）");
    }
    if !p.enforce_expiration {
        relaxed.push("--allow-expired（接受已过期密钥/签名）");
    }
    if !relaxed.is_empty() {
        eprintln!("[安全警告] 本次操作已显式放宽 OpenPGP 策略: {}", relaxed.join("、"));
    }
    p
}

/// L-02：usage=255 私钥包使用 16 位 sum16 校验和，导入时提示升级为 usage=254（SHA-1 强校验）
fn warn_weak_secret_checksum(key: &PgpKey) {
    let weak = key.secret.as_ref().is_some_and(|s| s.usage == 255)
        || key.subkeys.iter().any(|s| s.secret.as_ref().is_some_and(|p| p.usage == 255));
    if weak {
        eprintln!("[安全警告] 该私钥包使用旧的 sum16 校验和（usage=255），仅 16 位完整性保护，建议重新导出为 usage=254 格式");
    }
}

fn write_text(path: &Path, text: &str, force: bool) -> Result<()> {
    let mut out = AtomicOut::create(path, force)?;
    out.file_mut().write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        out.file_mut().write_all(b"\n")?;
    }
    out.commit()
}

/// 解析私钥文件并在需要时用口令解锁。
fn load_secret_key(path: &Path, pw: Option<&[u8]>, policy: &PgpPolicy) -> Result<PgpKey> {
    let text = read_text(path)?;
    if !is_secret_armor(&text) {
        return Err(usage(format!(
            "{} 不是 OpenPGP 私钥文件（需要 ASCII Armor 私钥块，-----BEGIN PGP PRIVATE KEY BLOCK-----）",
            path.display()
        )));
    }
    let mut key = parse_secret_key_text_with_policy(&text, pw, policy)
        .map_err(|e| AppError::new(e.code, format!("解析私钥 {} 失败: {}", path.display(), e.msg)))?;
    warn_weak_secret_checksum(&key);
    if key.is_locked() {
        let p = pw.ok_or_else(|| AppError::new(Code::Key, format!("私钥 {} 已加锁：请提供 --passphrase", path.display())))?;
        key.unlock(p)?;
    }
    Ok(key)
}

/// `lfem pgp keygen --uid <用户ID> [--bits 3072] [--passphrase ..] [--out-public F] [--out-secret F]`
pub fn keygen(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["uid", "bits", "passphrase", "passphrase-file", "passphrase-env", "out-secret", "out-public"],
        &["json", "force", "quiet"],
    )?;
    let uid = a.req("uid")?.to_string();
    if uid.trim().is_empty() {
        return Err(usage("--uid 不能为空"));
    }
    let bits = match a.get("bits") {
        Some(s) => parse_usize(s, "--bits")?,
        None => 3072,
    };
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), false, "私钥保护口令")?;
    let passphrase = pw
        .as_ref()
        .map(|z| String::from_utf8_lossy(z.as_slice()).to_string())
        .filter(|s| !s.is_empty());
    if !a.has("json") && !a.has("quiet") {
        eprintln!("正在生成 {bits} 位 RSA 密钥（主密钥承担认证/签名/加密）…");
    }
    let key = generate_rsa_key(&KeyGenOptions { user_id: uid, bits, passphrase: passphrase.clone(), created: 0 })?;
    let out_pub = a.get("out-public").map(|s| s.to_string());
    let out_sec = a.get("out-secret").map(|s| s.to_string());
    if out_pub.is_none() && out_sec.is_none() {
        // 只给一个都没指定时，把公钥打到 stdout（私钥不主动外泄）
        print!("{}", key.armor_public);
        return Ok(());
    }
    if let Some(p) = &out_pub {
        write_text(Path::new(p), &key.armor_public, a.has("force"))?;
    }
    if let Some(p) = &out_sec {
        let sec = key.armor_secret.clone().ok_or_else(|| AppError::new(Code::Internal, "密钥缺少私钥导出"))?;
        write_text(Path::new(p), &sec, a.has("force"))?;
    }
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "fingerprint": key.fingerprint_hex(),
            "key_id": key.key_id_hex(),
            "uid": key.primary_uid(),
            "public_file": out_pub,
            "secret_file": out_sec,
            "protected": passphrase.is_some(),
        });
        println!("{}", to_json(&v));
    } else {
        println!("已生成 OpenPGP 密钥");
        println!("  指纹      : {}", key.fingerprint_hex());
        println!("  密钥 ID   : {}", key.key_id_hex());
        println!("  用户 ID   : {}", key.primary_uid());
        println!("  公钥文件  : {}", out_pub.as_deref().unwrap_or("(未写出)"));
        println!("  私钥文件  : {}", out_sec.as_deref().unwrap_or("(未写出)"));
        println!("  私钥保护  : {}", if passphrase.is_some() { "口令加密" } else { "未加密" });
    }
    Ok(())
}

/// `lfem pgp inspect <keyfile>`：查看公钥/私钥结构、指纹、子密钥与锁定状态。
pub fn inspect(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["passphrase", "passphrase-file", "passphrase-env"],
        &["json", "allow-legacy-sha1", "allow-weak-rsa", "allow-expired"],
    )?;
    let policy = policy_from_args(&a);
    let path = PathBuf::from(a.pos(0, "<密钥文件>")?);
    let text = read_text(&path)?;
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), false, "口令")?;
    let pw_ref = pw.as_ref().map(|z| z.as_slice());
    let key = if is_secret_armor(&text) {
        // 容忍加锁的私钥包：没有口令也能显示指纹/子密钥/锁定状态
        parse_secret_key_text_lenient_with_policy(&text, pw_ref, &policy)?
    } else {
        parse_public_key_text_with_policy(&text, &policy)?
    };
    warn_weak_secret_checksum(&key);
    if a.has("json") {
        let subs: Vec<serde_json::Value> = key
            .subkeys
            .iter()
            .map(|s| {
                serde_json::json!({
                    "key_id": s.key.key_id_hex(),
                    "flags": s.flags,
                    "can_encrypt": s.key.can_encrypt(),
                    "can_sign": s.key.can_sign(),
                    "binding_valid": s.binding_valid,
                    "revoked": s.revoked,
                    "expired": s.expired,
                    "has_secret": s.secret.is_some(),
                })
            })
            .collect();
        let v = serde_json::json!({
            "fingerprint": key.fingerprint_hex(),
            "key_id": key.key_id_hex(),
            "user_ids": key.user_ids,
            "flags": key.flags,
            "revoked": key.revoked,
            "expired": key.expired,
            "has_secret": key.secret.is_some(),
            "locked": key.is_locked(),
            "subkeys": subs,
        });
        println!("{}", to_json(&v));
        return Ok(());
    }
    println!("指纹      : {}", key.fingerprint_hex());
    println!("密钥 ID   : {}", key.key_id_hex());
    println!("用户 ID   : {}", key.user_ids.join("; "));
    println!("主密钥标志: 0x{:02x}{}", key.flags, if key.flags_declared { "" } else { "（未声明）" });
    println!("已吊销    : {}", if key.revoked { "是" } else { "否" });
    println!("已过期    : {}", if key.expired { "是" } else { "否" });
    println!(
        "私钥      : {}",
        match (key.secret.is_some(), key.is_locked()) {
            (false, _) => "无（公钥）".to_string(),
            (true, true) => "有，已加锁".to_string(),
            (true, false) => "有，已解锁".to_string(),
        }
    );
    for (i, s) in key.subkeys.iter().enumerate() {
        println!(
            "  子密钥 {i}: {} flags=0x{:02x} 加密={} 签名={} 绑定={} 吊销={} 私钥={}",
            s.key.key_id_hex(),
            s.flags,
            s.key.can_encrypt(),
            s.key.can_sign(),
            s.binding_valid,
            s.revoked,
            s.secret.is_some()
        );
    }
    Ok(())
}

/// `lfem pgp encrypt <in> [-o out] --to pub.asc... | --passphrase ..`
pub fn encrypt(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["out", "to", "passphrase", "passphrase-file", "passphrase-env", "filename", "cipher"],
        &[
            "no-armor", "no-compress", "force", "json", "quiet", "allow-legacy-sha1", "allow-weak-rsa", "allow-expired",
        ],
    )?;
    let policy = policy_from_args(&a);
    let input = PathBuf::from(a.pos(0, "<输入文件>")?);
    let mut recipients: Vec<PgpKey> = Vec::new();
    for t in a.all("to") {
        let text = read_text(Path::new(t))?;
        let k = parse_public_key_text_with_policy(&text, &policy)
            .map_err(|e| AppError::new(e.code, format!("解析公钥 {t} 失败: {}", e.msg)))?;
        if k.revoked {
            return Err(AppError::new(Code::Trust, format!("拒绝为已吊销的密钥加密: {t}")));
        }
        if k.expired {
            return Err(AppError::new(Code::Expired, format!("拒绝为已过期的密钥加密: {t}")));
        }
        if k.encryption_key().is_none() {
            return Err(AppError::new(Code::Key, format!("公钥 {t} 没有可用的加密组件（子密钥）")));
        }
        recipients.push(k);
    }
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), false, "对称加密口令")?;
    if recipients.is_empty() && pw.is_none() {
        return Err(usage("需要 --to <公钥文件>（可多次）或 --passphrase（对称加密）"));
    }
    if !a.all("to").is_empty() && pw.is_some() {
        return Err(usage("--to（公钥加密）与 --passphrase（对称加密）不能同时使用"));
    }
    let cipher_alg = match a.get("cipher").unwrap_or("aes256") {
        "aes128" => 7u8,
        "aes192" => 8,
        "aes256" => 9,
        other => return Err(usage(format!("未知对称算法 {other}（可选 aes128/aes192/aes256）"))),
    };
    let filename = a
        .get("filename")
        .map(|s| s.to_string())
        .or_else(|| input.file_name().map(|n| n.to_string_lossy().to_string()));
    let opts = PgpEncryptOptions {
        armor: !a.has("no-armor"),
        compress: !a.has("no-compress"),
        filename,
        timestamp: 0,
        cipher_alg,
    };
    let out_path = match a.get("out") {
        Some(o) => PathBuf::from(o),
        None => {
            let mut s = input.clone().into_os_string();
            s.push(if opts.armor { ".asc" } else { ".pgp" });
            PathBuf::from(s)
        }
    };
    let mut fin = File::open(&input)?;
    let mut out = AtomicOut::create(&out_path, a.has("force"))?;
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let res = if recipients.is_empty() {
        let p = pw.as_ref().expect("上面已保证 recipients 为空时口令存在");
        encrypt_symmetric(&mut fin, p.as_slice(), &opts, &cancel, &mut cb, out.file_mut())?
    } else {
        let refs: Vec<&PgpKey> = recipients.iter().collect();
        encrypt_to_keys(&mut fin, &refs, &opts, &cancel, &mut cb, out.file_mut())?
    };
    out.commit()?;
    let size = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "output": out_path.display().to_string(),
            "size": size,
            "mode": if recipients.is_empty() { "symmetric" } else { "public-key" },
            "recipients": res.recipients,
            "session_cipher": res.session_cipher,
            "armor": opts.armor,
            "compress": opts.compress,
        });
        println!("{}", to_json(&v));
    } else if recipients.is_empty() {
        println!("已对称加密: {}（{}，AES-256 + MDC）", out_path.display(), human_bytes(size));
    } else {
        println!(
            "已加密: {}（{}，收件人数 {}，会话密钥算法 {}）",
            out_path.display(),
            human_bytes(size),
            res.recipients.len(),
            res.session_cipher
        );
    }
    Ok(())
}

fn default_pgp_out(input: &Path) -> PathBuf {
    let fname = input.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let lower = fname.to_ascii_lowercase();
    for suf in [".pgp.asc", ".asc", ".pgp", ".gpg"] {
        if lower.ends_with(suf) && fname.len() > suf.len() {
            let stem = &fname[..fname.len() - suf.len()];
            if !stem.is_empty() {
                return input.with_file_name(stem);
            }
        }
    }
    input.with_file_name(format!("{fname}.dec"))
}

/// `lfem pgp decrypt <in> [-o out] [--key secret.asc]... [--passphrase ..]`
pub fn decrypt(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["out", "key", "passphrase", "passphrase-file", "passphrase-env"],
        &[
            "force", "json", "quiet", "allow-legacy-sha1", "allow-weak-rsa", "allow-expired",
        ],
    )?;
    let policy = policy_from_args(&a);
    let input = PathBuf::from(a.pos(0, "<输入文件>")?);
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), false, "口令")?;
    let pw_ref = pw.as_ref().map(|z| z.as_slice());
    let mut keys: Vec<PgpKey> = Vec::new();
    for kp in a.all("key") {
        // 口令错误导致的解锁失败保持原错误码（E_KEY），不吞掉
        keys.push(load_secret_key(Path::new(kp), pw_ref, &policy)?);
    }
    if keys.is_empty() && pw.is_none() {
        return Err(usage("需要 --key <私钥文件>（可多次）或 --passphrase（对称消息）"));
    }
    let dest = match a.get("out") {
        Some(o) => PathBuf::from(o),
        None => default_pgp_out(&input),
    };
    let mut fin = File::open(&input)?;
    let mut out = AtomicOut::create(&dest, a.has("force"))?;
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let refs: Vec<&PgpKey> = keys.iter().collect();
    let outcome = decrypt_message(&mut fin, &refs, pw_ref, &cancel, &mut cb, out.file_mut())?;
    out.commit()?;
    // 报文里带了原始文件名时，未显式指定 --out 则尽量改名成原名
    let mut final_path = dest.clone();
    if a.get("out").is_none() {
        if let Some(fname) = outcome.filename.as_deref().and_then(sanitize_file_name) {
            let cand = dest.with_file_name(&fname);
            if cand != dest && !cand.exists() && std::fs::rename(&dest, &cand).is_ok() {
                final_path = cand;
            }
        }
    }
    let via = if outcome.via.is_empty() { "unknown".to_string() } else { outcome.via.clone() };
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "output": final_path.display().to_string(),
            "filename": outcome.filename,
            "format": outcome.format.to_string(),
            "bytes_written": outcome.bytes_written,
            "mdc_ok": outcome.mdc_ok,
            "via": via,
            "cipher_alg": outcome.cipher_alg,
        });
        println!("{}", to_json(&v));
    } else {
        println!(
            "已解密: {}（{}，方式 {}，格式 `{}`，MDC {}）",
            final_path.display(),
            human_bytes(outcome.bytes_written),
            via,
            outcome.format,
            if outcome.mdc_ok { "完整" } else { "未校验" }
        );
    }
    Ok(())
}

/// `lfem pgp sign <in> [-o sig] --key secret.asc [--passphrase ..] [--no-armor]`
pub fn sign(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["out", "key", "passphrase", "passphrase-file", "passphrase-env", "hash"],
        &[
            "no-armor", "force", "json", "quiet", "allow-legacy-sha1", "allow-weak-rsa", "allow-expired",
        ],
    )?;
    let policy = policy_from_args(&a);
    let input = PathBuf::from(a.pos(0, "<被签名文件>")?);
    let key_path = PathBuf::from(a.req("key")?);
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), false, "私钥口令")?;
    let key = load_secret_key(&key_path, pw.as_ref().map(|z| z.as_slice()), &policy)?;
    if key.signing_key().is_none() {
        return Err(AppError::new(Code::Key, format!("密钥 {} 没有可用的签名组件", key_path.display())));
    }
    let hash_alg = match a.get("hash").unwrap_or("sha256") {
        "sha256" => 8u8,
        "sha384" => 9,
        "sha512" => 10,
        other => return Err(usage(format!("不支持的摘要算法 {other}（可选 sha256/sha384/sha512）"))),
    };
    let armor = !a.has("no-armor");
    let opts = SignOptions { armor, timestamp: 0, hash_alg };
    let out_path = match a.get("out") {
        Some(o) => PathBuf::from(o),
        None => {
            let mut s = input.clone().into_os_string();
            s.push(if armor { ".asc" } else { ".sig" });
            PathBuf::from(s)
        }
    };
    let mut fin = File::open(&input)?;
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let sig = sign_detached(&mut fin, &key, &opts, &cancel, &mut cb)?;
    let mut out = AtomicOut::create(&out_path, a.has("force"))?;
    out.file_mut().write_all(&sig)?;
    out.commit()?;
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "output": out_path.display().to_string(),
            "signature_size": sig.len(),
            "armor": armor,
            "signer_fp": key.fingerprint_hex(),
            "key_id": key.key_id_hex(),
            "hash_alg": if hash_alg == 8 { "SHA-256" } else if hash_alg == 9 { "SHA-384" } else { "SHA-512" },
        });
        println!("{}", to_json(&v));
    } else {
        println!(
            "已生成分离签名: {}（{}，签名者 {}，密钥 {}）",
            out_path.display(),
            human_bytes(sig.len() as u64),
            key.primary_uid(),
            key.key_id_hex()
        );
    }
    Ok(())
}

/// `lfem pgp verify <in> --sig <sig> --key pub.asc...`
pub fn verify(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["sig", "key"],
        &["json", "quiet", "allow-legacy-sha1", "allow-weak-rsa", "allow-expired"],
    )?;
    let policy = policy_from_args(&a);
    let input = PathBuf::from(a.pos(0, "<被签名文件>")?);
    let sig_path = PathBuf::from(a.req("sig")?);
    let sig = std::fs::read(&sig_path)
        .map_err(|e| AppError::new(Code::Io, format!("读取签名文件 {} 失败: {e}", sig_path.display())))?;
    let key_args: Vec<String> = a.all("key").to_vec();
    if key_args.is_empty() {
        return Err(usage("需要 --key <公钥文件>（可多次，任一密钥验签通过即可）"));
    }
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let mut last_err: Option<AppError> = None;
    let mut outcome = None;
    for kp in &key_args {
        let text = read_text(Path::new(kp))?;
        let key = match parse_public_key_text_with_policy(&text, &policy) {
            Ok(k) => k,
            Err(e) => {
                last_err = Some(e);
                continue;
            }
        };
        let mut fin = File::open(&input)?;
        match verify_detached_with_policy(&mut fin, &sig, &key, &cancel, &mut cb, &policy) {
            Ok(o) => {
                outcome = Some(o);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let o = outcome.ok_or_else(|| last_err.unwrap_or_else(|| AppError::new(Code::Trust, "签名校验失败")))?;
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "sig_valid": true,
            "signer_fp": o.signer_fp,
            "signer_uid": o.signer_uid,
            "key_id": o.key_id,
            "created": o.created,
            "hash_alg": o.hash_alg,
            "sig_type": o.sig_type,
            "legacy_policy_relaxed": policy.allow_legacy_sha1 || policy.allow_weak_rsa || !policy.enforce_expiration,
        });
        println!("{}", to_json(&v));
    } else {
        println!("签名有效");
        println!("  签名者    : {} <{}>", o.signer_uid, o.signer_fp);
        println!("  密钥 ID   : {}", o.key_id);
        println!("  摘要算法  : {}", o.hash_alg);
        println!(
            "  签名时间  : {}",
            o.created.map(|t| format_rfc3339(t as u64)).unwrap_or_else(|| "(未记录)".to_string())
        );
    }
    Ok(())
}
