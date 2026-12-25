//! `lfem vault`：信封密钥库管理（创建/解锁校验/增删改密钥/轮换/吊销/口令与 OS 密钥链封套/自动锁定/审计锚定）。

use crate::args::{parse_u64, usage, Args};
use crate::cli_util::{secret_arg, AtomicOut};
use lfem_core::audit::AuditLog;
use lfem_core::crypto::KdfSpec;
use lfem_core::util::{b64_decode, b64_encode, format_rfc3339};
use lfem_core::vault::{random_symmetric_material, Vault};
use lfem_core::{AppError, Code, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

/// 所有 vault 子命令共享的基础选项
const BASE_VALUE: &[&str] = &[
    "vault",
    "file",
    "passphrase",
    "passphrase-file",
    "passphrase-env",
    "audit-log",
    "kek-name",
];
const BASE_BOOL: &[&str] = &["os-kek", "audit", "json"];
const DEFAULT_KEK_NAME: &str = "lfem-vault";

fn opts(raw: &[String], extra_value: &[&str], extra_bool: &[&str]) -> Result<Args> {
    let mut v: Vec<&str> = BASE_VALUE.to_vec();
    v.extend_from_slice(extra_value);
    let mut b: Vec<&str> = BASE_BOOL.to_vec();
    b.extend_from_slice(extra_bool);
    Args::parse(raw, &v, &b)
}

fn vault_path(a: &Args) -> PathBuf {
    // `-f` / `--file` / `--vault` 在 vault 子命令里都指 Vault 文件（密钥材料文件用 --material）
    a.get("vault")
        .or_else(|| a.get("file"))
        .map(PathBuf::from)
        .unwrap_or_else(lfem_platform::paths::vault_path)
}

fn kek_name(a: &Args) -> String {
    if let Some(n) = a.get("kek-name") {
        return n.to_string();
    }
    std::env::var("LFEM_KEK_NAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| DEFAULT_KEK_NAME.to_string())
}

fn unlock(v: &mut Vault, a: &Args) -> Result<()> {
    if let Some(pw) = secret_arg(a, "passphrase", Some("LFEM_PASSPHRASE"), false, "Vault 口令")? {
        return v.unlock_with_passphrase(pw.as_slice());
    }
    if a.has("os-kek") {
        let name = kek_name(a);
        let raw = lfem_platform::keystore_load(&name)?.ok_or_else(|| {
            AppError::new(Code::Auth, format!("系统凭据管理器中没有 KEK `{name}`（先执行 `lfem vault add-kek --os`）"))
        })?;
        let kek: [u8; 32] = raw
            .as_slice()
            .try_into()
            .map_err(|_| AppError::new(Code::Format, "凭据管理器中的 KEK 长度不是 32 字节"))?;
        return v.unlock_with_kek(&kek);
    }
    Err(AppError::new(Code::Locked, "Vault 已锁定：请提供 --passphrase / --passphrase-file / --passphrase-env，或 --os-kek"))
}

fn open_unlocked(a: &Args, path: &Path) -> Result<Vault> {
    let mut v = Vault::load(path)
        .map_err(|e| AppError::new(e.code, format!("加载 Vault 失败（{}）: {}", path.display(), e.msg)))?;
    unlock(&mut v, a)?;
    Ok(v)
}

fn audit_path(a: &Args) -> PathBuf {
    a.get("audit-log").map(PathBuf::from).unwrap_or_else(lfem_platform::paths::audit_path)
}

/// `--audit` 时把操作追加到哈希链审计日志（默认平台审计路径，`--audit-log` 可覆盖）
fn record_audit(a: &Args, event: &str, details: serde_json::Value) -> Result<()> {
    if !a.has("audit") {
        return Ok(());
    }
    let p = audit_path(a);
    let mut log = AuditLog::open(&p)?;
    log.append(event, Some("cli"), details)?;
    Ok(())
}

fn save_report(v: &mut Vault, path: &Path, json_mode: bool, human: String, extra: serde_json::Value) -> Result<()> {
    v.save(path)?;
    if json_mode {
        let mut obj = serde_json::Map::new();
        obj.insert("ok".into(), serde_json::Value::Bool(true));
        obj.insert("vault".into(), serde_json::Value::String(path.display().to_string()));
        obj.insert("generation".into(), serde_json::json!(v.generation()));
        if let serde_json::Value::Object(m) = extra {
            for (k, val) in m {
                obj.insert(k, val);
            }
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::Value::Object(obj)).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        println!("{human}");
    }
    Ok(())
}

/// 从 `--random`（生成 32 字节随机对称密钥）或 `--file <材料文件>` 构造密钥材料 JSON
fn load_material(a: &Args) -> Result<(String, serde_json::Value, &'static str)> {
    if a.has("random") {
        let kind = a.get("kind").unwrap_or("symmetric").to_string();
        return Ok((kind, random_symmetric_material(), "random"));
    }
    let file = a.get("material").ok_or_else(|| usage("需要 --random（生成随机对称密钥）或 --material <材料文件>"))?;
    let bytes = std::fs::read(file)
        .map_err(|e| AppError::new(Code::Io, format!("读取材料文件 {file} 失败: {e}")))?;
    if bytes.is_empty() {
        return Err(usage("材料文件为空"));
    }
    if bytes.len() > (8 << 20) {
        return Err(AppError::new(Code::Size, "材料文件过大（上限 8 MiB）"));
    }
    let size = bytes.len();
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => {
            let kind = a
                .get("kind")
                .map(|s| s.to_string())
                .unwrap_or_else(|| if text.contains("BEGIN PGP") { "pgp".to_string() } else { "raw".to_string() });
            Ok((kind, serde_json::json!({ "text": text, "bytes": size }), "file"))
        }
        Ok(text) => {
            // 可读 UTF-8 但含 NUL：按二进制材料存 base64
            let bytes = text.into_bytes();
            let kind = a.get("kind").unwrap_or("raw").to_string();
            Ok((kind, serde_json::json!({ "key": b64_encode(&bytes), "bytes": size }), "file"))
        }
        Err(e) => {
            let bytes = e.into_bytes();
            let kind = a.get("kind").unwrap_or("raw").to_string();
            Ok((kind, serde_json::json!({ "key": b64_encode(&bytes), "bytes": size }), "file"))
        }
    }
}

pub fn dispatch(raw: &[String]) -> Result<()> {
    let (pre, sub, tail) = crate::args::split_sub(raw, &["vault", "file", "passphrase", "passphrase-file", "passphrase-env", "audit-log", "kek-name"]);
    let sub = sub
        .as_deref()
        .ok_or_else(|| usage("vault 需要子命令：create/status/list/add-key/get-key/rotate/revoke/rename/add-passphrase/add-kek/remove-wrap/autolock/anchor"))?;
    // 子命令写在前面时，`rest` 仍从子命令后的参数开始；前导全局选项拼回末尾不会影响定位参数
    let rest: Vec<String> = tail.into_iter().chain(pre).collect();
    match sub {
        "create" => create(&rest),
        "status" => status(&rest),
        "list" => list(&rest),
        "add-key" => add_key(&rest),
        "get-key" => get_key(&rest),
        "rotate" => rotate(&rest),
        "revoke" => revoke(&rest),
        "rename" => rename(&rest),
        "add-passphrase" => add_passphrase(&rest),
        "add-kek" => add_kek(&rest),
        "remove-wrap" => remove_wrap(&rest),
        "autolock" => autolock(&rest),
        "anchor" => anchor(&rest),
        "help" | "--help" | "-h" => {
            println!("{VAULT_HELP}");
            Ok(())
        }
        other => Err(usage(format!("未知 vault 子命令 `{other}`（lfem vault help 查看用法）"))),
    }
}

const VAULT_HELP: &str = "\
lfem vault [-f vault.json] <子命令>
  create [--kdf fast|default|paranoid|compat] [--passphrase ..] [--force]   创建 Vault（默认口令封套）
  status                                                                    显示元信息（无需解锁）
  list                                                                      列出密钥条目（需解锁）
  add-key <名称> (--random | --material <材料文件>) [--kind K]               新增密钥
  get-key <id> [--out 文件 | --stdout]                                      导出密钥材料（默认写 --out，--stdout 需显式确认）
  rotate <id> (--random | --material <材料文件>)                            轮换密钥（旧条目保留可读并标记 rotated）
  revoke <id> [--reason 文本]                                               吊销密钥（不可再读取）
  rename <id> <新名称>
  add-passphrase --new-passphrase .. [--kdf ..]                             追加口令封套
  add-kek --label <标签> (--os | --kek-b64 <base64 32B>)                     追加 KEK 封套（OS 凭据管理器/DPAPI 或外部 KEK）
  remove-wrap <id>                                                          移除封套（最后一个不可移除）
  autolock <秒>                                                             设置空闲自动锁定时间（0=不自动锁）
  anchor                                                                    把审计日志链头写入 Vault 锚点
通用选项：-f/--vault <Vault 文件>（默认平台配置目录）、--passphrase / --passphrase-file / --passphrase-env / LFEM_PASSPHRASE、
         --os-kek（用凭据管理器里的 KEK 解锁，--kek-name 可改名）、--audit（把本次操作写入审计日志）、--json";

fn create(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["kdf"], &["force"])?;
    let path = vault_path(&a);
    if path.exists() && !a.has("force") {
        return Err(usage(format!("Vault 已存在：{}（加 --force 覆盖会丢失原有密钥）", path.display())));
    }
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), true, "Vault 主口令")?;
    let pw = pw.expect("required=true 时必有值");
    let kdf = KdfSpec::profile(a.get("kdf").unwrap_or("default"))?;
    let mut v = Vault::create(pw.as_slice(), kdf.clone())?;
    v.save(&path)?;
    record_audit(&a, "vault.create", serde_json::json!({"vault_id": v.vault_id(), "kdf": kdf.describe()}))?;
    if a.has("json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "vault": path.display().to_string(),
                "vault_id": v.vault_id(),
                "generation": v.generation(),
                "kdf": kdf.describe(),
                "auto_lock_secs": v.auto_lock_secs(),
            }))
            .unwrap_or_default()
        );
    } else {
        println!("已创建 Vault: {}", path.display());
        println!("  vault_id : {}", v.vault_id());
        println!("  KDF      : {}", kdf.describe());
        println!("  自动锁定 : {} 秒空闲", v.auto_lock_secs());
    }
    Ok(())
}

fn status(raw: &[String]) -> Result<()> {
    let a = opts(raw, &[], &[])?;
    let path = vault_path(&a);
    let v = Vault::load(&path)
        .map_err(|e| AppError::new(e.code, format!("加载 Vault 失败（{}）: {}", path.display(), e.msg)))?;
    let wraps = v.wraps();
    let keys = v.keys();
    if a.has("json") {
        let val = serde_json::json!({
            "ok": true,
            "vault": path.display().to_string(),
            "vault_id": v.vault_id(),
            "generation": v.generation(),
            "created": v.created(),
            "updated": v.updated(),
            "auto_lock_secs": v.auto_lock_secs(),
            "locked": v.is_locked(),
            "wraps": wraps,
            "keys": keys,
            "audit_anchor": v.audit_anchor(),
        });
        println!("{}", serde_json::to_string_pretty(&val).unwrap_or_default());
        return Ok(());
    }
    println!("Vault      : {}（{}）", path.display(), v.vault_id());
    println!("代数       : {}，创建 {}，更新 {}", v.generation(), format_rfc3339(v.created()), format_rfc3339(v.updated()));
    println!("自动锁定   : {} 秒空闲", v.auto_lock_secs());
    println!("解封方式   :");
    for w in &wraps {
        println!(
            "  - {} [{}] {} {} {}",
            w.id,
            w.kind,
            w.label.as_deref().unwrap_or(""),
            w.kdf.as_deref().unwrap_or(""),
            format_rfc3339(w.created)
        );
    }
    println!("密钥条目   : {} 个", keys.len());
    for k in &keys {
        println!(
            "  - {} {} [{}] {} 创建 {} 更新 {}{}",
            k.id,
            k.name,
            k.kind,
            k.status,
            format_rfc3339(k.created),
            format_rfc3339(k.updated),
            k.replaced_by.as_ref().map(|r| format!(" → {r}")).unwrap_or_default()
        );
    }
    if let Some(an) = v.audit_anchor() {
        println!("审计锚点   : {} 条，链头 {}", an.entries, an.head_hash);
    }
    Ok(())
}

fn list(raw: &[String]) -> Result<()> {
    let a = opts(raw, &[], &[])?;
    let path = vault_path(&a);
    let v = open_unlocked(&a, &path)?;
    let keys = v.keys();
    if a.has("json") {
        println!("{}", serde_json::to_string_pretty(&keys).unwrap_or_default());
        return Ok(());
    }
    if keys.is_empty() {
        println!("(Vault 中还没有密钥条目)");
        return Ok(());
    }
    println!("{:<8} {:<24} {:<12} {:<8} {}", "ID", "名称", "类别", "状态", "更新");
    for k in &keys {
        println!("{:<8} {:<24} {:<12} {:<8} {}", k.id, k.name, k.kind, k.status, format_rfc3339(k.updated));
    }
    Ok(())
}

fn add_key(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["name", "kind", "material"], &["random", "force"])?;
    let name = match a.get("name") {
        Some(n) => n.to_string(),
        None => a.pos(0, "<密钥名称>")?.to_string(),
    };
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    let (kind, material, source) = load_material(&a)?;
    let id = v.add_key(&name, &kind, &material)?;
    record_audit(
        &a,
        "vault.key.add",
        serde_json::json!({"vault_id": v.vault_id(), "key_id": id, "name": name, "kind": kind, "source": source}),
    )?;
    save_report(&mut v, &path, a.has("json"), format!("已新增密钥 {id}（{name}，类别 {kind}，来源 {source}）"), serde_json::json!({"id": id, "name": name, "kind": kind}))?;
    Ok(())
}

fn get_key(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["id", "out"], &["force", "stdout"])?;
    let id = match a.get("id") {
        Some(s) => s.to_string(),
        None => a.pos(0, "<密钥 id>")?.to_string(),
    };
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    let info = v.key_info(&id).ok();
    let m = v.get_key_material(&id)?;
    let text = serde_json::to_string_pretty(&m).unwrap_or_default();
    let dest = if let Some(p) = a.get("out") {
        let p = PathBuf::from(p);
        let mut out = AtomicOut::create(&p, a.has("force"))?;
        out.file_mut().write_all(text.as_bytes())?;
        out.file_mut().write_all(b"\n")?;
        out.commit()?;
        // Unix 0600 语义；Windows 上 create_new 的 ACL 继承自父目录，需确保目录仅当前用户可访问
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
        }
        eprintln!("[安全提示] 明文密钥材料已写入 {}（请妥善保管并及时删除）", p.display());
        "file"
    } else if a.has("stdout") {
        eprintln!("[安全警告] 明文密钥材料输出到 stdout，可能被管道/终端录制/日志系统捕获");
        println!("{text}");
        "stdout"
    } else {
        return Err(usage(
            "get-key 默认不向 stdout 打印明文密钥材料：请指定 --out <文件>，或显式使用 --stdout 确认风险",
        ));
    };
    // L-07：明文导出无论是否传 --audit 都强制留痕（不记录密钥材料本身）
    let audit_p = audit_path(&a);
    let mut log = AuditLog::open(&audit_p)?;
    log.append(
        "vault.key.export",
        Some("cli"),
        serde_json::json!({
            "vault_id": v.vault_id(),
            "key_id": id,
            "name": info.as_ref().map(|k| k.name.as_str()),
            "dest": dest,
        }),
    )?;
    Ok(())
}

fn rotate(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["id", "kind", "material"], &["random", "force"])?;
    let old = match a.get("id") {
        Some(s) => s.to_string(),
        None => a.pos(0, "<旧密钥 id>")?.to_string(),
    };
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    let (kind, material, source) = load_material(&a)?;
    let new_id = v.rotate_key(&old, &material)?;
    record_audit(
        &a,
        "vault.key.rotate",
        serde_json::json!({"vault_id": v.vault_id(), "old_id": old, "new_id": new_id, "kind": kind, "source": source}),
    )?;
    let human = format!("已轮换密钥 {old} → {new_id}（旧条目仍可解密旧文件，状态 rotated）");
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"old_id": old, "new_id": new_id, "kind": kind}))?;
    Ok(())
}

fn revoke(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["id", "reason"], &[])?;
    let id = match a.get("id") {
        Some(s) => s.to_string(),
        None => a.pos(0, "<密钥 id>")?.to_string(),
    };
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    v.revoke_key(&id, a.get("reason"))?;
    record_audit(
        &a,
        "vault.key.revoke",
        serde_json::json!({"vault_id": v.vault_id(), "key_id": id, "reason": a.get("reason")}),
    )?;
    let human = format!("已吊销密钥 {id}（此后拒绝导出/使用）");
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"id": id, "status": "revoked"}))?;
    Ok(())
}

fn rename(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["id", "name"], &[])?;
    let id = match a.get("id") {
        Some(s) => s.to_string(),
        None => a.pos(0, "<密钥 id>")?.to_string(),
    };
    let new_name = match a.get("name") {
        Some(s) => s.to_string(),
        None => {
            // 兼容 `rename <id> <新名称>` 写法：位置参数里找第二个
            let positional = &a.positional;
            if positional.len() >= 2 {
                positional[1].clone()
            } else {
                return Err(usage("缺少新名称：--name <新名称> 或 `lfem vault rename <id> <新名称>`"));
            }
        }
    };
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    v.rename_key(&id, &new_name)?;
    record_audit(&a, "vault.key.rename", serde_json::json!({"vault_id": v.vault_id(), "key_id": id, "name": new_name}))?;
    let human = format!("已重命名密钥 {id} → {new_name}");
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"id": id, "name": new_name}))?;
    Ok(())
}

fn add_passphrase(raw: &[String]) -> Result<()> {
    let a = opts(
        raw,
        &["new-passphrase", "new-passphrase-file", "new-passphrase-env", "kdf"],
        &[],
    )?;
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    let npw = secret_arg(&a, "new-passphrase", Some("LFEM_NEW_PASSPHRASE"), true, "新口令")?;
    let npw = npw.expect("required=true 时必有值");
    let kdf = KdfSpec::profile(a.get("kdf").unwrap_or("default"))?;
    let wid = v.add_passphrase_wrap(npw.as_slice(), kdf.clone())?;
    record_audit(&a, "vault.wrap.add", serde_json::json!({"vault_id": v.vault_id(), "wrap_id": wid, "kind": "passphrase"}))?;
    let human = format!("已追加口令封套 {wid}（KDF {}）", kdf.describe());
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"wrap_id": wid, "kind": "passphrase"}))?;
    Ok(())
}

fn add_kek(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["label", "kek-b64"], &["os"])?;
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    let (label, kek) = if a.has("os") {
        let name = kek_name(&a);
        // 凭据管理器中已有则复用，没有则生成并写入（Windows Credential Manager，由 DPAPI 保护）
        let kek = lfem_platform::keystore_kek(&name)?;
        (a.get("label").unwrap_or("windows-credential-manager").to_string(), kek)
    } else if let Some(b64) = a.get("kek-b64") {
        let bytes = lfem_core::Zeroizing::new(b64_decode(b64)?);
        let kek: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| usage("--kek-b64 解码后必须正好 32 字节"))?;
        (a.get("label").unwrap_or("external-kek").to_string(), lfem_core::Zeroizing::new(kek))
    } else {
        return Err(usage("需要 --os（写入 Windows 凭据管理器）或 --kek-b64 <base64 32 字节>"));
    };
    let wid = v.add_kek_wrap(&label, &kek)?;
    record_audit(&a, "vault.wrap.add", serde_json::json!({"vault_id": v.vault_id(), "wrap_id": wid, "kind": "raw", "label": label}))?;
    let human = format!("已追加 KEK 封套 {wid}（{label}）");
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"wrap_id": wid, "kind": "raw", "label": label}))?;
    Ok(())
}

fn remove_wrap(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["id"], &[])?;
    let id = match a.get("id") {
        Some(s) => s.to_string(),
        None => a.pos(0, "<封套 id>")?.to_string(),
    };
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    v.remove_wrap(&id)?;
    record_audit(&a, "vault.wrap.remove", serde_json::json!({"vault_id": v.vault_id(), "wrap_id": id}))?;
    let human = format!("已移除封套 {id}");
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"wrap_id": id}))?;
    Ok(())
}

fn autolock(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["secs"], &[])?;
    let secs = match a.get("secs") {
        Some(s) => parse_u64(s, "--secs")?,
        None => parse_u64(a.pos(0, "<秒>")?, "<秒>")?,
    };
    if secs > 30 * 24 * 3600 {
        return Err(usage("自动锁定时间上限为 30 天（2592000 秒）"));
    }
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    v.set_auto_lock_secs(secs);
    record_audit(&a, "vault.autolock", serde_json::json!({"vault_id": v.vault_id(), "secs": secs}))?;
    let human = format!("自动锁定时间已设为 {secs} 秒{}", if secs == 0 { "（关闭自动锁定）" } else { "" });
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"auto_lock_secs": secs}))?;
    Ok(())
}

fn anchor(raw: &[String]) -> Result<()> {
    let a = opts(raw, &["audit-log"], &[])?;
    let path = vault_path(&a);
    let mut v = open_unlocked(&a, &path)?;
    let ap = audit_path(&a);
    let log = AuditLog::open(&ap)
        .map_err(|e| AppError::new(e.code, format!("加载审计日志失败（{}）: {}", ap.display(), e.msg)))?;
    let an = log.anchor();
    v.set_audit_anchor(an.clone());
    let human = format!("已把审计锚点写入 Vault：{} 条，链头 {}", an.entries, an.head_hash);
    save_report(&mut v, &path, a.has("json"), human, serde_json::json!({"audit_anchor": an}))?;
    Ok(())
}
