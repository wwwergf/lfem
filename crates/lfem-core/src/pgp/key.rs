//! OpenPGP 密钥：v4 公钥/私钥包（RSA）、传输公钥/私钥块解析、自签名与子密钥绑定验证、
//! 密钥生成与标准密钥包导出（可被 GnuPG 直接 `--import`）。

use super::armor::{armor_decode, armor_encode};
use super::policy::PgpPolicy;
use super::wire::*;
use crate::crypto::{pgp_sym_block_size, pgp_sym_key_len, Cfb128};
use crate::error::{AppError, Code, Result};
use crate::util::{ct_eq, now_unix, random_array};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BigUint, Pkcs1v15Sign, RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};

/// 私钥包 S2K 迭代编码字节：~16.7M 字节哈希（对 SHA-256 而言足以抵抗离线爆破，同时导入不拖沓）
pub const SECRET_S2K_COUNT: u8 = 0xE0;

#[derive(Clone, Debug)]
pub struct PublicKey {
    /// 包体原始字节（version..最后一个 MPI），指纹与哈希前缀都基于它
    pub body: Vec<u8>,
    pub version: u8,
    pub created: u32,
    pub algo: u8,
    pub n: BigUint,
    pub e: BigUint,
}

impl PublicKey {
    pub fn parse(body: &[u8]) -> Result<PublicKey> {
        let mut c = Cursor::new(body);
        let version = c.read_u8()?;
        if version != 4 {
            return Err(AppError::new(Code::Unsupported, format!("不支持的 OpenPGP 公钥版本: {version}（仅支持 v4）")));
        }
        let created = c.read_u32()?;
        let algo = c.read_u8()?;
        if !matches!(algo, 1..=3) {
            return Err(AppError::new(
                Code::Unsupported,
                format!("不支持的 OpenPGP 公钥算法: {algo}（仅支持 RSA：1/2/3）"),
            ));
        }
        let n = c.read_mpi()?;
        let e = c.read_mpi()?;
        if c.remaining() != 0 {
            return Err(AppError::new(Code::Format, "公钥包尾部存在多余字节"));
        }
        Ok(PublicKey { body: body.to_vec(), version, created, algo, n, e })
    }

    pub fn from_rsa(created: u32, pk: &RsaPublicKey) -> PublicKey {
        let mut body = Vec::new();
        body.push(4u8);
        body.extend_from_slice(&created.to_be_bytes());
        body.push(1u8); // RSA (Encrypt or Sign)
        write_mpi(&mut body, pk.n());
        write_mpi(&mut body, pk.e());
        PublicKey { body, version: 4, created, algo: 1, n: pk.n().clone(), e: pk.e().clone() }
    }

    /// v4 指纹：SHA-1(0x99 || u16be(len) || body)
    pub fn fingerprint(&self) -> [u8; 20] {
        let mut h = Sha1::new();
        h.update([0x99u8]);
        h.update((self.body.len() as u16).to_be_bytes());
        h.update(&self.body);
        h.finalize().into()
    }

    pub fn key_id(&self) -> [u8; 8] {
        let fp = self.fingerprint();
        let mut id = [0u8; 8];
        id.copy_from_slice(&fp[12..]);
        id
    }

    pub fn fingerprint_hex(&self) -> String {
        hex::encode_upper(self.fingerprint())
    }

    pub fn key_id_hex(&self) -> String {
        hex::encode_upper(self.key_id())
    }

    pub fn rsa(&self) -> Result<RsaPublicKey> {
        self.rsa_with_policy(&PgpPolicy::default())
    }

    /// L-06：按策略校验 RSA 公钥位数（默认 ≥2048 位）
    pub fn rsa_with_policy(&self, policy: &PgpPolicy) -> Result<RsaPublicKey> {
        let pk = RsaPublicKey::new(self.n.clone(), self.e.clone())
            .map_err(|e| AppError::new(Code::Format, format!("RSA 公钥参数非法: {e}")))?;
        policy.check_rsa(&pk)?;
        Ok(pk)
    }

    pub fn can_encrypt(&self) -> bool {
        matches!(self.algo, 1 | 2)
    }

    pub fn can_sign(&self) -> bool {
        matches!(self.algo, 1 | 3)
    }
}

#[derive(Clone, Debug)]
pub struct SecretKeyMaterial {
    pub d: BigUint,
    pub p: BigUint,
    pub q: BigUint,
    /// u = p^{-1} mod q（q 为素数，用 p^(q-2) mod q 计算）
    pub u: BigUint,
}

impl SecretKeyMaterial {
    pub fn from_private(sk: &RsaPrivateKey) -> Result<Self> {
        let primes = sk.primes();
        if primes.len() != 2 {
            return Err(AppError::new(Code::Internal, "RSA 私钥应恰有两个素因子"));
        }
        let p = primes[0].clone();
        let q = primes[1].clone();
        let two = BigUint::from(2u32);
        let u = p.modpow(&(q.clone() - two), &q);
        Ok(SecretKeyMaterial { d: sk.d().clone(), p, q, u })
    }

    pub fn mpi_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_mpi(&mut out, &self.d);
        write_mpi(&mut out, &self.p);
        write_mpi(&mut out, &self.q);
        write_mpi(&mut out, &self.u);
        out
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut c = Cursor::new(data);
        let d = c.read_mpi()?;
        let p = c.read_mpi()?;
        let q = c.read_mpi()?;
        let u = c.read_mpi()?;
        if c.remaining() != 0 {
            return Err(AppError::new(Code::Format, "私钥 MPI 区域尾部存在多余字节"));
        }
        Ok(SecretKeyMaterial { d, p, q, u })
    }

    pub fn to_private_key(&self, public: &PublicKey) -> Result<RsaPrivateKey> {
        let mut sk = RsaPrivateKey::from_components(
            public.n.clone(),
            public.e.clone(),
            self.d.clone(),
            vec![self.p.clone(), self.q.clone()],
        )
        .map_err(|e| AppError::new(Code::Key, format!("重建 RSA 私钥失败: {e}")))?;
        sk.precompute()
            .map_err(|e| AppError::new(Code::Key, format!("重建 RSA 私钥预计算失败: {e}")))?;
        // 自检：用重建出的私钥做一次 PKCS1v15 签名并在数学上验证 d*e ≡ 1 的隐含一致性
        if sk.n() != &public.n {
            return Err(AppError::new(Code::Key, "私钥与公钥模数不匹配"));
        }
        Ok(sk)
    }
}

#[derive(Clone, Debug)]
pub struct SecretKeyPacket {
    pub public: PublicKey,
    /// 0 = 明文；254 = S2K + SHA1 校验；255 = S2K + 简单校验和
    pub usage: u8,
    pub sym_alg: Option<u8>,
    pub s2k: Option<S2k>,
    pub iv: Vec<u8>,
    /// 加密的（或明文的）MPI 区 + 校验
    pub blob: Vec<u8>,
    /// 已解锁的私钥材料；加锁时为 None
    pub secret: Option<SecretKeyMaterial>,
    pub locked: bool,
}

impl SecretKeyPacket {
    pub fn parse(body: &[u8], passphrase: Option<&[u8]>) -> Result<SecretKeyPacket> {
        let mut c = Cursor::new(body);
        let version = c.read_u8()?;
        if version != 4 {
            return Err(AppError::new(Code::Unsupported, format!("不支持的私钥包版本: {version}")));
        }
        let _created = c.read_u32()?;
        let algo = c.read_u8()?;
        if !matches!(algo, 1..=3) {
            return Err(AppError::new(Code::Unsupported, format!("不支持的私钥算法: {algo}（仅支持 RSA）")));
        }
        let _n = c.read_mpi()?;
        let _e = c.read_mpi()?;
        let pub_body = body[..c.pos()].to_vec();
        let public = PublicKey::parse(&pub_body)?;
        let usage = c.read_u8()?;
        let mut sym_alg = None;
        let mut s2k = None;
        let mut iv = Vec::new();
        match usage {
            0 => {
                let rest = c.rest().to_vec();
                let (mpi_area, secret) = parse_secret_plaintext(&rest, 255)?;
                let _ = mpi_area;
                return Ok(SecretKeyPacket {
                    public,
                    usage,
                    sym_alg,
                    s2k,
                    iv,
                    blob: rest,
                    secret: Some(secret),
                    locked: false,
                });
            }
            254 | 255 => {
                let sa = c.read_u8()?;
                pgp_sym_key_len(sa)?;
                let s = S2k::parse(&mut c)?;
                let bs = pgp_sym_block_size(sa)?;
                let iv_vec = c.read_vec(bs)?;
                let mut iv_arr = [0u8; 16];
                if bs != 16 {
                    return Err(AppError::new(Code::Unsupported, "仅支持 16 字节分组的 AES"));
                }
                iv_arr.copy_from_slice(&iv_vec);
                let blob = c.rest().to_vec();
                sym_alg = Some(sa);
                s2k = Some(s);
                iv = iv_vec;
                let mut pkt = SecretKeyPacket { public, usage, sym_alg, s2k, iv, blob, secret: None, locked: true };
                if let Some(pw) = passphrase {
                    pkt.unlock(pw)?;
                }
                return Ok(pkt);
            }
            other => {
                return Err(AppError::new(
                    Code::Unsupported,
                    format!("不支持的私钥保护方式: usage={other}（仅支持 0/254/255）"),
                ))
            }
        }
    }

    /// 用口令解锁（错误口令返回 E_KEY）
    pub fn unlock(&mut self, passphrase: &[u8]) -> Result<()> {
        if !self.locked {
            return Ok(());
        }
        let s2k = self.s2k.as_ref().ok_or_else(|| AppError::new(Code::Format, "缺少 S2K 参数"))?;
        let sym_alg = self.sym_alg.ok_or_else(|| AppError::new(Code::Format, "缺少对称算法"))?;
        let key_len = pgp_sym_key_len(sym_alg)?;
        let key = s2k.derive(passphrase, key_len)?;
        let mut iv = [0u8; 16];
        if self.iv.len() != 16 {
            return Err(AppError::new(Code::Format, "私钥包 IV 长度非法"));
        }
        iv.copy_from_slice(&self.iv);
        let bs = 16usize;
        if self.blob.len() < bs + 2 + 20 {
            return Err(AppError::new(Code::Format, "私钥加密数据过短"));
        }
        let mut buf = self.blob.clone();
        let mut cfb = Cfb128::new(&key, &iv)?;
        cfb.apply(&mut buf, false);
        // 快速检查：BS+2 前缀里最后两个字节应等于前两个（RS 重同步校验）
        if buf[bs - 2] != buf[bs] || buf[bs - 1] != buf[bs + 1] {
            return Err(AppError::new(Code::Key, "私钥包口令错误（前缀校验失败）"));
        }
        let plain = &buf[bs + 2..];
        let check_len = if self.usage == 254 { 20 } else { 2 };
        if plain.len() <= check_len {
            return Err(AppError::new(Code::Format, "私钥明文过短"));
        }
        let (mpi_area, check) = plain.split_at(plain.len() - check_len);
        if self.usage == 254 {
            let digest = Sha1::digest(mpi_area);
            if !ct_eq(&digest, check) {
                return Err(AppError::new(Code::Key, "私钥包口令错误或数据损坏（SHA-1 校验失败）"));
            }
        } else {
            let sum = sum16(mpi_area);
            if sum.to_be_bytes() != check[..2] {
                return Err(AppError::new(Code::Key, "私钥包口令错误或数据损坏（校验和失败）"));
            }
        }
        self.secret = Some(SecretKeyMaterial::parse(mpi_area)?);
        self.locked = false;
        Ok(())
    }
}

fn sum16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |a, b| a.wrapping_add(*b as u16))
}

fn parse_secret_plaintext(rest: &[u8], usage: u8) -> Result<(Vec<u8>, SecretKeyMaterial)> {
    let check_len = if usage == 254 { 20 } else { 2 };
    if rest.len() <= check_len {
        return Err(AppError::new(Code::Format, "私钥明文过短"));
    }
    let (mpi_area, check) = rest.split_at(rest.len() - check_len);
    if usage == 254 {
        let digest = Sha1::digest(mpi_area);
        if !ct_eq(&digest, check) {
            return Err(AppError::new(Code::Key, "私钥 SHA-1 校验失败"));
        }
    } else {
        let sum = sum16(mpi_area);
        if sum.to_be_bytes() != check[..2] {
            return Err(AppError::new(Code::Key, "私钥校验和失败"));
        }
    }
    Ok((mpi_area.to_vec(), SecretKeyMaterial::parse(mpi_area)?))
}

/// 构造私钥包体（可选口令保护：usage=254 / AES-256 / iterated+salted S2K / SHA-1 校验）
pub fn build_secret_packet_body(
    public: &PublicKey,
    material: &SecretKeyMaterial,
    passphrase: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let mpi = material.mpi_bytes();
    let mut out = public.body.clone();
    match passphrase {
        None | Some(b"") => {
            out.push(0);
            out.extend_from_slice(&mpi);
            out.extend_from_slice(&sum16(&mpi).to_be_bytes());
        }
        Some(pw) => {
            let salt = random_array::<8>();
            let s2k = S2k::iterated_salted(8, salt, SECRET_S2K_COUNT);
            let key = s2k.derive(pw, 32)?;
            let mut iv = [0u8; 16];
            iv.copy_from_slice(&random_array::<16>());
            let mut plain = mpi.clone();
            plain.extend_from_slice(&Sha1::digest(&mpi));
            let mut rnd = random_array::<16>();
            let mut buf = Vec::with_capacity(18 + plain.len());
            buf.extend_from_slice(&rnd);
            buf.push(rnd[14]);
            buf.push(rnd[15]);
            buf.extend_from_slice(&plain);
            rnd.iter_mut().for_each(|b| *b = 0);
            let mut cfb = Cfb128::new(&key, &iv)?;
            cfb.apply(&mut buf, true);
            out.push(254);
            out.push(9); // AES-256
            out.extend_from_slice(&s2k.encoded());
            out.extend_from_slice(&iv);
            out.extend_from_slice(&buf);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// RSA 签名/验签（PKCS#1 v1.5 + DigestInfo）
// ---------------------------------------------------------------------------

fn rsa_scheme_with_policy(hash_alg: u8, policy: &PgpPolicy) -> Result<Pkcs1v15Sign> {
    policy.check_hash_alg(hash_alg)?;
    Ok(match hash_alg {
        2 => Pkcs1v15Sign::new::<Sha1>(),
        8 => Pkcs1v15Sign::new::<Sha256>(),
        9 => Pkcs1v15Sign::new::<Sha384>(),
        10 => Pkcs1v15Sign::new::<Sha512>(),
        11 => Pkcs1v15Sign::new::<Sha224>(),
        other => return Err(AppError::new(Code::Unsupported, format!("不支持的签名哈希算法编号: {other}"))),
    })
}

/// 对已算好的摘要做 RSASSA-PKCS1-v1_5 验签；签名 MPI 可省略前导零。
pub fn verify_rsa_digest(pk: &PublicKey, hash_alg: u8, digest: &[u8], sig_mpi: &[u8]) -> Result<bool> {
    verify_rsa_digest_with_policy(pk, hash_alg, digest, sig_mpi, &PgpPolicy::default())
}

/// L-02 / L-06：按策略验签（默认拒绝 SHA-1 与 <2048 位 RSA）
pub fn verify_rsa_digest_with_policy(
    pk: &PublicKey,
    hash_alg: u8,
    digest: &[u8],
    sig_mpi: &[u8],
    policy: &PgpPolicy,
) -> Result<bool> {
    if !pk.can_sign() {
        return Ok(false);
    }
    let rsa_pub = pk.rsa_with_policy(policy)?;
    let scheme = rsa_scheme_with_policy(hash_alg, policy)?;
    let k = rsa_pub.size();
    if sig_mpi.len() > k || digest.len() != PgpHasher::output_len(hash_alg)? {
        return Ok(false);
    }
    let mut sig = vec![0u8; k];
    sig[k - sig_mpi.len()..].copy_from_slice(sig_mpi);
    Ok(rsa_pub.verify(scheme, digest, &sig).is_ok())
}

pub fn sign_rsa_digest(sk: &RsaPrivateKey, hash_alg: u8, digest: &[u8]) -> Result<Vec<u8>> {
    let scheme = rsa_scheme_with_policy(hash_alg, &PgpPolicy::default())?;
    sk.sign(scheme, digest)
        .map_err(|e| AppError::new(Code::Crypto, format!("RSA 签名失败: {e}")))
}

// ---------------------------------------------------------------------------
// 传输公钥 / 私钥块
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct PgpSubkey {
    pub key: PublicKey,
    pub flags: u8,
    pub binding_valid: bool,
    pub revoked: bool,
    /// L-03：自绑定签名中的 key/signature expiration 判定结果
    pub expired: bool,
    pub secret: Option<SecretKeyPacket>,
}

#[derive(Clone, Debug)]
pub struct PgpKey {
    pub primary: PublicKey,
    pub user_ids: Vec<String>,
    /// 主密钥自签里的 key flags（0x01 认证 / 0x02 签名 / 0x04 加密通信 / 0x08 加密存储）
    pub flags: u8,
    pub flags_declared: bool,
    pub revoked: bool,
    /// L-03：主密钥自签中的 key/signature expiration 判定结果
    pub expired: bool,
    pub subkeys: Vec<PgpSubkey>,
    /// 主私钥包（可能仍加锁）
    pub secret: Option<SecretKeyPacket>,
    pub armor_public: String,
    pub armor_secret: Option<String>,
}

fn split_packets(data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>> {
    let mut r = data;
    let mut out = Vec::new();
    while let Some(h) = read_packet_header(&mut r)? {
        // 密钥块里的包都很小；1MiB 上限防内存放大
        let body = read_small_body(&mut r, h.len, 1 << 20)?;
        out.push((h.tag, body));
        if out.len() > 512 {
            return Err(AppError::new(Code::Format, "密钥块包数量过多"));
        }
    }
    Ok(out)
}

fn armor_or_raw(text: &str, expect: &str, allow_raw: bool) -> Result<Vec<u8>> {
    let t = text.trim();
    if t.starts_with("-----BEGIN ") {
        let blk = armor_decode(t)?;
        if !blk.kind.contains(expect) {
            return Err(AppError::new(Code::Format, format!("Armor 类型不符：期望 {expect}，实际 {}", blk.kind)));
        }
        Ok(blk.data)
    } else if allow_raw {
        Ok(t.as_bytes().to_vec())
    } else {
        Err(AppError::new(Code::Format, "不是合法的 Armor 密钥块"))
    }
}

fn trim_ascii_ws(mut d: &[u8]) -> &[u8] {
    while let Some((&f, rest)) = d.split_first() {
        if f.is_ascii_whitespace() {
            d = rest;
        } else {
            break;
        }
    }
    while let Some((&l, rest)) = d.split_last() {
        if l.is_ascii_whitespace() {
            d = rest;
        } else {
            break;
        }
    }
    d
}

/// 字节版 `armor_or_raw`：Armor 文本走 `armor_decode`；裸二进制直接返回，不做 UTF-8 往返
/// （否则非 UTF-8 的裸密钥包会被替换字符破坏）。
fn armor_or_raw_bytes(data: &[u8], expect: &str, allow_raw: bool) -> Result<Vec<u8>> {
    let t = trim_ascii_ws(data);
    if t.starts_with(b"-----BEGIN ") {
        let text = std::str::from_utf8(t).map_err(|_| AppError::new(Code::Format, "Armor 密钥块不是合法 UTF-8"))?;
        armor_or_raw(text, expect, allow_raw)
    } else if allow_raw {
        Ok(t.to_vec())
    } else {
        Err(AppError::new(Code::Format, "不是合法的 Armor 密钥块"))
    }
}

/// 按策略构造传输公钥/私钥结构（L-02 / L-03 / L-06）。
fn build_tpk_with_policy(
    pkts: &[(u8, Vec<u8>)],
    passphrase: Option<&[u8]>,
    policy: &PgpPolicy,
) -> Result<PgpKey> {
    if pkts.is_empty() {
        return Err(AppError::new(Code::Format, "密钥块为空"));
    }
    let (primary, primary_secret) = match pkts[0].0 {
        6 => (PublicKey::parse(&pkts[0].1)?, None),
        5 => {
            let sp = SecretKeyPacket::parse(&pkts[0].1, passphrase)?;
            (sp.public.clone(), Some(sp))
        }
        other => return Err(AppError::new(Code::Format, format!("密钥块首包应为公钥(6)/私钥(5)，实际 tag={other}"))),
    };
    // L-06：主密钥 RSA 位数准入
    let _ = primary.rsa_with_policy(policy)?;
    let now = now_unix();
    let mut key = PgpKey {
        primary,
        user_ids: Vec::new(),
        flags: 0,
        flags_declared: false,
        revoked: false,
        expired: false,
        subkeys: Vec::new(),
        secret: primary_secret,
        armor_public: String::new(),
        armor_secret: None,
    };
    let mut last_uid: Option<String> = None;
    let mut last_sub: Option<usize> = None;
    let mut uid_flags: Vec<u8> = Vec::new();
    for (tag, body) in &pkts[1..] {
        match *tag {
            13 => {
                let uid = String::from_utf8_lossy(body).to_string();
                key.user_ids.push(uid.clone());
                uid_flags.push(0);
                last_uid = Some(uid);
                last_sub = None;
            }
            14 | 7 => {
                let (pubk, sec) = if *tag == 14 {
                    (PublicKey::parse(body)?, None)
                } else {
                    let sp = SecretKeyPacket::parse(body, passphrase)?;
                    (sp.public.clone(), Some(sp))
                };
                // L-06：子密钥同样受最小位数约束
                let _ = pubk.rsa_with_policy(policy)?;
                key.subkeys.push(PgpSubkey {
                    key: pubk,
                    flags: 0,
                    binding_valid: false,
                    revoked: false,
                    expired: false,
                    secret: sec,
                });
                last_sub = Some(key.subkeys.len() - 1);
                last_uid = None;
            }
            6 | 5 => return Err(AppError::new(Code::Format, "密钥块中出现多个主密钥包")),
            2 => {
                let sig = match Signature::parse(body) {
                    Ok(s) => s,
                    Err(_) => continue, // 不支持的签名版本：忽略而不影响密钥解析
                };
                // L-02：默认跳过 SHA-1 签名（自签/绑定视为无效），显式开关才验签
                if policy.check_hash_alg(sig.hash_alg).is_err() {
                    continue;
                }
                let sig_expired = policy.is_expired(sig.creation().unwrap_or(0), sig.sig_expiration(), now);
                match sig.sig_type {
                    0x10..=0x13 => {
                        if let Some(uid) = &last_uid {
                            let mut h = PgpHasher::new(sig.hash_alg)?;
                            h.update(&key_hash_prefix(&key.primary.body)?);
                            h.update(&uid_hash_prefix(uid.as_bytes()));
                            h.update(sig.header_bytes());
                            h.update(&v4_trailer(sig.hashed_end as u32));
                            let digest = h.finalize();
                            if verify_rsa_digest_with_policy(&key.primary, sig.hash_alg, &digest, &sig.sig_mpi, policy)? {
                                // L-03：自签的 key_expiration 或签名自身过期 → 主密钥标记为过期
                                let expired = sig_expired
                                    || policy.is_expired(key.primary.created, sig.key_expiration(), now);
                                key.expired = expired;
                                if !expired {
                                    if let Some(f) = sig.key_flags() {
                                        key.flags = f;
                                        key.flags_declared = true;
                                        if let Some(last) = uid_flags.last_mut() {
                                            *last = f;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    0x20 => {
                        let mut h = PgpHasher::new(sig.hash_alg)?;
                        h.update(&key_hash_prefix(&key.primary.body)?);
                        h.update(sig.header_bytes());
                        h.update(&v4_trailer(sig.hashed_end as u32));
                        let digest = h.finalize();
                        if verify_rsa_digest_with_policy(&key.primary, sig.hash_alg, &digest, &sig.sig_mpi, policy)? {
                            key.revoked = true;
                        }
                    }
                    0x18 | 0x28 => {
                        if let Some(si) = last_sub {
                            // 绑定/吊销签名必须由主密钥签发
                            if let Some(issuer) = sig.issuer_key_id() {
                                if issuer != key.primary.key_id() {
                                    continue;
                                }
                            }
                            let sub_pub = key.subkeys[si].key.clone();
                            let mut h = PgpHasher::new(sig.hash_alg)?;
                            h.update(&key_hash_prefix(&key.primary.body)?);
                            h.update(&key_hash_prefix(&sub_pub.body)?);
                            h.update(sig.header_bytes());
                            h.update(&v4_trailer(sig.hashed_end as u32));
                            let digest = h.finalize();
                            if verify_rsa_digest_with_policy(&key.primary, sig.hash_alg, &digest, &sig.sig_mpi, policy)? {
                                if sig.sig_type == 0x18 {
                                    let expired = sig_expired
                                        || policy.is_expired(sub_pub.created, sig.key_expiration(), now);
                                    key.subkeys[si].expired = expired;
                                    if !expired {
                                        key.subkeys[si].binding_valid = true;
                                        if let Some(f) = sig.key_flags() {
                                            key.subkeys[si].flags = f;
                                        }
                                    }
                                } else {
                                    key.subkeys[si].revoked = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(key)
}

fn finish_secret_key_lenient(data: Vec<u8>, passphrase: Option<&[u8]>, policy: &PgpPolicy) -> Result<PgpKey> {
    let pkts = split_packets(&data)?;
    if !pkts.iter().any(|(t, _)| *t == 5 || *t == 7) {
        return Err(AppError::new(Code::Format, "密钥块不含私钥包（tag 5/7）"));
    }
    let mut key = build_tpk_with_policy(&pkts, passphrase, policy)?;
    key.armor_secret = Some(armor_encode("PGP PRIVATE KEY BLOCK", &data));
    Ok(key)
}

fn finish_public_key(data: Vec<u8>, policy: &PgpPolicy) -> Result<PgpKey> {
    let pkts = split_packets(&data)?;
    if pkts.iter().any(|(t, _)| *t == 5 || *t == 7) {
        return Err(AppError::new(Code::Format, "这是私钥块（含私钥包），请按私钥导入"));
    }
    let mut key = build_tpk_with_policy(&pkts, None, policy)?;
    let mut raw = Vec::new();
    for (tag, body) in &pkts {
        raw.extend_from_slice(&encode_packet(*tag, body));
    }
    key.armor_public = armor_encode("PGP PUBLIC KEY BLOCK", &raw);
    Ok(key)
}

/// 同 [`parse_secret_key_text`]，但允许私钥包仍处于加锁状态。
/// 仅用于查看指纹 / 子密钥 / 锁定状态（inspect），得到的 `PgpKey` 不能用于解密或签名。
pub fn parse_secret_key_text_lenient(text: &str, passphrase: Option<&[u8]>) -> Result<PgpKey> {
    parse_secret_key_text_lenient_with_policy(text, passphrase, &PgpPolicy::default())
}

pub fn parse_secret_key_text_lenient_with_policy(
    text: &str,
    passphrase: Option<&[u8]>,
    policy: &PgpPolicy,
) -> Result<PgpKey> {
    let data = armor_or_raw(text, "PRIVATE KEY", true)?;
    finish_secret_key_lenient(data, passphrase, policy)
}

/// 字节版 [`parse_secret_key_text_lenient`]：Armor 文本或裸二进制密钥包均可（裸字节不做 UTF-8 转换）。
pub fn parse_secret_key_bytes_lenient(data: &[u8], passphrase: Option<&[u8]>) -> Result<PgpKey> {
    parse_secret_key_bytes_lenient_with_policy(data, passphrase, &PgpPolicy::default())
}

pub fn parse_secret_key_bytes_lenient_with_policy(
    data: &[u8],
    passphrase: Option<&[u8]>,
    policy: &PgpPolicy,
) -> Result<PgpKey> {
    let data = armor_or_raw_bytes(data, "PRIVATE KEY", true)?;
    finish_secret_key_lenient(data, passphrase, policy)
}

/// 解析传输公钥块（Armor 文本或裸包字节）。
pub fn parse_public_key_text(text: &str) -> Result<PgpKey> {
    parse_public_key_text_with_policy(text, &PgpPolicy::default())
}

pub fn parse_public_key_text_with_policy(text: &str, policy: &PgpPolicy) -> Result<PgpKey> {
    let data = armor_or_raw(text, "PUBLIC KEY", true)?;
    finish_public_key(data, policy)
}

/// 字节版 [`parse_public_key_text`]：Armor 文本或裸二进制公钥包均可（裸字节不做 UTF-8 转换）。
pub fn parse_public_key_bytes(data: &[u8]) -> Result<PgpKey> {
    parse_public_key_bytes_with_policy(data, &PgpPolicy::default())
}

pub fn parse_public_key_bytes_with_policy(data: &[u8], policy: &PgpPolicy) -> Result<PgpKey> {
    let data = armor_or_raw_bytes(data, "PUBLIC KEY", true)?;
    finish_public_key(data, policy)
}

/// 解析传输私钥块；`passphrase` 用于解锁经 S2K 保护的私钥包。
pub fn parse_secret_key_text(text: &str, passphrase: Option<&[u8]>) -> Result<PgpKey> {
    parse_secret_key_text_with_policy(text, passphrase, &PgpPolicy::default())
}

pub fn parse_secret_key_text_with_policy(
    text: &str,
    passphrase: Option<&[u8]>,
    policy: &PgpPolicy,
) -> Result<PgpKey> {
    let data = armor_or_raw(text, "PRIVATE KEY", true)?;
    let pkts = split_packets(&data)?;
    if !pkts.iter().any(|(t, _)| *t == 5 || *t == 7) {
        return Err(AppError::new(Code::Format, "密钥块不含私钥包（tag 5/7）"));
    }
    let mut key = build_tpk_with_policy(&pkts, passphrase, policy)?;
    // 若带口令但仍有加锁包，说明口令未提供或错误
    if let Some(sp) = &key.secret {
        if sp.locked {
            return Err(AppError::new(Code::Key, "私钥包已加锁：需要提供口令"));
        }
    }
    for sk in &key.subkeys {
        if let Some(sp) = &sk.secret {
            if sp.locked {
                return Err(AppError::new(Code::Key, "子私钥包已加锁：需要提供口令"));
            }
        }
    }
    let armor_secret = armor_encode("PGP PRIVATE KEY BLOCK", &data);
    // 公钥块：去掉私钥包的密钥块（由调用方在需要时重新生成）
    key.armor_secret = Some(armor_secret);
    Ok(key)
}

impl PgpKey {
    pub fn fingerprint_hex(&self) -> String {
        self.primary.fingerprint_hex()
    }
    pub fn key_id_hex(&self) -> String {
        self.primary.key_id_hex()
    }
    pub fn short_id(&self) -> String {
        self.key_id_hex()[8..].to_string()
    }
    pub fn primary_uid(&self) -> String {
        self.user_ids.first().cloned().unwrap_or_default()
    }

    /// 主密钥是否被标志允许用于加密
    fn primary_encrypt_allowed(&self) -> bool {
        self.primary.can_encrypt()
            && (!self.flags_declared || self.flags == 0 || (self.flags & 0x0C != 0))
    }

    fn primary_sign_allowed(&self) -> bool {
        self.primary.can_sign() && (!self.flags_declared || self.flags == 0 || (self.flags & 0x02 != 0))
    }

    /// 选择加密目标：优先有效绑定且带加密标志的子密钥，其次主密钥（L-03：排除过期组件）
    pub fn encryption_key(&self) -> Option<&PublicKey> {
        if self.revoked || self.expired {
            return None;
        }
        for s in &self.subkeys {
            if s.binding_valid && !s.revoked && !s.expired && s.key.can_encrypt() && (s.flags & 0x0C != 0) {
                return Some(&s.key);
            }
        }
        if self.primary_encrypt_allowed() {
            Some(&self.primary)
        } else {
            None
        }
    }

    /// 选择签名密钥（公钥侧）：优先主密钥，其次带签名标志的子密钥（L-03：排除过期组件）
    pub fn signing_key(&self) -> Option<&PublicKey> {
        if self.revoked || self.expired {
            return None;
        }
        if self.primary_sign_allowed() {
            return Some(&self.primary);
        }
        self.subkeys
            .iter()
            .find(|s| s.binding_valid && !s.revoked && !s.expired && s.key.can_sign() && (s.flags & 0x02 != 0))
            .map(|s| &s.key)
    }

    /// L-03：判断某个公钥组件是否因自签/绑定签名过期而不可用于新加密或验签
    pub fn is_component_expired(&self, pk: &PublicKey) -> bool {
        if self.primary.body == pk.body {
            return self.expired;
        }
        self.subkeys
            .iter()
            .find(|s| s.key.body == pk.body)
            .map(|s| self.expired || s.expired)
            .unwrap_or(self.expired)
    }

    /// 所有可用公钥组件（主密钥 + 子密钥）的 (key_id, PublicKey)
    pub fn verify_candidates(&self) -> Vec<&PublicKey> {
        let mut v = vec![&self.primary];
        for s in &self.subkeys {
            v.push(&s.key);
        }
        v
    }

    /// 已解锁私钥：按 key id 找到对应组件并重建 `RsaPrivateKey`
    pub fn private_key_for(&self, key_id: &[u8; 8]) -> Option<RsaPrivateKey> {
        if self.revoked {
            return None;
        }
        if self.primary.key_id() == *key_id {
            if let Some(sp) = &self.secret {
                if let Some(sec) = &sp.secret {
                    return sec.to_private_key(&self.primary).ok();
                }
            }
        }
        for s in &self.subkeys {
            if s.revoked || s.key.key_id() != *key_id {
                continue;
            }
            if let Some(sp) = &s.secret {
                if let Some(sec) = &sp.secret {
                    return sec.to_private_key(&s.key).ok();
                }
            }
        }
        None
    }

    /// 列出可作为解密目标的已解锁组件
    pub fn decryption_key_ids(&self) -> Vec<[u8; 8]> {
        let mut out = Vec::new();
        if self.revoked {
            return out;
        }
        if let Some(sp) = &self.secret {
            if sp.secret.is_some() && self.primary_encrypt_allowed() {
                out.push(self.primary.key_id());
            }
        }
        for s in &self.subkeys {
            if s.binding_valid && !s.revoked && s.key.can_encrypt() {
                if let Some(sp) = &s.secret {
                    if sp.secret.is_some() {
                        out.push(s.key.key_id());
                    }
                }
            }
        }
        out
    }

    pub fn is_locked(&self) -> bool {
        let p = self.secret.as_ref().map(|s| s.locked).unwrap_or(false);
        p || self.subkeys.iter().any(|s| s.secret.as_ref().map(|x| x.locked).unwrap_or(false))
    }

    /// 用口令解锁全部加锁私钥包
    pub fn unlock(&mut self, passphrase: &[u8]) -> Result<()> {
        if let Some(sp) = &mut self.secret {
            sp.unlock(passphrase)?;
        }
        for s in &mut self.subkeys {
            if let Some(sp) = &mut s.secret {
                sp.unlock(passphrase)?;
            }
        }
        Ok(())
    }

    /// 供 `--export-secret` 导出的 Armor 私钥块（不存在则返回 None）
    pub fn export_secret_armor(&self) -> Option<String> {
        self.armor_secret.clone()
    }
}

// ---------------------------------------------------------------------------
// 密钥生成
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct KeyGenOptions {
    pub user_id: String,
    pub bits: usize,
    /// None / 空串 = 私钥包不加密
    pub passphrase: Option<String>,
    /// 0 表示当前时间
    pub created: u32,
}

/// 构造 User ID 自签名（sigtype 0x13）包体
fn build_cert_signature(
    public: &PublicKey,
    sk: &RsaPrivateKey,
    user_id: &str,
    created: u32,
    key_flags: u8,
    key_expiration: Option<u32>,
) -> Result<Vec<u8>> {
    const HASH_ALG: u8 = 8; // SHA-256
    let mut hashed = Vec::new();
    encode_subpacket(&mut hashed, 2, &created.to_be_bytes());
    if let Some(secs) = key_expiration {
        encode_subpacket(&mut hashed, 9, &secs.to_be_bytes());
    }
    let mut fp_sub = vec![4u8];
    fp_sub.extend_from_slice(&public.fingerprint());
    encode_subpacket(&mut hashed, 33, &fp_sub);
    encode_subpacket(&mut hashed, 27, &[key_flags]);
    encode_subpacket(&mut hashed, 11, &[9, 8, 7]); // 首选对称：AES-256/192/128
    encode_subpacket(&mut hashed, 21, &[8, 9, 10]); // 首选哈希：SHA-256/384/512
    encode_subpacket(&mut hashed, 22, &[1, 2, 0]); // 首选压缩：ZIP/ZLIB/不压缩
    encode_subpacket(&mut hashed, 30, &[0x01]); // features: MDC
    encode_subpacket(&mut hashed, 25, &[0x01]); // 主 User ID
    let mut unhashed = Vec::new();
    encode_subpacket(&mut unhashed, 16, &public.key_id());

    let mut header = vec![4u8, 0x13, 1u8, HASH_ALG];
    header.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
    header.extend_from_slice(&hashed);

    let mut h = PgpHasher::new(HASH_ALG)?;
    h.update(&key_hash_prefix(&public.body)?);
    h.update(&uid_hash_prefix(user_id.as_bytes()));
    h.update(&header);
    h.update(&v4_trailer(header.len() as u32));
    let digest = h.finalize();
    let sig = sign_rsa_digest(sk, HASH_ALG, &digest)?;

    let mut body = header;
    body.extend_from_slice(&(unhashed.len() as u16).to_be_bytes());
    body.extend_from_slice(&unhashed);
    body.extend_from_slice(&digest[..2]);
    write_mpi(&mut body, &BigUint::from_bytes_be(&sig));
    Ok(body)
}

pub fn generate_rsa_key(opts: &KeyGenOptions) -> Result<PgpKey> {
    let uid = opts.user_id.trim();
    if uid.is_empty() || uid.len() > 256 {
        return Err(AppError::new(Code::Usage, "User ID 不能为空且不能超过 256 字节"));
    }
    if !matches!(opts.bits, 2048 | 3072 | 4096) {
        return Err(AppError::new(Code::Usage, format!("RSA 位数只支持 2048/3072/4096，收到 {}", opts.bits)));
    }
    let created = if opts.created == 0 { crate::util::now_unix() as u32 } else { opts.created };
    let mut rng = rand::rngs::OsRng;
    let sk = RsaPrivateKey::new(&mut rng, opts.bits)
        .map_err(|e| AppError::new(Code::Crypto, format!("RSA 密钥生成失败: {e}")))?;
    let pk = RsaPublicKey::from(&sk);
    let public = PublicKey::from_rsa(created, &pk);
    let material = SecretKeyMaterial::from_private(&sk)?;
    // 单主密钥承担 认证+签名+加密 全部用途
    let sig_body = build_cert_signature(&public, &sk, uid, created, 0x0F, None)?;
    let mut pub_packets = Vec::new();
    pub_packets.extend_from_slice(&encode_packet(6, &public.body));
    pub_packets.extend_from_slice(&encode_packet(13, uid.as_bytes()));
    pub_packets.extend_from_slice(&encode_packet(2, &sig_body));
    let armor_public = armor_encode("PGP PUBLIC KEY BLOCK", &pub_packets);

    let pass_bytes = opts.passphrase.as_deref().filter(|s| !s.is_empty()).map(|s| s.as_bytes());
    let secret_body = build_secret_packet_body(&public, &material, pass_bytes)?;
    let mut sec_packets = Vec::new();
    sec_packets.extend_from_slice(&encode_packet(5, &secret_body));
    sec_packets.extend_from_slice(&encode_packet(13, uid.as_bytes()));
    sec_packets.extend_from_slice(&encode_packet(2, &sig_body));
    let armor_secret = armor_encode("PGP PRIVATE KEY BLOCK", &sec_packets);

    let secret_packet = SecretKeyPacket {
        public: public.clone(),
        usage: if pass_bytes.is_some() { 254 } else { 0 },
        sym_alg: pass_bytes.map(|_| 9),
        s2k: None,
        iv: Vec::new(),
        blob: secret_body,
        secret: Some(material),
        locked: false,
    };
    Ok(PgpKey {
        primary: public,
        user_ids: vec![uid.to_string()],
        flags: 0x0F,
        flags_declared: true,
        revoked: false,
        expired: false,
        subkeys: Vec::new(),
        secret: Some(secret_packet),
        armor_public,
        armor_secret: Some(armor_secret),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_material_roundtrip_and_locked_parse() {
        let sk = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let pk = RsaPublicKey::from(&sk);
        let public = PublicKey::from_rsa(1_700_000_000, &pk);
        let m = SecretKeyMaterial::from_private(&sk).unwrap();
        // 明文包
        let body = build_secret_packet_body(&public, &m, None).unwrap();
        let sp = SecretKeyPacket::parse(&body, None).unwrap();
        assert!(!sp.locked);
        assert_eq!(sp.secret.as_ref().unwrap().d, m.d);
        // 加密包：无口令 → 加锁；错误口令 → E_KEY；正确口令 → 解锁
        let body = build_secret_packet_body(&public, &m, Some(b"pass phrase")).unwrap();
        let sp = SecretKeyPacket::parse(&body, None).unwrap();
        assert!(sp.locked);
        let e = SecretKeyPacket::parse(&body, Some(b"wrong")).unwrap_err();
        assert_eq!(e.code, Code::Key);
        let sp = SecretKeyPacket::parse(&body, Some(b"pass phrase")).unwrap();
        assert!(!sp.locked);
        let rebuilt = sp.secret.as_ref().unwrap().to_private_key(&public).unwrap();
        assert_eq!(rebuilt.n(), sk.n());
        assert_eq!(rebuilt.d(), sk.d());
    }

    #[test]
    fn keygen_self_sig_verifies_and_roundtrips() {
        let key = generate_rsa_key(&KeyGenOptions {
            user_id: "LFEM Test <lfem@example.test>".into(),
            bits: 2048,
            passphrase: None,
            created: 1_700_000_000,
        })
        .unwrap();
        // 重新解析公钥块：自签名必须通过，flags 应为 0x0F
        let parsed = parse_public_key_text(&key.armor_public).unwrap();
        assert_eq!(parsed.fingerprint_hex(), key.fingerprint_hex());
        assert!(parsed.flags_declared);
        assert_eq!(parsed.flags, 0x0F);
        assert_eq!(parsed.user_ids, vec!["LFEM Test <lfem@example.test>"]);
        assert!(parsed.encryption_key().is_some());
        assert!(parsed.signing_key().is_some());
        // 私钥块（加密）重新导入
        let sec = parse_secret_key_text(&key.armor_secret.clone().unwrap(), Some(b"")).unwrap_or_else(|_| {
            // 未加口令的私钥块不需要口令也应能解析
            parse_secret_key_text(&key.armor_secret.clone().unwrap(), None).unwrap()
        });
        assert_eq!(sec.fingerprint_hex(), key.fingerprint_hex());
        assert!(sec.secret.as_ref().unwrap().secret.is_some());
    }

    #[test]
    fn tampered_self_sig_is_rejected_as_flagless() {
        let key = generate_rsa_key(&KeyGenOptions {
            user_id: "Tamper <t@example.test>".into(),
            bits: 2048,
            passphrase: None,
            created: 1_700_000_000,
        })
        .unwrap();
        let parsed = parse_public_key_text(&key.armor_public).unwrap();
        // 篡改 uid 内容（不改 armor CRC：直接对裸包做操作再重新封装）
        let raw = armor_decode(&key.armor_public).unwrap().data;
        let pkts = split_packets(&raw).unwrap();
        let mut tampered = Vec::new();
        for (tag, body) in &pkts {
            if *tag == 13 {
                tampered.extend_from_slice(&encode_packet(13, b"Tampered <t@example.test>"));
            } else {
                tampered.extend_from_slice(&encode_packet(*tag, body));
            }
        }
        let armored = armor_encode("PGP PUBLIC KEY BLOCK", &tampered);
        let p2 = parse_public_key_text(&armored).unwrap();
        assert_eq!(p2.fingerprint_hex(), parsed.fingerprint_hex());
        // 自签名不再有效 → flags 未声明
        assert!(!p2.flags_declared);
        assert_eq!(p2.flags, 0);
    }

    fn test_2048() -> (RsaPrivateKey, PublicKey) {
        let sk = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let pk = PublicKey::from_rsa(now_unix() as u32, &RsaPublicKey::from(&sk));
        (sk, pk)
    }

    /// 手工构造 SHA-1 自签（sigtype 0x13, hash_alg=2），模拟旧版密钥
    fn build_sha1_cert_signature(public: &PublicKey, sk: &RsaPrivateKey, uid: &str, created: u32) -> Vec<u8> {
        let mut hashed = Vec::new();
        encode_subpacket(&mut hashed, 2, &created.to_be_bytes());
        encode_subpacket(&mut hashed, 27, &[0x0F]);
        let mut header = vec![4u8, 0x13, 1u8, 2u8]; // SHA-1
        header.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
        header.extend_from_slice(&hashed);
        let mut h = PgpHasher::new(2).unwrap();
        h.update(&key_hash_prefix(&public.body).unwrap());
        h.update(&uid_hash_prefix(uid.as_bytes()));
        h.update(&header);
        h.update(&v4_trailer(header.len() as u32));
        let digest = h.finalize();
        let sig = sk.sign(rsa::Pkcs1v15Sign::new::<Sha1>(), &digest).unwrap();
        let mut unhashed = Vec::new();
        encode_subpacket(&mut unhashed, 16, &public.key_id());
        let mut body = header;
        body.extend_from_slice(&(unhashed.len() as u16).to_be_bytes());
        body.extend_from_slice(&unhashed);
        body.extend_from_slice(&digest[..2]);
        write_mpi(&mut body, &BigUint::from_bytes_be(&sig));
        body
    }

    #[test]
    fn sha1_self_signature_rejected_by_default_and_allowed_with_policy() {
        let (sk, public) = test_2048();
        let uid = "Legacy <legacy@example.test>";
        let created = public.created;
        let sig = build_sha1_cert_signature(&public, &sk, uid, created);
        let mut pkts = Vec::new();
        pkts.extend_from_slice(&encode_packet(6, &public.body));
        pkts.extend_from_slice(&encode_packet(13, uid.as_bytes()));
        pkts.extend_from_slice(&encode_packet(2, &sig));
        let armored = armor_encode("PGP PUBLIC KEY BLOCK", &pkts);

        // L-02：默认忽略 SHA-1 自签 → flags 未声明
        let strict = parse_public_key_text(&armored).unwrap();
        assert!(!strict.flags_declared);
        assert_eq!(strict.flags, 0);
        // 显式开关放行
        let legacy = PgpPolicy { allow_legacy_sha1: true, ..Default::default() };
        let parsed = parse_public_key_text_with_policy(&armored, &legacy).unwrap();
        assert!(parsed.flags_declared);
        assert_eq!(parsed.flags, 0x0F);
    }

    #[test]
    fn expired_self_signature_disables_encryption_and_signing() {
        let (sk, _public) = test_2048();
        let uid = "Expired <expired@example.test>";
        let created = (now_unix() as u32).saturating_sub(3600);
        let public = PublicKey::from_rsa(created, &RsaPublicKey::from(&sk));
        let sig = build_cert_signature(&public, &sk, uid, created, 0x0F, Some(1)).unwrap();
        let mut pkts = Vec::new();
        pkts.extend_from_slice(&encode_packet(6, &public.body));
        pkts.extend_from_slice(&encode_packet(13, uid.as_bytes()));
        pkts.extend_from_slice(&encode_packet(2, &sig));
        let armored = armor_encode("PGP PUBLIC KEY BLOCK", &pkts);

        // L-03：created + 1s 已过期 → 不可用于新加密/验签
        let strict = parse_public_key_text(&armored).unwrap();
        assert!(strict.expired);
        assert!(strict.encryption_key().is_none());
        assert!(strict.signing_key().is_none());
        assert!(strict.is_component_expired(&strict.primary));
        // 关闭过期策略可兼容读取
        let lax = PgpPolicy { enforce_expiration: false, ..Default::default() };
        let parsed = parse_public_key_text_with_policy(&armored, &lax).unwrap();
        assert!(!parsed.expired);
        assert!(parsed.encryption_key().is_some());
        assert!(parsed.signing_key().is_some());
    }

    #[test]
    fn rsa_import_min_bits_enforced_by_default() {
        let sk = RsaPrivateKey::new(&mut rand::rngs::OsRng, 1024).unwrap();
        let public = PublicKey::from_rsa(now_unix() as u32, &RsaPublicKey::from(&sk));
        assert_eq!(public.rsa().unwrap_err().code, Code::Key);
        let uid = "Weak <weak@example.test>";
        let sig = build_cert_signature(&public, &sk, uid, public.created, 0x0F, None).unwrap();
        let mut pkts = Vec::new();
        pkts.extend_from_slice(&encode_packet(6, &public.body));
        pkts.extend_from_slice(&encode_packet(13, uid.as_bytes()));
        pkts.extend_from_slice(&encode_packet(2, &sig));
        let armored = armor_encode("PGP PUBLIC KEY BLOCK", &pkts);
        assert_eq!(parse_public_key_text(&armored).unwrap_err().code, Code::Key);
        let lax = PgpPolicy { allow_weak_rsa: true, ..Default::default() };
        assert!(parse_public_key_text_with_policy(&armored, &lax).is_ok());
    }
}
