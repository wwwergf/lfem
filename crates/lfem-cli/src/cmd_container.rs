//! 容器 / 哈希 / Merkle 相关子命令。

use crate::args::{parse_u64, parse_usize, usage, Args};
use crate::cli_util::{progress_printer, secret_arg, AtomicOut};
use lfem_core::container::{
    decrypt_to_writer, encrypt_stream, inspect_path, structural_check, ContainerReader, EncryptOptions,
    KeyMode, DEFAULT_CHUNK,
};
use lfem_core::crypto::KdfSpec;
use lfem_core::merkle::{merkle_reader, sha256_reader, verify_inclusion, MerkleProof, DEFAULT_LEAF_SIZE};
use lfem_core::stream::CancelToken;
use lfem_core::util::{format_rfc3339, hex_encode, human_bytes, now_unix, sanitize_file_name};
use lfem_core::{AppError, Code, Result};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

fn to_json(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".to_string())
}

/// `lfem encrypt <in> [-o out]`：口令模式流式加密为 LFEM v3 容器。
pub fn encrypt(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["out", "passphrase", "passphrase-file", "passphrase-env", "kdf", "chunk-size", "name"],
        &["compress", "force", "json", "quiet"],
    )?;
    let input = PathBuf::from(a.pos(0, "<输入文件>")?);
    let out_path = match a.get("out") {
        Some(o) => PathBuf::from(o),
        None => {
            let mut s = input.clone().into_os_string();
            s.push(".lfem");
            PathBuf::from(s)
        }
    };
    let meta = std::fs::metadata(&input)
        .map_err(|e| AppError::new(Code::Io, format!("无法读取输入文件 {}: {e}", input.display())))?;
    if !meta.is_file() {
        return Err(usage(format!("输入不是普通文件：{}", input.display())));
    }
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), true, "加密口令")?;
    let pw = pw.expect("required=true 时必有值");
    let kdf = KdfSpec::profile(a.get("kdf").unwrap_or("default"))?;
    let chunk_size = match a.get("chunk-size") {
        Some(s) => parse_usize(s, "--chunk-size")?,
        None => DEFAULT_CHUNK,
    };
    let name = a
        .get("name")
        .map(|s| s.to_string())
        .or_else(|| input.file_name().map(|n| n.to_string_lossy().to_string()));
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let opts = EncryptOptions {
        chunk_size,
        compress: a.has("compress"),
        name,
        mtime,
        orig_size: Some(meta.len()),
        created: now_unix(),
        alg: "aes-256-gcm".into(),
    };
    let mut fin = File::open(&input)?;
    let mut out = AtomicOut::create(&out_path, a.has("force"))?;
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let stats = encrypt_stream(
        &mut fin,
        out.file_mut(),
        KeyMode::Passphrase { passphrase: pw.as_slice(), kdf: kdf.clone() },
        &opts,
        &cancel,
        &mut cb,
    )?;
    out.commit()?;
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "output": out_path.display().to_string(),
            "input_size": meta.len(),
            "container_size": stats.container_size,
            "chunk_count": stats.chunk_count,
            "compressed": a.has("compress"),
            "kdf": kdf.describe(),
        });
        println!("{}", to_json(&v));
    } else {
        println!(
            "已加密: {}（{}，{} 个分块，KDF {}）",
            out_path.display(),
            human_bytes(stats.container_size),
            stats.chunk_count,
            kdf.describe()
        );
    }
    Ok(())
}

/// 未指定 `--out` 时的解密目标：优先去掉 `.lfem` 后缀，其次用容器头里的原始文件名，最后加 `.dec`。
fn default_decrypt_out(input: &Path, header_name: Option<&str>) -> PathBuf {
    let fname = input.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let lower = fname.to_ascii_lowercase();
    if lower.ends_with(".lfem") && fname.len() > 5 {
        let stem = &fname[..fname.len() - 5];
        if !stem.is_empty() {
            return input.with_file_name(stem);
        }
    }
    if let Some(n) = header_name.and_then(sanitize_file_name) {
        // 安全（H-01）：header.name 来自不可信容器，必须净化后再拼路径，
        // 防止 "..\..\x" / 绝对路径把解密产物写到输入目录之外。
        let parent = match input.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        return parent.join(n);
    }
    input.with_file_name(format!("{fname}.dec"))
}

/// `lfem decrypt <in> [-o out]`：口令解锁 + 流式解密 + 认证校验；临时文件只有在校验通过后才改名。
pub fn decrypt(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["out", "passphrase", "passphrase-file", "passphrase-env"],
        &["force", "json", "quiet"],
    )?;
    let input = PathBuf::from(a.pos(0, "<输入文件>")?);
    let f = File::open(&input)
        .map_err(|e| AppError::new(Code::Io, format!("无法打开 {}: {e}", input.display())))?;
    let cr = ContainerReader::open(BufReader::new(f))?;
    let header = cr.header().clone();
    if header.key_mode != "passphrase" {
        return Err(AppError::new(
            Code::Unsupported,
            format!("该容器为 `{}` 模式，CLI 仅解锁口令容器（收件人容器请在桌面端用私钥解锁）", header.key_mode),
        ));
    }
    let dest = match a.get("out") {
        Some(o) => PathBuf::from(o),
        None => default_decrypt_out(&input, header.name.as_deref()),
    };
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), true, "解密口令")?;
    let pw = pw.expect("required=true 时必有值");
    let mut dec = cr.unlock_passphrase(pw.as_slice())?;
    let compression = header.compression.clone();
    let total = header.orig_size;
    let mut out = AtomicOut::create(&dest, a.has("force"))?;
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let n = decrypt_to_writer(&mut dec, &compression, out.file_mut(), &cancel, total, &mut cb)?;
    let stats = dec.finish()?;
    out.commit()?;
    let hash = hex_encode(&stats.footer.content_hash);
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "output": dest.display().to_string(),
            "decrypted_size": n,
            "chunk_count": stats.chunk_count,
            "stream_size": stats.footer.stream_size,
            "content_hash": hash,
        });
        println!("{}", to_json(&v));
    } else {
        println!(
            "已解密: {}（{}，{} 个分块，内容哈希 {}…）",
            dest.display(),
            human_bytes(n),
            stats.chunk_count,
            &hash[..16.min(hash.len())]
        );
    }
    Ok(())
}

/// `lfem inspect <file>`：不需要密钥即可查看头部与尾部摘要（右键菜单 `open` 也走这里）。
pub fn inspect(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &[], &["json"])?;
    let input = PathBuf::from(a.pos(0, "<容器文件或文件夹>")?);
    if input.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&input)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("lfem")).unwrap_or(false))
            .collect();
        entries.sort();
        if entries.is_empty() {
            println!("{} 下没有 .lfem 文件", input.display());
            return Ok(());
        }
        for p in entries {
            match inspect_path(&p) {
                Ok(info) => println!(
                    "{}  —  {}，{}，压缩 {}，创建 {}",
                    p.file_name().unwrap_or_default().to_string_lossy(),
                    info.header.key_mode,
                    human_bytes(info.file_size),
                    info.header.compression,
                    format_rfc3339(info.header.created)
                ),
                Err(e) => println!("{}  —  无法解析: {e}", p.display()),
            }
        }
        return Ok(());
    }
    let info = inspect_path(&input)?;
    if a.has("json") {
        let v = serde_json::to_value(&info)
            .map_err(|e| AppError::new(Code::Internal, format!("序列化失败: {e}")))?;
        println!("{}", to_json(&v));
        return Ok(());
    }
    let h = &info.header;
    println!("文件        : {}（{}）", input.display(), human_bytes(info.file_size));
    println!("版本        : v{} / {}", h.version, h.alg);
    println!(
        "密钥模式    : {}{}",
        h.key_mode,
        h.kdf.as_ref().map(|k| format!("，KDF {}", k.describe())).unwrap_or_default()
    );
    println!(
        "分块        : 每块 {}，共 {} 块",
        human_bytes(h.chunk_size as u64),
        info.footer.as_ref().map(|f| f.chunk_count).unwrap_or(0)
    );
    println!("压缩        : {}", h.compression);
    println!("原始名称    : {}", info.name.as_deref().unwrap_or("(无)"));
    println!(
        "原始大小    : {}",
        h.orig_size.map(human_bytes).unwrap_or_else(|| "(未知)".to_string())
    );
    println!("创建时间    : {}", format_rfc3339(h.created));
    if let Some(f) = &info.footer {
        println!("内容哈希    : {}", f.content_hash);
        println!("流大小      : {}", human_bytes(f.stream_size));
    }
    Ok(())
}

/// `lfem check <file>`：结构校验；给了口令则完整解密并核对每块 AEAD 与 footer 哈希（不落盘）。
pub fn check(raw: &[String]) -> Result<()> {
    let a = Args::parse(
        raw,
        &["passphrase", "passphrase-file", "passphrase-env"],
        &["json", "quiet"],
    )?;
    let input = PathBuf::from(a.pos(0, "<容器文件>")?);
    structural_check(&input)?;
    let pw = secret_arg(&a, "passphrase", Some("LFEM_PASSPHRASE"), false, "解密口令")?;
    let mut decrypted = false;
    let mut chunk_count = 0u64;
    let mut content_hash = String::new();
    let mut plain_size = 0u64;
    if let Some(pw) = pw {
        let f = File::open(&input)?;
        let cr = ContainerReader::open(BufReader::new(f))?;
        let header = cr.header().clone();
        if header.key_mode != "passphrase" {
            return Err(AppError::new(Code::Unsupported, "收件人容器无法在 CLI 中做完整校验"));
        }
        let mut dec = cr.unlock_passphrase(pw.as_slice())?;
        let mut sink = std::io::sink();
        let cancel = CancelToken::new();
        let mut cb = progress_printer(a.has("json"), a.has("quiet"));
        plain_size = decrypt_to_writer(&mut dec, &header.compression, &mut sink, &cancel, header.orig_size, &mut cb)?;
        let stats = dec.finish()?;
        decrypted = true;
        chunk_count = stats.chunk_count;
        content_hash = hex_encode(&stats.footer.content_hash);
    }
    if a.has("json") {
        let v = serde_json::json!({
            "ok": true,
            "structural": true,
            "decrypted": decrypted,
            "chunk_count": chunk_count,
            "content_hash": content_hash,
            "plain_size": plain_size,
        });
        println!("{}", to_json(&v));
    } else if decrypted {
        println!(
            "校验通过: {}（结构完整，全部 {} 个分块认证通过，内容哈希 {}）",
            input.display(),
            chunk_count,
            content_hash
        );
    } else {
        println!("结构校验通过: {}（未提供口令，未做逐块认证）", input.display());
    }
    Ok(())
}

/// `lfem hash <file>`：流式 SHA-256，恒定内存。
pub fn hash(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &[], &["json", "quiet"])?;
    let input = PathBuf::from(a.pos(0, "<文件>")?);
    let mut f = File::open(&input)?;
    let len = f.metadata().ok().map(|m| m.len());
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let (hex, size) = sha256_reader(&mut f, &cancel, "sha256", len, &mut cb)?;
    if a.has("json") {
        let v = serde_json::json!({"alg": "sha256", "hash": hex, "size": size, "file": input.display().to_string()});
        println!("{}", to_json(&v));
    } else {
        println!("{hex}  {}", input.display());
    }
    Ok(())
}

/// `lfem merkle <file> [--leaf-size N] [--witness INDEX]`：分块增量 Merkle 根，可选单叶包含证明。
pub fn merkle(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["leaf-size", "witness"], &["json", "quiet"])?;
    let input = PathBuf::from(a.pos(0, "<文件>")?);
    let leaf = match a.get("leaf-size") {
        Some(s) => parse_usize(s, "--leaf-size")?,
        None => DEFAULT_LEAF_SIZE,
    };
    let witness = match a.get("witness") {
        Some(s) => Some(parse_u64(s, "--witness")?),
        None => None,
    };
    let mut f = File::open(&input)?;
    let len = f.metadata().ok().map(|m| m.len());
    let cancel = CancelToken::new();
    let mut cb = progress_printer(a.has("json"), a.has("quiet"));
    let d = merkle_reader(&mut f, leaf, witness, &cancel, "merkle", len, &mut cb)?;
    if a.has("json") {
        let v = serde_json::to_value(&d).map_err(|e| AppError::new(Code::Internal, e.to_string()))?;
        println!("{}", to_json(&v));
        return Ok(());
    }
    println!("root      : {}", d.root);
    println!("算法      : {}  叶子大小: {}  叶子数: {}  大小: {}", d.alg, d.leaf_size, d.leaves, d.size);
    if let Some(p) = &d.proof {
        println!("包含证明  : 叶 #{}（共 {} 叶）", p.index, p.leaves);
        for (i, s) in p.steps.iter().enumerate() {
            println!("  [{i}] {} {}", if s.sibling_is_left { "左" } else { "右" }, s.sibling);
        }
    }
    Ok(())
}

/// `lfem proof-verify --leaf <文件> (--proof <证明JSON文件或内联JSON>) [--root <hex>]`。
/// `--proof` 既接受 `MerkleProof`（`{index,leaf_size,leaves,steps}`），也接受 `lfem merkle --json`
/// 直接输出的 `MerkleDigest`（取其 `proof` 与 `root`）。
pub fn proof_verify(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["root", "leaf", "proof"], &["json"])?;
    let leaf_path = PathBuf::from(a.req("leaf")?);
    let leaf = std::fs::read(&leaf_path)
        .map_err(|e| AppError::new(Code::Io, format!("读取叶文件 {} 失败: {e}", leaf_path.display())))?;
    let proof_src = a.req("proof")?;
    let proof_text = if proof_src.trim_start().starts_with('{') {
        proof_src.to_string()
    } else {
        std::fs::read_to_string(proof_src)
            .map_err(|e| AppError::new(Code::Io, format!("读取证明文件失败: {e}")))?
    };
    let val: serde_json::Value = serde_json::from_str(&proof_text)
        .map_err(|e| AppError::new(Code::Format, format!("证明 JSON 解析失败: {e}")))?;
    let root = match a.get("root") {
        Some(r) => r.to_string(),
        None => val
            .get("root")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| usage("缺少 --root（且证明 JSON 中没有 root 字段）"))?,
    };
    let proof_val = if val.get("steps").is_some() {
        val.clone()
    } else if let Some(p) = val.get("proof") {
        p.clone()
    } else {
        return Err(AppError::new(Code::Format, "证明 JSON 既不是 MerkleProof 也不含 proof 字段"));
    };
    let proof: MerkleProof = serde_json::from_value(proof_val)
        .map_err(|e| AppError::new(Code::Format, format!("证明结构解析失败: {e}")))?;
    let ok = verify_inclusion(&root, &leaf, &proof)?;
    if !ok {
        return Err(AppError::new(Code::Trust, "包含证明校验失败：叶内容与 Merkle 根/证明路径不匹配"));
    }
    if a.has("json") {
        let v = serde_json::json!({"ok": true, "root": root, "index": proof.index, "leaves": proof.leaves});
        println!("{}", to_json(&v));
    } else {
        println!("包含证明有效: 叶 #{}（共 {} 叶）属于根 {}", proof.index, proof.leaves, root);
    }
    Ok(())
}

/// 供测试/调试：读取整个文件（带上限），仅用于见证文件一致性。
#[allow(dead_code)]
pub fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let f = File::open(path)?;
    let mut buf = Vec::new();
    f.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(AppError::new(Code::Size, "文件超过读取上限"));
    }
    Ok(buf)
}

#[allow(dead_code)]
fn write_all(out: &mut AtomicOut, data: &[u8]) -> Result<()> {
    out.file_mut().write_all(data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 安全回归（H-01）：容器 header.name 不可信，默认解密输出不得逃出输入目录。
    #[test]
    fn default_decrypt_out_never_escapes_input_dir() {
        let input = Path::new("C:/data/in/payload.bin");
        let parent = Path::new("C:/data/in");
        for evil in [
            "..\\..\\evil.bat",
            "../../evil.bat",
            "C:\\Windows\\System32\\evil.dll",
            "C:/Windows/evil.dll",
            "\\\\server\\share\\evil.bin",
        ] {
            let out = default_decrypt_out(input, Some(evil));
            assert_eq!(out.parent(), Some(parent), "evil={evil:?} out={out:?}");
            let name = out.file_name().unwrap().to_string_lossy().to_string();
            assert!(!name.contains("..") && !name.contains(['/', '\\']), "evil={evil:?} name={name:?}");
        }
        // 净化失败 → .dec 兜底
        for evil in ["..", ".", "\u{0}", "   "] {
            assert_eq!(default_decrypt_out(input, Some(evil)), Path::new("C:/data/in/payload.bin.dec"), "evil={evil:?}");
        }
        // 控制字符被剔除但仍有合法基名 → 留在输入目录内（sanitize 语义）
        assert_eq!(default_decrypt_out(input, Some("\u{0}x")), Path::new("C:/data/in/x"));
        // 正常名与 .lfem 后缀优先级不变
        assert_eq!(default_decrypt_out(input, Some("报告.docx")), Path::new("C:/data/in/报告.docx"));
        assert_eq!(
            default_decrypt_out(Path::new("C:/data/in/a.txt.lfem"), Some("..\\..\\x")),
            Path::new("C:/data/in/a.txt")
        );
    }
}
