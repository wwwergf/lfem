//! LFEM v3 流式认证容器（magic `LFEM3STR`）。
//!
//! 设计目标：**恒定内存**处理任意大小文件、无 256MB 上限、可顺序流式读写（管道/重定向）。
//!
//! ```text
//! +---------------------------------------------------------------+
//! | magic "LFEM3STR" (8B) | header_len u32 LE | header (JSON UTF-8) |
//! +---------------------------------------------------------------+
//! | 分块记录 × n：每块 = plain_len(u32 LE) || AES-256-GCM 密文(plain_len) || 16B tag |
//! +---------------------------------------------------------------+
//! | footer: "LFEM3END"(8B) | chunk_count u64 | sha256(前面全部字节)(32B) | stream_size u64 |
//! +---------------------------------------------------------------+
//! ```
//!
//! 认证细节（STREAM 构造）：
//! - `enc_key  = HKDF-SHA256(CEK, salt, "LFEM3/enc/v1")`
//! - `nonce    = prefix(7B, HKDF 派生) || seq(u32 BE) || last(u8)`，每个分块唯一
//! - `AAD      = header_hash(32B) || seq(u32 BE) || last(u8)`，把头部与块序绑进认证
//! - 只有最后一块 `last=1`：截断到任意块边界都会认证失败；重排/重复由 seq 拦截
//! - footer 的整文件 SHA-256 在流式读完后核对，额外防"尾部追加/替换"
//!
//! `CEK`（内容密钥）两种来源：
//! - `key_mode = "passphrase"`：`CEK = KDF(passphrase, salt)`（Argon2id / PBKDF2）
//! - `key_mode = "wrapped"`：随机 CEK，用每个收件人的 RSA 公钥 OAEP-SHA256 封装（多收件人混合加密）

use crate::crypto::{
    derive_key, hkdf_sha256, open_detached_in_place_for, open_for, seal_detached_in_place_for, seal_for, KdfSpec,
};
use crate::error::{AppError, Code, Result};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use crate::stream::{CancelToken, Progress, Tracker};
use crate::util::{b64_decode, b64_encode, sanitize_file_name};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use rand::rngs::OsRng;
use rsa::pkcs8::EncodePublicKey;
use rsa::{Oaep, RsaPrivateKey, RsaPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::io::{Read, Write};
use zeroize::Zeroize;

pub const MAGIC: &[u8; 8] = b"LFEM3STR";
pub const FOOTER_MAGIC: &[u8; 8] = b"LFEM3END";
pub const FOOTER_LEN: usize = 8 + 8 + 32 + 8;
pub const DEFAULT_CHUNK: usize = 1 << 20;
pub const MIN_CHUNK: usize = 4096;
pub const MAX_CHUNK: usize = 16 << 20;
pub const MAX_HEADER: usize = 1 << 20;
const INFO_ENC: &[u8] = b"LFEM3/enc/v1";
const INFO_NONCE: &[u8] = b"LFEM3/nonce/v1";
const INFO_ECDH: &[u8] = b"LFEM3/ecdh-wrap/v1";
const AAD_ECDH: &[u8] = b"LFEM3/ecdh/wrap";
/// ECDH-P256 收件人条目固定长度：未压缩公钥 65B + nonce 12B + (密文 32B + tag 16B)
pub const ECDH_WRAPPED_LEN: usize = 65 + 12 + 48;

/// 容器可选的对称算法（AEAD 均为 AES-GCM，tag 16B、nonce 12B）。
pub const ALG_AES256GCM: &str = "aes-256-gcm";
pub const ALG_AES192GCM: &str = "aes-192-gcm";
pub const ALG_AES128GCM: &str = "aes-128-gcm";
pub const SYM_ALGS: [&str; 3] = [ALG_AES256GCM, ALG_AES192GCM, ALG_AES128GCM];

/// 容器可选的收件人（非对称封装）算法。
pub const RECIPIENT_RSA_OAEP: &str = "rsa-oaep-sha256";
pub const RECIPIENT_ECDH_P256: &str = "ecdh-p256-hkdf-sha256";

/// 内容密钥/认证密钥的字节长度（AES-256 → 32，AES-192 → 24，AES-128 → 16）。
pub fn sym_key_len(alg: &str) -> Result<usize> {
    match alg {
        ALG_AES256GCM => Ok(32),
        ALG_AES192GCM => Ok(24),
        ALG_AES128GCM => Ok(16),
        // 算法标识「字面合法但本程序不支持」→ E_UNSUPPORTED，与结构损坏（E_FORMAT）区分
        other => Err(AppError::new(Code::Unsupported, format!("不支持的对称算法: {other}"))),
    }
}

/// 收件人条目的算法标识。
pub fn recipient_alg_label(alg: &str) -> &str {
    match alg {
        RECIPIENT_RSA_OAEP => "RSA-OAEP-SHA256",
        RECIPIENT_ECDH_P256 => "ECDH-P256 + HKDF-SHA256",
        other => other,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recipient {
    /// 收件人指纹：SHA-256(SPKI DER) 前 16 字节的 hex
    pub fp: String,
    pub alg: String,
    pub wrapped_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Header {
    pub version: u32,
    pub alg: String,
    /// "passphrase" | "wrapped"
    pub key_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kdf: Option<KdfSpec>,
    pub salt: String,
    pub chunk_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<u64>,
    /// 原始文件大小（提示值；受头部认证保护，但以实际解密流为准）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_size: Option<u64>,
    /// "none" | "deflate"
    pub compression: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<Recipient>,
    pub created: u64,
}

impl Header {
    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| AppError::new(Code::Format, format!("容器头非法：{m}"));
        // 「字段存在且字面合法，但本程序这一代不支持」统一用 E_UNSUPPORTED，
        // 让调用方能把「需要升级程序」（Unsupported）与「文件损坏/被篡改」（Format）分开处理。
        let unsupported = |m: String| AppError::new(Code::Unsupported, format!("容器头不兼容：{m}"));
        if self.version != 3 {
            return Err(unsupported(format!("不支持的版本 {}", self.version)));
        }
        let key_len = sym_key_len(&self.alg).map_err(|e| AppError::new(Code::Unsupported, format!("容器头不兼容：{}", e.msg)))?;
        debug_assert!(matches!(key_len, 16 | 24 | 32));
        if !(MIN_CHUNK..=MAX_CHUNK).contains(&(self.chunk_size as usize)) {
            return Err(bad(format!("chunk_size 越界: {}", self.chunk_size)));
        }
        if !matches!(self.compression.as_str(), "none" | "deflate") {
            return Err(unsupported(format!("不支持的压缩标识 {}", self.compression)));
        }
        let salt = b64_decode(&self.salt).map_err(|_| bad("salt 不是合法 base64".into()))?;
        if salt.len() != 32 {
            return Err(bad(format!("salt 长度应为 32，实际 {}", salt.len())));
        }
        match self.key_mode.as_str() {
            "passphrase" => {
                let kdf = self.kdf.as_ref().ok_or_else(|| bad("口令模式缺少 kdf".into()))?;
                kdf.validate()?;
                if !self.recipients.is_empty() {
                    return Err(bad("口令模式不应带 recipients".into()));
                }
            }
            "wrapped" => {
                if self.kdf.is_some() {
                    return Err(bad("wrapped 模式不应带 kdf".into()));
                }
                self.validate_recipients(&bad)?;
            }
            "hybrid" => {
                let kdf = self.kdf.as_ref().ok_or_else(|| bad("混合模式缺少 kdf".into()))?;
                kdf.validate()?;
                self.validate_recipients(&bad)?;
            }
            other => return Err(unsupported(format!("未知 key_mode `{other}`"))),
        }
        if let Some(n) = &self.name {
            // 安全（H-01）：读取侧必须与写入侧（Encryptor::new）对称校验。
            // 恶意容器可携带 name = "..\..\x" 或绝对路径；若放行，CLI/桌面端
            // 默认解密输出会把攻击者可控的明文写到容器目录之外（路径穿越）。
            if n.len() > 512 || n.contains(['/', '\\', '\0']) || n.chars().any(|c| c.is_control()) {
                return Err(bad("name 非法：过长或含路径分隔符/控制字符".into()));
            }
        }
        Ok(())
    }

    fn validate_recipients(&self, bad: &dyn Fn(String) -> AppError) -> Result<()> {
        if self.recipients.is_empty() || self.recipients.len() > 64 {
            return Err(bad(format!("recipients 数量非法: {}", self.recipients.len())));
        }
        for (i, r) in self.recipients.iter().enumerate() {
            if r.fp.len() != 32 || !r.fp.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(bad(format!("recipients[{i}] 指纹非法")));
            }
            let wk = b64_decode(&r.wrapped_key).map_err(|_| bad(format!("recipients[{i}] wrapped_key 非法 base64")))?;
            match r.alg.as_str() {
                RECIPIENT_RSA_OAEP => {
                    if wk.len() < 64 || wk.len() > 1024 {
                        return Err(bad(format!("recipients[{i}] wrapped_key 长度非法: {}", wk.len())));
                    }
                }
                RECIPIENT_ECDH_P256 => {
                    if wk.len() != ECDH_WRAPPED_LEN || wk[0] != 0x04 {
                        return Err(bad(format!("recipients[{i}] ECDH 封装数据长度非法: {}", wk.len())));
                    }
                }
                other => {
                    return Err(AppError::new(
                        Code::Unsupported,
                        format!("容器头不兼容：recipients[{i}] 算法不受支持: {other}"),
                    ))
                }
            }
        }
        Ok(())
    }
}

/// 指纹：SHA-256(SubjectPublicKeyInfo DER) 的前 16 字节（hex，32 字符）
pub fn rsa_fingerprint(pk: &RsaPublicKey) -> Result<String> {
    let der = pk
        .to_public_key_der()
        .map_err(|e| AppError::new(Code::Internal, format!("SPKI 编码失败: {e}")))?;
    let h = Sha256::digest(der.as_bytes());
    Ok(hex::encode(&h[..16]))
}

pub fn rsa_fingerprint_of_private(sk: &RsaPrivateKey) -> Result<String> {
    rsa_fingerprint(&RsaPublicKey::from(sk))
}

/// P-256 公钥指纹：同样取 SubjectPublicKeyInfo DER 的 SHA-256 前 16 字节（32 个 hex 字符）。
pub fn p256_fingerprint(pk: &p256::PublicKey) -> Result<String> {
    use p256::pkcs8::EncodePublicKey as _;
    let der = pk
        .to_public_key_der()
        .map_err(|e| AppError::new(Code::Internal, format!("P-256 SPKI 编码失败: {e}")))?;
    let h = Sha256::digest(der.as_bytes());
    Ok(hex::encode(&h[..16]))
}

pub fn p256_fingerprint_of_secret(sk: &p256::SecretKey) -> Result<String> {
    p256_fingerprint(&sk.public_key())
}

/// 收件人公钥：RSA（OAEP-SHA256 封装）或 P-256（ECIES 风格：临时 ECDH + HKDF + AES-256-GCM 封装）。
#[derive(Clone)]
pub enum WrapKey {
    Rsa(RsaPublicKey),
    P256(Box<p256::PublicKey>),
}

impl WrapKey {
    pub fn from_rsa(pk: RsaPublicKey) -> Self {
        WrapKey::Rsa(pk)
    }
    pub fn from_p256(pk: p256::PublicKey) -> Self {
        WrapKey::P256(Box::new(pk))
    }
    pub fn alg(&self) -> &'static str {
        match self {
            WrapKey::Rsa(_) => RECIPIENT_RSA_OAEP,
            WrapKey::P256(_) => RECIPIENT_ECDH_P256,
        }
    }
    pub fn fingerprint(&self) -> Result<String> {
        match self {
            WrapKey::Rsa(pk) => rsa_fingerprint(pk),
            WrapKey::P256(pk) => p256_fingerprint(pk),
        }
    }
    /// 用该公钥封装 32 字节内容密钥，产出写入头部的 `Recipient` 条目。
    pub fn wrap(&self, cek: &[u8; 32]) -> Result<Recipient> {
        match self {
            WrapKey::Rsa(pk) => {
                let wrapped = pk
                    .encrypt(&mut OsRng, Oaep::new::<Sha256>(), cek)
                    .map_err(|e| AppError::new(Code::Crypto, format!("RSA-OAEP 封装会话密钥失败: {e}")))?;
                Ok(Recipient {
                    fp: rsa_fingerprint(pk)?,
                    alg: RECIPIENT_RSA_OAEP.into(),
                    wrapped_key: b64_encode(&wrapped),
                })
            }
            WrapKey::P256(pk) => {
                let epk_sk = p256::SecretKey::random(&mut OsRng);
                let epk_pk = epk_sk.public_key();
                let epk_bytes = epk_pk.to_encoded_point(false);
                let epk_bytes = epk_bytes.as_bytes();
                if epk_bytes.len() != 65 || epk_bytes[0] != 0x04 {
                    return Err(AppError::new(Code::Internal, "P-256 未压缩公钥编码异常"));
                }
                let shared = p256::ecdh::diffie_hellman(epk_sk.to_nonzero_scalar(), pk.as_affine());
                let mut kek = [0u8; 32];
                hkdf_sha256(&shared.raw_secret_bytes()[..], epk_bytes, INFO_ECDH, &mut kek)?;
                let fp = p256_fingerprint(pk)?;
                let mut aad = Vec::with_capacity(AAD_ECDH.len() + fp.len());
                aad.extend_from_slice(AAD_ECDH);
                aad.extend_from_slice(fp.as_bytes());
                let nonce_arr = crate::util::random_array::<12>();
                let mut wrapped = seal_for(&kek, &nonce_arr, &aad, cek)?;
                let mut blob = Vec::with_capacity(ECDH_WRAPPED_LEN);
                blob.extend_from_slice(epk_bytes);
                blob.extend_from_slice(&nonce_arr);
                blob.append(&mut wrapped);
                kek.zeroize();
                Ok(Recipient { fp, alg: RECIPIENT_ECDH_P256.into(), wrapped_key: b64_encode(&blob) })
            }
        }
    }
}

/// 用 P-256 私钥解封一个 ECDH 收件人条目，返回 32 字节内容密钥。
fn unwrap_p256(sk: &p256::SecretKey, r: &Recipient) -> Result<[u8; 32]> {
    let blob = b64_decode(&r.wrapped_key)?;
    if blob.len() != ECDH_WRAPPED_LEN || blob[0] != 0x04 {
        return Err(AppError::new(Code::Format, "ECDH 收件人封装数据长度非法"));
    }
    let epk = p256::PublicKey::from_sec1_bytes(&blob[..65])
        .map_err(|_| AppError::new(Code::Crypto, "ECDH 临时公钥不是合法 P-256 点"))?;
    let shared = p256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), epk.as_affine());
    let mut kek = [0u8; 32];
    hkdf_sha256(&shared.raw_secret_bytes()[..], &blob[..65], INFO_ECDH, &mut kek)?;
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&blob[65..77]);
    let mut aad = Vec::with_capacity(AAD_ECDH.len() + r.fp.len());
    aad.extend_from_slice(AAD_ECDH);
    aad.extend_from_slice(r.fp.as_bytes());
    let cek_vec = open_for(&kek, &nonce, &aad, &blob[77..]).map_err(|_| {
        AppError::new(Code::Crypto, "ECDH 密钥封装解封失败：收件人条目与私钥不匹配或被篡改")
    })?;
    kek.zeroize();
    if cek_vec.len() != 32 {
        return Err(AppError::new(Code::Crypto, "ECDH 解封出的内容密钥长度不是 32"));
    }
    let mut cek = [0u8; 32];
    cek.copy_from_slice(&cek_vec);
    Ok(cek)
}

fn nonce_for(prefix: &[u8; 7], seq: u32, last: bool) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..7].copy_from_slice(prefix);
    n[7..11].copy_from_slice(&seq.to_be_bytes());
    n[11] = last as u8;
    n
}

fn aad_for(header_hash: &[u8; 32], seq: u32, last: bool) -> [u8; 37] {
    let mut a = [0u8; 37];
    a[..32].copy_from_slice(header_hash);
    a[32..36].copy_from_slice(&seq.to_be_bytes());
    a[36] = last as u8;
    a
}

fn derive_stream_keys(cek: &[u8; 32], salt: &[u8], alg: &str) -> Result<([u8; 32], [u8; 7])> {
    let key_len = sym_key_len(alg)?;
    let mut enc_key = [0u8; 32];
    let mut prefix = [0u8; 7];
    // 只把前 key_len 字节作为 AES-GCM 密钥（16/24/32）；其余保持 0 且不参与运算
    hkdf_sha256(cek, salt, INFO_ENC, &mut enc_key[..key_len])?;
    hkdf_sha256(cek, salt, INFO_NONCE, &mut prefix)?;
    Ok((enc_key, prefix))
}

#[derive(Debug, Clone)]
pub struct EncryptOptions {
    pub chunk_size: usize,
    pub compress: bool,
    pub name: Option<String>,
    pub mtime: Option<u64>,
    pub orig_size: Option<u64>,
    pub created: u64,
    /// 内容加密对称算法：`aes-256-gcm`（默认）| `aes-192-gcm` | `aes-128-gcm`
    pub alg: String,
}

impl Default for EncryptOptions {
    fn default() -> Self {
        EncryptOptions {
            chunk_size: DEFAULT_CHUNK,
            compress: false,
            name: None,
            mtime: None,
            orig_size: None,
            created: crate::util::now_unix(),
            alg: ALG_AES256GCM.to_string(),
        }
    }
}

/// 密钥模式：
/// - `Passphrase`：口令 → KDF → 内容密钥（key_mode = `passphrase`）
/// - `Recipients`：随机内容密钥，逐收件人公钥封装（RSA-OAEP 或 ECDH-P256；key_mode = `wrapped`）
/// - `Hybrid`：口令与公钥两条路可解——内容密钥由口令派生，同时用每个收件人公钥封装（key_mode = `hybrid`）
pub enum KeyMode<'a> {
    Passphrase { passphrase: &'a [u8], kdf: KdfSpec },
    Recipients(&'a [WrapKey]),
    Hybrid { passphrase: &'a [u8], kdf: KdfSpec, recipients: &'a [WrapKey] },
}

#[derive(Debug, Clone, Serialize)]
pub struct EncryptStats {
    pub chunk_count: u64,
    /// 进入 AEAD 流的明文字节数（未压缩时即原始大小；压缩时为压缩后大小）
    pub stream_size: u64,
    pub container_size: u64,
    pub fingerprint: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Footer {
    pub chunk_count: u64,
    pub content_hash: [u8; 32],
    pub stream_size: u64,
}

#[derive(Debug, Clone)]
pub struct CommandStats {
    pub chunk_count: u64,
    pub stream_size: u64,
    pub footer: Footer,
}

/// 流式加密器：实现 `std::io::Write`，内部只保留至多一个分块的缓冲（有界内存）。
pub struct Encryptor<W: Write> {
    w: W,
    enc_key: [u8; 32],
    key_len: usize,
    prefix: [u8; 7],
    chunk_size: usize,
    buf: Vec<u8>,
    seq: u32,
    total: u64,
    hasher: Sha256,
    header_hash: [u8; 32],
    written: u64,
    finished: bool,
}

impl<W: Write> Encryptor<W> {
    pub fn new(mut writer: W, mode: KeyMode<'_>, opts: &EncryptOptions) -> Result<Self> {
        if !(MIN_CHUNK..=MAX_CHUNK).contains(&opts.chunk_size) {
            return Err(AppError::new(
                Code::Usage,
                format!("chunk_size 必须在 {MIN_CHUNK}..={MAX_CHUNK} 之间"),
            ));
        }
        if let Some(n) = &opts.name {
            if n.len() > 512 || n.contains(['/', '\\', '\0']) {
                return Err(AppError::new(Code::Usage, "name 含路径分隔符或过长"));
            }
        }
        let alg = if opts.alg.is_empty() { ALG_AES256GCM.to_string() } else { opts.alg.clone() };
        let key_len = sym_key_len(&alg).map_err(|_| AppError::new(Code::Usage, format!("不支持的对称算法: {alg}")))?;
        let salt_arr = crate::util::random_array::<32>();
        let mut salt = salt_arr.to_vec();
        let mut cek = [0u8; 32];
        let mut recipients = Vec::new();
        let wrap_all = |cek: &[u8; 32], keys: &[WrapKey], recipients: &mut Vec<Recipient>| -> Result<()> {
            if keys.is_empty() {
                return Err(AppError::new(Code::Usage, "至少需要一个收件人公钥"));
            }
            if keys.len() > 64 {
                return Err(AppError::new(Code::Usage, "收件人数量不能超过 64"));
            }
            for k in keys {
                recipients.push(k.wrap(cek)?);
            }
            Ok(())
        };
        let (key_mode, kdf_field) = match mode {
            KeyMode::Passphrase { passphrase, kdf } => {
                if passphrase.is_empty() {
                    return Err(AppError::new(Code::Usage, "口令不能为空"));
                }
                let derived = derive_key(&kdf, passphrase, &salt, 32)?;
                cek.copy_from_slice(&derived);
                ("passphrase", Some(kdf))
            }
            KeyMode::Recipients(rcpts) => {
                cek = crate::util::random_array::<32>();
                wrap_all(&cek, rcpts, &mut recipients)?;
                ("wrapped", None)
            }
            KeyMode::Hybrid { passphrase, kdf, recipients: rcpts } => {
                if passphrase.is_empty() {
                    return Err(AppError::new(Code::Usage, "混合加密需要非空口令"));
                }
                let derived = derive_key(&kdf, passphrase, &salt, 32)?;
                cek.copy_from_slice(&derived);
                wrap_all(&cek, rcpts, &mut recipients)?;
                ("hybrid", Some(kdf))
            }
        };
        let header = Header {
            version: 3,
            alg: alg.clone(),
            key_mode: key_mode.into(),
            kdf: kdf_field,
            salt: b64_encode(&salt),
            chunk_size: opts.chunk_size as u32,
            name: opts.name.clone(),
            mtime: opts.mtime,
            orig_size: opts.orig_size,
            compression: if opts.compress { "deflate".into() } else { "none".into() },
            recipients: recipients.clone(),
            created: opts.created,
        };
        header.validate()?;
        let header_bytes = serde_json::to_vec(&header)
            .map_err(|e| AppError::new(Code::Internal, format!("头部序列化失败: {e}")))?;
        if header_bytes.len() > MAX_HEADER {
            return Err(AppError::new(Code::Format, "头部超过 1MiB 上限"));
        }
        let (enc_key, prefix) = derive_stream_keys(&cek, &salt, &alg)?;
        cek.zeroize();
        salt.zeroize();

        let mut hasher = Sha256::new();
        hasher.update(MAGIC);
        hasher.update((header_bytes.len() as u32).to_le_bytes());
        hasher.update(&header_bytes);
        let header_hash: [u8; 32] = Sha256::digest(&header_bytes).into();

        writer.write_all(MAGIC)?;
        writer.write_all(&(header_bytes.len() as u32).to_le_bytes())?;
        writer.write_all(&header_bytes)?;
        let written = 8 + 4 + header_bytes.len() as u64;

        Ok(Encryptor {
            w: writer,
            enc_key,
            key_len,
            prefix,
            chunk_size: opts.chunk_size,
            buf: Vec::with_capacity(opts.chunk_size),
            seq: 0,
            total: 0,
            hasher,
            header_hash,
            written,
            finished: false,
        })
    }

    fn emit(&mut self, chunk: &mut Vec<u8>, last: bool) -> Result<()> {
        if self.seq == u32::MAX {
            return Err(AppError::new(Code::Size, "分块数量超过 u32 上限"));
        }
        let nonce = nonce_for(&self.prefix, self.seq, last);
        let aad = aad_for(&self.header_hash, self.seq, last);
        let tag = seal_detached_in_place_for(&self.enc_key[..self.key_len], &nonce, &aad, chunk)?;
        let len_le = (chunk.len() as u32).to_le_bytes();
        self.w.write_all(&len_le)?;
        self.w.write_all(chunk)?;
        self.w.write_all(&tag)?;
        self.hasher.update(len_le);
        self.hasher.update(&chunk[..]);
        self.hasher.update(tag);
        self.written += 4 + chunk.len() as u64 + 16;
        self.total += chunk.len() as u64;
        self.seq += 1;
        Ok(())
    }

    /// 写入明文（与 `io::Write` 等价，但返回带错误码的 `AppError`）
    pub fn write_plain(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            if self.buf.len() == self.chunk_size {
                // 还有后续数据 → 当前缓冲确定不是最后一块
                let mut chunk = std::mem::take(&mut self.buf);
                self.emit(&mut chunk, false)?;
                chunk.clear();
                self.buf = chunk;
            }
            let take = (self.chunk_size - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
        Ok(())
    }

    /// 结束：写出最后一块（可能为空块）+ footer。
    pub fn finish(mut self) -> Result<EncryptStats> {
        if self.finished {
            return Err(AppError::new(Code::Internal, "Encryptor 已结束"));
        }
        self.finished = true;
        let mut last = std::mem::take(&mut self.buf);
        self.emit(&mut last, true)?;
        let hash: [u8; 32] = self.hasher.clone().finalize().into();
        self.w.write_all(FOOTER_MAGIC)?;
        self.w.write_all(&(self.seq as u64).to_le_bytes())?;
        self.w.write_all(&hash)?;
        self.w.write_all(&self.total.to_le_bytes())?;
        self.written += FOOTER_LEN as u64;
        self.w.flush()?;
        Ok(EncryptStats {
            chunk_count: self.seq as u64,
            stream_size: self.total,
            container_size: self.written,
            fingerprint: Vec::new(),
        })
    }
}

impl<W: Write> Write for Encryptor<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.write_plain(data).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.w.flush()
    }
}

/// 解析容器头（不消费后续分块）。返回 `(Header, header_hash)`。
pub fn read_header<R: Read>(r: &mut R) -> Result<(Header, [u8; 32])> {
    let (h, hh, _state) = read_header_with_state(r)?;
    Ok((h, hh))
}

/// 解析容器头，同时返回已喂入 `magic || len || header` 的 SHA-256 状态（用于整文件哈希续算）。
fn read_header_with_state<R: Read>(r: &mut R) -> Result<(Header, [u8; 32], Sha256)> {
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic).map_err(|_| AppError::new(Code::Format, "文件过短：缺少容器 magic"))?;
    if &magic != MAGIC {
        // 旧代际容器（如 `LFEM2STR` / `LFEM1STR`）是「需要升级程序」而非「文件损坏」。
        // 这里只把形如 `LFEM<digit>STR` 且代际 ≠ 3 的魔数识别为不兼容；其余仍按格式错误。
        if magic.starts_with(b"LFEM") && magic.ends_with(b"STR") {
            let gen_digit = magic[4];
            if gen_digit.is_ascii_digit() && gen_digit != b'3' {
                return Err(AppError::new(
                    Code::Unsupported,
                    format!(
                        "容器格式第 {} 代（magic LFEM{}STR）不受本程序支持：当前只读取第 3 代（LFEM3STR），请升级 LFEM",
                        gen_digit - b'0',
                        gen_digit as char
                    ),
                ));
            }
        }
        return Err(AppError::new(Code::Format, "不是 LFEM v3 容器（magic 不匹配）"));
    }
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_HEADER {
        return Err(AppError::new(Code::Format, format!("容器头长度越界: {len}")));
    }
    let mut header_bytes = vec![0u8; len];
    r.read_exact(&mut header_bytes)?;
    let header: Header = serde_json::from_slice(&header_bytes)
        .map_err(|e| AppError::new(Code::Format, format!("容器头不是合法 JSON: {e}")))?;
    header.validate()?;
    let header_hash: [u8; 32] = Sha256::digest(&header_bytes).into();
    let mut state = Sha256::new();
    state.update(MAGIC);
    state.update((len as u32).to_le_bytes());
    state.update(&header_bytes);
    Ok((header, header_hash, state))
}

fn read_upto<R: Read>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// 已解析头部、尚未解锁的容器读取器。
pub struct ContainerReader<R: Read> {
    r: R,
    header: Header,
    header_hash: [u8; 32],
    hasher_state: Sha256,
}

impl<R: Read> ContainerReader<R> {
    pub fn open(mut r: R) -> Result<Self> {
        let (header, header_hash, hasher_state) = read_header_with_state(&mut r)?;
        Ok(ContainerReader { r, header, header_hash, hasher_state })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// 用口令解锁：`passphrase` 模式（口令派生内容密钥）与 `hybrid` 模式（口令 + 公钥双通道）均可。
    pub fn unlock_passphrase(self, passphrase: &[u8]) -> Result<Decryptor<R>> {
        if !matches!(self.header.key_mode.as_str(), "passphrase" | "hybrid") {
            return Err(AppError::new(Code::Usage, "该容器只能用收件人私钥解锁（无口令通道）"));
        }
        let kdf = self.header.kdf.as_ref().ok_or_else(|| AppError::new(Code::Format, "缺少 kdf"))?;
        let salt = b64_decode(&self.header.salt)?;
        let derived = derive_key(kdf, passphrase, &salt, 32)?;
        let mut cek = [0u8; 32];
        cek.copy_from_slice(&derived);
        self.unlock_content_key(&cek)
    }

    pub fn unlock_content_key(self, cek: &[u8; 32]) -> Result<Decryptor<R>> {
        let salt = b64_decode(&self.header.salt)?;
        let alg = self.header.alg.clone();
        let (enc_key, prefix) = derive_stream_keys(cek, &salt, &alg)?;
        Ok(Decryptor::new(self.r, self.header, self.header_hash, enc_key, prefix, self.hasher_state))
    }

    /// 用 RSA 私钥解锁：`wrapped` 与 `hybrid` 模式下按指纹 + 算法匹配 recipients，逐个尝试 OAEP 解封。
    pub fn unlock_rsa(self, sk: &RsaPrivateKey) -> Result<Decryptor<R>> {
        if !matches!(self.header.key_mode.as_str(), "wrapped" | "hybrid") {
            return Err(AppError::new(Code::Usage, "该容器不是公钥封装模式（纯口令容器请用口令解锁）"));
        }
        let fp = rsa_fingerprint_of_private(sk)?;
        let candidates: Vec<&Recipient> = self
            .header
            .recipients
            .iter()
            .filter(|r| r.fp == fp && r.alg == RECIPIENT_RSA_OAEP)
            .collect();
        if candidates.is_empty() {
            return Err(AppError::new(Code::Key, format!("容器没有发给 RSA 指纹 {fp} 的收件人条目")));
        }
        let salt = b64_decode(&self.header.salt)?;
        let mut last_err = None;
        for r in candidates {
            let wrapped = b64_decode(&r.wrapped_key)?;
            match sk.decrypt(Oaep::new::<Sha256>(), &wrapped) {
                Ok(cek_vec) if cek_vec.len() == 32 => {
                    let mut cek = [0u8; 32];
                    cek.copy_from_slice(&cek_vec);
                    let keys = derive_stream_keys(&cek, &salt, &self.header.alg);
                    cek.zeroize();
                    let (enc_key, prefix) = keys?;
                    return Ok(Decryptor::new(
                        self.r,
                        self.header.clone(),
                        self.header_hash,
                        enc_key,
                        prefix,
                        self.hasher_state.clone(),
                    ));
                }
                Ok(_) => last_err = Some(AppError::new(Code::Crypto, "解封出的内容密钥长度不是 32")),
                Err(e) => last_err = Some(AppError::new(Code::Crypto, format!("RSA-OAEP 解封失败: {e}"))),
            }
        }
        Err(last_err.unwrap_or_else(|| AppError::new(Code::Key, "收件人条目解密失败")))
    }

    /// 用 P-256 私钥解锁：`wrapped` 与 `hybrid` 模式下按指纹 + 算法匹配 ECDH 收件人条目。
    pub fn unlock_p256(self, sk: &p256::SecretKey) -> Result<Decryptor<R>> {
        if !matches!(self.header.key_mode.as_str(), "wrapped" | "hybrid") {
            return Err(AppError::new(Code::Usage, "该容器不是公钥封装模式（纯口令容器请用口令解锁）"));
        }
        let fp = p256_fingerprint_of_secret(sk)?;
        let candidates: Vec<&Recipient> = self
            .header
            .recipients
            .iter()
            .filter(|r| r.fp == fp && r.alg == RECIPIENT_ECDH_P256)
            .collect();
        if candidates.is_empty() {
            return Err(AppError::new(Code::Key, format!("容器没有发给 P-256 指纹 {fp} 的收件人条目")));
        }
        let salt = b64_decode(&self.header.salt)?;
        let mut last_err = None;
        for r in candidates {
            match unwrap_p256(sk, r) {
                Ok(mut cek) => {
                    let keys = derive_stream_keys(&cek, &salt, &self.header.alg);
                    cek.zeroize();
                    let (enc_key, prefix) = keys?;
                    return Ok(Decryptor::new(
                        self.r,
                        self.header.clone(),
                        self.header_hash,
                        enc_key,
                        prefix,
                        self.hasher_state.clone(),
                    ));
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| AppError::new(Code::Key, "收件人条目解密失败")))
    }
}

/// 流式解密器。先校验每块 AEAD，再交出明文；footer 在最后一块之后校验。
///
/// 注意：`read_plain` 在返回 `Ok(0)` 之前**已经**完成 footer 与整文件哈希校验；
/// 调用方应把输出写到临时文件并仅在 `finish()` 成功后再改名落盘（CLI 正是这样做的）。
pub struct Decryptor<R: Read> {
    r: R,
    header: Header,
    header_hash: [u8; 32],
    enc_key: [u8; 32],
    key_len: usize,
    prefix: [u8; 7],
    chunk_size: usize,
    seq: u32,
    total: u64,
    hasher: Sha256,
    pending_len: Option<[u8; 4]>,
    ct_buf: Vec<u8>,
    plain_buf: Vec<u8>,
    plain_pos: usize,
    footer_done: bool,
    footer: Option<Footer>,
}

impl<R: Read> Decryptor<R> {
    fn new(
        r: R,
        header: Header,
        header_hash: [u8; 32],
        enc_key: [u8; 32],
        prefix: [u8; 7],
        hasher: Sha256,
    ) -> Self {
        let chunk_size = header.chunk_size as usize;
        let key_len = sym_key_len(&header.alg).unwrap_or(32);
        Decryptor {
            r,
            header,
            header_hash,
            enc_key,
            key_len,
            prefix,
            chunk_size,
            seq: 0,
            total: 0,
            hasher,
            pending_len: None,
            ct_buf: vec![0u8; chunk_size + 16 + 1],
            plain_buf: Vec::with_capacity(chunk_size),
            plain_pos: 0,
            footer_done: false,
            footer: None,
        }
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// 读出下一块明文到 `plain_buf`；返回明文长度（最后一块可能为 0）。
    fn next_chunk(&mut self) -> Result<usize> {
        // 1) 4 字节分块长度头（或上一块前瞻时已读入的下一块长度）
        let len_bytes: [u8; 4] = match self.pending_len.take() {
            Some(b) => b,
            None => {
                let mut b = [0u8; 4];
                let k = read_upto(&mut self.r, &mut b)?;
                if k == 0 {
                    return Err(AppError::new(Code::Format, "容器被截断：缺少分块（既无数据块也无 footer）"));
                }
                if k < 4 {
                    return Err(AppError::new(Code::Format, "容器被截断：分块长度头不完整"));
                }
                b
            }
        };
        let plain_len = u32::from_le_bytes(len_bytes) as usize;
        if plain_len > self.chunk_size {
            return Err(AppError::new(Code::Format, format!("分块长度 {plain_len} 超过 chunk_size")));
        }
        let rec = plain_len + 16;
        let got = read_upto(&mut self.r, &mut self.ct_buf[..rec])?;
        if got < rec {
            return Err(AppError::new(Code::Format, "容器被截断：分块数据不完整"));
        }
        // 2) 前瞻 4 字节：footer 以 "LFEM" 开头；其它值即下一块的长度头
        let mut peek = [0u8; 4];
        let k = read_upto(&mut self.r, &mut peek)?;
        let last = if k == 4 {
            if &peek == &FOOTER_MAGIC[..4] {
                true
            } else {
                self.pending_len = Some(peek);
                false
            }
        } else if k == 0 {
            return Err(AppError::new(Code::Format, "容器被截断：缺少 footer"));
        } else {
            return Err(AppError::new(Code::Format, "容器尾部结构异常"));
        };
        if self.seq == u32::MAX {
            return Err(AppError::new(Code::Size, "分块数量超过 u32 上限"));
        }
        // 3) 先把密文记录喂给整文件哈希（原地解密会覆盖 ct_buf），再做 AEAD 认证
        self.hasher.update(len_bytes);
        self.hasher.update(&self.ct_buf[..rec]);
        // nonce / AAD 同时绑定 seq 与 last 标志
        let nonce = nonce_for(&self.prefix, self.seq, last);
        let aad = aad_for(&self.header_hash, self.seq, last);
        {
            let (body, tag_slice) = self.ct_buf[..rec].split_at_mut(plain_len);
            let mut tag = [0u8; 16];
            tag.copy_from_slice(tag_slice);
            open_detached_in_place_for(&self.enc_key[..self.key_len], &nonce, &aad, body, &tag).map_err(|_| {
                AppError::new(
                    Code::Crypto,
                    format!("第 {} 块认证失败：密文被篡改、块序被调整或口令/密钥不匹配", self.seq),
                )
            })?;
        }
        if !last && plain_len != self.chunk_size {
            return Err(AppError::new(Code::Crypto, "非末块长度不等于 chunk_size，容器结构异常"));
        }
        self.plain_buf.clear();
        self.plain_buf.extend_from_slice(&self.ct_buf[..plain_len]);
        self.plain_pos = 0;
        self.total += plain_len as u64;
        self.seq += 1;

        if last {
            // 4) footer：前 4 字节 "LFEM" 已在前瞻中读出
            let mut fb = [0u8; FOOTER_LEN - 4];
            self.r
                .read_exact(&mut fb)
                .map_err(|_| AppError::new(Code::Format, "footer 不完整"))?;
            let mut full = [0u8; FOOTER_LEN];
            full[..4].copy_from_slice(&peek);
            full[4..].copy_from_slice(&fb);
            if &full[..8] != FOOTER_MAGIC {
                return Err(AppError::new(Code::Format, "footer magic 不匹配"));
            }
            let count = u64::from_le_bytes(full[8..16].try_into().expect("8"));
            let content_hash: [u8; 32] = full[16..48].try_into().expect("32");
            let stream_size = u64::from_le_bytes(full[48..56].try_into().expect("8"));
            let calc: [u8; 32] = self.hasher.clone().finalize().into();
            if count != self.seq as u64 {
                return Err(AppError::new(Code::Crypto, "footer 分块计数不一致"));
            }
            if !crate::util::ct_eq(&calc, &content_hash) {
                return Err(AppError::new(Code::Crypto, "整文件哈希校验失败：容器被修改"));
            }
            if stream_size != self.total {
                return Err(AppError::new(Code::Crypto, "footer 明文字节数不一致"));
            }
            let mut tail = [0u8; 1];
            if read_upto(&mut self.r, &mut tail)? != 0 {
                return Err(AppError::new(Code::Format, "footer 之后存在多余数据"));
            }
            self.footer = Some(Footer { chunk_count: count, content_hash, stream_size });
            self.footer_done = true;
        }
        Ok(plain_len)
    }

    /// 读取明文（有界内存：每次最多 `chunk_size`）。
    pub fn read_plain(&mut self, out: &mut [u8]) -> Result<usize> {
        loop {
            if self.plain_pos < self.plain_buf.len() {
                let avail = self.plain_buf.len() - self.plain_pos;
                let take = avail.min(out.len());
                out[..take].copy_from_slice(&self.plain_buf[self.plain_pos..self.plain_pos + take]);
                self.plain_pos += take;
                return Ok(take);
            }
            if self.footer_done {
                return Ok(0);
            }
            // 丢弃已消费缓冲后取下一块；空末块时继续循环直到 footer 读完
            let produced = self.next_chunk()?;
            if produced == 0 && self.plain_pos == 0 {
                // 空块：可能是空文件的唯一末块，也可能是"内容恰为 chunk_size 整数倍"后的空末块
                continue;
            }
        }
    }

    /// 结束并返回统计；若尚未读完（footer 未校验）则报错。
    pub fn finish(self) -> Result<CommandStats> {
        if !self.footer_done || self.plain_pos < self.plain_buf.len() {
            return Err(AppError::new(Code::Format, "解密流未完整消费（容器可能被截断）"));
        }
        Ok(CommandStats {
            chunk_count: self.seq as u64,
            stream_size: self.total,
            footer: self.footer.clone().expect("footer_done 保证 Some"),
        })
    }

    pub fn chunks_processed(&self) -> u32 {
        self.seq
    }

    pub fn bytes_produced(&self) -> u64 {
        self.total
    }
}

impl<R: Read> Drop for Decryptor<R> {
    fn drop(&mut self) {
        self.enc_key.zeroize();
    }
}

// ---------------------------------------------------------------------------
// 高层便捷函数
// ---------------------------------------------------------------------------

/// 从 `Read` 流式加密到 `Write`。`total_hint` 仅用于进度 ETA（未知可传 None）。
pub fn encrypt_stream(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    mode: KeyMode<'_>,
    opts: &EncryptOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(Progress),
) -> Result<EncryptStats> {
    let mut enc = Encryptor::new(writer, mode, opts)?;
    let total = opts.orig_size;
    let mut tk = Tracker::new("encrypt", total, progress);
    let bufsize = opts.chunk_size.clamp(MIN_CHUNK, 1 << 20);
    let mut buf = vec![0u8; bufsize];
    if opts.compress {
        struct EncWriter<'a, W: Write>(&'a mut Encryptor<W>);
        impl<W: Write> Write for EncWriter<'_, W> {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0
                    .write_plain(data)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut deflate = DeflateEncoder::new(EncWriter(&mut enc), Compression::new(6));
        loop {
            cancel.check()?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            deflate.write_all(&buf[..n])?;
            tk.advance(n as u64);
        }
        deflate.finish()?;
    } else {
        loop {
            cancel.check()?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            enc.write_plain(&buf[..n])?;
            tk.advance(n as u64);
        }
    }
    tk.finish();
    enc.finish()
}

struct ErrTap<'a, D: PlainRead + ?Sized> {
    inner: &'a mut D,
    slot: &'a RefCell<Option<AppError>>,
}

impl<D: PlainRead + ?Sized> Read for ErrTap<'_, D> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.inner.read_plain(buf) {
            Ok(n) => Ok(n),
            Err(e) => {
                let msg = e.to_string();
                *self.slot.borrow_mut() = Some(e);
                Err(std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
            }
        }
    }
}

/// 明文读取抽象：`Decryptor` 与 OpenPGP 明文流都实现它
pub trait PlainRead {
    fn read_plain(&mut self, out: &mut [u8]) -> Result<usize>;
}

impl<R: Read> PlainRead for Decryptor<R> {
    fn read_plain(&mut self, out: &mut [u8]) -> Result<usize> {
        Decryptor::read_plain(self, out)
    }
}

/// 把已解锁容器里的明文（按 header.compression 自动解压）流式写到 `writer`。
/// 返回写出的明文字节数。任何认证失败都会原样抛出 `E_CRYPTO`。
pub fn decrypt_to_writer<D: PlainRead + ?Sized>(
    dec: &mut D,
    compression: &str,
    writer: &mut dyn Write,
    cancel: &CancelToken,
    total_hint: Option<u64>,
    progress: &mut dyn FnMut(Progress),
) -> Result<u64> {
    let mut tk = Tracker::new("decrypt", total_hint, progress);
    let mut out_total = 0u64;
    let mut buf = vec![0u8; 256 * 1024];
    match compression {
        "none" => loop {
            cancel.check()?;
            let n = dec.read_plain(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            out_total += n as u64;
            tk.advance(n as u64);
        },
        "deflate" => {
            let slot = RefCell::new(None);
            let mut written_here = 0u64;
            {
                let tap = ErrTap { inner: dec, slot: &slot };
                let mut inflater = DeflateDecoder::new(tap);
                let mut obuf = vec![0u8; 256 * 1024];
                loop {
                    cancel.check()?;
                    match inflater.read(&mut obuf) {
                        Ok(0) => break,
                        Ok(n) => {
                            writer.write_all(&obuf[..n])?;
                            written_here += n as u64;
                            out_total += n as u64;
                            tk.advance(n as u64);
                        }
                        Err(e) => {
                            if let Some(app) = slot.borrow_mut().take() {
                                return Err(app);
                            }
                            return Err(AppError::new(Code::Format, format!("deflate 解压失败: {e}")));
                        }
                    }
                }
            }
            // 若底层认证失败但解压器已提前结束，错误保存在 slot 中，这里补查一次
            if let Some(app) = slot.borrow_mut().take() {
                return Err(app);
            }
            let _ = written_here;
            // 关键：压缩流结束后，底层容器可能还有"空末块 + footer"没被读走，这里强制排空。
            loop {
                cancel.check()?;
                let n = dec.read_plain(&mut buf)?;
                if n == 0 {
                    break;
                }
                // 压缩流之后还有明文：属于畸形/夹带数据，拒绝
                return Err(AppError::new(Code::Format, "压缩载荷之后存在多余明文数据"));
            }
        }
        other => return Err(AppError::new(Code::Unsupported, format!("不支持的压缩标识: {other}"))),
    }
    tk.finish();
    writer.flush()?;
    Ok(out_total)
}

#[derive(Debug, Clone, Serialize)]
pub struct ContainerInfo {
    pub header: Header,
    pub name: Option<String>,
    pub footer: Option<FooterSummary>,
    pub file_size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FooterSummary {
    pub chunk_count: u64,
    pub stream_size: u64,
    pub content_hash: String,
}

/// 无需密钥即可读取的容器元信息（头部 + 从文件尾部定位 footer）。
pub fn inspect_path(path: &std::path::Path) -> Result<ContainerInfo> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let file_size = f.metadata()?.len();
    let (header, _) = read_header(&mut f)?;
    let pos = f.stream_position()?;
    let mut footer = None;
    if file_size >= pos + FOOTER_LEN as u64 {
        f.seek(SeekFrom::End(-(FOOTER_LEN as i64)))?;
        let mut fb = [0u8; FOOTER_LEN];
        f.read_exact(&mut fb)?;
        if &fb[..8] == FOOTER_MAGIC {
            footer = Some(FooterSummary {
                chunk_count: u64::from_le_bytes(fb[8..16].try_into().expect("8")),
                content_hash: hex::encode(&fb[16..48]),
                stream_size: u64::from_le_bytes(fb[48..56].try_into().expect("8")),
            });
        }
    }
    let name = header.name.as_ref().and_then(|n| sanitize_file_name(n));
    Ok(ContainerInfo { header, name, footer, file_size })
}

/// 只读方式校验容器结构（不解密内容）：顺序走完分块记录，核对 footer 与块数、文件尾无多余字节。
pub fn structural_check(path: &std::path::Path) -> Result<()> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let file_size = f.metadata()?.len();
    let (header, _) = read_header(&mut f)?;
    let mut pos = f.stream_position()?;
    let mut chunks = 0u64;
    loop {
        let mut tag4 = [0u8; 4];
        if pos + 4 > file_size {
            return Err(AppError::new(Code::Format, "容器结构异常：缺少 footer"));
        }
        f.read_exact(&mut tag4)?;
        pos += 4;
        if &tag4 == &FOOTER_MAGIC[..4] {
            let mut rest = [0u8; FOOTER_LEN - 4];
            if pos + (FOOTER_LEN as u64 - 4) > file_size {
                return Err(AppError::new(Code::Format, "容器结构异常：footer 不完整"));
            }
            f.read_exact(&mut rest)?;
            pos += FOOTER_LEN as u64 - 4;
            let mut full = [0u8; FOOTER_LEN];
            full[..4].copy_from_slice(&tag4);
            full[4..].copy_from_slice(&rest);
            if &full[..8] != FOOTER_MAGIC {
                return Err(AppError::new(Code::Format, "footer magic 不匹配"));
            }
            let count = u64::from_le_bytes(full[8..16].try_into().expect("8"));
            if count != chunks {
                return Err(AppError::new(Code::Format, format!("footer 分块计数 {count} 与实际记录数 {chunks} 不一致")));
            }
            if pos != file_size {
                return Err(AppError::new(Code::Format, "footer 之后存在多余数据"));
            }
            return Ok(());
        }
        let len = u32::from_le_bytes(tag4) as usize;
        if len > header.chunk_size as usize + 0 && len > header.chunk_size as usize {
            return Err(AppError::new(Code::Format, format!("分块长度 {len} 超过 chunk_size")));
        }
        let rec = len as u64 + 16;
        if pos + rec > file_size {
            return Err(AppError::new(Code::Format, "容器被截断：分块数据不完整"));
        }
        f.seek(SeekFrom::Current(rec as i64))?;
        pos += rec;
        chunks += 1;
        if chunks > u32::MAX as u64 {
            return Err(AppError::new(Code::Size, "分块数量过多"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::RsaPrivateKey;

    fn enc_pass(
        data: &[u8],
        pass: &[u8],
        chunk: usize,
        compress: bool,
    ) -> Vec<u8> {
        let opts = EncryptOptions {
            chunk_size: chunk,
            compress,
            name: Some("测试文件.bin".into()),
            mtime: Some(1_700_000_000),
            orig_size: Some(data.len() as u64),
            created: 1_700_000_001,
            alg: ALG_AES256GCM.into(),
        };
        let kdf = KdfSpec::Pbkdf2Sha256 { iterations: 10_000 };
        let mut out = Vec::new();
        let mut r = data;
        encrypt_stream(
            &mut r,
            &mut out,
            KeyMode::Passphrase { passphrase: pass, kdf },
            &opts,
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        out
    }

    fn dec_pass(ct: &[u8], pass: &[u8]) -> Result<Vec<u8>> {
        let mut cur: &[u8] = ct;
        let reader = ContainerReader::open(&mut cur)?;
        let comp = reader.header().compression.clone();
        let mut dec = reader.unlock_passphrase(pass)?;
        let mut out = Vec::new();
        decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {})?;
        dec.finish()?;
        Ok(out)
    }

    #[test]
    fn roundtrip_sizes_and_chunk_boundaries() {
        let pass = b"correct horse battery staple";
        for &size in &[0usize, 1, 4095, 4096, 4097, 8191, 8192, 8193, 20_000] {
            let data: Vec<u8> = (0..size).map(|i| (i * 7 % 256) as u8).collect();
            for compress in [false, true] {
                let ct = enc_pass(&data, pass, 4096, compress);
                assert_eq!(&ct[..8], MAGIC);
                let pt = dec_pass(&ct, pass).unwrap();
                assert_eq!(pt, data, "size={size} compress={compress}");
                // 结构自洽
                let mut cur: &[u8] = &ct;
                let reader = ContainerReader::open(&mut cur).unwrap();
                let hdr = reader.header();
                assert_eq!(hdr.name.as_deref(), Some("测试文件.bin"));
                let expect_chunks = if size == 0 { 1 } else { size.div_ceil(4096) };
                if !compress {
                    assert_eq!(hdr.chunk_size as usize, 4096);
                    assert_eq!(hdr.orig_size, Some(size as u64));
                }
                let _ = expect_chunks;
            }
        }
    }

    #[test]
    fn wrong_passphrase_reports_crypto() {
        let ct = enc_pass(b"secret data", b"pw1", 4096, false);
        let e = dec_pass(&ct, b"pw2").unwrap_err();
        assert_eq!(e.code, Code::Crypto);
    }

    #[test]
    fn tamper_header_rejected() {
        let ct = enc_pass(b"secret data", b"pw", 4096, false);
        // 改 header 里的 name 字段长度不变：把 "测试文件" 改成别的同长度内容
        let mut bad = ct.clone();
        let pos = bad.windows(3).position(|w| w == "测".as_bytes()).unwrap();
        bad[pos] ^= 0x01; // 头部被改动（AAD 绑定 header_hash）→ 第 0 块认证失败
        let e = dec_pass(&bad, b"pw").unwrap_err();
        assert_eq!(e.code, Code::Crypto);
        // 直接破坏 JSON 结构 → 解析阶段就报 E_FORMAT
        let mut bad2 = ct.clone();
        let hlen = 12 + u32::from_le_bytes(ct[8..12].try_into().unwrap()) as usize;
        bad2[hlen - 2] = b'X';
        // 尾部去掉一个 '}' 之类的暴力破坏：把 header 首字节改成非 '{'
        bad2[12] = b'[';
        assert_eq!(dec_pass(&bad2, b"pw").unwrap_err().code, Code::Format);
    }

    /// 分块记录长度：4 字节长度头 + 明文长 + 16 字节 tag
    fn rec_len(chunk: usize) -> usize {
        4 + chunk + 16
    }

    #[test]
    fn tamper_chunk_tag_or_body_rejected() {
        let data = vec![0xABu8; 10_000];
        let ct = enc_pass(&data, b"pw", 4096, false);
        let hlen = {
            let mut cur: &[u8] = &ct;
            let (_, _) = read_header(&mut cur).unwrap();
            ct.len() - cur.len()
        };
        // 翻转第 2 块明文区的一个字节（第 2 块记录起点 + 4 字节长度头 + 100）
        let mut bad = ct.clone();
        bad[hlen + rec_len(4096) + 4 + 100] ^= 0x40;
        assert_eq!(dec_pass(&bad, b"pw").unwrap_err().code, Code::Crypto);
        // 翻转第 1 块 tag 最后一个字节：记录起点 + 4 + 4096 + 15
        let mut bad = ct.clone();
        bad[hlen + 4 + 4096 + 15] ^= 0x01;
        assert_eq!(dec_pass(&bad, b"pw").unwrap_err().code, Code::Crypto);
        // 翻转第 1 块长度头（改成 4095）：结构/认证都应拒绝
        let mut bad = ct.clone();
        bad[hlen] ^= 0x01;
        assert!(dec_pass(&bad, b"pw").is_err());
    }

    #[test]
    fn truncation_and_reorder_rejected() {
        let data: Vec<u8> = (0..12_000).map(|i| (i % 251) as u8).collect();
        let ct = enc_pass(&data, b"pw", 4096, false);
        let hlen = {
            let mut cur: &[u8] = &ct;
            read_header(&mut cur).unwrap();
            ct.len() - cur.len()
        };
        // 去掉最后一块+footer（截断到块边界）
        let r = rec_len(4096);
        let cut = hlen + r * 2;
        assert!(dec_pass(&ct[..cut], b"pw").is_err());
        // 只去掉 footer 的最后一个字节
        assert!(dec_pass(&ct[..ct.len() - 1], b"pw").is_err());
        // 尾部追加垃圾
        let mut extra = ct.clone();
        extra.extend_from_slice(b"junk");
        assert!(dec_pass(&extra, b"pw").is_err());
        // 交换第 1、2 块（整条分块记录）
        let b1 = ct[hlen..hlen + r].to_vec();
        let b2 = ct[hlen + r..hlen + 2 * r].to_vec();
        let mut swapped = ct[..hlen].to_vec();
        swapped.extend_from_slice(&b2);
        swapped.extend_from_slice(&b1);
        swapped.extend_from_slice(&ct[hlen + 2 * r..]);
        assert_eq!(dec_pass(&swapped, b"pw").unwrap_err().code, Code::Crypto);
    }

    #[test]
    fn rsa_multi_recipient_roundtrip() {
        let sk1 = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let sk2 = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let pk1 = RsaPublicKey::from(&sk1);
        let pk2 = RsaPublicKey::from(&sk2);
        let data = b"multi recipient payload".repeat(1000);
        let opts = EncryptOptions { chunk_size: 8192, compress: true, name: Some("m.bin".into()), ..Default::default() };
        let mut ct = Vec::new();
        let mut r = &data[..];
        encrypt_stream(
            &mut r,
            &mut ct,
            KeyMode::Recipients(&[WrapKey::from_rsa(pk1.clone()), WrapKey::from_rsa(pk2.clone())]),
            &opts,
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        for sk in [&sk1, &sk2] {
            let mut cur: &[u8] = &ct;
            let reader = ContainerReader::open(&mut cur).unwrap();
            assert_eq!(reader.header().recipients.len(), 2);
            assert_ne!(reader.header().recipients[0].wrapped_key, reader.header().recipients[1].wrapped_key);
            let comp = reader.header().compression.clone();
            let mut dec = reader.unlock_rsa(sk).unwrap();
            let mut out = Vec::new();
            decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap();
            dec.finish().unwrap();
            assert_eq!(out, data);
        }
        // 第三方私钥无法解锁
        let sk3 = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        assert_eq!(reader.unlock_rsa(&sk3).err().unwrap().code, Code::Key);
    }

    #[test]
    fn header_validation_rejects_garbage_fields() {
        let mut h = Header {
            version: 3,
            alg: "aes-256-gcm".into(),
            key_mode: "passphrase".into(),
            kdf: Some(KdfSpec::argon2id_default()),
            salt: b64_encode(&[1u8; 32]),
            chunk_size: 1 << 20,
            name: None,
            mtime: None,
            orig_size: None,
            compression: "none".into(),
            recipients: vec![],
            created: 0,
        };
        assert!(h.validate().is_ok());
        h.version = 2;
        assert_eq!(h.validate().unwrap_err().code, Code::Unsupported);
        h.version = 3;
        h.alg = "aes-999-gcm".into();
        assert_eq!(h.validate().unwrap_err().code, Code::Unsupported);
        h.alg = "aes-256-gcm".into();
        h.chunk_size = 1024;
        assert_eq!(h.validate().unwrap_err().code, Code::Format);
        h.chunk_size = 1 << 20;
        h.compression = "gzip".into();
        assert_eq!(h.validate().unwrap_err().code, Code::Unsupported);
        h.compression = "none".into();
        h.kdf = Some(KdfSpec::Argon2id { m_kib: 1 << 30, t: 1, p: 1 });
        assert!(h.validate().is_err());
    }

    /// 安全回归（H-01）：读取侧 name 校验必须与写入侧（Encryptor::new）对称——
    /// 路径分隔符 / NUL / 控制字符 / 超长一律拒绝，防止恶意容器经默认解密输出路径穿越。
    #[test]
    fn header_validation_rejects_path_traversal_names() {
        let base = Header {
            version: 3,
            alg: "aes-256-gcm".into(),
            key_mode: "passphrase".into(),
            kdf: Some(KdfSpec::argon2id_default()),
            salt: b64_encode(&[1u8; 32]),
            chunk_size: 1 << 20,
            name: None,
            mtime: None,
            orig_size: None,
            compression: "none".into(),
            recipients: vec![],
            created: 0,
        };
        for evil in [
            "..\\..\\evil.bat",
            "../../evil.bat",
            "C:\\Windows\\evil.dll",
            "C:/Windows/evil.dll",
            "\\\\server\\share\\x",
            "a/b.txt",
            "a\u{0}b.txt",
            "a\u{1b}[31m.txt",
            "a\nb.txt",
        ] {
            let mut h = base.clone();
            h.name = Some(evil.into());
            assert_eq!(h.validate().unwrap_err().code, Code::Format, "name={evil:?}");
        }
        let mut h = base.clone();
        h.name = Some("x".repeat(513));
        assert_eq!(h.validate().unwrap_err().code, Code::Format);
        // 合法名不受影响
        let mut h = base.clone();
        h.name = Some("正常文件 report (2026).docx".into());
        assert!(h.validate().is_ok());
        assert!(base.validate().is_ok());
    }

    /// 安全回归（H-01）端到端：手工构造携带穿越 name 的容器字节流，
    /// read_header（解析即校验）必须在打开阶段拒绝，而不是等到解密输出。
    #[test]
    fn crafted_container_with_traversal_name_rejected_at_open() {
        let mut h = Header {
            version: 3,
            alg: "aes-256-gcm".into(),
            key_mode: "passphrase".into(),
            kdf: Some(KdfSpec::Pbkdf2Sha256 { iterations: 10_000 }),
            salt: b64_encode(&[7u8; 32]),
            chunk_size: 1 << 20,
            name: Some("..\\..\\Startup\\evil.bat".into()),
            mtime: None,
            orig_size: Some(0),
            compression: "none".into(),
            recipients: vec![],
            created: 1_700_000_000,
        };
        let json = serde_json::to_vec(&h).unwrap();
        let mut ct = Vec::new();
        ct.extend_from_slice(MAGIC);
        ct.extend_from_slice(&(json.len() as u32).to_le_bytes());
        ct.extend_from_slice(&json);
        let mut cur: &[u8] = &ct;
        assert_eq!(read_header(&mut cur).unwrap_err().code, Code::Format);
        // 换成合法 name 后同一构造应能通过头部解析
        h.name = Some("evil.bat".into());
        let json = serde_json::to_vec(&h).unwrap();
        let mut ok = Vec::new();
        ok.extend_from_slice(MAGIC);
        ok.extend_from_slice(&(json.len() as u32).to_le_bytes());
        ok.extend_from_slice(&json);
        let mut cur: &[u8] = &ok;
        assert!(read_header(&mut cur).is_ok());
    }

    #[test]
    fn older_generation_magic_reports_unsupported_not_format() {
        // 旧代际容器魔数 → E_UNSUPPORTED（提示升级程序），而不是 E_FORMAT（文件损坏）
        let mut old = Vec::new();
        old.extend_from_slice(b"LFEM2STR");
        old.extend_from_slice(&0u32.to_le_bytes());
        let mut cur: &[u8] = &old;
        assert_eq!(read_header(&mut cur).unwrap_err().code, Code::Unsupported);
        // 形似但非 LFEM<digit>STR 的垃圾仍是 E_FORMAT（魔数不匹配）
        let mut junk = Vec::new();
        junk.extend_from_slice(b"NOTLFEM!");
        junk.extend_from_slice(&0u32.to_le_bytes());
        let mut cur: &[u8] = &junk;
        assert_eq!(read_header(&mut cur).unwrap_err().code, Code::Format);
        // 当前代魔数 + 损坏的 header JSON → E_FORMAT（结构损坏）
        let mut bad = Vec::new();
        bad.extend_from_slice(MAGIC);
        let hdr = b"{not json";
        bad.extend_from_slice(&(hdr.len() as u32).to_le_bytes());
        bad.extend_from_slice(hdr);
        let mut cur: &[u8] = &bad;
        assert_eq!(read_header(&mut cur).unwrap_err().code, Code::Format);
    }

    #[test]
    fn aes192_aes128_containers_roundtrip_and_alg_is_authenticated() {
        for (alg, len) in [(ALG_AES192GCM, 24usize), (ALG_AES128GCM, 16)] {
            assert_eq!(sym_key_len(alg).unwrap(), len);
            let data = b"algorithm-selectable payload".repeat(500);
            let opts = EncryptOptions {
                chunk_size: 4096,
                compress: false,
                name: Some("a.bin".into()),
                orig_size: Some(data.len() as u64),
                alg: alg.into(),
                ..Default::default()
            };
            let kdf = KdfSpec::Pbkdf2Sha256 { iterations: 10_000 };
            let mut ct = Vec::new();
            let mut r = &data[..];
            encrypt_stream(
                &mut r,
                &mut ct,
                KeyMode::Passphrase { passphrase: b"pw-alg", kdf },
                &opts,
                &CancelToken::new(),
                &mut |_| {},
            )
            .unwrap();
            // 头部记录了所选算法
            let mut cur: &[u8] = &ct;
            let reader = ContainerReader::open(&mut cur).unwrap();
            assert_eq!(reader.header().alg, alg);
            let comp = reader.header().compression.clone();
            let mut dec = reader.unlock_passphrase(b"pw-alg").unwrap();
            let mut out = Vec::new();
            decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap();
            dec.finish().unwrap();
            assert_eq!(out, data);

            // 头部 alg 字段被换（同长度 128 ↔ 256）：header_hash 进 AAD，首块认证必然失败
            let mut bad = ct.clone();
            let from = format!("\"alg\":\"{alg}\"");
            let to = format!("\"alg\":\"{}\"", if alg == ALG_AES128GCM { ALG_AES256GCM } else { ALG_AES128GCM });
            let pos = bad
                .windows(from.len())
                .position(|w| w == from.as_bytes())
                .expect("header JSON 应包含 alg 字段");
            bad[pos..pos + from.len()].copy_from_slice(to.as_bytes());
            let mut cur: &[u8] = &bad;
            let reader = ContainerReader::open(&mut cur).unwrap();
            let comp = reader.header().compression.clone();
            let mut dec = reader.unlock_passphrase(b"pw-alg").unwrap();
            let mut out = Vec::new();
            let err = decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap_err();
            assert_eq!(err.code, Code::Crypto, "换掉 alg 字段应导致 AEAD 认证失败");
        }
    }

    #[test]
    fn p256_ecdh_recipient_roundtrip() {
        let sk = p256::SecretKey::random(&mut OsRng);
        let pk = sk.public_key();
        let other = p256::SecretKey::random(&mut OsRng);
        let data = b"ecdh-p256 recipient payload".repeat(300);
        let opts = EncryptOptions { chunk_size: 4096, compress: true, alg: ALG_AES128GCM.into(), ..Default::default() };
        let mut ct = Vec::new();
        let mut r = &data[..];
        encrypt_stream(
            &mut r,
            &mut ct,
            KeyMode::Recipients(&[WrapKey::from_p256(pk)]),
            &opts,
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        {
            let h = reader.header();
            assert_eq!(h.key_mode, "wrapped");
            assert_eq!(h.alg, ALG_AES128GCM);
            assert_eq!(h.recipients.len(), 1);
            assert_eq!(h.recipients[0].alg, RECIPIENT_ECDH_P256);
            assert_eq!(h.recipients[0].fp, p256_fingerprint(&pk).unwrap());
            assert_eq!(b64_decode(&h.recipients[0].wrapped_key).unwrap().len(), ECDH_WRAPPED_LEN);
        }
        let comp = reader.header().compression.clone();
        let mut dec = reader.unlock_p256(&sk).unwrap();
        let mut out = Vec::new();
        decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap();
        dec.finish().unwrap();
        assert_eq!(out, data);

        // 其他 P-256 私钥无法解锁（指纹不匹配）
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        assert_eq!(reader.unlock_p256(&other).err().unwrap().code, Code::Key);
        // 口令解锁对 wrapped 容器不适用
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        assert_eq!(reader.unlock_passphrase(b"pw").err().unwrap().code, Code::Usage);
    }

    #[test]
    fn hybrid_container_opens_with_passphrase_rsa_or_p256() {
        let rsa_sk = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let rsa_pk = RsaPublicKey::from(&rsa_sk);
        let p256_sk = p256::SecretKey::random(&mut OsRng);
        let p256_pk = p256_sk.public_key();
        let strangers_rsa = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let data = b"hybrid: passphrase OR any recipient key".repeat(400);
        let keys = [WrapKey::from_rsa(rsa_pk), WrapKey::from_p256(p256_pk)];
        let opts = EncryptOptions { chunk_size: 4096, compress: false, alg: ALG_AES192GCM.into(), ..Default::default() };
        let kdf = KdfSpec::Pbkdf2Sha256 { iterations: 10_000 };
        let mut ct = Vec::new();
        let mut r = &data[..];
        encrypt_stream(
            &mut r,
            &mut ct,
            KeyMode::Hybrid { passphrase: b"hybrid-pw", kdf, recipients: &keys },
            &opts,
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        {
            let mut cur: &[u8] = &ct;
            let reader = ContainerReader::open(&mut cur).unwrap();
            let h = reader.header();
            assert_eq!(h.key_mode, "hybrid");
            assert!(h.kdf.is_some());
            assert_eq!(h.recipients.len(), 2);
            assert_eq!(h.recipients[0].alg, RECIPIENT_RSA_OAEP);
            assert_eq!(h.recipients[1].alg, RECIPIENT_ECDH_P256);
        }
        fn read_back(ct: &[u8], which: u8, rsa: &RsaPrivateKey, p256: &p256::SecretKey) -> Vec<u8> {
            let mut cur: &[u8] = ct;
            let reader = ContainerReader::open(&mut cur).unwrap();
            let comp = reader.header().compression.clone();
            let mut dec = match which {
                0 => reader.unlock_passphrase(b"hybrid-pw").unwrap(),
                1 => reader.unlock_rsa(rsa).unwrap(),
                _ => reader.unlock_p256(p256).unwrap(),
            };
            let mut out = Vec::new();
            decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap();
            dec.finish().unwrap();
            out
        }
        assert_eq!(read_back(&ct, 0, &rsa_sk, &p256_sk), data);
        assert_eq!(read_back(&ct, 1, &rsa_sk, &p256_sk), data);
        assert_eq!(read_back(&ct, 2, &rsa_sk, &p256_sk), data);

        // 错误口令 → E_CRYPTO；无关 RSA 私钥 → E_KEY；RSA 解锁入口拒绝 ECDH 条目
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        let mut dec = reader.unlock_passphrase(b"wrong").unwrap();
        let mut out = Vec::new();
        assert_eq!(
            decrypt_to_writer(&mut dec, "none", &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap_err().code,
            Code::Crypto
        );
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        assert_eq!(reader.unlock_rsa(&strangers_rsa).err().unwrap().code, Code::Key);
    }

    #[test]
    fn inspect_and_structural_check() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.lfem");
        let data = vec![7u8; 9000];
        let ct = enc_pass(&data, b"pw", 4096, false);
        std::fs::write(&p, &ct).unwrap();
        let info = inspect_path(&p).unwrap();
        assert_eq!(info.footer.as_ref().unwrap().chunk_count, 3);
        assert_eq!(info.name.as_deref(), Some("测试文件.bin"));
        structural_check(&p).unwrap();
        // 追加一个字节后结构不再自洽
        let mut bad = ct.clone();
        bad.push(0);
        std::fs::write(&p, &bad).unwrap();
        assert!(structural_check(&p).is_err());
    }
}
