//! OpenPGP 消息层：PKESK / SKESK / SEIPD(v1)+MDC、字面量、压缩、流式 Armor。
//!
//! 与 GnuPG 2.4 的互通由 `tests/pgp_gpg.rs` 实测覆盖（双向加密/解密、对称加密、分离签名）。

use super::armor::{dearmor_or_raw, is_armored, ArmorEncoder, ArmorReader};
use super::key::{sign_rsa_digest, verify_rsa_digest_with_policy, PgpKey, PublicKey};
use super::policy::PgpPolicy;
use super::wire::*;
use crate::crypto::{pgp_sym_key_len, Cfb128};
use crate::error::{AppError, Code, Result};
use crate::stream::{CancelToken, Progress, Tracker};
use crate::util::{ct_eq, now_unix, random_array};
use flate2::read::{DeflateDecoder, ZlibDecoder};
use flate2::write::DeflateEncoder;
use flate2::Compression;
use rsa::{BigUint, Pkcs1v15Encrypt, RsaPublicKey};
use sha1::{Digest, Sha1};
use std::io::{BufRead, BufReader, Cursor as IoCursor, Read, Write};

pub const SYM_AES128: u8 = 7;
pub const SYM_AES192: u8 = 8;
pub const SYM_AES256: u8 = 9;
pub const HASH_SHA256: u8 = 8;
/// L-13：SEIPD 快速前缀校验与 MDC 校验失败对外统一错误码/文案，避免「会话密钥错误 vs 数据篡改」区分 oracle
const DECRYPT_AUTH_FAIL_MSG: &str = "MDC 校验失败：消息被篡改或口令/密钥不匹配";

#[derive(Debug, Clone)]
pub struct EncryptOptions {
    pub armor: bool,
    pub compress: bool,
    pub filename: Option<String>,
    /// 0 表示当前时间
    pub timestamp: u32,
    /// SEIPD 对称算法（默认 AES-256 = 9）
    pub cipher_alg: u8,
}

impl Default for EncryptOptions {
    fn default() -> Self {
        EncryptOptions { armor: true, compress: true, filename: None, timestamp: 0, cipher_alg: SYM_AES256 }
    }
}

#[derive(Debug, Clone)]
pub struct PgpEncryptResult {
    pub recipients: Vec<String>,
    pub session_cipher: u8,
}

#[derive(Debug, Clone)]
pub struct DecryptOutcome {
    pub filename: Option<String>,
    pub format: char,
    pub bytes_written: u64,
    pub mdc_ok: bool,
    pub via: String,
    pub cipher_alg: u8,
}

// ---------------------------------------------------------------------------
// 明文层写入抽象
// ---------------------------------------------------------------------------

trait PlainSink {
    /// 明文（参与 MDC 哈希 + 被加密）
    fn write_plain(&mut self, data: &[u8]) -> Result<()>;
    /// 只加密、不参与哈希（MDC 摘要本体）
    fn write_raw(&mut self, data: &[u8]) -> Result<()>;
}

/// SEIPD 密文输出：新格式包 tag 18，部分长度分块（每块 1MiB），末段固定长度。
struct PartialCipherWriter<'a> {
    w: &'a mut dyn Write,
    tag: u8,
    chunk: usize,
    partial: u8,
    buf: Vec<u8>,
    header_written: bool,
}

impl<'a> PartialCipherWriter<'a> {
    fn new(w: &'a mut dyn Write, tag: u8, chunk: usize) -> Result<Self> {
        let partial = partial_octet(chunk)?;
        Ok(PartialCipherWriter { w, tag, chunk, partial, buf: Vec::with_capacity(chunk + 1), header_written: false })
    }

    fn write_bytes(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            let space = self.chunk + 1 - self.buf.len();
            let take = space.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == self.chunk + 1 {
                self.flush_partial()?;
            }
        }
        Ok(())
    }

    fn flush_partial(&mut self) -> Result<()> {
        if !self.header_written {
            self.w.write_all(&[0xC0 | self.tag, self.partial])?;
            self.header_written = true;
        } else {
            self.w.write_all(&[self.partial])?;
        }
        self.w.write_all(&self.buf[..self.chunk])?;
        self.buf.drain(..self.chunk);
        Ok(())
    }

    fn finish(self) -> Result<()> {
        if !self.header_written {
            self.w.write_all(&[0xC0 | self.tag])?;
        }
        let mut hdr = Vec::with_capacity(5);
        encode_len(self.buf.len() as u64, &mut hdr);
        self.w.write_all(&hdr)?;
        self.w.write_all(&self.buf)?;
        Ok(())
    }
}

/// 明文字节层的部分长度包写入器：用于字面量包与压缩包（tag 11 / 8）
struct PartialPacketWriter<'a> {
    sink: &'a mut dyn PlainSink,
    tag: u8,
    chunk: usize,
    partial: u8,
    buf: Vec<u8>,
    header_written: bool,
}

impl<'a> PartialPacketWriter<'a> {
    fn new(sink: &'a mut dyn PlainSink, tag: u8, chunk: usize) -> Result<Self> {
        let partial = partial_octet(chunk)?;
        Ok(PartialPacketWriter { sink, tag, chunk, partial, buf: Vec::with_capacity(chunk + 1), header_written: false })
    }

    fn write_bytes(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            let space = self.chunk + 1 - self.buf.len();
            let take = space.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == self.chunk + 1 {
                self.flush_partial()?;
            }
        }
        Ok(())
    }

    fn flush_partial(&mut self) -> Result<()> {
        if !self.header_written {
            self.sink.write_plain(&[0xC0 | self.tag, self.partial])?;
            self.header_written = true;
        } else {
            self.sink.write_plain(&[self.partial])?;
        }
        let data = self.buf[..self.chunk].to_vec();
        self.sink.write_plain(&data)?;
        self.buf.drain(..self.chunk);
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        if !self.header_written {
            self.sink.write_plain(&[0xC0 | self.tag])?;
        }
        let mut hdr = Vec::with_capacity(5);
        encode_len(self.buf.len() as u64, &mut hdr);
        self.sink.write_plain(&hdr)?;
        let tail = std::mem::take(&mut self.buf);
        self.sink.write_plain(&tail)?;
        Ok(())
    }
}

impl Write for PartialPacketWriter<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.write_bytes(data)
            .map(|_| data.len())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// SEIPD 明文入口：前缀 → 明文参与 SHA-1 → CFB 加密 → 分块密文输出
struct SeipdSink<'a> {
    out: PartialCipherWriter<'a>,
    cfb: Cfb128,
    hasher: Sha1,
    buf: Vec<u8>,
}

impl<'a> SeipdSink<'a> {
    fn new(w: &'a mut dyn Write, session_key: &[u8]) -> Result<Self> {
        let mut out = PartialCipherWriter::new(w, 18, 1 << 20)?;
        out.write_bytes(&[1u8])?; // SEIPD 版本号 1（不参与 CFB/MDC）
        let cfb = Cfb128::new(session_key, &[0u8; 16])?;
        Ok(SeipdSink { out, cfb, hasher: Sha1::new(), buf: Vec::with_capacity(256 * 1024) })
    }
}

impl PlainSink for SeipdSink<'_> {
    fn write_plain(&mut self, data: &[u8]) -> Result<()> {
        self.hasher.update(data);
        self.write_raw(data)
    }
    fn write_raw(&mut self, data: &[u8]) -> Result<()> {
        self.buf.clear();
        self.buf.extend_from_slice(data);
        self.cfb.apply(&mut self.buf, true);
        self.out.write_bytes(&self.buf)
    }
}

fn write_literal(
    sink: &mut dyn PlainSink,
    data: &mut dyn Read,
    fname: &str,
    timestamp: u32,
    cancel: &CancelToken,
    tk: &mut Tracker<'_>,
) -> Result<()> {
    let fb = fname.as_bytes();
    if fb.len() > 255 {
        return Err(AppError::new(Code::Usage, "OpenPGP 字面量文件名不能超过 255 字节"));
    }
    let mut pw = PartialPacketWriter::new(sink, 11, 1 << 20)?;
    let mut hdr = Vec::with_capacity(6 + fb.len());
    hdr.push(b'b');
    hdr.push(fb.len() as u8);
    hdr.extend_from_slice(fb);
    hdr.extend_from_slice(&timestamp.to_be_bytes());
    pw.write_bytes(&hdr)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        cancel.check()?;
        let n = data.read(&mut buf)?;
        if n == 0 {
            break;
        }
        pw.write_bytes(&buf[..n])?;
        tk.advance(n as u64);
    }
    pw.finish()
}

fn write_payload(
    sink: &mut dyn PlainSink,
    data: &mut dyn Read,
    opts: &EncryptOptions,
    ts: u32,
    cancel: &CancelToken,
    tk: &mut Tracker<'_>,
) -> Result<()> {
    let fname = opts.filename.clone().unwrap_or_else(|| "_CONSOLE".to_string());
    if !opts.compress {
        return write_literal(sink, data, &fname, ts, cancel, tk);
    }
    // 压缩包（tag 8, alg 1 = ZIP/raw deflate）作为部分长度包，内部是字面量包
    let mut pw = PartialPacketWriter::new(sink, 8, 1 << 20)?;
    // 压缩算法字节属于包体但不进 deflate 流（必须原样写出）
    pw.write_bytes(&[1u8])?;
    let mut deflate = DeflateEncoder::new(pw, Compression::new(6));
    // 字面量包写入 DeflateEncoder（其 Write 错误转成 io::Error，ErrorKind::Other 携带原始错误文本）
    let mut literal_sink = DeflateSink(&mut deflate);
    write_literal(&mut literal_sink, data, &fname, ts, cancel, tk)?;
    let pw = deflate.finish()?;
    pw.finish()
}

/// 把 DeflateEncoder 适配成 PlainSink（错误信息保留在 io::Error 文本里）
struct DeflateSink<'a, W: Write>(&'a mut W);

impl<W: Write> PlainSink for DeflateSink<'_, W> {
    fn write_plain(&mut self, data: &[u8]) -> Result<()> {
        self.0.write_all(data).map_err(|e| AppError::new(Code::Io, format!("压缩写入失败: {e}")))
    }
    fn write_raw(&mut self, data: &[u8]) -> Result<()> {
        self.write_plain(data)
    }
}

fn encrypt_seipd_body(
    reader: &mut dyn Read,
    out: &mut dyn Write,
    session_key: &[u8],
    opts: &EncryptOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> Result<()> {
    let ts = if opts.timestamp == 0 { crate::util::now_unix() as u32 } else { opts.timestamp };
    let mut tk = Tracker::new("pgp-encrypt", None, progress);
    let mut sink = SeipdSink::new(out, session_key)?;
    // 前缀：16 随机字节 + 重复末 2 字节
    let rnd = random_array::<16>();
    let mut prefix = Vec::with_capacity(18);
    prefix.extend_from_slice(&rnd);
    prefix.push(rnd[14]);
    prefix.push(rnd[15]);
    sink.write_plain(&prefix)?;
    write_payload(&mut sink, reader, opts, ts, cancel, &mut tk)?;
    // MDC 包头（0xD3 0x14 = 新格式 tag 19, len 20）参与哈希，摘要本体不参与
    sink.write_plain(&[0xD3, 0x14])?;
    let digest: [u8; 20] = sink.hasher.clone().finalize().into();
    sink.write_raw(&digest)?;
    sink.out.finish()?;
    out.flush()?;
    tk.finish();
    Ok(())
}

fn cipher_alg_check(cipher_alg: u8) -> Result<usize> {
    match cipher_alg {
        SYM_AES128 | SYM_AES192 | SYM_AES256 => pgp_sym_key_len(cipher_alg),
        other => Err(AppError::new(Code::Unsupported, format!("不支持的 OpenPGP 对称算法: {other}（仅支持 AES-128/192/256）"))),
    }
}

/// 用收件人公钥加密（每个收件人一个 PKESK v3，RSA PKCS#1 v1.5 封装会话密钥）。
pub fn encrypt_to_keys(
    reader: &mut dyn Read,
    recipients: &[&PgpKey],
    opts: &EncryptOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    out: &mut dyn Write,
) -> Result<PgpEncryptResult> {
    let key_len = cipher_alg_check(opts.cipher_alg)?;
    if recipients.is_empty() {
        return Err(AppError::new(Code::Usage, "至少需要一个收件人公钥"));
    }
    let mut targets: Vec<&PublicKey> = Vec::new();
    let mut ids = Vec::new();
    for k in recipients {
        let ek = k.encryption_key().ok_or_else(|| {
            AppError::new(Code::Key, format!("密钥 {} 没有可用的加密组件（已吊销、无加密标志或算法不支持）", k.fingerprint_hex()))
        })?;
        targets.push(ek);
        ids.push(ek.key_id_hex());
    }
    let session_key = random_array::<32>()[..key_len].to_vec();
    // 先构造全部 PKESK（小包，放内存）
    let mut pkesks = Vec::new();
    for t in &targets {
        let rsa_pub = t.rsa()?;
        let mut m = Vec::with_capacity(1 + key_len + 2);
        m.push(opts.cipher_alg);
        m.extend_from_slice(&session_key);
        let cksum: u16 = session_key.iter().fold(0u16, |a, b| a.wrapping_add(*b as u16));
        m.extend_from_slice(&cksum.to_be_bytes());
        let enc = rsa_pub
            .encrypt(&mut rand::rngs::OsRng, Pkcs1v15Encrypt, &m)
            .map_err(|e| AppError::new(Code::Crypto, format!("PKESK RSA 封装失败: {e}")))?;
        let mut body = vec![3u8];
        body.extend_from_slice(&t.key_id());
        body.push(t.algo);
        write_mpi(&mut body, &BigUint::from_bytes_be(&enc));
        pkesks.extend_from_slice(&encode_packet(1, &body));
    }
    if opts.armor {
        let mut arm = ArmorEncoder::new(&mut *out, "PGP MESSAGE")?;
        arm.write_all(&pkesks)?;
        let res = encrypt_seipd_body(reader, &mut arm, &session_key, opts, cancel, progress);
        if let Err(e) = res {
            return Err(e);
        }
        arm.finish()?;
    } else {
        out.write_all(&pkesks)?;
        encrypt_seipd_body(reader, &mut *out, &session_key, opts, cancel, progress)?;
    }
    Ok(PgpEncryptResult { recipients: ids, session_cipher: opts.cipher_alg })
}

/// 口令对称加密：SKESK v4（iterated+salted S2K, SHA-256）+ SEIPD v1。
pub fn encrypt_symmetric(
    reader: &mut dyn Read,
    passphrase: &[u8],
    opts: &EncryptOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    out: &mut dyn Write,
) -> Result<PgpEncryptResult> {
    if passphrase.is_empty() {
        return Err(AppError::new(Code::Usage, "口令不能为空"));
    }
    let key_len = cipher_alg_check(opts.cipher_alg)?;
    let session_key = random_array::<32>()[..key_len].to_vec();
    let salt = random_array::<8>();
    // SECRET_S2K_COUNT=0xE0 → 16,777,216 字节哈希迭代（SHA-256）
    let s2k = S2k::iterated_salted(HASH_SHA256, salt, 0xE0);
    let skesk_key = s2k.derive(passphrase, key_len)?;
    let mut blob = Vec::with_capacity(1 + key_len);
    blob.push(opts.cipher_alg);
    blob.extend_from_slice(&session_key);
    let mut cfb = Cfb128::new(&skesk_key, &[0u8; 16])?;
    cfb.apply(&mut blob, true);
    let mut body = vec![4u8, opts.cipher_alg];
    body.extend_from_slice(&s2k.encoded());
    body.extend_from_slice(&blob);
    let skesk = encode_packet(3, &body);
    if opts.armor {
        let mut arm = ArmorEncoder::new(&mut *out, "PGP MESSAGE")?;
        arm.write_all(&skesk)?;
        encrypt_seipd_body(reader, &mut arm, &session_key, opts, cancel, progress)?;
        arm.finish()?;
    } else {
        out.write_all(&skesk)?;
        encrypt_seipd_body(reader, &mut *out, &session_key, opts, cancel, progress)?;
    }
    Ok(PgpEncryptResult { recipients: Vec::new(), session_cipher: opts.cipher_alg })
}

// ---------------------------------------------------------------------------
// 解密
// ---------------------------------------------------------------------------

/// SEIPD 明文流：CFB 解密 + "保留最后 20 字节" 的 MDC 哈希（与上层如何预读无关）
struct SeipdReader<R: Read> {
    body: R,
    cfb: Cfb128,
    hasher: Sha1,
    hold: Vec<u8>,
    ct_buf: Vec<u8>,
    out: Vec<u8>,
    out_pos: usize,
    eof: bool,
    total: u64,
}

impl<R: Read> SeipdReader<R> {
    fn new(body: R, cipher_alg: u8, session_key: &[u8]) -> Result<Self> {
        let key_len = pgp_sym_key_len(cipher_alg)?;
        if session_key.len() != key_len {
            return Err(AppError::new(Code::Key, "会话密钥长度与算法不匹配"));
        }
        Ok(SeipdReader {
            body,
            cfb: Cfb128::new(session_key, &[0u8; 16])?,
            hasher: Sha1::new(),
            hold: Vec::with_capacity(64),
            ct_buf: vec![0u8; 128 * 1024],
            out: Vec::with_capacity(128 * 1024),
            out_pos: 0,
            eof: false,
            total: 0,
        })
    }

    fn fill(&mut self) -> Result<usize> {
        if self.eof {
            return Ok(0);
        }
        let n = self.body.read(&mut self.ct_buf)?;
        if n == 0 {
            self.eof = true;
            return Ok(0);
        }
        self.total += n as u64;
        self.cfb.apply(&mut self.ct_buf[..n], false);
        self.hold.extend_from_slice(&self.ct_buf[..n]);
        self.out.clear();
        self.out_pos = 0;
        if self.hold.len() > 20 {
            let ready = self.hold.len() - 20;
            self.hasher.update(&self.hold[..ready]);
            self.out.extend_from_slice(&self.hold[..ready]);
            self.hold.drain(..ready);
        }
        Ok(self.out.len())
    }

    /// 校验 MDC：明文 = [被哈希的数据] || 20 字节 SHA-1
    fn verify_mdc(mut self) -> Result<()> {
        // 把剩余明文全部读尽
        loop {
            if self.out_pos < self.out.len() {
                self.out_pos = self.out.len();
            }
            if self.eof {
                break;
            }
            self.fill()?;
        }
        if self.hold.len() != 20 {
            return Err(AppError::new(Code::Crypto, "缺少 MDC 完整性校验（明文过短）"));
        }
        let calc: [u8; 20] = self.hasher.clone().finalize().into();
        if !ct_eq(&calc, &self.hold) {
            return Err(AppError::new(Code::Crypto, DECRYPT_AUTH_FAIL_MSG));
        }
        Ok(())
    }
}

impl<R: Read> Read for SeipdReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // 底层可能一次只返回少量字节（如 Chain 的前半段耗尽），此时 hold 还不够 20 字节、
        // out 为空但并未 EOF：必须继续 fill 直到有可交付的明文或真正读到末尾。
        while self.out_pos >= self.out.len() {
            if self.eof {
                return Ok(0);
            }
            self.fill()
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
        }
        let avail = self.out.len() - self.out_pos;
        let take = avail.min(buf.len());
        buf[..take].copy_from_slice(&self.out[self.out_pos..self.out_pos + take]);
        self.out_pos += take;
        Ok(take)
    }
}

#[derive(Default)]
struct InnerMeta {
    filename: Option<String>,
    format: char,
    bytes: u64,
    mdc: Option<Vec<u8>>,
    saw_literal: bool,
    saw_sig: bool,
}

/// 明文层输入流：除了 `Read` 还支持"退回"预读字节。
///
/// GnuPG 在 SEIPD 内部会用**不定长**（旧格式 lt=3）的压缩包（tag 8）：压缩数据自带结束标记，
/// 包体边界是 deflate 流结束处而不是外层流末尾，紧随其后的是 MDC 包。解压器预读多出来的字节
/// （MDC 头 + 摘要）必须退回给上层解析器，否则会报"缺少 MDC 包"。
trait PgpStream: Read {
    fn unread(&mut self, data: &[u8]) -> Result<()>;
}

/// 带退回缓冲的流适配器：把退回的字节按原顺序优先读出，读完后继续读内层。
struct PushbackReader<'a> {
    inner: &'a mut dyn Read,
    pending: Vec<u8>,
}

impl<'a> PushbackReader<'a> {
    fn new(inner: &'a mut dyn Read) -> Self {
        PushbackReader { inner, pending: Vec::new() }
    }
}

impl Read for PushbackReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.pending.is_empty() {
            let take = self.pending.len().min(buf.len());
            buf[..take].copy_from_slice(&self.pending[..take]);
            self.pending.drain(..take);
            return Ok(take);
        }
        self.inner.read(buf)
    }
}

impl PgpStream for PushbackReader<'_> {
    fn unread(&mut self, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        if self.pending.len() + data.len() > 16 * 1024 * 1024 {
            return Err(AppError::new(Code::Format, "OpenPGP 预读退回缓冲溢出"));
        }
        // 退回的数据应当排在最前面：把已有 pending 接到新数据之后
        let mut np = Vec::with_capacity(self.pending.len() + data.len());
        np.extend_from_slice(data);
        np.append(&mut self.pending);
        self.pending = np;
        Ok(())
    }
}

const MAX_NESTING: usize = 4;

/// 解析 OpenPGP 明文消息流（字面量 / 压缩 / 标记 / 一次性签名 / 签名 / MDC）
fn parse_message_stream(
    r: &mut dyn PgpStream,
    out: &mut dyn Write,
    cancel: &CancelToken,
    tk: &mut Tracker<'_>,
    depth: usize,
    meta: &mut InnerMeta,
) -> Result<()> {
    if depth > MAX_NESTING {
        return Err(AppError::new(Code::Format, "OpenPGP 内嵌/压缩包嵌套过深"));
    }
    loop {
        cancel.check()?;
        let h = match read_packet_header(r)? {
            Some(h) => h,
            None => break,
        };
        if std::env::var_os("LFEM_PGP_DEBUG").is_some() {
            eprintln!("[pgp] inner packet tag={} len={:?}", h.tag, h.len);
        }
        if meta.mdc.is_some() {
            return Err(AppError::new(Code::Format, "MDC 包之后存在额外数据"));
        }
        match h.tag {
            11 => {
                let mut body = BodyReader::new(r, h.len);
                let mut b = [0u8; 1];
                body.read_exact(&mut b)?;
                let fmt = b[0] as char;
                if !matches!(fmt, 'b' | 't' | 'u') {
                    return Err(AppError::new(Code::Format, format!("字面量格式字节非法: 0x{:02x}", b[0])));
                }
                body.read_exact(&mut b)?;
                let mut fname = vec![0u8; b[0] as usize];
                body.read_exact(&mut fname)?;
                let mut date = [0u8; 4];
                body.read_exact(&mut date)?;
                meta.filename = crate::util::sanitize_file_name(&String::from_utf8_lossy(&fname));
                meta.format = fmt;
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    cancel.check()?;
                    let n = body.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])?;
                    meta.bytes += n as u64;
                    tk.advance(n as u64);
                }
                meta.saw_literal = true;
            }
            8 => match h.len {
                BodyLen::Indeterminate => {
                    // 不定长压缩包（GnuPG 在 SEIPD 内的默认写法）：边界 = 压缩流结束。
                    // 用 bufread 版解压器 + BufReader，结束后把预读但未消费的字节（MDC 头/摘要）退回上层。
                    let mut br = BufReader::with_capacity(16 * 1024, &mut *r);
                    let mut a = [0u8; 1];
                    br.read_exact(&mut a)?;
                    let alg = a[0];
                    let res: Result<()> = (|| {
                        match alg {
                            0 => {
                                let mut inner = PushbackReader::new(&mut br);
                                parse_message_stream(&mut inner, out, cancel, tk, depth + 1, meta)?;
                            }
                            1 => {
                                let mut dec = flate2::bufread::DeflateDecoder::new(&mut br);
                                let mut inner = PushbackReader::new(&mut dec);
                                parse_message_stream(&mut inner, out, cancel, tk, depth + 1, meta)?;
                            }
                            2 => {
                                let mut dec = flate2::bufread::ZlibDecoder::new(&mut br);
                                let mut inner = PushbackReader::new(&mut dec);
                                parse_message_stream(&mut inner, out, cancel, tk, depth + 1, meta)?;
                            }
                            other => {
                                return Err(AppError::new(
                                    Code::Unsupported,
                                    format!("不支持的 OpenPGP 压缩算法: {other}（仅支持 ZIP/ZLIB/不压缩）"),
                                ))
                            }
                        }
                        Ok(())
                    })();
                    // 无论解压是否成功，都把 BufReader 里未消费的缓冲退回外层流
                    let leftover = br.buffer().to_vec();
                    let n = leftover.len();
                    br.consume(n);
                    drop(br);
                    if !leftover.is_empty() {
                        r.unread(&leftover)?;
                    }
                    res?;
                }
                len => {
                    // 定长/部分长度压缩包：BodyReader 的包边界精确，解压器预读不会越过包尾
                    let mut body = BodyReader::new(r, len);
                    let mut a = [0u8; 1];
                    body.read_exact(&mut a)?;
                    match a[0] {
                        0 => {
                            let mut inner = PushbackReader::new(&mut body);
                            parse_message_stream(&mut inner, out, cancel, tk, depth + 1, meta)?;
                        }
                        1 => {
                            let mut dec = DeflateDecoder::new(body);
                            let mut inner = PushbackReader::new(&mut dec);
                            parse_message_stream(&mut inner, out, cancel, tk, depth + 1, meta)?;
                        }
                        2 => {
                            let mut dec = ZlibDecoder::new(body);
                            let mut inner = PushbackReader::new(&mut dec);
                            parse_message_stream(&mut inner, out, cancel, tk, depth + 1, meta)?;
                        }
                        other => {
                            return Err(AppError::new(
                                Code::Unsupported,
                                format!("不支持的 OpenPGP 压缩算法: {other}（仅支持 ZIP/ZLIB/不压缩）"),
                            ))
                        }
                    }
                }
            },
            19 => {
                // MDC 包的 20 字节摘要本体是整段明文的最后 20 字节，由 SeipdReader 留在 hold 中核对，
                // 这里只消费 0xD3 0x14 包头并确认包长为 20。
                if h.len != BodyLen::Fixed(20) {
                    return Err(AppError::new(Code::Format, "MDC 包体长度应为 20 字节"));
                }
                meta.mdc = Some(Vec::new());
            }
            10 => {
                let _ = read_small_body(r, h.len, 8)?; // Marker: "PGP"，忽略
            }
            4 => {
                let _ = read_small_body(r, h.len, 64)?; // One-Pass Signature：跳过（不验签）
            }
            2 => {
                let _ = read_small_body(r, h.len, 1 << 16)?;
                meta.saw_sig = true;
            }
            14 => {
                let _ = read_small_body(r, h.len, 1 << 16)?;
            }
            9 => {
                return Err(AppError::new(Code::Unsupported, "不支持旧式 SED 包（无 MDC，不安全）"));
            }
            other => {
                return Err(AppError::new(Code::Unsupported, format!("消息内层不支持的包 tag={other}")));
            }
        }
    }
    Ok(())
}

fn decrypt_seipd(
    r: &mut dyn Read,
    len: BodyLen,
    cipher_alg: u8,
    session_key: &[u8],
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    out: &mut dyn Write,
) -> Result<(Option<String>, char, u64, bool)> {
    let mut body = BodyReader::new(r, len);
    let mut ver = [0u8; 1];
    body.read_exact(&mut ver)?;
    if ver[0] != 1 {
        return Err(AppError::new(Code::Unsupported, format!("不支持的 SEIPD 版本: {}", ver[0])));
    }
    let mut stream = SeipdReader::new(body, cipher_alg, session_key)?;
    // 前缀 18 字节：前 16 随机 + 复制末 2 字节（用于快速判断会话密钥是否正确）
    let mut prefix = [0u8; 18];
    stream.read_exact(&mut prefix)?;
    if prefix[14] != prefix[16] || prefix[15] != prefix[17] {
        // L-13：与 MDC 失败返回完全一致的 Code::Crypto 与文案，不暴露「密钥错误/篡改」区分
        return Err(AppError::new(Code::Crypto, DECRYPT_AUTH_FAIL_MSG));
    }
    let mut tk = Tracker::new("pgp-decrypt", None, progress);
    let mut meta = InnerMeta::default();
    let parse_res = {
        let mut pr = PushbackReader::new(&mut stream);
        parse_message_stream(&mut pr, out, cancel, &mut tk, 0, &mut meta)
    };
    let mdc_header_seen = meta.mdc.is_some();
    // 无论解析是否成功都排空并核对 MDC：MDC 是密文完整性的权威判据
    let mdc_res = stream.verify_mdc();
    if let Err(e) = parse_res {
        if let Err(m) = mdc_res {
            return Err(m);
        }
        return Err(e);
    }
    mdc_res?;
    tk.finish();
    if !mdc_header_seen {
        return Err(AppError::new(Code::Crypto, "缺少 MDC 包"));
    }
    if !meta.saw_literal {
        return Err(AppError::new(Code::Format, "消息中没有字面量数据包"));
    }
    out.flush()?;
    Ok((meta.filename, meta.format, meta.bytes, true))
}

struct DecryptState {
    session: Option<(u8, Vec<u8>)>,
    via: String,
}

fn parse_session_key(m: &[u8]) -> Result<(u8, Vec<u8>)> {
    if m.is_empty() {
        return Err(AppError::new(Code::Key, "PKESK 解密结果为空"));
    }
    let alg = m[0];
    let klen = pgp_sym_key_len(alg)?;
    if m.len() != 1 + klen + 2 {
        return Err(AppError::new(Code::Key, "PKESK 解密结果长度与算法不符（会话密钥损坏）"));
    }
    let key = &m[1..1 + klen];
    let sum: u16 = key.iter().fold(0u16, |a, b| a.wrapping_add(*b as u16));
    if sum.to_be_bytes() != m[1 + klen..] {
        return Err(AppError::new(Code::Key, "PKESK 会话密钥校验和错误"));
    }
    Ok((alg, key.to_vec()))
}

fn decrypt_stream(
    r: &mut dyn Read,
    keys: &[&PgpKey],
    passphrase: Option<&[u8]>,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    out: &mut dyn Write,
) -> Result<DecryptOutcome> {
    let mut st = DecryptState { session: None, via: String::new() };
    loop {
        cancel.check()?;
        let h = match read_packet_header(r)? {
            Some(h) => h,
            None => break,
        };
        if std::env::var_os("LFEM_PGP_DEBUG").is_some() {
            eprintln!("[pgp] outer packet tag={} len={:?}", h.tag, h.len);
        }
        match h.tag {
            10 => {
                let _ = read_small_body(r, h.len, 16)?;
            }
            1 => {
                let body = read_small_body(r, h.len, 4096)?;
                let mut c = super::wire::Cursor::new(&body);
                let ver = c.read_u8()?;
                if ver != 3 {
                    return Err(AppError::new(Code::Unsupported, format!("不支持的 PKESK 版本: {ver}")));
                }
                let kid_vec = c.read_vec(8)?;
                let mut kid = [0u8; 8];
                kid.copy_from_slice(&kid_vec);
                let alg = c.read_u8()?;
                if !matches!(alg, 1 | 2) {
                    return Err(AppError::new(Code::Unsupported, format!("不支持的 PKESK 公钥算法: {alg}")));
                }
                let enc_mpi = c.read_mpi_bytes()?;
                if st.session.is_some() {
                    continue;
                }
                for k in keys {
                    if let Some(sk) = k.private_key_for(&kid) {
                        match sk.decrypt(Pkcs1v15Encrypt, &enc_mpi) {
                            Ok(m) => {
                                let (ca, ck) = parse_session_key(&m)?;
                                st.session = Some((ca, ck));
                                st.via = format!("pkesk:{}", hex::encode_upper(kid));
                                break;
                            }
                            Err(_) => continue,
                        }
                    }
                }
            }
            3 => {
                let body = read_small_body(r, h.len, 4096)?;
                let mut c = super::wire::Cursor::new(&body);
                let ver = c.read_u8()?;
                if ver != 4 {
                    return Err(AppError::new(Code::Unsupported, format!("不支持的 SKESK 版本: {ver}")));
                }
                let sym_alg = c.read_u8()?;
                let klen = pgp_sym_key_len(sym_alg)?;
                let s2k = S2k::parse(&mut c)?;
                let rest = c.rest().to_vec();
                if st.session.is_none() {
                    if let Some(pw) = passphrase {
                        let derived = s2k.derive(pw, klen)?;
                        if rest.is_empty() {
                            st.session = Some((sym_alg, derived));
                            st.via = "skesk".into();
                        } else {
                            if rest.len() < 2 {
                                return Err(AppError::new(Code::Format, "SKESK 加密会话密钥长度非法"));
                            }
                            let mut buf = rest;
                            let mut cfb = Cfb128::new(&derived, &[0u8; 16])?;
                            cfb.apply(&mut buf, false);
                            let a = buf[0];
                            // 口令错误时 CFB 解密结果是随机字节：算法编号/长度非法一律归为密钥错误
                            let inner_len = pgp_sym_key_len(a)
                                .map_err(|_| AppError::new(Code::Key, "SKESK 解密失败：口令错误或数据损坏"))?;
                            if buf.len() != 1 + inner_len {
                                return Err(AppError::new(Code::Key, "SKESK 解密结果长度不符：口令错误或数据损坏"));
                            }
                            let key = buf[1..1 + inner_len].to_vec();
                            st.session = Some((a, key));
                            st.via = "skesk".into();
                        }
                    }
                }
            }
            18 => {
                let (alg, key) = st
                    .session
                    .take()
                    .ok_or_else(|| AppError::new(Code::Key, "没有能够解开该消息的私钥或口令"))?;
                let (filename, format, bytes, mdc_ok) =
                    decrypt_seipd(r, h.len, alg, &key, cancel, progress, out)?;
                return Ok(DecryptOutcome { filename, format, bytes_written: bytes, mdc_ok, via: st.via.clone(), cipher_alg: alg });
            }
            8 | 11 => {
                return Err(AppError::new(Code::Format, "输入是未加密的 OpenPGP 明文包，不是加密消息"));
            }
            13 => {
                let _ = read_small_body(r, h.len, 4096)?;
            }
            other => {
                return Err(AppError::new(Code::Unsupported, format!("外层不支持的公钥加密消息包 tag={other}")));
            }
        }
    }
    Err(AppError::new(Code::Format, "消息中没有 SEIPD 加密数据包"))
}

/// 解密 OpenPGP 消息（Armor 或二进制均可），自动处理 PKESK（RSA 私钥）与 SKESK（口令）。
///
/// 安全性：明文会流式写给 `out`，但只有 MDC 校验通过且函数返回 `Ok` 才可信；
/// 调用方应写入临时文件并在成功后改名（CLI 即如此）。
pub fn decrypt_message(
    input: &mut dyn Read,
    keys: &[&PgpKey],
    passphrase: Option<&[u8]>,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    out: &mut dyn Write,
) -> Result<DecryptOutcome> {
    // 预读最多 64 字节判断是否 Armor
    let mut head = vec![0u8; 64];
    let mut got = 0usize;
    while got < head.len() {
        let n = input.read(&mut head[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    head.truncate(got);
    if head.is_empty() {
        return Err(AppError::new(Code::Format, "输入为空"));
    }
    let mut chained = IoCursor::new(head.clone()).chain(input);
    if is_armored(&head) {
        let buffered = BufReader::new(chained);
        let mut armor = ArmorReader::new(buffered)?;
        let kind = armor.kind().to_string();
        if !kind.contains("MESSAGE") && !kind.contains("SIGNATURE") {
            return Err(AppError::new(Code::Format, format!("Armor 类型不是加密消息: {kind}")));
        }
        decrypt_stream(&mut armor, keys, passphrase, cancel, progress, out)
    } else {
        decrypt_stream(&mut chained, keys, passphrase, cancel, progress, out)
    }
}

// ---------------------------------------------------------------------------
// 分离签名（二进制文档签名 sigtype 0x00）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct SignOptions {
    pub armor: bool,
    /// 0 表示当前时间
    pub timestamp: u32,
    pub hash_alg: u8,
}

impl Default for SignOptions {
    fn default() -> Self {
        SignOptions { armor: true, timestamp: 0, hash_alg: HASH_SHA256 }
    }
}

/// 生成分离签名（`gpg --detach-sign` 等价物；`gpg --verify` 可验证）。
pub fn sign_detached(
    data: &mut dyn Read,
    key: &PgpKey,
    opts: &SignOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>> {
    let signer = key.signing_key().ok_or_else(|| AppError::new(Code::Key, "该密钥没有可用的签名组件"))?;
    let kid = signer.key_id();
    let sk = key.private_key_for(&kid).ok_or_else(|| AppError::new(Code::Key, "签名私钥不存在或尚未解锁"))?;
    let hash_alg = opts.hash_alg;
    PgpHasher::output_len(hash_alg)?;
    let ts = if opts.timestamp == 0 { crate::util::now_unix() as u32 } else { opts.timestamp };

    let mut hashed = Vec::new();
    encode_subpacket(&mut hashed, 2, &ts.to_be_bytes());
    let mut fp = vec![4u8];
    fp.extend_from_slice(&signer.fingerprint());
    encode_subpacket(&mut hashed, 33, &fp);
    let mut header = vec![4u8, 0x00, 1u8, hash_alg];
    header.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
    header.extend_from_slice(&hashed);

    let mut h = PgpHasher::new(hash_alg)?;
    let mut tk = Tracker::new("pgp-sign", None, progress);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        cancel.check()?;
        let n = data.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        tk.advance(n as u64);
    }
    tk.finish();
    h.update(&header);
    h.update(&v4_trailer(header.len() as u32));
    let digest = h.finalize();
    let sig = sign_rsa_digest(&sk, hash_alg, &digest)?;

    let mut unhashed = Vec::new();
    encode_subpacket(&mut unhashed, 16, &kid);
    let mut body = header;
    body.extend_from_slice(&(unhashed.len() as u16).to_be_bytes());
    body.extend_from_slice(&unhashed);
    body.extend_from_slice(&digest[..2]);
    write_mpi(&mut body, &BigUint::from_bytes_be(&sig));
    let pkt = encode_packet(2, &body);
    if opts.armor {
        Ok(super::armor::armor_encode("PGP SIGNATURE", &pkt).into_bytes())
    } else {
        Ok(pkt)
    }
}

#[derive(Debug, Clone)]
pub struct VerifyOutcome {
    pub signer_fp: String,
    pub signer_uid: String,
    pub key_id: String,
    pub created: Option<u32>,
    pub hash_alg: &'static str,
    pub sig_type: u8,
}

/// 校验分离签名（`gpg --detach-sign` 生成的 0x00 二进制签名），默认安全策略。
pub fn verify_detached(
    data: &mut dyn Read,
    sig_input: &[u8],
    key: &PgpKey,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> Result<VerifyOutcome> {
    verify_detached_with_policy(data, sig_input, key, cancel, progress, &PgpPolicy::default())
}

/// 按策略校验分离签名（L-02 / L-03 / L-06）。
pub fn verify_detached_with_policy(
    data: &mut dyn Read,
    sig_input: &[u8],
    key: &PgpKey,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
    policy: &PgpPolicy,
) -> Result<VerifyOutcome> {
    let (_, sig_bytes) = dearmor_or_raw(sig_input)?;
    let mut c: &[u8] = &sig_bytes;
    let h = read_packet_header(&mut c)?
        .ok_or_else(|| AppError::new(Code::Format, "签名数据为空"))?;
    if h.tag != 2 {
        return Err(AppError::new(Code::Format, format!("签名数据首包不是签名包（tag={}）", h.tag)));
    }
    let body = read_small_body(&mut c, h.len, 1 << 16)?;
    let sig = Signature::parse(&body)?;
    if sig.sig_type != 0x00 {
        return Err(AppError::new(
            Code::Unsupported,
            format!("仅支持二进制文档签名（sigtype 0x00），收到 0x{:02x}", sig.sig_type),
        ));
    }
    PgpHasher::output_len(sig.hash_alg)?;
    // L-02：默认拒绝 SHA-1 签名；L-03：签名自身过期拒绝
    policy.check_hash_alg(sig.hash_alg)?;
    policy.check_signature_expiration(sig.creation(), sig.sig_expiration(), now_unix())?;
    let mut hasher = PgpHasher::new(sig.hash_alg)?;
    let mut tk = Tracker::new("pgp-verify", None, progress);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        cancel.check()?;
        let n = data.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        tk.advance(n as u64);
    }
    tk.finish();
    hasher.update(sig.header_bytes());
    hasher.update(&v4_trailer(sig.hashed_end as u32));
    let digest = hasher.finalize();
    if digest.len() < 2 || digest[..2] != sig.left16 {
        return Err(AppError::new(Code::Crypto, "签名校验失败：哈希前缀不匹配（数据或签名被改动）"));
    }
    // 优先按 issuer 选组件，否则遍历全部组件
    let issuer_kid = sig.issuer_key_id();
    let issuer_fp = sig.issuer_fingerprint().map(|(_, fp)| fp);
    let mut candidates: Vec<&PublicKey> = Vec::new();
    for pk in key.verify_candidates() {
        let kid_match = issuer_kid.map(|k| k == pk.key_id()).unwrap_or(false);
        let fp_match = issuer_fp.as_ref().map(|f| *f == pk.fingerprint()).unwrap_or(false);
        if kid_match || fp_match {
            candidates.insert(0, pk);
        } else {
            candidates.push(pk);
        }
    }
    let mut expired_hit = false;
    for pk in candidates {
        // L-03：过期组件不得用于新验签
        if key.is_component_expired(pk) {
            expired_hit = true;
            continue;
        }
        if verify_rsa_digest_with_policy(pk, sig.hash_alg, &digest, &sig.sig_mpi, policy)? {
            return Ok(VerifyOutcome {
                signer_fp: pk.fingerprint_hex(),
                signer_uid: key.primary_uid(),
                key_id: pk.key_id_hex(),
                created: sig.creation(),
                hash_alg: PgpHasher::alg_name(sig.hash_alg),
                sig_type: sig.sig_type,
            });
        }
    }
    if expired_hit {
        return Err(AppError::new(Code::Expired, "签名校验失败：用于验签的 OpenPGP 密钥已过期（L-03）"));
    }
    Err(AppError::new(Code::Crypto, "签名校验失败：RSA 验签不通过"))
}

// 让 Cursor 链式读取 dyn Read（std::io::Cursor<Vec<u8>> 与 &mut dyn Read 的 Chain）
#[allow(dead_code)]
fn _assert_rsa_pub(_: &RsaPublicKey) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pgp::key::{generate_rsa_key, parse_public_key_text, KeyGenOptions};

    fn test_key(uid: &str) -> PgpKey {
        generate_rsa_key(&KeyGenOptions { user_id: uid.into(), bits: 2048, passphrase: None, created: 1_700_000_000 }).unwrap()
    }

    #[test]
    fn pubkey_roundtrip_binary_and_armor() {
        let key = test_key("Alice <alice@example.test>");
        let pubk = parse_public_key_text(&key.armor_public).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 13 % 251) as u8).collect();
        for (armor, compress) in [(true, true), (true, false), (false, true), (false, false)] {
            let opts = EncryptOptions { armor, compress, filename: Some("数据.bin".into()), ..Default::default() };
            let mut ct = Vec::new();
            let mut r = &data[..];
            let res = encrypt_to_keys(&mut r, &[&pubk], &opts, &CancelToken::new(), &mut |_| {}, &mut ct).unwrap();
            assert_eq!(res.recipients.len(), 1);
            let mut pt = Vec::new();
            let mut cin = &ct[..];
            let out = decrypt_message(&mut cin, &[&key], None, &CancelToken::new(), &mut |_| {}, &mut pt).unwrap();
            assert_eq!(pt, data, "armor={armor} compress={compress}");
            assert!(out.mdc_ok);
            assert_eq!(out.filename.as_deref(), Some("数据.bin"));
            assert!(out.via.starts_with("pkesk:"));
        }
    }

    #[test]
    fn symmetric_roundtrip_and_wrong_passphrase() {
        let data = b"top secret symmetric payload".repeat(1000);
        for compress in [false, true] {
            let opts = EncryptOptions { compress, ..Default::default() };
            let mut ct = Vec::new();
            let mut r = &data[..];
            encrypt_symmetric(&mut r, b"pw-123", &opts, &CancelToken::new(), &mut |_| {}, &mut ct).unwrap();
            let mut pt = Vec::new();
            let mut cin = &ct[..];
            let out = decrypt_message(&mut cin, &[], Some(b"pw-123"), &CancelToken::new(), &mut |_| {}, &mut pt).unwrap();
            assert_eq!(pt, data);
            assert_eq!(out.via, "skesk");
            let mut cin = &ct[..];
            let mut pt2 = Vec::new();
            let e = decrypt_message(&mut cin, &[], Some(b"wrong"), &CancelToken::new(), &mut |_| {}, &mut pt2).unwrap_err();
            assert!(matches!(e.code, Code::Key | Code::Crypto), "{e}");
        }
    }

    #[test]
    fn mdc_tamper_is_detected() {
        let data = vec![0x5Au8; 70_000];
        let opts = EncryptOptions { armor: false, compress: false, ..Default::default() };
        let mut ct = Vec::new();
        let mut r = &data[..];
        encrypt_symmetric(&mut r, b"pw", &opts, &CancelToken::new(), &mut |_| {}, &mut ct).unwrap();
        // 从后往前找密文载荷中的某字节翻转（避开前两个包：SKESK 约 50 字节，SEIPD 头）
        let mid = ct.len() / 2;
        ct[mid] ^= 0x01;
        let mut cin = &ct[..];
        let mut pt = Vec::new();
        let e = decrypt_message(&mut cin, &[], Some(b"pw"), &CancelToken::new(), &mut |_| {}, &mut pt).unwrap_err();
        assert_eq!(e.code, Code::Crypto);
    }

    #[test]
    fn detach_sign_and_verify_roundtrip() {
        let key = test_key("Signer <s@example.test>");
        let pubk = parse_public_key_text(&key.armor_public).unwrap();
        let data = b"document to be signed\n".repeat(500);
        let mut r = &data[..];
        let sig = sign_detached(&mut r, &key, &SignOptions::default(), &CancelToken::new(), &mut |_| {}).unwrap();
        let mut r = &data[..];
        let out = verify_detached(&mut r, &sig, &pubk, &CancelToken::new(), &mut |_| {}).unwrap();
        assert_eq!(out.key_id, key.key_id_hex());
        assert_eq!(out.signer_uid, "Signer <s@example.test>");
        // 篡改数据
        let mut bad = data.clone();
        bad[10] ^= 0x20;
        let mut r = &bad[..];
        let e = verify_detached(&mut r, &sig, &pubk, &CancelToken::new(), &mut |_| {}).unwrap_err();
        assert_eq!(e.code, Code::Crypto);
        // 错误签名：换一把密钥的签名
        let other = test_key("Other <o@example.test>");
        let mut r = &data[..];
        let sig2 = sign_detached(&mut r, &other, &SignOptions::default(), &CancelToken::new(), &mut |_| {}).unwrap();
        let mut r = &data[..];
        assert!(verify_detached(&mut r, &sig2, &pubk, &CancelToken::new(), &mut |_| {}).is_err());
    }

    #[test]
    fn sha1_and_expired_detached_signatures_rejected() {
        let key = test_key("Legacy Signer <ls@example.test>");
        let pubk = parse_public_key_text(&key.armor_public).unwrap();
        let signer = pubk.signing_key().unwrap();
        let sk = key.private_key_for(&signer.key_id()).unwrap();
        let data = b"signed document payload";

        // 构造 SHA-1 分离签名（签名本身密码学有效）
        let created = now_unix() as u32;
        let mut hashed = Vec::new();
        encode_subpacket(&mut hashed, 2, &created.to_be_bytes());
        let mut fp = vec![4u8];
        fp.extend_from_slice(&signer.fingerprint());
        encode_subpacket(&mut hashed, 33, &fp);
        let mut header = vec![4u8, 0x00, 1u8, 2u8]; // SHA-1
        header.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
        header.extend_from_slice(&hashed);
        let mut h = PgpHasher::new(2).unwrap();
        h.update(data);
        h.update(&header);
        h.update(&v4_trailer(header.len() as u32));
        let digest = h.finalize();
        let sig = sk.sign(rsa::Pkcs1v15Sign::new::<Sha1>(), &digest).unwrap();
        let mut unhashed = Vec::new();
        encode_subpacket(&mut unhashed, 16, &signer.key_id());
        let mut body = header;
        body.extend_from_slice(&(unhashed.len() as u16).to_be_bytes());
        body.extend_from_slice(&unhashed);
        body.extend_from_slice(&digest[..2]);
        write_mpi(&mut body, &BigUint::from_bytes_be(&sig));
        let sig_pkt = encode_packet(2, &body);
        let mut r = &data[..];
        assert_eq!(verify_detached(&mut r, &sig_pkt, &pubk, &CancelToken::new(), &mut |_| {}).unwrap_err().code, Code::Unsupported);
        let legacy = PgpPolicy { allow_legacy_sha1: true, ..Default::default() };
        let mut r = &data[..];
        assert!(verify_detached_with_policy(&mut r, &sig_pkt, &pubk, &CancelToken::new(), &mut |_| {}, &legacy).is_ok());

        // 构造已过期的 SHA-256 分离签名（sig_expiration=1s，creation 为 1 小时前）
        let old = (now_unix() as u32).saturating_sub(3600);
        let mut hashed = Vec::new();
        encode_subpacket(&mut hashed, 2, &old.to_be_bytes());
        encode_subpacket(&mut hashed, 3, &1u32.to_be_bytes());
        let mut header = vec![4u8, 0x00, 1u8, HASH_SHA256];
        header.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
        header.extend_from_slice(&hashed);
        let mut h = PgpHasher::new(HASH_SHA256).unwrap();
        h.update(data);
        h.update(&header);
        h.update(&v4_trailer(header.len() as u32));
        let digest = h.finalize();
        let sig = sk.sign(rsa::Pkcs1v15Sign::new::<sha2::Sha256>(), &digest).unwrap();
        let mut unhashed = Vec::new();
        encode_subpacket(&mut unhashed, 16, &signer.key_id());
        let mut body = header;
        body.extend_from_slice(&(unhashed.len() as u16).to_be_bytes());
        body.extend_from_slice(&unhashed);
        body.extend_from_slice(&digest[..2]);
        write_mpi(&mut body, &BigUint::from_bytes_be(&sig));
        let sig_pkt = encode_packet(2, &body);
        let mut r = &data[..];
        assert_eq!(verify_detached(&mut r, &sig_pkt, &pubk, &CancelToken::new(), &mut |_| {}).unwrap_err().code, Code::Expired);
    }

    #[test]
    fn seipd_prefix_and_mdc_failures_are_indistinguishable() {
        let data = vec![0x5Au8; 4096];
        let opts = EncryptOptions { armor: false, compress: false, ..Default::default() };
        let mut ct = Vec::new();
        let mut r = &data[..];
        encrypt_symmetric(&mut r, b"correct", &opts, &CancelToken::new(), &mut |_| {}, &mut ct).unwrap();
        // 定位 SEIPD 密文起点：SKESK 包 + SEIPD 包头 + version(1)+cipher(1)+IV(16)
        let mut r = &ct[..];
        let skesk = read_packet_header(&mut r).unwrap().unwrap();
        assert_eq!(skesk.tag, 3);
        let BodyLen::Fixed(n) = skesk.len else { panic!("SKESK 应为定长包") };
        r = &r[n as usize..];
        let _seipd_hdr = read_packet_header(&mut r).unwrap().unwrap();
        let cipher_start = ct.len() - r.len() + 18;
        // A：正确口令 + 篡改 SEIPD 首个密文块 → SEIPD 18 字节前缀快速校验失败
        let mut prefix_bad = ct.clone();
        prefix_bad[cipher_start] ^= 0x01;
        let mut cin = &prefix_bad[..];
        let e1 = decrypt_message(&mut cin, &[], Some(b"correct"), &CancelToken::new(), &mut |_| {}, &mut Vec::new())
            .unwrap_err();
        // B：正确口令 + 篡改密文中段 → MDC 校验失败
        let mut mid_bad = ct;
        let mid = mid_bad.len() / 2;
        mid_bad[mid] ^= 0x01;
        let mut cin = &mid_bad[..];
        let e2 = decrypt_message(&mut cin, &[], Some(b"correct"), &CancelToken::new(), &mut |_| {}, &mut Vec::new())
            .unwrap_err();
        // L-13：对外错误码与文案完全一致，不泄露「密钥错误 vs 数据篡改」
        assert_eq!(e1.code, Code::Crypto, "{e1}");
        assert_eq!(e2.code, Code::Crypto, "{e2}");
        assert_eq!(e1.to_string(), e2.to_string());
    }
}
