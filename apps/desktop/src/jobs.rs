//! 不依赖 GPUI 的后台作业函数：每个函数都在工作线程里跑，只做纯逻辑 + 文件 IO + 进度回调。
//! 所有会写文件的函数都写同目录临时文件，校验/认证通过后才 rename 到目标路径；
//! 输出目标已存在时由 `files::unique_path` 在文件名后加序号（不覆盖）。

use crate::files;
use crate::i18n::{t, ts};
use lfem_core::asym::{self, SecretKey};
use lfem_core::audit::AuditLog;
use lfem_core::container::{
    decrypt_to_writer, encrypt_stream, inspect_path, structural_check, ContainerReader, Decryptor, EncryptOptions, Header,
    KeyMode, WrapKey, DEFAULT_CHUNK, MAGIC,
};
use lfem_core::crypto::KdfSpec;
use lfem_core::merkle::{merkle_reader, sha256_reader, MerkleDigest};
use lfem_core::pgp::{
    decrypt_message, encrypt_symmetric, encrypt_to_keys, generate_rsa_key, parse_public_key_text,
    parse_secret_key_text, parse_secret_key_text_lenient, sign_detached, verify_detached, EncryptOptions as PgpEncryptOptions,
    KeyGenOptions, PgpKey, SignOptions,
};
use lfem_core::stream::{CancelToken, Progress};
use lfem_core::util::{format_rfc3339, hex_encode, human_bytes, now_unix, random_array, sanitize_file_name};
use lfem_core::{AppError, Code, Result};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// 原子输出文件
// ---------------------------------------------------------------------------

pub struct OutFile {
    dest: PathBuf,
    tmp: PathBuf,
    file: Option<File>,
    done: bool,
}

impl OutFile {
    pub fn create(dest: &Path, force: bool) -> Result<OutFile> {
        if dest.is_dir() {
            return Err(AppError::new(Code::Usage, t("job.err.out_is_dir", &[("path", &dest.display().to_string())])));
        }
        if dest.exists() && !force {
            return Err(AppError::new(
                Code::Usage,
                t("job.err.out_exists", &[("path", &dest.display().to_string())]),
            ));
        }
        let parent = match dest.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        std::fs::create_dir_all(&parent)?;
        let fname = dest
            .file_name()
            .ok_or_else(|| AppError::new(Code::Usage, ts("job.err.out_no_name")))?
            .to_string_lossy()
            .to_string();
        // 安全（M-01）：临时名带 CSPRNG 随机后缀，攻击者无法预测/预占；
        // create_new 独占创建，路径已被占用（含符号链接占位）时直接报错，
        // 绝不截断或跟随既有文件，消除 TOCTOU/链接竞态。
        let rnd: [u8; 8] = random_array();
        let tmp = parent.join(format!(
            ".{fname}.lfem-tmp-{}-{}",
            std::process::id(),
            hex_encode(&rnd)
        ));
        let file = open_tmp_exclusive(&tmp)?;
        Ok(OutFile { dest: dest.to_path_buf(), tmp, file: Some(file), done: false })
    }

    pub fn file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("OutFile 句柄在 commit 前有效")
    }

    pub fn commit(mut self) -> Result<()> {
        if let Some(f) = self.file.take() {
            f.sync_all()?;
            drop(f);
        }
        // 安全（M-01）：std::fs::rename 本身即原子替换——Windows 底层是
        // MoveFileExW(MOVEFILE_REPLACE_EXISTING)，Unix 是 rename(2)。
        // 绝不能先 remove_file(dest)：那会制造「旧文件已删、新文件未就位」的
        // 竞态窗口，且 remove 成功而 rename 失败时原目标文件直接丢失。
        std::fs::rename(&self.tmp, &self.dest)?;
        self.done = true;
        Ok(())
    }
}

/// 安全（M-01）：独占创建临时文件。create_new 拒绝任何已存在路径（普通文件、
/// 目录、符号链接占位一律失败），不会截断或写入攻击者预置的目标。
fn open_tmp_exclusive(tmp: &Path) -> Result<File> {
    OpenOptions::new().write(true).create_new(true).open(tmp).map_err(|e| {
        AppError::new(
            Code::Io,
            t("job.err.tmp_create", &[("path", &tmp.display().to_string()), ("e", &e.to_string())]),
        )
    })
}

impl Drop for OutFile {
    fn drop(&mut self) {
        if !self.done {
            self.file.take();
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

fn write_atomic(dest: &Path, data: &[u8], force: bool) -> Result<()> {
    let mut o = OutFile::create(dest, force)?;
    o.file_mut().write_all(data)?;
    o.commit()
}

fn input_meta(input: &Path) -> Result<std::fs::Metadata> {
    let m = std::fs::metadata(input)
        .map_err(|e| AppError::new(Code::Io, t("job.err.read_input", &[("path", &input.display().to_string()), ("e", &e.to_string())])))?;
    if !m.is_file() {
        return Err(AppError::new(Code::Usage, t("job.err.not_file", &[("path", &input.display().to_string())])));
    }
    Ok(m)
}

fn read_key_text(path: &Path) -> Result<String> {
    let b = std::fs::read(path).map_err(|e| AppError::new(Code::Io, t("job.err.read_file", &[("path", &path.display().to_string()), ("e", &e.to_string())])))?;
    if b.len() > (16 << 20) {
        return Err(AppError::new(Code::Size, ts("job.err.key_too_big")));
    }
    Ok(String::from_utf8_lossy(&b).to_string())
}

fn nonempty(s: Option<&str>) -> Option<&str> {
    s.filter(|v| !v.is_empty())
}

// ---------------------------------------------------------------------------
// LFEM 容器
// ---------------------------------------------------------------------------

/// 容器加密的密钥方式（与界面「加密方式」一一对应）。
pub enum EncReqMode {
    Passphrase { passphrase: String, kdf: String },
    Recipients(Vec<WrapKey>),
    Hybrid { passphrase: String, kdf: String, recipients: Vec<WrapKey> },
}

pub struct EncryptReq {
    pub input: PathBuf,
    pub output: PathBuf,
    pub mode: EncReqMode,
    /// 对称算法：aes-256-gcm（默认）| aes-192-gcm | aes-128-gcm
    pub alg: String,
    pub compress: bool,
    pub chunk_size: Option<usize>,
}

pub fn container_encrypt(req: EncryptReq, cancel: &CancelToken, cb: &mut dyn FnMut(Progress)) -> Result<String> {
    let EncryptReq { input, output, mode, alg, compress, chunk_size } = req;
    let meta = input_meta(&input)?;
    let alg = if alg.is_empty() { "aes-256-gcm".to_string() } else { alg };
    let name = input.file_name().map(|n| n.to_string_lossy().to_string());
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let opts = EncryptOptions {
        chunk_size: chunk_size.unwrap_or(DEFAULT_CHUNK),
        compress,
        name,
        mtime,
        orig_size: Some(meta.len()),
        created: now_unix(),
        alg: alg.clone(),
    };
    // 先按模式构造 KeyMode 与描述（KDF 档位在开始加密前就会校验）
    let (key_mode, mode_desc) = match &mode {
        EncReqMode::Passphrase { passphrase, kdf } => {
            if passphrase.is_empty() {
                return Err(AppError::new(Code::Usage, ts("job.err.pass_empty")));
            }
            let k = KdfSpec::profile(kdf)?;
            let d = t("job.mode.pass", &[("kdf", &k.describe().to_string())]);
            (KeyMode::Passphrase { passphrase: passphrase.as_bytes(), kdf: k.clone() }, d)
        }
        EncReqMode::Recipients(keys) => {
            if keys.is_empty() {
                return Err(AppError::new(Code::Usage, ts("job.err.need_recip")));
            }
            let algs: Vec<&str> = keys.iter().map(|k| k.alg()).collect();
            let d = t("job.mode.pub", &[("n", &keys.len().to_string()), ("algs", &algs.join(", "))]);
            (KeyMode::Recipients(keys), d)
        }
        EncReqMode::Hybrid { passphrase, kdf, recipients } => {
            if passphrase.is_empty() {
                return Err(AppError::new(Code::Usage, ts("job.err.hybrid_pass")));
            }
            if recipients.is_empty() {
                return Err(AppError::new(Code::Usage, ts("job.err.hybrid_recip")));
            }
            let k = KdfSpec::profile(kdf)?;
            let algs: Vec<&str> = recipients.iter().map(|r| r.alg()).collect();
            let d = t("job.mode.hybrid", &[("kdf", &k.describe().to_string()), ("n", &recipients.len().to_string()), ("algs", &algs.join(", "))]);
            (KeyMode::Hybrid { passphrase: passphrase.as_bytes(), kdf: k.clone(), recipients }, d)
        }
    };
    let dest = files::unique_path(&output);
    let mut fin = File::open(&input)?;
    let mut out = OutFile::create(&dest, false)?;
    let stats = encrypt_stream(&mut fin, out.file_mut(), key_mode, &opts, cancel, cb)?;
    out.commit()?;
    Ok(t("job.enc_done", &[
        ("input", &input.display().to_string()),
        ("output", &dest.display().to_string()),
        ("plain", &human_bytes(meta.len())),
        ("container", &human_bytes(stats.container_size)),
        ("chunks", &stats.chunk_count.to_string()),
        ("alg", &alg),
        ("mode", &mode_desc),
        ("compress", if compress { "deflate" } else { ts("job.word.none") }),
    ]))
}

/// 未指定输出时的解密目标：去掉 `.lfem` → 用容器头原始名 → 加 `.dec`
pub fn default_decrypt_output(input: &Path, header_name: Option<&str>) -> PathBuf {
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
        // 防止 "..\..\x" / 绝对路径把解密产物写到输入目录之外（与 pgp_decrypt 同策略）。
        let parent = match input.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        return parent.join(n);
    }
    input.with_file_name(format!("{fname}.dec"))
}

fn load_container_secret(path: &Path, pass: Option<&str>) -> Result<SecretKey> {
    let text = read_key_text(path)?;
    asym::parse_secret_key_any(&text, nonempty(pass).map(|p| p.as_bytes()))
        .map_err(|e| AppError::new(e.code, t("job.err.path_ctx", &[("path", &path.display().to_string()), ("e", &e.to_string())])))
}

fn unlock_with_secret<R: Read>(reader: ContainerReader<R>, sk: &SecretKey) -> Result<Decryptor<R>> {
    match sk {
        SecretKey::Rsa(k) => reader.unlock_rsa(k),
        SecretKey::P256(k) => reader.unlock_p256(k),
    }
}

/// 自动识别 `.lfem` 容器或 OpenPGP 报文并解密；口令 / 私钥按需使用。
pub fn decrypt_auto(
    input: &Path,
    pass: Option<&str>,
    key_path: Option<&Path>,
    cancel: &CancelToken,
    cb: &mut dyn FnMut(Progress),
) -> Result<String> {
    input_meta(input)?;
    let mut head = [0u8; 8];
    let n = File::open(input).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    if n == 8 && &head == MAGIC {
        container_decrypt_auto(input, pass, key_path, cancel, cb)
    } else {
        let keys: Vec<PathBuf> = key_path
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .into_iter()
            .collect();
        pgp_decrypt(input, None, &keys, pass, cancel, cb)
    }
}

/// 用给定的解密器把整个容器解到 `dest`（原子输出）；失败时不留下文件。
fn decrypt_attempt(
    dest: &Path,
    header: &Header,
    mut dec: Decryptor<BufReader<File>>,
    cancel: &CancelToken,
    cb: &mut dyn FnMut(Progress),
) -> Result<(u64, u64, [u8; 32])> {
    let total = header.orig_size;
    let mut out = OutFile::create(dest, false)?;
    let n = decrypt_to_writer(&mut dec, &header.compression, out.file_mut(), cancel, total, cb)?;
    let stats = dec.finish()?;
    out.commit()?;
    Ok((n, stats.chunk_count, stats.footer.content_hash))
}

fn decrypt_summary(input: &Path, dest: &Path, n: u64, chunks: u64, content_hash: &[u8; 32], header: &Header) -> String {
    let recips: Vec<String> = header
        .recipients
        .iter()
        .map(|r| format!("{}#{}", r.alg, &r.fp[..8.min(r.fp.len())]))
        .collect();
    t("job.dec_done", &[
        ("input", &input.display().to_string()),
        ("output", &dest.display().to_string()),
        ("plain", &human_bytes(n)),
        ("chunks", &chunks.to_string()),
        ("alg", &header.alg),
        ("key_mode", &header.key_mode),
        ("detail", &if recips.is_empty() { ts("app.mode.passphrase").to_string() } else { t("job.word.recips", &[("list", &recips.join(", "))]) }),
        ("hash", &hex_encode(content_hash)),
    ])
}

/// 容器解密：自动选择通道并校验。
/// - 口令容器：口令派生内容密钥后逐块认证；
/// - 公钥容器：用收件人私钥（OpenPGP RSA / PEM RSA / PEM P-256）解封内容密钥；
/// - 混合容器：先试口令；口令不对（首块认证失败）或未填口令时，若有私钥则走私钥通道。
/// 口令在混合模式下同时作为私钥保护口令（OpenPGP 私钥带锁时）。
fn container_decrypt_auto(
    input: &Path,
    pass: Option<&str>,
    key_path: Option<&Path>,
    cancel: &CancelToken,
    cb: &mut dyn FnMut(Progress),
) -> Result<String> {
    input_meta(input)?;
    let pass = nonempty(pass);
    let key_path = key_path.filter(|p| !p.as_os_str().is_empty());
    let header = {
        let cr = ContainerReader::open(BufReader::new(File::open(input)?))?;
        cr.header().clone()
    };
    let dest = files::unique_path(&default_decrypt_output(input, header.name.as_deref()));
    let mode = header.key_mode.as_str();
    let can_pass = matches!(mode, "passphrase" | "hybrid");
    let can_key = matches!(mode, "wrapped" | "hybrid") && key_path.is_some();
    if !can_pass && !can_key {
        let msg = match mode {
            "passphrase" => ts("job.err.container_need_pass"),
            "wrapped" => ts("job.err.container_need_key"),
            _ => ts("job.err.container_hybrid_need"),
        };
        return Err(AppError::new(Code::Usage, msg));
    }
    let mut last_err: Option<AppError> = None;

    // 1) 口令通道（passphrase / hybrid）
    if can_pass {
        if let Some(pw) = pass {
            let attempt: Result<(u64, u64, [u8; 32])> = (|| {
                let cr = ContainerReader::open(BufReader::new(File::open(input)?))?;
                let dec = cr.unlock_passphrase(pw.as_bytes())?;
                decrypt_attempt(&dest, &header, dec, cancel, cb)
            })();
            match attempt {
                Ok((n, chunks, hash)) => return Ok(decrypt_summary(input, &dest, n, chunks, &hash, &header)),
                Err(e) => {
                    if e.code == Code::Cancel {
                        return Err(e);
                    }
                    last_err = Some(e);
                }
            }
        }
    }
    if cancel.is_cancelled() {
        return Err(AppError::new(Code::Cancel, ts("job.err.canceled")));
    }
    // 2) 收件人私钥通道（wrapped / hybrid）：口令框此时作为私钥保护口令
    if can_key {
        if let Some(kp) = key_path {
            let attempt: Result<(u64, u64, [u8; 32])> = (|| {
                let sk = load_container_secret(kp, pass)?;
                let cr = ContainerReader::open(BufReader::new(File::open(input)?))?;
                let dec = unlock_with_secret(cr, &sk)?;
                decrypt_attempt(&dest, &header, dec, cancel, cb)
            })();
            match attempt {
                Ok((n, chunks, hash)) => return Ok(decrypt_summary(input, &dest, n, chunks, &hash, &header)),
                Err(e) => {
                    if e.code == Code::Cancel {
                        return Err(e);
                    }
                    last_err = Some(e);
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| AppError::new(Code::Usage, ts("job.err.dec_bad_credential"))))
}

pub fn container_inspect(input: &Path) -> Result<String> {
    let info = inspect_path(input)?;
    let h = &info.header;
    let mut s = String::new();
    s.push_str(&t("job.inspect.file", &[("path", &input.display().to_string()), ("size", &human_bytes(info.file_size))]));
    s.push_str(&t("job.inspect.version", &[("ver", &h.version.to_string()), ("magic", &h.alg)]));
    s.push_str(&t("job.inspect.key_mode", &[
        ("mode", &h.key_mode),
        ("suffix", &h.kdf.as_ref().map(|k| t("job.inspect.kdf_suffix", &[("kdf", &k.describe().to_string())])).unwrap_or_default()),
    ]));
    for (i, r) in h.recipients.iter().enumerate() {
        s.push_str(&t("job.inspect.recip", &[("i", &i.to_string()), ("fp_or_key", &r.alg), ("fp", &r.fp)]));
    }
    s.push_str(&t("job.inspect.chunk", &[
        ("chunk", &human_bytes(h.chunk_size as u64)),
        ("n", &info.footer.as_ref().map(|f| f.chunk_count).unwrap_or(0).to_string()),
    ]));
    s.push_str(&t("job.inspect.compress", &[("c", &h.compression)]));
    s.push_str(&t("job.inspect.orig_name", &[("name", info.name.as_deref().unwrap_or(ts("job.word.none_paren")))]));
    s.push_str(&t("job.inspect.orig_size", &[
        ("size", &h.orig_size.map(human_bytes).unwrap_or_else(|| ts("job.word.unknown").to_string())),
    ]));
    s.push_str(&t("job.inspect.created", &[("t", &format_rfc3339(h.created))]));
    if let Some(f) = &info.footer {
        s.push_str(&t("job.inspect.content_hash", &[("hash", &f.content_hash)]));
        s.push_str(&t("job.inspect.stream_size", &[("size", &human_bytes(f.stream_size))]));
    } else {
        s.push_str(ts("job.inspect.no_footer"));
    }
    Ok(s)
}

pub fn container_check(input: &Path, passphrase: Option<&str>, cancel: &CancelToken, cb: &mut dyn FnMut(Progress)) -> Result<String> {
    input_meta(input)?;
    structural_check(input)?;
    let Some(pw) = nonempty(passphrase) else {
        return Ok(t("job.check.struct_only", &[("path", &input.display().to_string())]));
    };
    let cr = ContainerReader::open(BufReader::new(File::open(input)?))?;
    let header = cr.header().clone();
    if header.key_mode == "wrapped" {
        return Ok(t("job.check.struct_pubkey", &[("path", &input.display().to_string())]));
    }
    let mut dec = cr.unlock_passphrase(pw.as_bytes())?;
    let mut sink = std::io::sink();
    let n = decrypt_to_writer(&mut dec, &header.compression, &mut sink, cancel, header.orig_size, cb)?;
    let stats = dec.finish()?;
    Ok(t("job.check.full_ok", &[
        ("path", &input.display().to_string()),
        ("alg", &header.alg),
        ("n", &stats.chunk_count.to_string()),
        ("plain", &human_bytes(n)),
        ("hash", &hex_encode(&stats.footer.content_hash)),
    ]))
}

// ---------------------------------------------------------------------------
// 哈希 / Merkle
// ---------------------------------------------------------------------------

pub fn sha256_file(input: &Path, cancel: &CancelToken, cb: &mut dyn FnMut(Progress)) -> Result<String> {
    let meta = input_meta(input)?;
    let mut f = File::open(input)?;
    let (hex, size) = sha256_reader(&mut f, cancel, "sha256", Some(meta.len()), cb)?;
    Ok(t("job.hash_done", &[("path", &input.display().to_string()), ("hash", &hex), ("size", &human_bytes(size))]))
}

pub fn merkle_file(input: &Path, leaf_size: usize, witness: Option<u64>, cancel: &CancelToken, cb: &mut dyn FnMut(Progress)) -> Result<MerkleDigest> {
    let meta = input_meta(input)?;
    let mut f = File::open(input)?;
    merkle_reader(&mut f, leaf_size, witness, cancel, "merkle", Some(meta.len()), cb)
}

pub fn merkle_summary(input: &Path, d: &MerkleDigest) -> String {
    let mut s = t("job.merkle_done", &[
        ("path", &input.display().to_string()),
        ("root", &d.root),
        ("alg", &d.alg),
        ("leaf", &human_bytes(d.leaf_size)),
        ("leaves", &d.leaves.to_string()),
        ("size", &human_bytes(d.size)),
    ]);
    if let Some(p) = &d.proof {
        s.push_str(&t("job.merkle_proof", &[("index", &p.index.to_string()), ("leaves", &p.leaves.to_string()), ("steps", &p.steps.len().to_string())]));
        for (i, st) in p.steps.iter().enumerate() {
            s.push_str(&format!("\n  [{i}] {} {}", if st.sibling_is_left { ts("job.word.left") } else { ts("job.word.right") }, st.sibling));
        }
    }
    s
}

// ---------------------------------------------------------------------------
// OpenPGP
// ---------------------------------------------------------------------------

fn is_secret_armor(t: &str) -> bool {
    t.contains("PRIVATE KEY BLOCK") || t.contains("SECRET KEY BLOCK")
}

fn load_secret_key(path: &Path, pw: Option<&str>) -> Result<PgpKey> {
    let text = read_key_text(path)?;
    if !is_secret_armor(&text) {
        return Err(AppError::new(Code::Usage, t("job.err.not_pgp_sec", &[("path", &path.display().to_string())])));
    }
    let pw = nonempty(pw).map(|p| p.as_bytes());
    let mut key = parse_secret_key_text(&text, pw).map_err(|e| AppError::new(e.code, t("job.err.parse_sec", &[("path", &path.display().to_string()), ("e", &e.msg)])))?;
    if key.is_locked() {
        let p = pw.ok_or_else(|| AppError::new(Code::Key, t("job.err.sec_locked", &[("path", &path.display().to_string())])))?;
        key.unlock(p)?;
    }
    Ok(key)
}

pub fn pgp_keygen(uid: &str, bits: usize, passphrase: Option<&str>, out_pub: &Path, out_sec: &Path) -> Result<String> {
    let uid = uid.trim();
    if uid.is_empty() {
        return Err(AppError::new(Code::Usage, ts("job.err.uid_empty")));
    }
    let pass = nonempty(passphrase).map(|p| p.to_string());
    let key = generate_rsa_key(&KeyGenOptions { user_id: uid.to_string(), bits, passphrase: pass.clone(), created: 0 })?;
    let sec = key.armor_secret.clone().ok_or_else(|| AppError::new(Code::Internal, ts("job.err.no_sec_export")))?;
    let mut pub_text = key.armor_public.clone();
    if !pub_text.ends_with('\n') {
        pub_text.push('\n');
    }
    let mut sec_text = sec;
    if !sec_text.ends_with('\n') {
        sec_text.push('\n');
    }
    write_atomic(out_pub, pub_text.as_bytes(), false)?;
    write_atomic(out_sec, sec_text.as_bytes(), false)?;
    Ok(t("job.keygen_rsa_done", &[
        ("bits", &bits.to_string()),
        ("fp", &key.fingerprint_hex()),
        ("kid", &key.key_id_hex()),
        ("uid", &key.primary_uid()),
        ("pub", &out_pub.display().to_string()),
        ("sec", &out_sec.display().to_string()),
        ("prot", if pass.is_some() { ts("job.word.pass_protected") } else { ts("job.word.unprotected") }),
    ]))
}

/// 生成 ECDH P-256（容器收件人用）密钥对：PEM 公钥 + PKCS#8 PEM 私钥。
pub fn p256_keygen(out_pub: &Path, out_sec: &Path) -> Result<String> {
    let (pub_pem, sec_pem) = asym::generate_p256_keypair_pem()?;
    let fp = {
        let k = asym::parse_public_key_any(&pub_pem)?;
        k.fingerprint()?
    };
    write_atomic(out_pub, pub_pem.as_bytes(), false)?;
    write_atomic(out_sec, sec_pem.as_bytes(), false)?;
    Ok(t("job.keygen_p256_done", &[
        ("fp", &fp),
        ("pub", &out_pub.display().to_string()),
        ("sec", &out_sec.display().to_string()),
    ]))
}

pub fn pgp_inspect(key_path: &Path, passphrase: Option<&str>) -> Result<String> {
    let text = read_key_text(key_path)?;
    let pw = nonempty(passphrase).map(|p| p.as_bytes());
    let is_secret = is_secret_armor(&text);
    // PEM 公钥 / 私钥（容器收件人用的 RSA / P-256）也走这里
    if !is_secret && !text.contains("BEGIN PGP PUBLIC KEY") {
        if let Ok(wk) = asym::parse_public_key_any(&text) {
            return Ok(t("job.ki.pem_pub", &[
                ("alg", asym::alg_label(wk.alg())),
                ("fp", &wk.fingerprint()?),
                ("path", &key_path.display().to_string()),
            ]));
        }
        if let Ok(sk) = asym::parse_secret_key_any(&text, pw) {
            return Ok(t("job.ki.pem_sec", &[
                ("alg", asym::alg_label(sk.alg())),
                ("fp", &sk.fingerprint()?),
                ("path", &key_path.display().to_string()),
            ]));
        }
        return Err(AppError::new(Code::Usage, ts("job.err.unrecognized_key")));
    }
    let key = if is_secret { parse_secret_key_text_lenient(&text, pw)? } else { parse_public_key_text(&text)? };
    let mut s = String::new();
    s.push_str(&t("job.ki.pgp_head", &[("fp", &key.fingerprint_hex()), ("kid", &key.key_id_hex()), ("uid", &key.user_ids.join("; "))]));
    s.push_str(&t("job.ki.pgp_flags", &[("flags", &format!("{:02x}", key.flags)), ("revoked", if key.revoked { ts("job.word.yes") } else { ts("job.word.no") })]));
    s.push_str(&t("job.ki.sec_line", &[("state", match (key.secret.is_some(), key.is_locked()) {
        (false, _) => ts("job.word.no_pub"),
        (true, true) => ts("job.word.locked"),
        (true, false) => ts("job.word.unlocked"),
    })]));
    for (i, sub) in key.subkeys.iter().enumerate() {
        s.push_str(&t("job.ki.subkey", &[
            ("i", &i.to_string()),
            ("desc", &sub.key.key_id_hex()),
            ("flags", &format!("{:02x}", sub.flags)),
            ("enc", &sub.key.can_encrypt().to_string()),
            ("sign", &sub.key.can_sign().to_string()),
            ("bind", &sub.binding_valid.to_string()),
            ("rev", &sub.revoked.to_string()),
            ("sec", &sub.secret.is_some().to_string()),
        ]));
    }
    if !is_secret {
        s.push_str(ts("job.word.pub_only"));
    }
    Ok(s)
}

pub fn pgp_cipher_label(alg: u8) -> &'static str {
    match alg {
        7 => "AES-128",
        8 => "AES-192",
        9 => "AES-256",
        _ => ts("job.word.unknown_alg"),
    }
}

pub struct PgpEncryptReq {
    pub input: PathBuf,
    pub output: PathBuf,
    pub to: Vec<PathBuf>,
    pub passphrase: Option<String>,
    pub armor: bool,
    pub compress: bool,
    /// 7 = AES-128，8 = AES-192，9 = AES-256（RFC 4880 对称算法编号）
    pub cipher_alg: u8,
}

pub fn pgp_encrypt(req: PgpEncryptReq, cancel: &CancelToken, cb: &mut dyn FnMut(Progress)) -> Result<String> {
    input_meta(&req.input)?;
    let mut recipients: Vec<PgpKey> = Vec::new();
    for kp in &req.to {
        let text = read_key_text(kp)?;
        let k = parse_public_key_text(&text).map_err(|e| AppError::new(e.code, t("job.err.parse_pub", &[("path", &kp.display().to_string()), ("e", &e.msg)])))?;
        if k.revoked {
            return Err(AppError::new(Code::Trust, t("job.err.revoked", &[("path", &kp.display().to_string())])));
        }
        if k.encryption_key().is_none() {
            return Err(AppError::new(Code::Key, t("job.err.no_enc_component", &[("path", &kp.display().to_string())])));
        }
        recipients.push(k);
    }
    let pw = req.passphrase.clone().filter(|p| !p.is_empty());
    if recipients.is_empty() && pw.is_none() {
        return Err(AppError::new(Code::Usage, ts("job.err.pgp_need_credential")));
    }
    let filename = req.input.file_name().map(|n| n.to_string_lossy().to_string());
    let opts = PgpEncryptOptions { armor: req.armor, compress: req.compress, filename, timestamp: 0, cipher_alg: req.cipher_alg };
    let dest = files::unique_path(&req.output);
    let mut fin = File::open(&req.input)?;
    let mut out = OutFile::create(&dest, false)?;
    let mode = if recipients.is_empty() {
        encrypt_symmetric(&mut fin, pw.as_ref().expect("已保证有口令").as_bytes(), &opts, cancel, cb, out.file_mut())?;
        t("job.pgp.sym_desc", &[("alg", pgp_cipher_label(req.cipher_alg))])
    } else {
        let refs: Vec<&PgpKey> = recipients.iter().collect();
        let r = encrypt_to_keys(&mut fin, &refs, &opts, cancel, cb, out.file_mut())?;
        t("job.pgp.pub_desc", &[("n", &r.recipients.len().to_string()), ("keyid", &r.recipients.join(", ")), ("alg", pgp_cipher_label(req.cipher_alg))])
    };
    out.commit()?;
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    Ok(t("job.pgp.enc_done", &[
        ("input", &req.input.display().to_string()),
        ("output", &dest.display().to_string()),
        ("mode", &mode),
        ("alg", &human_bytes(size)),
        ("armor", if req.armor { ts("job.word.on") } else { ts("job.word.off") }),
        ("compress", if req.compress { "ZIP" } else { ts("job.word.off") }),
    ]))
}

pub fn default_pgp_output(input: &Path) -> PathBuf {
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

pub fn pgp_decrypt(
    input: &Path,
    output: Option<&Path>,
    keys: &[PathBuf],
    passphrase: Option<&str>,
    cancel: &CancelToken,
    cb: &mut dyn FnMut(Progress),
) -> Result<String> {
    input_meta(input)?;
    let pw = nonempty(passphrase);
    let mut loaded: Vec<PgpKey> = Vec::new();
    for kp in keys {
        loaded.push(load_secret_key(kp, pw)?);
    }
    if loaded.is_empty() && pw.is_none() {
        return Err(AppError::new(Code::Usage, ts("job.err.pgp_dec_need")));
    }
    let mut dest = files::unique_path(&match output {
        Some(o) => o.to_path_buf(),
        None => default_pgp_output(input),
    });
    let mut fin = File::open(input)?;
    let mut out = OutFile::create(&dest, false)?;
    let refs: Vec<&PgpKey> = loaded.iter().collect();
    let outcome = decrypt_message(&mut fin, &refs, pw.map(|p| p.as_bytes()), cancel, cb, out.file_mut())?;
    out.commit()?;
    if output.is_none() {
        if let Some(fname) = outcome.filename.as_deref().and_then(sanitize_file_name) {
            // 以报文内嵌原始文件名落盘；已占用则加序号。刚写的 `dest` 不算占用，避免同名时跳号成 (2)
            let cand = files::unique_path_avoiding(&dest.with_file_name(&fname), Some(&dest));
            if cand != dest && !cand.exists() && std::fs::rename(&dest, &cand).is_ok() {
                dest = cand;
            }
        }
    }
    Ok(t("job.pgp.dec_done", &[
        ("input", &input.display().to_string()),
        ("output", &dest.display().to_string()),
        ("detail", &human_bytes(outcome.bytes_written)),
        ("mode", if outcome.via.is_empty() { "unknown" } else { outcome.via.as_str() }),
        ("alg", pgp_cipher_label(outcome.cipher_alg)),
        ("fmt", &outcome.format.to_string()),
        ("mdc", if outcome.mdc_ok { ts("job.word.mdc_ok") } else { ts("job.word.mdc_unchecked") }),
    ]))
}

pub fn pgp_sign(
    input: &Path,
    output: &Path,
    key_path: &Path,
    passphrase: Option<&str>,
    armor: bool,
    cancel: &CancelToken,
    cb: &mut dyn FnMut(Progress),
) -> Result<String> {
    input_meta(input)?;
    let key = load_secret_key(key_path, passphrase)?;
    if key.signing_key().is_none() {
        return Err(AppError::new(Code::Key, t("job.err.no_sign_component", &[("path", &key_path.display().to_string())])));
    }
    let opts = SignOptions { armor, timestamp: 0, hash_alg: 8 };
    let mut fin = File::open(input)?;
    let sig = sign_detached(&mut fin, &key, &opts, cancel, cb)?;
    let dest = files::unique_path(output);
    write_atomic(&dest, &sig, false)?;
    Ok(t("job.sign_done", &[
        ("path", &dest.display().to_string()),
        ("bytes", &sig.len().to_string()),
        ("signer", &key.primary_uid()),
        ("keyid", &key.key_id_hex()),
    ]))
}

pub fn pgp_verify(input: &Path, sig_path: &Path, key_path: &Path) -> Result<String> {
    input_meta(input)?;
    let sig = std::fs::read(sig_path).map_err(|e| AppError::new(Code::Io, t("job.err.read_sig", &[("path", &sig_path.display().to_string()), ("e", &e.to_string())])))?;
    let text = read_key_text(key_path)?;
    let key = parse_public_key_text(&text)?;
    let cancel = CancelToken::new();
    let mut fin = File::open(input)?;
    let mut cb = |_p: Progress| {};
    let o = verify_detached(&mut fin, &sig, &key, &cancel, &mut cb)?;
    Ok(t("job.verify_ok", &[
        ("uid", &o.signer_uid),
        ("fp", &o.signer_fp),
        ("kid", &o.key_id),
        ("hash", &o.hash_alg),
        ("time", &o.created.map(|t| format_rfc3339(t as u64)).unwrap_or_else(|| ts("job.word.not_recorded").to_string())),
    ]))
}

// ---------------------------------------------------------------------------
// 审计（供 UI 线程同步调用；日志很小）
// ---------------------------------------------------------------------------

pub fn audit_append(path: &Path, event: &str, actor: &str, details: serde_json::Value) -> Result<String> {
    let mut log = AuditLog::open(path)?;
    let e = log.append(event, Some(actor), details)?.clone();
    Ok(t("job.audit_appended", &[("seq", &e.seq.to_string()), ("event", &e.event), ("hash", &e.hash[..12.min(e.hash.len())].to_string())]))
}

pub fn audit_verify(path: &Path) -> Result<String> {
    // verify_file 流式校验并直接返回 (条数, 链头)，不再二次 open 整个文件（M-02）
    let (n, head) = AuditLog::verify_file(path)?;
    Ok(t("job.audit_verified", &[("n", &n.to_string()), ("head", &head)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn sandbox(tag: &str) -> PathBuf {
        let base = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".to_string());
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(base).join("desktop-it").join(format!("{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn data(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(len);
        out
    }

    fn sym_req(input: &Path, output: &Path, pass: &str, kdf: &str, alg: &str, compress: bool) -> EncryptReq {
        EncryptReq {
            input: input.to_path_buf(),
            output: output.to_path_buf(),
            mode: EncReqMode::Passphrase { passphrase: pass.into(), kdf: kdf.into() },
            alg: alg.into(),
            compress,
            chunk_size: Some(65536),
        }
    }

    /// 安全回归（M-01）：独占创建拒绝已存在路径（文件/目录/链接占位）且不截断既有内容；
    /// 临时名随机唯一；commit 原子替换；失败/未提交不残留 tmp。
    #[test]
    fn out_file_exclusive_tmp_atomic_commit_and_cleanup() {
        let dir = sandbox("outfile");
        // 1) 已存在的普通文件被占位：报错且内容不动（旧实现会截断它）
        let occupied = dir.join("occupied.tmp");
        std::fs::write(&occupied, b"sentinel").unwrap();
        let err = open_tmp_exclusive(&occupied).unwrap_err();
        assert_eq!(err.code, Code::Io);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"sentinel");
        // 2) 目录占位同样拒绝
        let as_dir = dir.join("dir.tmp");
        std::fs::create_dir(&as_dir).unwrap();
        assert!(open_tmp_exclusive(&as_dir).is_err());
        // 3) 符号链接占位（无权限创建链接则跳过）：必须拒绝且受害者不被写
        let victim = dir.join("victim.bin");
        std::fs::write(&victim, b"victim-sentinel").unwrap();
        let link = dir.join("link.tmp");
        #[cfg(windows)]
        let link_res = std::os::windows::fs::symlink_file(&victim, &link);
        #[cfg(unix)]
        let link_res = std::os::unix::fs::symlink(&victim, &link);
        if link_res.is_ok() {
            assert!(open_tmp_exclusive(&link).is_err());
            assert_eq!(std::fs::read(&victim).unwrap(), b"victim-sentinel");
            let _ = std::fs::remove_file(&link);
        }
        // 4) 同进程同目标两个 OutFile：tmp 必须不同（旧实现仅 PID 会碰撞）
        let dest = dir.join("out.bin");
        let a = OutFile::create(&dest, false).unwrap();
        let b = OutFile::create(&dest, false).unwrap();
        assert_ne!(a.tmp, b.tmp);
        let b_tmp = b.tmp.clone();
        drop(b); // 未提交 → Drop 清理
        assert!(!b_tmp.exists() && !dest.exists());
        let mut a = a;
        a.file_mut().write_all(b"payload-A").unwrap();
        let a_tmp = a.tmp.clone();
        a.commit().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload-A");
        assert!(!a_tmp.exists());
        // force=false 不覆盖
        let no_force = match OutFile::create(&dest, false) {
            Err(e) => e,
            Ok(_) => panic!("force=false 且目标已存在时必须拒绝"),
        };
        assert_eq!(no_force.code, Code::Usage);
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload-A");
        // force=true 原子替换
        write_atomic(&dest, b"payload-B-longer", true).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload-B-longer");
        // commit 失败：目标被换成目录 → rename 必败，目录内容保留，tmp 清理
        let dest2 = dir.join("out2.bin");
        let mut e = OutFile::create(&dest2, false).unwrap();
        e.file_mut().write_all(b"payload-C").unwrap();
        std::fs::create_dir(&dest2).unwrap();
        std::fs::write(dest2.join("inner.txt"), b"inner").unwrap();
        assert!(e.commit().is_err());
        assert!(dest2.is_dir() && dest2.join("inner.txt").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("lfem-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "任何路径都不得残留临时文件");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 安全回归（M-01）：并发写同一目标不得产生半截/混合文件。
    #[test]
    fn out_file_concurrent_commit_never_yields_partial_file() {
        let dir = sandbox("outfile-conc");
        let dest = dir.join("shared.bin");
        const LEN: usize = 64 * 1024;
        std::thread::scope(|s| {
            for fill in 0u8..8 {
                let dest = &dest;
                s.spawn(move || {
                    let payload = vec![fill; LEN];
                    for _ in 0..5 {
                        write_atomic(dest, &payload, true).unwrap();
                    }
                });
            }
        });
        let got = std::fs::read(&dest).unwrap();
        assert_eq!(got.len(), LEN);
        assert!(got.iter().all(|&b| b == got[0]), "内容必须恰好是某一份完整 payload");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("lfem-tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn container_jobs_roundtrip_tamper_unique_names_and_merkle() {
        let dir = sandbox("container");
        let plain = data(200_000, 5);
        let src = dir.join("in.bin");
        std::fs::write(&src, &plain).unwrap();
        let out = dir.join("in.bin.lfem");
        let cancel = CancelToken::new();
        let mut noop = |_p: Progress| {};

        // 加密（fast KDF、压缩、小分块覆盖多块）
        let req = sym_req(&src, &out, "ui-pass", "fast", "aes-256-gcm", true);
        let msg = container_encrypt(req, &cancel, &mut noop).unwrap();
        assert!(msg.contains("已加密") && msg.contains("aes-256-gcm") && msg.contains("deflate"), "{msg}");

        // 再次加密到同一路径：不覆盖，输出自动加序号 in.bin (1).lfem
        let req = sym_req(&src, &out, "ui-pass", "fast", "aes-256-gcm", false);
        let msg = container_encrypt(req, &cancel, &mut noop).unwrap();
        let out1 = dir.join("in.bin (1).lfem");
        assert_eq!(files::parse_output_path(&msg), Some(out1.clone()), "{msg}");
        assert!(out1.exists() && out.exists(), "两份容器都应保留");

        // inspect / 结构校验
        let info = container_inspect(&out).unwrap();
        assert!(info.contains("aes-256-gcm") && info.contains("deflate") && info.contains("in.bin"), "{info}");
        let chk = container_check(&out, None, &cancel, &mut noop).unwrap();
        assert!(chk.contains("未填口令"), "{chk}");
        let chk = container_check(&out, Some("ui-pass"), &cancel, &mut noop).unwrap();
        assert!(chk.contains("校验通过") && chk.contains("认证通过"), "{chk}");

        // 自动解密到默认输出名（去掉 .lfem）；先移走原明文，模拟“只有容器”的场景
        std::fs::remove_file(&src).unwrap();
        let msg = decrypt_auto(&out, Some("ui-pass"), None, &cancel, &mut noop).unwrap();
        assert_eq!(files::parse_output_path(&msg), Some(dir.join("in.bin")), "{msg}");
        assert_eq!(std::fs::read(dir.join("in.bin")).unwrap(), plain);
        // 目标已存在：自动编号 in (1).bin，不覆盖也不报错
        let msg = decrypt_auto(&out, Some("ui-pass"), None, &cancel, &mut noop).unwrap();
        assert_eq!(files::parse_output_path(&msg), Some(dir.join("in (1).bin")), "{msg}");
        assert_eq!(std::fs::read(dir.join("in (1).bin")).unwrap(), plain);
        // 原文件大小/内容不被破坏
        assert_eq!(std::fs::read(dir.join("in.bin")).unwrap(), plain);

        // 错误口令：E_CRYPTO/E_KEY，且不产生输出
        let err = decrypt_auto(&out, Some("wrong"), None, &cancel, &mut noop).unwrap_err();
        assert!(matches!(err.code, Code::Crypto | Code::Key), "{}", err.code.as_str());
        assert!(!dir.join("in (2).bin").exists());
        // 口令模式不提供口令：Usage
        let err = decrypt_auto(&out, None, None, &cancel, &mut noop).unwrap_err();
        assert_eq!(err.code, Code::Usage);
        // 临时文件也要清理干净
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("lfem-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "失败后不应残留临时文件");

        // 篡改密文：结构/认证失败，不产生输出
        let mut ct = std::fs::read(&out).unwrap();
        let mid = ct.len() / 2;
        ct[mid] ^= 0x33;
        let bad = dir.join("tampered.lfem");
        std::fs::write(&bad, &ct).unwrap();
        assert!(decrypt_auto(&bad, Some("ui-pass"), None, &cancel, &mut noop).is_err());
        assert!(!dir.join("tampered.bin").exists());

        // SHA-256 与 Merkle 证明
        let h = sha256_file(&dir.join("in.bin"), &cancel, &mut noop).unwrap();
        assert!(h.contains("SHA-256") && h.contains(" = "));
        let d = merkle_file(&dir.join("in.bin"), 65536, Some(1), &cancel, &mut noop).unwrap();
        assert_eq!(d.leaves, 4);
        assert_eq!(d.proof.as_ref().unwrap().index, 1);
        let s = merkle_summary(&dir.join("in.bin"), &d);
        assert!(s.contains("包含证明") && s.contains("Merkle 根"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn container_algorithms_sym_asym_hybrid_roundtrip() {
        let dir = sandbox("alg");
        let plain = data(90_000, 21);
        let src = dir.join("doc.bin");
        std::fs::write(&src, &plain).unwrap();
        let cancel = CancelToken::new();
        let mut noop = |_p: Progress| {};

        // 1) AES-128 + AES-192 对称
        for alg in ["aes-128-gcm", "aes-192-gcm"] {
            let out = dir.join(format!("doc-{alg}.lfem"));
            let msg = container_encrypt(sym_req(&src, &out, "pw", "fast", alg, true), &cancel, &mut noop).unwrap();
            assert!(msg.contains(alg), "{msg}");
            let info = container_inspect(&out).unwrap();
            assert!(info.contains(alg), "{info}");
            let msg = decrypt_auto(&out, Some("pw"), None, &cancel, &mut noop).unwrap();
            let got = files::parse_output_path(&msg).unwrap();
            assert_eq!(std::fs::read(&got).unwrap(), plain, "{alg}");
            let _ = std::fs::remove_file(&got);
        }

        // 2) 非对称：RSA-OAEP（OpenPGP RSA 密钥）+ ECDH-P256（PEM 密钥）
        let rsa_pub = dir.join("rsa.pub.asc");
        let rsa_sec = dir.join("rsa.sec.asc");
        pgp_keygen("容器测试 <c@example.test>", 2048, Some("kpw"), &rsa_pub, &rsa_sec).unwrap();
        let rsa_text = std::fs::read_to_string(&rsa_pub).unwrap();
        let rsa_key = asym::parse_public_key_any(&rsa_text).unwrap();

        let p256_pub = dir.join("p256.pub.pem");
        let p256_sec = dir.join("p256.sec.pem");
        let kgen = p256_keygen(&p256_pub, &p256_sec).unwrap();
        assert!(kgen.contains("ECDH-P256"), "{kgen}");
        let p256_text = std::fs::read_to_string(&p256_pub).unwrap();
        let p256_key = asym::parse_public_key_any(&p256_text).unwrap();

        // 同一容器发给两个不同算法的收件人（RSA + ECDH）
        let out = dir.join("doc.multi.lfem");
        let req = EncryptReq {
            input: src.clone(),
            output: out.clone(),
            mode: EncReqMode::Recipients(vec![rsa_key.clone(), p256_key.clone()]),
            alg: "aes-128-gcm".into(),
            compress: false,
            chunk_size: Some(4096),
        };
        let msg = container_encrypt(req, &cancel, &mut noop).unwrap();
        assert!(msg.contains("rsa-oaep-sha256") && msg.contains("ecdh-p256-hkdf-sha256"), "{msg}");
        assert!(container_inspect(&out).unwrap().contains("ecdh-p256-hkdf-sha256"));
        // 用 RSA 私钥解（pass 同时是私钥保护口令）
        let msg = decrypt_auto(&out, Some("kpw"), Some(&rsa_sec), &cancel, &mut noop).unwrap();
        assert_eq!(std::fs::read(files::parse_output_path(&msg).unwrap()).unwrap(), plain);
        // 用 P-256 私钥解（无口令）
        let msg = decrypt_auto(&out, None, Some(&p256_sec), &cancel, &mut noop).unwrap();
        let got = files::parse_output_path(&msg).unwrap();
        assert_eq!(std::fs::read(&got).unwrap(), plain);
        let _ = std::fs::remove_file(&got);
        // 不给私钥 → Usage
        assert_eq!(decrypt_auto(&out, None, None, &cancel, &mut noop).unwrap_err().code, Code::Usage);

        // 3) 混合：口令 + ECDH 收件人；口令能解、私钥也能解
        let hyb = dir.join("doc.hybrid.lfem");
        let req = EncryptReq {
            input: src.clone(),
            output: hyb.clone(),
            mode: EncReqMode::Hybrid { passphrase: "hpw".into(), kdf: "fast".into(), recipients: vec![p256_key] },
            alg: "aes-192-gcm".into(),
            compress: true,
            chunk_size: None,
        };
        let msg = container_encrypt(req, &cancel, &mut noop).unwrap();
        assert!(msg.contains("混合"), "{msg}");
        let info = container_inspect(&hyb).unwrap();
        assert!(info.contains("hybrid") && info.contains("ecdh-p256-hkdf-sha256"), "{info}");
        // 口令解
        let msg = decrypt_auto(&hyb, Some("hpw"), None, &cancel, &mut noop).unwrap();
        let got = files::parse_output_path(&msg).unwrap();
        assert_eq!(std::fs::read(&got).unwrap(), plain);
        let _ = std::fs::remove_file(&got);
        // 私钥解（口令留空）
        let msg = decrypt_auto(&hyb, None, Some(&p256_sec), &cancel, &mut noop).unwrap();
        let got = files::parse_output_path(&msg).unwrap();
        assert_eq!(std::fs::read(&got).unwrap(), plain);
        let _ = std::fs::remove_file(&got);
        // 口令错且无私钥 → 失败且不产生输出
        assert!(decrypt_auto(&hyb, Some("bad"), None, &cancel, &mut noop).is_err());
        // 口令错但有私钥 → 仍可用私钥解出
        let msg = decrypt_auto(&hyb, Some("bad"), Some(&p256_sec), &cancel, &mut noop).unwrap();
        let got = files::parse_output_path(&msg).unwrap();
        assert_eq!(std::fs::read(&got).unwrap(), plain);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pgp_jobs_and_audit_chain() {
        let dir = sandbox("pgp");
        let plain = data(70_000, 11);
        let src = dir.join("note.bin");
        std::fs::write(&src, &plain).unwrap();
        let pubk = dir.join("k.pub.asc");
        let seck = dir.join("k.sec.asc");
        let cancel = CancelToken::new();
        let mut noop = |_p: Progress| {};

        // 生成密钥对（口令保护私钥）
        let m = pgp_keygen("桌面端测试 <desk@example.test>", 2048, Some("kpw"), &pubk, &seck).unwrap();
        assert!(m.contains("已生成 2048 位 RSA OpenPGP 密钥") && m.contains("指纹"), "{m}");
        // 不覆盖已有密钥
        assert_eq!(pgp_keygen("x <x@y>", 2048, None, &pubk, &seck).unwrap_err().code, Code::Usage);

        // 查看：公钥无锁；私钥无口令显示加锁、带口令显示解锁
        let i1 = pgp_inspect(&pubk, None).unwrap();
        assert!(i1.contains("无（公钥）"), "{i1}");
        let i2 = pgp_inspect(&seck, None).unwrap();
        assert!(i2.contains("已加锁"), "{i2}");
        let i3 = pgp_inspect(&seck, Some("kpw")).unwrap();
        assert!(i3.contains("已解锁"), "{i3}");

        // 公钥加密（AES-192 对称算法）→ 自动识别解密
        let enc = dir.join("note.bin.asc");
        let req = PgpEncryptReq { input: src.clone(), output: enc.clone(), to: vec![pubk.clone()], passphrase: None, armor: true, compress: true, cipher_alg: 8 };
        let m = pgp_encrypt(req, &cancel, &mut noop).unwrap();
        assert!(m.contains("公钥加密，收件人 1 个") && m.contains("AES-192"), "{m}");
        let msg = decrypt_auto(&enc, Some("kpw"), Some(&seck), &cancel, &mut noop).unwrap();
        assert_eq!(std::fs::read(files::parse_output_path(&msg).unwrap()).unwrap(), plain);

        // 私钥口令错误 → E_KEY；不产生输出
        let err = pgp_decrypt(&enc, Some(&dir.join("x.out")), &[seck.clone()], Some("bad"), &cancel, &mut noop).unwrap_err();
        assert_eq!(err.code, Code::Key);
        assert!(!dir.join("x.out").exists());

        // 对称加密（AES-256）→ 口令解密；同一路径再加密自动编号 → 不覆盖
        let sym = dir.join("note.sym.pgp");
        let req = PgpEncryptReq { input: src.clone(), output: sym.clone(), to: Vec::new(), passphrase: Some("spw".into()), armor: false, compress: false, cipher_alg: 9 };
        pgp_encrypt(req, &cancel, &mut noop).unwrap();
        assert_ne!(std::fs::read(&sym).unwrap()[0], b'-');
        let msg = pgp_decrypt(&sym, Some(&dir.join("sym.out")), &[], Some("spw"), &cancel, &mut noop).unwrap();
        assert!(msg.contains("AES-256"), "{msg}");
        assert_eq!(std::fs::read(dir.join("sym.out")).unwrap(), plain);
        assert!(pgp_decrypt(&sym, Some(&dir.join("sym.bad")), &[], Some("nope"), &cancel, &mut noop).is_err());
        let req = PgpEncryptReq { input: src.clone(), output: sym.clone(), to: Vec::new(), passphrase: Some("spw".into()), armor: false, compress: false, cipher_alg: 9 };
        let msg = pgp_encrypt(req, &cancel, &mut noop).unwrap();
        assert!(dir.join("note.sym (1).pgp").exists(), "{msg}");

        // 分离签名 + 验签；重复签名自动编号
        let sig = dir.join("note.sig.asc");
        let msg = pgp_sign(&src, &sig, &seck, Some("kpw"), true, &cancel, &mut noop).unwrap();
        assert!(msg.contains("已生成分离签名") && sig.exists(), "{msg}");
        let msg2 = pgp_sign(&src, &sig, &seck, Some("kpw"), true, &cancel, &mut noop).unwrap();
        assert!(dir.join("note.sig (1).asc").exists(), "签名输出重名应加序号: {msg2}");
        let v = pgp_verify(&src, &sig, &pubk).unwrap();
        assert!(v.contains("签名有效") && v.contains("SHA-256"), "{v}");
        let mut tampered = plain.clone();
        tampered[7] ^= 1;
        let bad = dir.join("bad.bin");
        std::fs::write(&bad, &tampered).unwrap();
        assert!(pgp_verify(&bad, &sig, &pubk).is_err());

        // PEM 密钥查看（容器收件人用的 P-256）
        let (pp, sp) = (dir.join("p.pem"), dir.join("s.pem"));
        p256_keygen(&pp, &sp).unwrap();
        let vi = pgp_inspect(&pp, None).unwrap();
        assert!(vi.contains("PEM 公钥") && vi.contains("ECDH-P256"), "{vi}");
        let vi = pgp_inspect(&sp, None).unwrap();
        assert!(vi.contains("PEM 私钥") && vi.contains("ECDH-P256"), "{vi}");

        // 审计链：追加 → 校验通过；改一条 / 删一条 → 校验失败
        let audit = dir.join("audit.jsonl");
        for i in 0..4 {
            audit_append(&audit, "test.event", "desktop-test", serde_json::json!({ "i": i })).unwrap();
        }
        let v = audit_verify(&audit).unwrap();
        assert!(v.contains("4 条记录"), "{v}");
        let original = std::fs::read_to_string(&audit).unwrap();
        let tampered = original.replacen("test.event", "test.evenX", 1);
        std::fs::write(&audit, tampered).unwrap();
        assert!(audit_verify(&audit).is_err());
        let lines: Vec<&str> = original.lines().collect();
        let mut dropped = lines.clone();
        dropped.remove(1);
        std::fs::write(&audit, dropped.join("\n") + "\n").unwrap();
        assert!(audit_verify(&audit).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 安全回归（H-01）：容器 header.name 不可信，默认解密输出不得逃出输入目录。
    #[test]
    fn default_decrypt_output_never_escapes_input_dir() {
        let input = Path::new("C:/data/in/payload.bin");
        let parent = Path::new("C:/data/in");
        // 相对穿越 / 绝对路径 / 混合分隔符 → 只取净化后的基名，仍在输入目录内
        for evil in [
            "..\\..\\evil.bat",
            "../../evil.bat",
            "C:\\Windows\\System32\\evil.dll",
            "C:/Windows/evil.dll",
            "\\\\server\\share\\evil.bin",
            "..\\..\\Startup\\x.bat",
        ] {
            let out = default_decrypt_output(input, Some(evil));
            assert_eq!(out.parent(), Some(parent), "evil={evil:?} out={out:?}");
            let name = out.file_name().unwrap().to_string_lossy().to_string();
            assert!(!name.contains("..") && !name.contains(['/', '\\']), "evil={evil:?} name={name:?}");
        }
        // 纯 ".." / 空 → 净化失败，落回 .dec 兜底
        for evil in ["..", ".", "   "] {
            let out = default_decrypt_output(input, Some(evil));
            assert_eq!(out, Path::new("C:/data/in/payload.bin.dec"), "evil={evil:?}");
        }
        // 控制字符被剔除后仍须留在输入目录内（sanitize 语义）
        let out = default_decrypt_output(input, Some("\u{0}\u{1b}[31m"));
        assert_eq!(out.parent(), Some(parent));
        assert_eq!(out, Path::new("C:/data/in/[31m"));
        // 正常名不受影响；.lfem 后缀优先级不变
        assert_eq!(default_decrypt_output(input, Some("报告.docx")), Path::new("C:/data/in/报告.docx"));
        assert_eq!(
            default_decrypt_output(Path::new("C:/data/in/a.txt.lfem"), Some("..\\..\\x")),
            Path::new("C:/data/in/a.txt")
        );
    }
    /// en-US 语言下的作业回环：结果 / 错误文案走英文词条，输出路径解析语言无关。
    /// （thread_local locale 按测试线程隔离，不影响其它用例的 zh-CN 断言。）
    #[test]
    fn english_locale_jobs_roundtrip_and_path_parsing() {
        use crate::i18n::Locale;
        crate::i18n::set_locale(Locale::EnUs);
        let dir = sandbox("en-locale");
        let plain = data(120_000, 23);
        let src = dir.join("doc.txt");
        std::fs::write(&src, &plain).unwrap();
        let out = dir.join("doc.txt.lfem");
        let cancel = CancelToken::new();
        let mut noop = |_p: Progress| {};

        // 加密：英文模板 + 自动编号路径可解析
        let req = sym_req(&src, &out, "en-pass", "fast", "aes-256-gcm", false);
        let msg = container_encrypt(req, &cancel, &mut noop).unwrap();
        assert!(msg.starts_with("Encrypted "), "{msg}");
        assert!(!msg.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "en 结果不得残留中文：{msg}");
        let msg2 = container_encrypt(sym_req(&src, &out, "en-pass", "fast", "aes-256-gcm", false), &cancel, &mut noop).unwrap();
        assert_eq!(files::parse_output_path(&msg2), Some(dir.join("doc.txt (1).lfem")), "{msg2}");

        // 解密：英文模板 + 内容一致
        std::fs::remove_file(&src).unwrap();
        let msg = decrypt_auto(&out, Some("en-pass"), None, &cancel, &mut noop).unwrap();
        assert!(msg.starts_with("Decrypted "), "{msg}");
        assert_eq!(files::parse_output_path(&msg), Some(dir.join("doc.txt")), "{msg}");
        assert_eq!(std::fs::read(dir.join("doc.txt")).unwrap(), plain);

        // 缺凭据：Usage 错误走英文词条（错误口令时 core 的逐块认证错误原样透传，属核心库文案，不在桌面词条范围）
        let e = decrypt_auto(&out, None, None, &cancel, &mut noop).unwrap_err();
        assert_eq!(e.code, Code::Usage);
        assert_eq!(e.msg, ts("job.err.dec_bad_credential"));

        // 分离签名 + 验签：英文前缀可被语言无关解析命中
        let pubk = dir.join("k.pub.asc");
        let seck = dir.join("k.sec.asc");
        pgp_keygen("En Test <en@example.test>", 2048, Some("kpw"), &pubk, &seck).unwrap();
        let sig = dir.join("doc.sig.asc");
        let msg = pgp_sign(&src, &sig, &seck, Some("kpw"), true, &cancel, &mut noop).unwrap();
        assert!(msg.starts_with("Detached signature written: "), "{msg}");
        assert_eq!(files::parse_output_path(&msg), Some(sig.clone()), "{msg}");
        let v = pgp_verify(&src, &sig, &pubk).unwrap();
        assert!(v.starts_with("Signature valid"), "{v}");

        // 切回 zh-CN 后，旧英文消息仍可解析（消息可能产自切换语言前的工作线程）
        crate::i18n::set_locale(Locale::ZhCn);
        assert_eq!(files::parse_output_path(&msg), Some(sig));
        let _ = std::fs::remove_dir_all(&dir);
    }

}
