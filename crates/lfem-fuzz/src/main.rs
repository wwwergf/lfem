//! LFEM 确定性模糊测试器（无需 nightly / cargo-fuzz 即可运行）。
//!
//! 思路：用合法 API 在内存里造一批「好语料」（容器、Armor、PGP 包/报文/密钥、
//! Vault JSON、审计 JSONL、CBOR/COSE/authenticatorData），再用固定种子的
//! xorshift64* 做结构感知变异（位翻转、增删段、拼接、长度字段改写、截断……），
//! 把每个样本喂给对应的解析入口，用 `catch_unwind` 捕获任何 panic。
//!
//! - 确定性：同一 `--seed` 产生同一串变异序列（语料由随机 API 生成，会快照到
//!   `<work>/fuzz/corpus/`，崩溃样本落盘到 `<work>/fuzz/crashes/` 供 `--replay`）。
//! - 不变量：任何字节输入都只能返回 `Ok` 或 `Err`，不允许 panic / 栈溢出 /
//!   超线性耗时（容器与 Vault 的 KDF 参数有预算闸门，避免变异出 1 GiB 的 Argon2）。
//!
//! 用法：
//!   lfem-fuzz [--iters N] [--seed N] [--target NAME]... [--max-seconds N] [--work DIR]
//!   lfem-fuzz --replay <崩溃样本.bin> --target <NAME>
//!   lfem-fuzz --list

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lfem_core::audit::AuditLog;
use lfem_core::container::{self, ContainerReader, EncryptOptions, KeyMode};
use lfem_core::crypto::kdf::KdfSpec;
use lfem_core::pgp::armor::{armor_decode, armor_encode, armor_encode_with_headers, ArmorReader};
use lfem_core::pgp::key::{
    generate_rsa_key, parse_public_key_bytes, parse_secret_key_bytes_lenient, KeyGenOptions, PgpKey,
};
use lfem_core::pgp::message::{decrypt_message, encrypt_symmetric, encrypt_to_keys};
use lfem_core::pgp::message::EncryptOptions as PgpEncryptOptions;
use lfem_core::pgp::wire::{encode_packet, read_packet_header, BodyReader};
use lfem_core::stream::{CancelToken, Progress};
use lfem_core::vault::Vault;
use lfem_core::webauthn::{cbor_decode_exact, cbor_to_vec, AuthData, Cbor, CoseEc2Key};

const TARGETS: [&str; 10] = ["container", "armor", "pgp-packets", "pgp-message", "pgp-key", "vault", "audit", "cbor", "cose", "authdata"];
const DEFAULT_SEED: u64 = 0x4C46_454D; // "LFEM"
const DEFAULT_ITERS: u64 = 1500;
const MAX_INPUT: usize = 128 * 1024;
const MAX_CRASHES_KEPT_PER_TARGET: usize = 8;

// ---------------------------------------------------------------------------
// 随机数（确定性）与基础工具
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }
}

/// FNV-1a：让每个目标拥有各自独立的变异流
fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn pattern(n: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng::new(seed);
    (0..n).map(|_| (r.next() >> 24) as u8).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    let mut i = 0;
    while i + 1 < b.len() {
        let h = (b[i] as char).to_digit(16).unwrap_or(0) as u8;
        let l = (b[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
        out.push((h << 4) | l);
        i += 2;
    }
    out
}

fn none_progress(_p: Progress) {}

/// 调试用：设置 LFEM_FUZZ_TRACE=1 时打印目标内部阶段
fn trace(msg: &str) {
    if std::env::var_os("LFEM_FUZZ_TRACE").is_some() {
        eprintln!("[trace] {msg}");
    }
}

fn payload_msg(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "未知 panic 载荷".to_string()
    }
}

// ---------------------------------------------------------------------------
// 语料（种子）构造
// ---------------------------------------------------------------------------

struct Ctx {
    key: Option<PgpKey>,
}

fn cose_valid() -> Vec<u8> {
    // P-256 生成元 G（合法曲线点）
    let gx = unhex("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296");
    let gy = unhex("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5");
    cbor_to_vec(&Cbor::Map(vec![
        (Cbor::Int(1), Cbor::Int(2)),
        (Cbor::Int(3), Cbor::Int(-7)),
        (Cbor::Int(-1), Cbor::Int(1)),
        (Cbor::Int(-2), Cbor::Bytes(gx)),
        (Cbor::Int(-3), Cbor::Bytes(gy)),
    ]))
}

fn seeds_container() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let plain = pattern(12_000, 0x1001);
    for compress in [false, true] {
        let mut buf = Vec::new();
        let opts = EncryptOptions {
            chunk_size: 4096,
            compress,
            name: Some("seed.bin".into()),
            mtime: Some(1_700_000_000),
            orig_size: Some(plain.len() as u64),
            created: 1_700_000_000,
            ..Default::default()
        };
        let kdf = KdfSpec::Argon2id { m_kib: 16 * 1024, t: 1, p: 1 };
        let cancel = CancelToken::new();
        let mut rd: &[u8] = &plain;
        if container::encrypt_stream(&mut rd, &mut buf, KeyMode::Passphrase { passphrase: b"seed-pass", kdf }, &opts, &cancel, &mut none_progress).is_ok() {
            out.push(buf);
        }
    }
    out
}

fn seeds_armor() -> Vec<Vec<u8>> {
    let payload = pattern(700, 0x2002);
    let a = armor_encode("PGP MESSAGE", &payload);
    let b = armor_encode_with_headers("PGP PRIVATE KEY BLOCK", &[("Version", "LFEM 0.3"), ("Comment", "seed")], &payload);
    let c = format!("Subject: seed\r\n\r\n{a}\r\n");
    let d = String::from_utf8_lossy(&pattern(256, 0x2003)).into_owned();
    vec![a.into_bytes(), b.into_bytes(), c.into_bytes(), d.into_bytes()]
}

fn seeds_packets(ctx: &Ctx) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Some(key) = ctx.key.as_ref() else { return out };
    let cancel = CancelToken::new();
    let plain = pattern(512, 0x3001);
    for compress in [false, true] {
        let mut buf = Vec::new();
        let mut rd: &[u8] = &plain;
        let opts = PgpEncryptOptions { armor: false, compress, filename: Some("seed.bin".into()), timestamp: 1_700_000_000, cipher_alg: 9 };
        if encrypt_symmetric(&mut rd, b"pw", &opts, &cancel, &mut none_progress, &mut buf).is_ok() {
            out.push(buf);
        }
    }
    // PKESK + SEIPD（公钥路径）
    let mut buf = Vec::new();
    let mut rd: &[u8] = &plain;
    let opts = PgpEncryptOptions { armor: false, compress: true, filename: Some("seed.bin".into()), timestamp: 1_700_000_000, cipher_alg: 9 };
    if encrypt_to_keys(&mut rd, &[key], &opts, &cancel, &mut none_progress, &mut buf).is_ok() {
        out.push(buf);
    }
    // 公钥包 / 私钥包（S2K 在私钥包里）
    if let Ok(blk) = armor_decode(&key.armor_public) {
        out.push(blk.data.clone());
        let mut mixed = encode_packet(13, b"Fuzz Seed <seed@example.invalid>");
        mixed.extend_from_slice(&blk.data);
        out.push(mixed);
    }
    if let Some(sec) = key.armor_secret.as_deref() {
        if let Ok(blk) = armor_decode(sec) {
            out.push(blk.data);
        }
    }
    out
}

fn seeds_message(ctx: &Ctx) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Some(key) = ctx.key.as_ref() else { return out };
    let cancel = CancelToken::new();
    let plain = pattern(600, 0x4001);
    for (armor, compress) in [(true, true), (false, true), (true, false)] {
        let mut buf = Vec::new();
        let mut rd: &[u8] = &plain;
        let opts = PgpEncryptOptions { armor, compress, filename: Some("report.txt".into()), timestamp: 1_700_000_000, cipher_alg: 9 };
        if encrypt_symmetric(&mut rd, b"pw", &opts, &cancel, &mut none_progress, &mut buf).is_ok() {
            out.push(buf);
        }
    }
    let mut buf = Vec::new();
    let mut rd: &[u8] = &plain;
    let opts = PgpEncryptOptions { armor: true, compress: true, filename: Some("report.txt".into()), timestamp: 1_700_000_000, cipher_alg: 9 };
    if encrypt_to_keys(&mut rd, &[key], &opts, &cancel, &mut none_progress, &mut buf).is_ok() {
        out.push(buf);
    }
    out
}

fn seeds_key(ctx: &Ctx) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Some(key) = ctx.key.as_ref() else { return out };
    out.push(key.armor_public.clone().into_bytes());
    if let Some(sec) = key.armor_secret.as_deref() {
        out.push(sec.as_bytes().to_vec());
    }
    // 裸二进制密钥包：变异几乎总能穿过 Armor/CRC，直达包解析、MPI、S2K 与自签名校验
    if let Ok(blk) = armor_decode(&key.armor_public) {
        out.push(blk.data);
    }
    if let Some(sec) = key.armor_secret.as_deref() {
        if let Ok(blk) = armor_decode(sec) {
            out.push(blk.data);
        }
    }
    out
}

fn seeds_vault() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let kdf = KdfSpec::Argon2id { m_kib: 16 * 1024, t: 1, p: 1 };
    if let Ok(mut v) = Vault::create(b"pw", kdf) {
        let _ = v.add_key("seed-symmetric", "symmetric", &lfem_core::vault::random_symmetric_material());
        let _ = v.add_key("seed-raw", "raw", &serde_json::json!({"key": "c2VlZA==", "bytes": 4}));
        let _ = v.add_kek_wrap("seed-os-kek", &[7u8; 32]);
        if let Ok(s) = v.to_json() {
            out.push(s.into_bytes());
        }
    }
    out
}

fn seeds_audit() -> Vec<Vec<u8>> {
    let mut log = AuditLog::new();
    let _ = log.append_at(1_700_000_000, "vault.unlock", Some("fuzz"), serde_json::json!({"kdf": "argon2id"}));
    let _ = log.append_at(1_700_000_060, "key.add", None, serde_json::json!({"id": "k-0001", "kind": "pgp"}));
    let _ = log.append_at(1_700_000_120, "key.revoke", Some("fuzz"), serde_json::json!({"id": "k-0001", "reason": "seed"}));
    let text = log.entries().iter().filter_map(|e| serde_json::to_string(e).ok()).collect::<Vec<_>>().join("\n") + "\n";
    vec![text.into_bytes()]
}

fn seeds_cbor() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let map = Cbor::Map(vec![
        (Cbor::Int(1), Cbor::Int(2)),
        (Cbor::Int(3), Cbor::Int(-7)),
        (Cbor::Int(-1), Cbor::Int(1)),
        (Cbor::Int(-2), Cbor::Bytes(pattern(32, 1))),
        (Cbor::Int(-3), Cbor::Bytes(pattern(32, 2))),
    ]);
    out.push(cbor_to_vec(&map));
    // 深嵌套（40 层）
    let mut v = Cbor::Int(0);
    for i in 0..40 {
        v = if i % 2 == 0 {
            Cbor::Array(vec![v, Cbor::Text(format!("lvl{i}"))])
        } else {
            Cbor::Map(vec![(Cbor::Text("k".into()), v)])
        };
    }
    out.push(cbor_to_vec(&v));
    out.push(cbor_to_vec(&Cbor::Tag(
        55799,
        Box::new(Cbor::Array(vec![Cbor::Bool(true), Cbor::Null, Cbor::Float(1.5), Cbor::Int(-1_000_000), Cbor::Bytes(vec![0u8; 64])])),
    )));
    let raws: Vec<Vec<u8>> = vec![
        vec![0x5f, 0x42, 0x01, 0x02, 0xff],                         // 不定长字节串
        vec![0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff], // 声明超大字节串长度
        vec![0x9f, 0x01, 0x02, 0x9f, 0x03, 0xff, 0xff],             // 不定长数组（嵌套）
        vec![0xbf, 0x61, b'a', 0x01, 0xff],                         // 不定长映射
        vec![0xba, 0xff, 0xff, 0xff, 0xff],                         // 超大映射条目数
        vec![0xfb, 0x7f, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // float64 NaN
        vec![0xfa, 0x7f, 0xc0, 0x00, 0x00],                         // float32 NaN
        vec![0x7b, 0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff], // 超大文本串长度
        vec![0x1c],
        vec![0x1d],
        vec![0x1e],
        vec![0xff],
        vec![0xf8, 0x20],
        vec![0xf9, 0x00, 0x00],
        vec![0xd8, 0x40],
        vec![0x81],
        vec![0xa1, 0x01],
        vec![],
    ];
    out.extend(raws);
    out
}

fn seeds_cose() -> Vec<Vec<u8>> {
    let mut out = vec![cose_valid()];
    let gx = unhex("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296");
    let gy = unhex("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5");
    // 不带 alg 字段
    out.push(cbor_to_vec(&Cbor::Map(vec![
        (Cbor::Int(1), Cbor::Int(2)),
        (Cbor::Int(-1), Cbor::Int(1)),
        (Cbor::Int(-2), Cbor::Bytes(gx)),
        (Cbor::Int(-3), Cbor::Bytes(gy)),
    ])));
    out.push(pattern(64, 0x9001));
    out
}

fn authdata_seed(flags: u8) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&pattern(32, 0xA001));
    v.push(flags);
    v.extend_from_slice(&42u32.to_be_bytes());
    if flags & 0x40 != 0 {
        v.extend_from_slice(&[0x11u8; 16]);
        let cred = pattern(32, 0xA002);
        v.extend_from_slice(&(cred.len() as u16).to_be_bytes());
        v.extend_from_slice(&cred);
        v.extend_from_slice(&cose_valid());
    }
    if flags & 0x80 != 0 {
        v.extend_from_slice(&cbor_to_vec(&Cbor::Map(vec![(Cbor::Text("credProtect".into()), Cbor::Int(2))])));
    }
    v
}

fn seeds_authdata() -> Vec<Vec<u8>> {
    vec![authdata_seed(0x01), authdata_seed(0x45), authdata_seed(0x41), authdata_seed(0xC5)]
}

fn seeds_for(target: &str, ctx: &Ctx) -> Vec<Vec<u8>> {
    match target {
        "container" => seeds_container(),
        "armor" => seeds_armor(),
        "pgp-packets" => seeds_packets(ctx),
        "pgp-message" => seeds_message(ctx),
        "pgp-key" => seeds_key(ctx),
        "vault" => seeds_vault(),
        "audit" => seeds_audit(),
        "cbor" => seeds_cbor(),
        "cose" => seeds_cose(),
        "authdata" => seeds_authdata(),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 变异器
// ---------------------------------------------------------------------------

const INTERESTING_BYTES: [u8; 16] = [0x00, 0x01, 0x02, 0x07, 0x08, 0x10, 0x1f, 0x20, 0x40, 0x5f, 0x7f, 0x80, 0xc0, 0xdf, 0xfe, 0xff];
const INTERESTING_U32: [u32; 8] = [0, 1, 2, 0x7fff_ffff, 0xffff_ffff, 0x0000_ffff, 0xffff_0000, 0x0001_0000];

fn mutate(seed: &[u8], pool: &[Vec<u8>], rng: &mut Rng) -> Vec<u8> {
    let mut data = seed.to_vec();
    if data.len() > MAX_INPUT {
        data.truncate(MAX_INPUT);
    }
    let rounds = 1 + rng.below(4) as usize;
    for _ in 0..rounds {
        if data.is_empty() {
            data.push(rng.next() as u8);
            continue;
        }
        let len = data.len();
        match rng.below(12) {
            0 => {
                // 单比特翻转
                let i = rng.below(len as u64) as usize;
                data[i] ^= 1u8 << (rng.below(8) as u32);
            }
            1 => {
                // 有趣字节替换
                let i = rng.below(len as u64) as usize;
                data[i] = INTERESTING_BYTES[rng.below(INTERESTING_BYTES.len() as u64) as usize];
            }
            2 => {
                // 删除一段
                if len > 1 {
                    let start = rng.below(len as u64) as usize;
                    let maxdel = (len - start).min(64).max(1);
                    let n = 1 + rng.below(maxdel as u64) as usize;
                    let end = (start + n).min(len);
                    data.drain(start..end);
                }
            }
            3 => {
                // 插入一段
                let pos = rng.below(len as u64 + 1) as usize;
                let n = 1 + rng.below(8) as usize;
                let ins: Vec<u8> = (0..n)
                    .map(|_| {
                        if rng.below(2) == 0 {
                            INTERESTING_BYTES[rng.below(INTERESTING_BYTES.len() as u64) as usize]
                        } else {
                            rng.next() as u8
                        }
                    })
                    .collect();
                data.splice(pos..pos, ins);
            }
            4 => {
                // 复制一段并插入
                let start = rng.below(len as u64) as usize;
                let maxn = (len - start).min(64).max(1);
                let n = 1 + rng.below(maxn as u64) as usize;
                let end = (start + n).min(len);
                let chunk = data[start..end].to_vec();
                let pos = rng.below(len as u64 + 1) as usize;
                data.splice(pos..pos, chunk);
            }
            5 => {
                // 与语料池里另一颗种子拼接
                if !pool.is_empty() {
                    let other = &pool[rng.below(pool.len() as u64) as usize];
                    if !other.is_empty() {
                        let cut = rng.below(len as u64 + 1) as usize;
                        let from = rng.below(other.len() as u64) as usize;
                        let take = (other.len() - from).min(256).max(1);
                        let end = (from + take).min(other.len());
                        data.truncate(cut);
                        data.extend_from_slice(&other[from..end]);
                    }
                }
            }
            6 => {
                // 截断
                let n = rng.below(len as u64) as usize;
                data.truncate(n);
            }
            7 => {
                // 连续填充 0x00 / 0xFF
                let start = rng.below(len as u64) as usize;
                let b = if rng.below(2) == 0 { 0u8 } else { 0xff };
                let n = (1 + rng.below(32) as usize).min(len - start);
                for x in &mut data[start..start + n] {
                    *x = b;
                }
            }
            8 => {
                // 改写一个 32 位长度字段（大端/小端，有趣值或随机）
                if len >= 4 {
                    let pos = rng.below(len as u64 - 3) as usize;
                    let v = if rng.below(2) == 0 {
                        INTERESTING_U32[rng.below(INTERESTING_U32.len() as u64) as usize]
                    } else {
                        rng.next() as u32
                    };
                    let bytes = if rng.below(2) == 0 { v.to_be_bytes() } else { v.to_le_bytes() };
                    data[pos..pos + 4].copy_from_slice(&bytes);
                }
            }
            9 => {
                // 随机覆盖一小段
                let start = rng.below(len as u64) as usize;
                let n = (1 + rng.below(16) as usize).min(len - start);
                for x in &mut data[start..start + n] {
                    *x = rng.next() as u8;
                }
            }
            10 => {
                // 多处比特翻转
                let k = 1 + rng.below(4);
                for _ in 0..k {
                    let i = rng.below(len as u64) as usize;
                    data[i] ^= 1u8 << (rng.below(8) as u32);
                }
            }
            _ => {
                // 交换两个字节
                let i = rng.below(len as u64) as usize;
                let j = rng.below(len as u64) as usize;
                data.swap(i, j);
            }
        }
        if data.len() > MAX_INPUT {
            data.truncate(MAX_INPUT);
        }
    }
    data
}

// ---------------------------------------------------------------------------
// 目标：只调用解析入口，不关心业务结果；任何输入都不得 panic
// ---------------------------------------------------------------------------

/// 限制 Argon2/PBKDF2 预算，避免变异出来的头部参数把测试拖死
fn kdf_affordable(k: &KdfSpec) -> bool {
    match *k {
        KdfSpec::Argon2id { m_kib, t, p } => m_kib <= 32 * 1024 && t <= 2 && p <= 2,
        KdfSpec::Pbkdf2Sha256 { iterations } => iterations <= 200_000,
    }
}

/// 丢弃型写入器：超过上限直接报错，防止解压炸弹撑爆内存/磁盘
struct CapSink {
    written: usize,
    cap: usize,
}

impl Write for CapSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written.saturating_add(buf.len()) > self.cap {
            return Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "fuzz 输出超过上限"));
        }
        self.written += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn fuzz_container(data: &[u8]) {
    let mut cur = std::io::Cursor::new(data);
    let (header, _hh) = match container::read_header(&mut cur) {
        Ok(v) => v,
        Err(e) => {
            trace(&format!("read_header err: {e}"));
            return;
        }
    };
    trace(&format!("header ok kdf={:?}", header.kdf));
    if let Some(k) = &header.kdf {
        if !kdf_affordable(k) {
            trace("kdf over budget");
            return;
        }
    }
    let _ = header.validate();
    let _ = serde_json::to_string(&header);

    let Ok(reader) = ContainerReader::open(std::io::Cursor::new(data)) else { trace("open failed"); return };
    match reader.unlock_passphrase(b"seed-pass") {
        Ok(mut dec) => {
            trace("unlock ok");
            let mut buf = [0u8; 8192];
            let mut total = 0usize;
            loop {
                match dec.read_plain(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        total += n;
                        if total > (4 << 20) {
                            return;
                        }
                    }
                    Err(e) => { trace(&format!("read_plain err {e}")); return; }
                }
            }
            let _ = dec.finish();
            trace(&format!("decrypt ok bytes={total}"));
        }
        Err(e) => trace(&format!("unlock failed: {e}")),
    }

    // 另一条入口：任意 32 字节内容密钥直接解封
    let Ok(reader) = ContainerReader::open(std::io::Cursor::new(data)) else { return };
    if let Ok(mut dec) = reader.unlock_content_key(&[0u8; 32]) {
        trace("unlock_content_key ok");
        let mut buf = [0u8; 4096];
        let mut calls = 0usize;
        loop {
            match dec.read_plain(&mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    calls += 1;
                    if calls > 128 {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
        let _ = dec.finish();
    }
}

fn fuzz_armor(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(block) = armor_decode(&text) {
        let _ = (block.kind.len(), block.headers.len(), block.data.len());
        let _ = armor_encode(&block.kind, &block.data);
    }
    let cursor = std::io::Cursor::new(data);
    if let Ok(mut rd) = ArmorReader::new(cursor) {
        let _ = (rd.kind().len(), rd.headers().len());
        let mut buf = [0u8; 8192];
        let mut total = 0usize;
        loop {
            match rd.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    total += n;
                    if total > (256 << 10) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }
}

fn fuzz_packets(data: &[u8]) {
    let mut cur = std::io::Cursor::new(data);
    for _ in 0..64 {
        let Ok(Some(h)) = read_packet_header(&mut cur) else { break };
        let _ = h.tag;
        let mut body = BodyReader::new(&mut cur, h.len);
        let mut buf = [0u8; 4096];
        let mut total = 0usize;
        let mut stop = false;
        loop {
            match body.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    total += n;
                    if total > (1 << 20) {
                        stop = true;
                        break;
                    }
                }
                Err(_) => {
                    stop = true;
                    break;
                }
            }
        }
        drop(body);
        if stop {
            break;
        }
    }
}

fn fuzz_pgp_message(data: &[u8]) {
    let cancel = CancelToken::new();
    let mut sink = CapSink { written: 0, cap: 1 << 20 };
    let mut cur = std::io::Cursor::new(data);
    let _ = decrypt_message(&mut cur, &[], Some(b"pw"), &cancel, &mut none_progress, &mut sink);
}

fn inspect_key(k: &PgpKey) {
    let _ = k.fingerprint_hex();
    let _ = k.key_id_hex();
    let _ = k.short_id();
    let _ = k.primary_uid();
    let _ = k.is_locked();
    let _ = k.verify_candidates().len();
    let _ = k.encryption_key().map(|e| e.key_id_hex());
    let _ = k.signing_key().map(|e| e.key_id_hex());
    let _ = k.decryption_key_ids();
    let _ = k.export_secret_armor();
    let _ = k.user_ids.len() + k.subkeys.len();
}

/// Armor 或裸二进制都接受：同时走公钥入口与（宽松）私钥入口
fn fuzz_pgp_key(data: &[u8]) {
    if let Ok(k) = parse_public_key_bytes(data) {
        inspect_key(&k);
    }
    if let Ok(k) = parse_secret_key_bytes_lenient(data, Some(b"pw")) {
        inspect_key(&k);
    }
}

/// 从变异后的 Vault JSON 里检查所有口令封套的 KDF 参数是否在预算内
fn vault_kdfs_affordable(data: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(data) else { return false };
    let Some(arr) = val.get("wraps").and_then(|w| w.as_array()) else { return true };
    for w in arr {
        let Some(kdf) = w.get("kdf") else { continue };
        let algo = kdf.get("algo").and_then(|a| a.as_str()).unwrap_or("");
        let ok = match algo {
            "argon2id" => {
                let m = kdf.get("m_kib").and_then(|x| x.as_u64()).unwrap_or(u64::MAX);
                let t = kdf.get("t").and_then(|x| x.as_u64()).unwrap_or(u64::MAX);
                let p = kdf.get("p").and_then(|x| x.as_u64()).unwrap_or(u64::MAX);
                m <= 32 * 1024 && t <= 2 && p <= 2
            }
            "pbkdf2-sha256" => kdf.get("iterations").and_then(|x| x.as_u64()).unwrap_or(u64::MAX) <= 200_000,
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

fn fuzz_vault(data: &[u8]) {
    let Ok(mut v) = Vault::from_bytes(data) else { return };
    let _ = (v.is_locked(), v.vault_id().len(), v.generation(), v.auto_lock_secs());
    let _ = v.wraps().len();
    let _ = v.keys().len();
    let _ = v.tick(u64::MAX / 2);
    if !vault_kdfs_affordable(data) {
        return;
    }
    if v.unlock_with_passphrase(b"pw").is_ok() {
        let _ = v.to_json();
        for k in v.keys() {
            if let Ok(m) = v.get_key_material(&k.id) {
                let _ = m.to_string().len();
            }
        }
        let _ = v.unlock_with_kek(&[7u8; 32]);
    }
}

fn fuzz_audit(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(log) = AuditLog::from_jsonl(&text) {
        let _ = log.len();
        let _ = log.head_hash();
        let _ = log.anchor();
        let _ = log.entries().len();
    }
}

fn walk_cbor(v: &Cbor, depth: usize) {
    if depth > 64 {
        return;
    }
    match v {
        Cbor::Array(items) => {
            for x in items {
                walk_cbor(x, depth + 1);
            }
        }
        Cbor::Map(pairs) => {
            for (k, val) in pairs {
                walk_cbor(k, depth + 1);
                walk_cbor(val, depth + 1);
            }
        }
        Cbor::Tag(_, inner) => walk_cbor(inner, depth + 1),
        _ => {}
    }
}

fn fuzz_cbor(data: &[u8]) {
    if let Ok(v) = cbor_decode_exact(data) {
        let _ = cbor_to_vec(&v).len();
        walk_cbor(&v, 0);
    }
}

fn fuzz_cose(data: &[u8]) {
    if let Ok(k) = CoseEc2Key::from_cose(data) {
        let _ = k.sec1_uncompressed().len();
        let _ = k.to_cose().len();
        let _ = k.verifying_key().map(|v| v.to_encoded_point(false).as_bytes().len());
    }
}

fn fuzz_authdata(data: &[u8]) {
    if let Ok(ad) = AuthData::parse(data) {
        let _ = (ad.user_present(), ad.user_verified(), ad.has_attested_credential(), ad.has_extensions(), ad.sign_count);
        let _ = ad.rp_id_hash[0];
        if let Some(pk) = &ad.credential_public_key {
            if let Ok(k) = CoseEc2Key::from_cose(pk) {
                let _ = k.to_cose().len();
            }
        }
        if let Some(ext) = &ad.extensions {
            let _ = cbor_decode_exact(ext).is_ok();
        }
    }
}

fn run_target(target: &str, data: &[u8]) {
    match target {
        "container" => fuzz_container(data),
        "armor" => fuzz_armor(data),
        "pgp-packets" => fuzz_packets(data),
        "pgp-message" => fuzz_pgp_message(data),
        "pgp-key" => fuzz_pgp_key(data),
        "vault" => fuzz_vault(data),
        "audit" => fuzz_audit(data),
        "cbor" => fuzz_cbor(data),
        "cose" => fuzz_cose(data),
        "authdata" => fuzz_authdata(data),
        _ => {}
    }
}

fn describe_target(t: &str) -> &'static str {
    match t {
        "container" => "LFEM v3 容器：read_header + 口令解锁 + 流式解密/解压 + footer 校验",
        "armor" => "ASCII Armor：armor_decode（整块）与 ArmorReader（流式、CRC-24）",
        "pgp-packets" => "OpenPGP 包层：read_packet_header + BodyReader（定长/部分长度/不定长）",
        "pgp-message" => "OpenPGP 报文：decrypt_message（PKESK/SKESK、S2K、CFB、压缩、MDC）",
        "pgp-key" => "OpenPGP 密钥：parse_public_key_bytes / parse_secret_key_bytes_lenient（Armor/裸包、S2K、自签名与绑定）",
        "vault" => "密钥库 JSON：Vault::from_bytes + 口令/Kek 解封 + 取密钥材料 + tick",
        "audit" => "审计日志 JSONL：AuditLog::from_jsonl（逐行反序列化 + 哈希链校验）",
        "cbor" => "WebAuthn CBOR：cbor_decode_exact + 重新编码 + 深度遍历",
        "cose" => "COSE_Key：CoseEc2Key::from_cose + 曲线点校验 + 回编码",
        "authdata" => "authenticatorData：AuthData::parse + 内嵌 COSE 公钥/扩展解析",
        _ => "",
    }
}

/// 慢目标（每样本要做 RSA 解析或 16M 次哈希的 S2K）少跑一些
fn effective_iters(target: &str, iters: u64) -> u64 {
    match target {
        "pgp-key" => iters.min(3000),
        "pgp-message" => iters.min(1200),
        _ => iters,
    }
}

// ---------------------------------------------------------------------------
// 命令行
// ---------------------------------------------------------------------------

struct Config {
    iters: u64,
    seed: u64,
    targets: Vec<String>,
    max_seconds: Option<u64>,
    work: Option<String>,
    replay: Option<String>,
    list: bool,
    help: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { iters: DEFAULT_ITERS, seed: DEFAULT_SEED, targets: Vec::new(), max_seconds: None, work: None, replay: None, list: false, help: false }
    }
}

fn parse_u64(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(b) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        u64::from_str_radix(b, 2).ok()
    } else {
        s.parse::<u64>().ok()
    }
}

fn print_help() {
    println!(
        "lfem-fuzz — LFEM 确定性变异模糊测试器\n\n\
用法:\n  \
lfem-fuzz [选项]\n  \
lfem-fuzz --replay <样本.bin> --target <名称>\n  \
lfem-fuzz --list\n\n\
选项:\n  \
--iters <N>          每个目标的迭代次数（默认 {DEFAULT_ITERS}；pgp-key 上限 3000，pgp-message 上限 1200）\n  \
--seed <N>           变异种子（十进制或 0x 十六进制，默认 0x{DEFAULT_SEED:X}）\n  \
--target <名称>      只跑指定目标（可重复）；默认全部\n  \
--max-seconds <N>    每个目标的时间上限（秒），到点提前收尾\n  \
--work <目录>        工作目录（默认取 LFEM_WORK_DIR，再兜底 E:/lfem-build）；语料/崩溃/摘要写到 <目录>/fuzz\n  \
--replay <文件>      回放一个崩溃样本：复现 panic 退出码 1，安全处理退出码 0\n  \
--list               列出全部目标与说明\n  \
-h, --help           显示本帮助\n\n\
退出码: 0 通过 / 1 发现或复现崩溃 / 2 用法错误\n\
产物:   <work>/fuzz/corpus/<target>-<n>.bin  语料快照\n        \
<work>/fuzz/crashes/<target>-seed<hex>-iter<n>.bin(.txt)  崩溃样本与复现命令\n        \
<work>/fuzz/last-run.json  本次运行摘要"
    );
}

fn parse_args(raw: &[String]) -> std::result::Result<Config, String> {
    let mut cfg = Config::default();
    let mut i = 0;
    let take = |i: &mut usize, opt: &str| -> std::result::Result<String, String> {
        *i += 1;
        raw.get(*i).cloned().ok_or_else(|| format!("选项 {opt} 缺少数值"))
    };
    while i < raw.len() {
        let a = raw[i].as_str();
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k, Some(v.to_string())),
            _ => (a, None),
        };
        let value = |i: &mut usize, opt: &str| -> std::result::Result<String, String> {
            match inline.clone() {
                Some(v) => Ok(v),
                None => take(i, opt),
            }
        };
        match key {
            "--iters" => cfg.iters = parse_u64(&value(&mut i, "--iters")?).ok_or("--iters 需要非负整数")?,
            "--seed" => cfg.seed = parse_u64(&value(&mut i, "--seed")?).ok_or("--seed 需要整数（可用 0x 前缀）")?,
            "--target" => cfg.targets.push(value(&mut i, "--target")?),
            "--max-seconds" => cfg.max_seconds = Some(parse_u64(&value(&mut i, "--max-seconds")?).ok_or("--max-seconds 需要非负整数")?),
            "--work" => cfg.work = Some(value(&mut i, "--work")?),
            "--replay" => cfg.replay = Some(value(&mut i, "--replay")?),
            "--list" => cfg.list = true,
            "--help" | "-h" => cfg.help = true,
            other => return Err(format!("未知选项 `{other}`（--help 查看用法）")),
        }
        i += 1;
    }
    Ok(cfg)
}

fn resolve_work(cfg: &Config) -> PathBuf {
    let w = cfg
        .work
        .clone()
        .or_else(|| std::env::var("LFEM_WORK_DIR").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "E:/lfem-build".to_string());
    PathBuf::from(w)
}

struct TargetReport {
    target: String,
    iters: u64,
    execs: u64,
    crashes: u64,
    elapsed_secs: f64,
    per_sec: f64,
    first_crash: Option<String>,
}

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let cfg = match parse_args(&raw) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("参数错误：{e}");
            return 2;
        }
    };
    if cfg.help {
        print_help();
        return 0;
    }
    if cfg.list {
        for t in TARGETS {
            println!("{t:<12} {}", describe_target(t));
        }
        return 0;
    }
    for t in &cfg.targets {
        if !TARGETS.contains(&t.as_str()) {
            eprintln!("未知目标 `{t}`（--list 查看可选目标）");
            return 2;
        }
    }
    if cfg.iters == 0 {
        eprintln!("参数错误：--iters 必须大于 0");
        return 2;
    }

    let work = resolve_work(&cfg);
    let fuzz_root = work.join("fuzz");
    let corpus_dir = fuzz_root.join("corpus");
    let crashes_dir = fuzz_root.join("crashes");
    for d in [&fuzz_root, &corpus_dir, &crashes_dir] {
        if let Err(e) = std::fs::create_dir_all(d) {
            eprintln!("无法创建目录 {}：{e}", d.display());
            return 2;
        }
    }
    // 静默 panic 输出：我们自己在 catch_unwind 里记录
    std::panic::set_hook(Box::new(|_| {}));

    // ---- --replay：回放崩溃样本 ----
    if let Some(replay) = &cfg.replay {
        if cfg.targets.len() != 1 {
            eprintln!("参数错误：--replay 需要且只能配一个 --target");
            return 2;
        }
        let target = cfg.targets[0].as_str();
        let path = Path::new(replay);
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("无法读取样本 {}：{e}", path.display());
                return 2;
            }
        };
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| run_target(target, &data)));
        return match outcome {
            Ok(()) => {
                println!("回放 {target}（{} 字节）：未复现崩溃，输入被安全处理。", data.len());
                0
            }
            Err(p) => {
                println!("回放 {target}（{} 字节）：复现崩溃 → panic: {}", data.len(), payload_msg(&*p));
                1
            }
        };
    }

    // ---- 选定目标 ----
    let selected: Vec<&'static str> = if cfg.targets.is_empty() {
        TARGETS.to_vec()
    } else {
        let mut v: Vec<&'static str> = Vec::new();
        for t in &cfg.targets {
            if let Some(found) = TARGETS.iter().find(|x| **x == t.as_str()) {
                if !v.contains(found) {
                    v.push(found);
                }
            }
        }
        v
    };

    println!("LFEM fuzz — 确定性变异模糊测试");
    println!("  工作目录 : {}", fuzz_root.display());
    println!("  种子     : 0x{:x}   每目标迭代: {}", cfg.seed, cfg.iters);
    if let Some(ms) = cfg.max_seconds {
        println!("  时间上限 : 每目标 {ms}s");
    }

    // ---- 语料 ----
    let need_key = selected.iter().any(|t| matches!(*t, "pgp-key" | "pgp-message" | "pgp-packets"));
    let mut ctx = Ctx { key: None };
    if need_key {
        let t0 = Instant::now();
        let kg = KeyGenOptions { user_id: "LFEM Fuzz Seed <fuzz-seed@example.invalid>".into(), bits: 2048, passphrase: Some("pw".into()), created: 1_700_000_000 };
        match generate_rsa_key(&kg) {
            Ok(k) => {
                println!("  [语料] 已生成临时 RSA-2048 种子密钥（{:.2}s，仅用于本次模糊测试）", t0.elapsed().as_secs_f64());
                ctx.key = Some(k);
            }
            Err(e) => {
                eprintln!("无法生成 PGP 种子密钥：{e}");
                return 2;
            }
        }
    }

    let mut reports: Vec<TargetReport> = Vec::new();
    let mut crash_files: Vec<String> = Vec::new();
    let mut total_execs: u64 = 0;
    let mut total_crashes: u64 = 0;
    let run_start = Instant::now();

    for target in &selected {
        let seeds = seeds_for(target, &ctx);
        if seeds.is_empty() {
            println!("[{target:<11}] 无可用语料，跳过");
            continue;
        }
        // 语料快照（便于事后复现/扩充），最多保存 16 个、每个不超过 MAX_INPUT
        for (i, s) in seeds.iter().enumerate().take(16) {
            let path = corpus_dir.join(format!("{target}-{i}.bin"));
            let _ = std::fs::write(path, &s[..s.len().min(MAX_INPUT)]);
        }

        let iters = effective_iters(target, cfg.iters);
        let mut rng = Rng::new(cfg.seed ^ fnv1a(target));
        let start = Instant::now();
        let deadline = cfg.max_seconds.map(|s| Duration::from_secs(s));
        let mut execs = 0u64;
        let mut crashes = 0u64;
        let mut first_crash: Option<String> = None;

        for iter in 0..iters {
            if let Some(d) = deadline {
                if start.elapsed() >= d {
                    break;
                }
            }
            let base = &seeds[(iter as usize) % seeds.len()];
            let input = mutate(base, &seeds, &mut rng);
            execs += 1;
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| run_target(target, &input)));
            if let Err(p) = outcome {
                let msg = payload_msg(&*p);
                crashes += 1;
                if crashes <= MAX_CRASHES_KEPT_PER_TARGET as u64 {
                    let stem = format!("{target}-seed{:x}-iter{iter}", cfg.seed);
                    let bin_path = crashes_dir.join(format!("{stem}.bin"));
                    let txt_path = crashes_dir.join(format!("{stem}.txt"));
                    let _ = std::fs::write(&bin_path, &input);
                    let bin_disp = bin_path.to_string_lossy().replace('\\', "/");
                    let work_disp = work.to_string_lossy().replace('\\', "/");
                    let txt = format!(
                        "target: {target}\nseed: 0x{:x}\niter: {iter}\ninput_bytes: {}\npanic: {msg}\nrepro: lfem-fuzz --work {work_disp} --target {target} --replay {bin_disp}\n",
                        cfg.seed,
                        input.len()
                    );
                    let _ = std::fs::write(&txt_path, txt);
                    crash_files.push(bin_disp);
                }
                if first_crash.is_none() {
                    first_crash = Some(msg.clone());
                    println!("[{target:<11}] !! 第 {iter} 次迭代触发 panic：{msg}");
                    println!("             样本已写入 {}", crashes_dir.display());
                }
                if crashes as usize >= MAX_CRASHES_KEPT_PER_TARGET {
                    break;
                }
            }
        }

        let elapsed = start.elapsed().as_secs_f64();
        let per_sec = if elapsed > 0.0 { execs as f64 / elapsed } else { execs as f64 };
        total_execs += execs;
        total_crashes += crashes;
        println!(
            "[{target:<11}] 执行 {execs:>5} / 迭代 {iters:<5}  崩溃 {crashes}  {elapsed:.2}s  ({per_sec:.0}/s){}",
            if crashes > 0 { "  <-- 需修复" } else { "" }
        );
        reports.push(TargetReport { target: target.to_string(), iters, execs, crashes, elapsed_secs: (elapsed * 1000.0).round() / 1000.0, per_sec: per_sec.round(), first_crash });
    }

    let total_secs = run_start.elapsed().as_secs_f64();
    println!("—— 合计：执行 {total_execs} 次，崩溃 {total_crashes} 个，用时 {total_secs:.2}s ——");
    if total_crashes == 0 {
        println!("结论：未发现 panic / 崩溃（不变量：任意字节输入只返回 Ok 或 Err）。");
    } else {
        println!("结论：发现 {total_crashes} 个崩溃，样本在 {}，可用 --replay 复现。", crashes_dir.display());
    }

    // ---- 摘要 JSON ----
    let mut by_target: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for r in &reports {
        by_target.insert(
            r.target.clone(),
            serde_json::json!({
                "iters": r.iters,
                "execs": r.execs,
                "crashes": r.crashes,
                "elapsed_secs": r.elapsed_secs,
                "per_sec": r.per_sec,
                "first_crash": r.first_crash,
            }),
        );
    }
    let summary = serde_json::json!({
        "tool": "lfem-fuzz",
        "version": env!("CARGO_PKG_VERSION"),
        "seed": format!("0x{:x}", cfg.seed),
        "seed_u64": cfg.seed,
        "requested_iters": cfg.iters,
        "max_seconds": cfg.max_seconds,
        "work_dir": fuzz_root.to_string_lossy().replace('\\', "/"),
        "total_execs": total_execs,
        "total_crashes": total_crashes,
        "elapsed_secs": (total_secs * 1000.0).round() / 1000.0,
        "execs_per_sec": if total_secs > 0.0 { (total_execs as f64 / total_secs).round() } else { 0.0 },
        "targets": by_target,
        "crash_samples": crash_files,
        "finished_at_unix": lfem_core::util::now_unix(),
    });
    let summary_path = fuzz_root.join("last-run.json");
    match std::fs::write(&summary_path, serde_json::to_string_pretty(&summary).unwrap_or_default()) {
        Ok(()) => println!("摘要已写入 {}", summary_path.display()),
        Err(e) => eprintln!("摘要写入失败：{e}"),
    }

    if total_crashes > 0 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_and_mutation_are_deterministic() {
        let seeds = vec![b"-----BEGIN PGP MESSAGE-----\n\nAAAA\n-----END PGP MESSAGE-----\n".to_vec()];
        let mut a = Rng::new(DEFAULT_SEED);
        let mut b = Rng::new(DEFAULT_SEED);
        for _ in 0..50 {
            let x = mutate(&seeds[0], &seeds, &mut a);
            let y = mutate(&seeds[0], &seeds, &mut b);
            assert_eq!(x, y, "同一 seed 的变异序列必须一致");
            assert!(x.len() <= MAX_INPUT);
        }
        // 不同 seed 应产生不同序列
        let mut c = Rng::new(DEFAULT_SEED ^ 1);
        assert_ne!(mutate(&seeds[0], &seeds, &mut a), mutate(&seeds[0], &seeds, &mut c));
        // 超长输入必须被截断到上限
        let big = vec![b'A'; MAX_INPUT * 2];
        let mut r = Rng::new(7);
        assert!(mutate(&big, &[big.clone()], &mut r).len() <= MAX_INPUT);
    }

    #[test]
    fn mutated_armor_cbor_and_keys_never_panic() {
        let seeds = seeds_armor();
        let mut r = Rng::new(0xABCD);
        for _ in 0..300 {
            let input = mutate(&seeds[0], &seeds, &mut r);
            assert!(std::panic::catch_unwind(|| run_target("armor", &input)).is_ok());
        }
        let cs = seeds_cbor();
        let mut r = Rng::new(0x1234);
        for _ in 0..300 {
            let base = &cs[0];
            let input = mutate(base, &cs, &mut r);
            assert!(std::panic::catch_unwind(|| run_target("cbor", &input)).is_ok());
        }
        let asd = seeds_authdata();
        let mut r = Rng::new(0x55AA);
        for _ in 0..300 {
            let input = mutate(&asd[3], &asd, &mut r);
            assert!(std::panic::catch_unwind(|| run_target("authdata", &input)).is_ok());
        }
    }

    #[test]
    fn kdf_budget_gate_and_seed_sanity() {
        assert!(kdf_affordable(&KdfSpec::Argon2id { m_kib: 32 * 1024, t: 2, p: 2 }));
        assert!(!kdf_affordable(&KdfSpec::Argon2id { m_kib: 1024 * 1024, t: 3, p: 1 }));
        assert!(!kdf_affordable(&KdfSpec::Argon2id { m_kib: 16 * 1024, t: 3, p: 1 }));
        assert!(!kdf_affordable(&KdfSpec::Pbkdf2Sha256 { iterations: 600_000 }));
        assert!(kdf_affordable(&KdfSpec::Pbkdf2Sha256 { iterations: 100_000 }));

        let v = seeds_vault();
        assert!(!v.is_empty(), "vault 种子应能构造");
        assert!(vault_kdfs_affordable(&v[0]));
        assert!(!vault_kdfs_affordable(
            b"{\"wraps\":[{\"kdf\":{\"algo\":\"argon2id\",\"m_kib\":1048576,\"t\":4,\"p\":1}}]}"
        ));
        assert!(vault_kdfs_affordable(b"{}"));

        // 非 ASCII Armor 文本（F-1 回归形态）不得 panic
        let bad = b"-----BEGIN PGP MESSAGE-----\n\nAAAA\xe4\xb8\xad\xe4\xb8\xadAAAA\n=AAAA\n-----END PGP MESSAGE-----\n";
        assert!(std::panic::catch_unwind(|| run_target("armor", bad)).is_ok());
    }
}
