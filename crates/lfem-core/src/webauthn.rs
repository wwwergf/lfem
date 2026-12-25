//! WebAuthn 断言校验 + PRF 派生（无外部依赖的最小实现，供桌面壳/CLI 把私钥封套绑定到硬件密钥）。
//!
//! 覆盖：
//! - 最小 CBOR 编解码（CTAP2 规范编码：定长、无 indefinite）；
//! - COSE EC2 P-256 公钥解析（`kty=2, alg=-7, crv=1, x, y`）；
//! - authenticatorData / clientDataJSON 校验 + ES256（DER）验签 + signCount 单调性检查；
//! - `prf` 扩展结果提取与 KEK 派生（`prf_salt` / `derive_kek_from_prf`）。
//!
//! 信任模型：WebAuthn 断言证明"持有绑定到该凭据的硬件密钥"；PRF 输出由 authenticator
//! 用硬件密钥派生，只有拿到断言（且 rpIdHash 匹配本应用）的一方能算出同一 KEK，
//! 从而解开 Vault 中 `kind="raw"` 的主密钥封套（见 `vault.rs`）。

use crate::crypto::aead::hkdf_sha256;
use crate::error::{AppError, Code, Result};
use crate::util::{b64url_decode, ct_eq};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

// ---------------------------------------------------------------------------
// CBOR
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Cbor {
    /// 同时承载 major 0（无符号）与 major 1（负数）
    Int(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Tag(u64, Box<Cbor>),
    Bool(bool),
    Null,
    Float(f64),
}

impl Cbor {
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Cbor::Int(v) => Some(*v),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Cbor::Bytes(b) => Some(b),
            _ => None,
        }
    }
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Cbor::Text(t) => Some(t),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[Cbor]> {
        match self {
            Cbor::Array(a) => Some(a),
            _ => None,
        }
    }
    /// 取映射里整数键对应的值
    pub fn map_get_int(&self, key: i128) -> Option<&Cbor> {
        match self {
            Cbor::Map(m) => m.iter().find(|(k, _)| k.as_int() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }
    /// 取映射里文本键对应的值
    pub fn map_get_text(&self, key: &str) -> Option<&Cbor> {
        match self {
            Cbor::Map(m) => m.iter().find(|(k, _)| k.as_text() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }
}

const CBOR_MAX_DEPTH: usize = 16;
const CBOR_MAX_ITEMS: usize = 4096;

struct CborReader<'a> {
    d: &'a [u8],
    pos: usize,
    items: usize,
}

impl<'a> CborReader<'a> {
    fn err(&self, m: &str) -> AppError {
        AppError::new(Code::Format, format!("CBOR 解析失败（偏移 {}）: {m}", self.pos))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.d.len().saturating_sub(self.pos) {
            return Err(self.err("数据被截断"));
        }
        let s = &self.d[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn read_uint_arg(&mut self, ai: u8) -> Result<u64> {
        Ok(match ai {
            0..=23 => ai as u64,
            24 => self.take(1)?[0] as u64,
            25 => u16::from_be_bytes(self.take(2)?.try_into().expect("2")) as u64,
            26 => u32::from_be_bytes(self.take(4)?.try_into().expect("4")) as u64,
            27 => u64::from_be_bytes(self.take(8)?.try_into().expect("8")),
            28..=30 => return Err(self.err("保留的附加信息值")),
            _ => return Err(self.err("不支持不定长（indefinite）编码")),
        })
    }

    fn value(&mut self, depth: usize) -> Result<Cbor> {
        if depth > CBOR_MAX_DEPTH {
            return Err(self.err("嵌套过深"));
        }
        self.items += 1;
        if self.items > CBOR_MAX_ITEMS {
            return Err(self.err("元素过多"));
        }
        let b = self.take(1)?[0];
        let major = b >> 5;
        let ai = b & 0x1F;
        match major {
            0 => {
                let v = self.read_uint_arg(ai)?;
                Ok(Cbor::Int(v as i128))
            }
            1 => {
                let v = self.read_uint_arg(ai)?;
                Ok(Cbor::Int(-1 - v as i128))
            }
            2 => {
                let n = self.read_uint_arg(ai)? as usize;
                if n > (1 << 20) {
                    return Err(self.err("字节串过长"));
                }
                Ok(Cbor::Bytes(self.take(n)?.to_vec()))
            }
            3 => {
                let n = self.read_uint_arg(ai)? as usize;
                if n > (1 << 20) {
                    return Err(self.err("文本串过长"));
                }
                let s = std::str::from_utf8(self.take(n)?).map_err(|_| self.err("文本不是合法 UTF-8"))?;
                Ok(Cbor::Text(s.to_string()))
            }
            4 => {
                let n = self.read_uint_arg(ai)? as usize;
                if n > CBOR_MAX_ITEMS {
                    return Err(self.err("数组过长"));
                }
                let mut v = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    v.push(self.value(depth + 1)?);
                }
                Ok(Cbor::Array(v))
            }
            5 => {
                let n = self.read_uint_arg(ai)? as usize;
                if n > CBOR_MAX_ITEMS {
                    return Err(self.err("映射过长"));
                }
                let mut v = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    let k = self.value(depth + 1)?;
                    let val = self.value(depth + 1)?;
                    v.push((k, val));
                }
                Ok(Cbor::Map(v))
            }
            6 => {
                let tag = self.read_uint_arg(ai)?;
                let inner = self.value(depth + 1)?;
                Ok(Cbor::Tag(tag, Box::new(inner)))
            }
            _ => match ai {
                20 => Ok(Cbor::Bool(false)),
                21 => Ok(Cbor::Bool(true)),
                22 => Ok(Cbor::Null),
                23 => Ok(Cbor::Null),
                25 => {
                    // half float：解析成 f64
                    let h = u16::from_be_bytes(self.take(2)?.try_into().expect("2"));
                    Ok(Cbor::Float(half_to_f64(h)))
                }
                26 => {
                    let v = f32::from_be_bytes(self.take(4)?.try_into().expect("4"));
                    Ok(Cbor::Float(v as f64))
                }
                27 => {
                    let v = f64::from_be_bytes(self.take(8)?.try_into().expect("8"));
                    Ok(Cbor::Float(v))
                }
                _ => Err(self.err("不支持的简单值/浮点编码")),
            },
        }
    }
}

fn half_to_f64(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1F) as i32;
    let frac = (h & 0x03FF) as f64;
    if exp == 0 {
        sign * frac * 2f64.powi(-24)
    } else if exp == 31 {
        if frac == 0.0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        }
    } else {
        sign * (1.0 + frac / 1024.0) * 2f64.powi(exp - 15)
    }
}

/// 解码一个 CBOR 值，返回 `(值, 消耗字节数)`
pub fn cbor_decode(data: &[u8]) -> Result<(Cbor, usize)> {
    if data.len() > (8 << 20) {
        return Err(AppError::new(Code::Format, "CBOR 输入过大"));
    }
    let mut r = CborReader { d: data, pos: 0, items: 0 };
    let v = r.value(0)?;
    Ok((v, r.pos))
}

/// 严格解码：整个切片必须恰好是一个 CBOR 值
pub fn cbor_decode_exact(data: &[u8]) -> Result<Cbor> {
    let (v, used) = cbor_decode(data)?;
    if used != data.len() {
        return Err(AppError::new(Code::Format, format!("CBOR 之后存在多余数据: {} 字节", data.len() - used)));
    }
    Ok(v)
}

fn write_head(out: &mut Vec<u8>, major: u8, arg: u64) {
    let m = major << 5;
    if arg < 24 {
        out.push(m | arg as u8);
    } else if arg <= 0xFF {
        out.push(m | 24);
        out.push(arg as u8);
    } else if arg <= 0xFFFF {
        out.push(m | 25);
        out.extend_from_slice(&(arg as u16).to_be_bytes());
    } else if arg <= 0xFFFF_FFFF {
        out.push(m | 26);
        out.extend_from_slice(&(arg as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&arg.to_be_bytes());
    }
}

/// 规范 CBOR 编码
pub fn cbor_encode(v: &Cbor, out: &mut Vec<u8>) {
    match v {
        Cbor::Int(n) => {
            if *n >= 0 {
                write_head(out, 0, *n as u64);
            } else {
                write_head(out, 1, (-1 - *n) as u64);
            }
        }
        Cbor::Bytes(b) => {
            write_head(out, 2, b.len() as u64);
            out.extend_from_slice(b);
        }
        Cbor::Text(t) => {
            write_head(out, 3, t.len() as u64);
            out.extend_from_slice(t.as_bytes());
        }
        Cbor::Array(a) => {
            write_head(out, 4, a.len() as u64);
            for x in a {
                cbor_encode(x, out);
            }
        }
        Cbor::Map(m) => {
            write_head(out, 5, m.len() as u64);
            for (k, val) in m {
                cbor_encode(k, out);
                cbor_encode(val, out);
            }
        }
        Cbor::Tag(t, inner) => {
            write_head(out, 6, *t);
            cbor_encode(inner, out);
        }
        Cbor::Bool(b) => out.push(if *b { 0xF5 } else { 0xF4 }),
        Cbor::Null => out.push(0xF6),
        Cbor::Float(f) => {
            out.push(0xFB);
            out.extend_from_slice(&f.to_be_bytes());
        }
    }
}

pub fn cbor_to_vec(v: &Cbor) -> Vec<u8> {
    let mut out = Vec::new();
    cbor_encode(v, &mut out);
    out
}

// ---------------------------------------------------------------------------
// COSE EC2 P-256 公钥
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoseEc2Key {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

impl CoseEc2Key {
    /// 解析 COSE_Key（CBOR）：要求 kty=EC2(2)、crv=P-256(1)、alg=ES256(-7)（如存在）、x/y 各 32 字节
    pub fn from_cose(cose: &[u8]) -> Result<Self> {
        let v = cbor_decode_exact(cose)?;
        if !matches!(v, Cbor::Map(_)) {
            return Err(AppError::new(Code::Format, "COSE 公钥不是 CBOR 映射"));
        }
        let kty = v.map_get_int(1).and_then(|c| c.as_int());
        if kty != Some(2) {
            return Err(AppError::new(Code::Unsupported, format!("不支持的 COSE kty: {kty:?}（仅支持 EC2=2）")));
        }
        let crv = v.map_get_int(-1).and_then(|c| c.as_int());
        if crv != Some(1) {
            return Err(AppError::new(Code::Unsupported, format!("不支持的 COSE crv: {crv:?}（仅支持 P-256=1）")));
        }
        if let Some(alg) = v.map_get_int(3).and_then(|c| c.as_int()) {
            if alg != -7 {
                return Err(AppError::new(Code::Unsupported, format!("不支持的 COSE alg: {alg}（仅支持 ES256=-7）")));
            }
        }
        let x = v.map_get_int(-2).and_then(|c| c.as_bytes()).ok_or_else(|| AppError::new(Code::Format, "COSE 公钥缺少 x"))?;
        let y = v.map_get_int(-3).and_then(|c| c.as_bytes()).ok_or_else(|| AppError::new(Code::Format, "COSE 公钥缺少 y"))?;
        if x.len() != 32 || y.len() != 32 {
            return Err(AppError::new(Code::Format, "COSE 公钥 x/y 长度应为 32"));
        }
        let mut k = CoseEc2Key { x: [0u8; 32], y: [0u8; 32] };
        k.x.copy_from_slice(x);
        k.y.copy_from_slice(y);
        // 校验点在曲线上
        k.verifying_key()?;
        Ok(k)
    }

    /// 从原始坐标构造并校验在 P-256 曲线上
    pub fn from_coordinates(x: &[u8], y: &[u8]) -> Result<Self> {
        if x.len() != 32 || y.len() != 32 {
            return Err(AppError::new(Code::Format, "P-256 坐标长度应为 32"));
        }
        let mut k = CoseEc2Key { x: [0u8; 32], y: [0u8; 32] };
        k.x.copy_from_slice(x);
        k.y.copy_from_slice(y);
        k.verifying_key()?;
        Ok(k)
    }

    pub fn sec1_uncompressed(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(65);
        v.push(0x04);
        v.extend_from_slice(&self.x);
        v.extend_from_slice(&self.y);
        v
    }

    pub fn verifying_key(&self) -> Result<VerifyingKey> {
        VerifyingKey::from_sec1_bytes(&self.sec1_uncompressed())
            .map_err(|_| AppError::new(Code::Format, "COSE 公钥不是合法的 P-256 曲线点"))
    }

    /// 编码为 COSE_Key CBOR（注册/测试用）
    pub fn to_cose(&self) -> Vec<u8> {
        let m = Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(2)),
            (Cbor::Int(3), Cbor::Int(-7)),
            (Cbor::Int(-1), Cbor::Int(1)),
            (Cbor::Int(-2), Cbor::Bytes(self.x.to_vec())),
            (Cbor::Int(-3), Cbor::Bytes(self.y.to_vec())),
        ]);
        cbor_to_vec(&m)
    }
}

// ---------------------------------------------------------------------------
// authenticatorData / 断言校验
// ---------------------------------------------------------------------------

pub const FLAG_UP: u8 = 0x01;
pub const FLAG_UV: u8 = 0x04;
pub const FLAG_BE: u8 = 0x08;
pub const FLAG_BS: u8 = 0x10;
pub const FLAG_AT: u8 = 0x40;
pub const FLAG_ED: u8 = 0x80;

#[derive(Debug, Clone, PartialEq)]
pub struct AuthData {
    pub rp_id_hash: [u8; 32],
    pub flags: u8,
    pub sign_count: u32,
    /// 注册时携带的凭证数据（断言通常没有）
    pub aaguid: Option<[u8; 16]>,
    pub credential_id: Option<Vec<u8>>,
    pub credential_public_key: Option<Vec<u8>>,
    /// 扩展的原始 CBOR 映射字节
    pub extensions: Option<Vec<u8>>,
}

impl AuthData {
    pub fn parse(data: &[u8]) -> Result<AuthData> {
        if data.len() < 37 {
            return Err(AppError::new(Code::Format, "authenticatorData 过短（至少 37 字节）"));
        }
        let mut rp_id_hash = [0u8; 32];
        rp_id_hash.copy_from_slice(&data[..32]);
        let flags = data[32];
        let sign_count = u32::from_be_bytes(data[33..37].try_into().expect("4"));
        let mut pos = 37;
        let mut aaguid = None;
        let mut credential_id = None;
        let mut credential_public_key = None;
        if flags & FLAG_AT != 0 {
            if data.len() < pos + 18 {
                return Err(AppError::new(Code::Format, "attestedCredentialData 被截断"));
            }
            let mut ag = [0u8; 16];
            ag.copy_from_slice(&data[pos..pos + 16]);
            pos += 16;
            let id_len = u16::from_be_bytes(data[pos..pos + 2].try_into().expect("2")) as usize;
            pos += 2;
            if id_len == 0 || id_len > 1023 || data.len() < pos + id_len {
                return Err(AppError::new(Code::Format, "credentialId 长度非法或被截断"));
            }
            credential_id = Some(data[pos..pos + id_len].to_vec());
            pos += id_len;
            // COSE 公钥是自定界 CBOR；从剩余切片解一个值得到其长度
            let rest = &data[pos..];
            match cbor_decode(rest) {
                Ok((_, used)) if used > 0 && pos + used <= data.len() => {
                    credential_public_key = Some(rest[..used].to_vec());
                    pos += used;
                }
                _ => {
                    // 有些 authenticator 在 AT 之后不放 ED 时直接结束；仍按格式错误处理
                    return Err(AppError::new(Code::Format, "attestedCredentialData 中的 COSE 公钥无法解析"));
                }
            }
            aaguid = Some(ag);
        }
        let extensions = if flags & FLAG_ED != 0 {
            if pos >= data.len() || pos > data.len() {
                return Err(AppError::new(Code::Format, "设置了 ED 标志但缺少扩展数据"));
            }
            Some(data[pos..].to_vec())
        } else if pos != data.len() {
            return Err(AppError::new(Code::Format, "authenticatorData 尾部存在未声明标志的多余字节"));
        } else {
            None
        };
        Ok(AuthData { rp_id_hash, flags, sign_count, aaguid, credential_id, credential_public_key, extensions })
    }

    pub fn user_present(&self) -> bool {
        self.flags & FLAG_UP != 0
    }
    pub fn user_verified(&self) -> bool {
        self.flags & FLAG_UV != 0
    }
    pub fn has_attested_credential(&self) -> bool {
        self.flags & FLAG_AT != 0
    }
    pub fn has_extensions(&self) -> bool {
        self.flags & FLAG_ED != 0
    }
}

/// CTAP2 PRF/hmac-secret 输出长度：规范规定为 32 字节（L-11 严格校验）
pub const PRF_OUTPUT_LEN: usize = 32;

/// PRF 扩展结果（32 字节 each）
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrfResults {
    pub first: Option<Vec<u8>>,
    pub second: Option<Vec<u8>>,
}

/// 断言校验的全部输入
#[derive(Debug, Clone)]
pub struct AssertionInput<'a> {
    /// 依赖方 ID（如 "lfem.local"）
    pub rp_id: &'a str,
    /// 期望的 origin（与 clientDataJSON.origin 精确匹配，如 "https://lfem.local"）
    pub origin: &'a str,
    /// 服务端生成的随机挑战（原始字节）
    pub expected_challenge: &'a [u8],
    /// 注册时保存的 COSE 公钥字节
    pub credential_public_key: &'a [u8],
    /// 上次记录的签名计数器
    pub stored_sign_count: u32,
    /// 是否要求用户验证（UV，如指纹/PIN）
    pub require_user_verification: bool,
    pub client_data_json: &'a [u8],
    pub authenticator_data: &'a [u8],
    /// ES256 签名（ASN.1 DER）
    pub signature: &'a [u8],
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssertionResult {
    pub new_sign_count: u32,
    pub user_present: bool,
    pub user_verified: bool,
    pub prf: Option<PrfResults>,
}

#[derive(serde::Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    typ: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: Option<bool>,
}

/// 校验一次 WebAuthn 断言（用于解锁 Vault：`rp_id`/`origin` 必须与本应用注册时一致）
pub fn verify_assertion(input: &AssertionInput<'_>) -> Result<AssertionResult> {
    if input.expected_challenge.len() < 16 {
        return Err(AppError::new(Code::Usage, "挑战值过短（至少 16 字节随机数）"));
    }
    // 1) clientDataJSON
    let cd: ClientData = serde_json::from_slice(input.client_data_json)
        .map_err(|e| AppError::new(Code::Format, format!("clientDataJSON 不是合法 JSON: {e}")))?;
    if cd.typ != "webauthn.get" {
        return Err(AppError::new(Code::Format, format!("clientDataJSON.type 应为 webauthn.get，实际 {}", cd.typ)));
    }
    let chal = b64url_decode(&cd.challenge)?;
    if !ct_eq(&chal, input.expected_challenge) {
        return Err(AppError::new(Code::Auth, "WebAuthn 挑战值不匹配（可能为重放攻击）"));
    }
    if cd.origin != input.origin {
        return Err(AppError::new(Code::Trust, format!("WebAuthn origin 不匹配：期望 {}，实际 {}", input.origin, cd.origin)));
    }
    if cd.cross_origin == Some(true) {
        return Err(AppError::new(Code::Trust, "不接受跨域 WebAuthn 断言（crossOrigin=true）"));
    }
    // 2) authenticatorData
    let ad = AuthData::parse(input.authenticator_data)?;
    let expect_rp = Sha256::digest(input.rp_id.as_bytes());
    if !ct_eq(&ad.rp_id_hash, &expect_rp) {
        return Err(AppError::new(Code::Trust, "WebAuthn rpIdHash 不匹配：断言并非签发给本应用"));
    }
    if !ad.user_present() {
        return Err(AppError::new(Code::Auth, "WebAuthn 断言缺少用户在场标志（UP）"));
    }
    if input.require_user_verification && !ad.user_verified() {
        return Err(AppError::new(Code::Auth, "WebAuthn 断言缺少用户验证标志（UV）"));
    }
    if ad.has_attested_credential() {
        // 断言响应不应携带注册数据；保守拒绝，避免把注册流当断言用
        return Err(AppError::new(Code::Format, "断言响应中不应包含 attestedCredentialData（AT 标志）"));
    }
    // 3) signCount 单调性（防克隆）
    if ad.sign_count != 0 || input.stored_sign_count != 0 {
        if ad.sign_count <= input.stored_sign_count {
            return Err(AppError::new(
                Code::Trust,
                format!(
                    "WebAuthn 签名计数器未递增（存储 {}，收到 {}）：可能遭遇凭证克隆或重放",
                    input.stored_sign_count, ad.sign_count
                ),
            ));
        }
    }
    // 4) ES256 验签：签名覆盖 authenticatorData || SHA-256(clientDataJSON)
    let key = CoseEc2Key::from_cose(input.credential_public_key)?;
    let vk = key.verifying_key()?;
    let cd_hash = Sha256::digest(input.client_data_json);
    let mut signed = Vec::with_capacity(input.authenticator_data.len() + 32);
    signed.extend_from_slice(input.authenticator_data);
    signed.extend_from_slice(&cd_hash);
    let sig = Signature::from_der(input.signature)
        .map_err(|e| AppError::new(Code::Format, format!("WebAuthn 签名不是合法 DER: {e}")))?;
    vk.verify(&signed, &sig)
        .map_err(|_| AppError::new(Code::Auth, "WebAuthn 断言验签失败：签名无效或公钥不匹配"))?;
    // 5) PRF 扩展结果
    let prf = extract_prf(&ad)?;
    Ok(AssertionResult {
        new_sign_count: ad.sign_count,
        user_present: ad.user_present(),
        user_verified: ad.user_verified(),
        prf,
    })
}

/// 从 authenticatorData 的扩展段里提取 `prf.results`（`first` / `second`）
///
/// 除标准的 `{"prf":{"results":{"first":..}}}` 外，还接受：
/// - 旧版 `hmac-secret` 输出（`{"hmac-secret": h'..'}` → 当作 `first`），Windows 原生 API 在
///   `WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG` 下可能返回这种形态；
/// - `prf` 对象里直接放 `first`（个别实现省略 `results` 一层）。
pub fn extract_prf(ad: &AuthData) -> Result<Option<PrfResults>> {
    fn checked(b: &[u8], field: &str) -> Result<Vec<u8>> {
        if b.len() != PRF_OUTPUT_LEN {
            return Err(AppError::new(
                Code::Format,
                format!("PRF {field} 输出长度应为 {PRF_OUTPUT_LEN} 字节，实际 {}", b.len()),
            ));
        }
        Ok(b.to_vec())
    }
    let Some(ext) = &ad.extensions else {
        return Ok(None);
    };
    let v = cbor_decode_exact(ext).map_err(|e| AppError::new(Code::Format, format!("扩展 CBOR 非法: {e}")))?;
    if let Some(legacy) = v.map_get_text("hmac-secret").and_then(|c| c.as_bytes()) {
        return Ok(Some(PrfResults { first: Some(checked(legacy, "hmac-secret")?), second: None }));
    }
    let Some(prf) = v.map_get_text("prf") else {
        return Ok(None);
    };
    let results = prf.map_get_text("results").unwrap_or(prf);
    let first = results.map_get_text("first").and_then(|c| c.as_bytes()).map(|b| checked(b, "first")).transpose()?;
    let second = results.map_get_text("second").and_then(|c| c.as_bytes()).map(|b| checked(b, "second")).transpose()?;
    if first.is_none() && second.is_none() {
        return Ok(None);
    }
    Ok(Some(PrfResults { first, second }))
}

/// 从 `clientExtensionResults` 形态的 JSON（Windows `WEBAUTHN_ASSERTION` v6+ 的 JSON 序列化）中提取 PRF
/// 输出：兼容 W3C 形态 `{"prf":{"results":{"first":"base64url…"}}}` 与原始字节形态
/// `{"prf":{"results":{"first":[1,2,…]}}}` / `{"hmac-secret": …}`。
pub fn parse_prf_json(v: &serde_json::Value) -> Option<PrfResults> {
    fn bytes_at(v: &serde_json::Value) -> Option<Vec<u8>> {
        if let Some(s) = v.as_str() {
            return b64url_decode(s).ok().filter(|b| b.len() == PRF_OUTPUT_LEN);
        }
        if let Some(arr) = v.as_array() {
            if arr.len() != PRF_OUTPUT_LEN {
                return None;
            }
            let mut out = Vec::with_capacity(PRF_OUTPUT_LEN);
            for x in arr {
                out.push(u8::try_from(x.as_u64()?).ok()?);
            }
            return Some(out);
        }
        None
    }
    fn find_map<'a>(v: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
        let mut cur = v;
        for k in keys {
            cur = cur.get(*k)?;
        }
        Some(cur)
    }
    let mut results: Option<PrfResults> = None;
    for base in [Some(v), v.get("clientExtensionResults"), v.get("extensions")].into_iter().flatten() {
        if let Some(first) = find_map(base, &["prf", "results", "first"]).and_then(bytes_at) {
            let second = find_map(base, &["prf", "results", "second"]).and_then(bytes_at);
            results = Some(PrfResults { first: Some(first), second });
            break;
        }
        if let Some(first) = find_map(base, &["prf", "first"]).and_then(bytes_at) {
            results = Some(PrfResults { first: Some(first), second: None });
            break;
        }
        if let Some(first) = base.get("hmac-secret").and_then(bytes_at) {
            results = Some(PrfResults { first: Some(first), second: None });
            break;
        }
    }
    results
}

/// 注册结果（`AuthData`，带 AT 标志）校验：
/// - `rpIdHash == SHA-256(rp_id)`；UP 置位；按策略要求 UV；
/// - 必须携带 attestedCredentialData（credentialId + COSE EC2 P-256 公钥）；
/// - 若带 PRF 扩展输出，要求至少 `first` 存在。
///
/// 返回解析出的注册数据（含可选 PRF 输出），供调用方保存凭证记录并用 `derive_kek_from_prf` 派生 KEK。
pub fn verify_registration(rp_id: &str, authenticator_data: &[u8], require_user_verification: bool) -> Result<RegistrationResult> {
    let ad = AuthData::parse(authenticator_data)?;
    let expect_rp = Sha256::digest(rp_id.as_bytes());
    if !ct_eq(&ad.rp_id_hash, &expect_rp) {
        return Err(AppError::new(Code::Trust, "WebAuthn rpIdHash 不匹配：注册结果并非签发给本应用"));
    }
    if !ad.user_present() {
        return Err(AppError::new(Code::Auth, "WebAuthn 注册结果缺少用户在场标志（UP）"));
    }
    if require_user_verification && !ad.user_verified() {
        return Err(AppError::new(Code::Auth, "WebAuthn 注册结果缺少用户验证标志（UV）"));
    }
    let credential_id = ad.credential_id.clone().ok_or_else(|| AppError::new(Code::Format, "注册结果缺少 credentialId（AT 标志）"))?;
    let cose = ad.credential_public_key.clone().ok_or_else(|| AppError::new(Code::Format, "注册结果缺少 COSE 公钥"))?;
    let key = CoseEc2Key::from_cose(&cose)?;
    let prf = extract_prf(&ad)?;
    Ok(RegistrationResult {
        credential_id,
        cose_public_key: cose,
        aaguid: ad.aaguid,
        sign_count: ad.sign_count,
        user_present: ad.user_present(),
        user_verified: ad.user_verified(),
        prf,
        key,
    })
}

/// 一次注册在客户端侧校验后的结果
#[derive(Debug, Clone, PartialEq)]
pub struct RegistrationResult {
    pub credential_id: Vec<u8>,
    pub cose_public_key: Vec<u8>,
    pub aaguid: Option<[u8; 16]>,
    pub sign_count: u32,
    pub user_present: bool,
    pub user_verified: bool,
    pub prf: Option<PrfResults>,
    pub key: CoseEc2Key,
}

// ---------------------------------------------------------------------------
// PRF → KEK
// ---------------------------------------------------------------------------

/// 为某个用途标签派生 32 字节 PRF 盐（作为 `prf.eval.first` 的输入）
pub fn prf_salt(label: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"LFEM-WEBAUTHN-PRF-SALT-V1|");
    h.update(label.as_bytes());
    h.finalize().into()
}

/// 把 authenticator 返回的 PRF first 输出（严格 32 字节）经 HKDF 派生成 Vault 主密钥封套用的 KEK
pub fn derive_kek_from_prf(prf_output: &[u8]) -> Result<[u8; 32]> {
    if prf_output.len() != PRF_OUTPUT_LEN {
        return Err(AppError::new(
            Code::Key,
            format!("PRF 输出长度应为 {PRF_OUTPUT_LEN} 字节，实际 {}", prf_output.len()),
        ));
    }
    let mut kek = [0u8; 32];
    hkdf_sha256(prf_output, b"LFEM-WEBAUTHN-KEK-V1", b"vault-master-wrap", &mut kek)?;
    Ok(kek)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::SigningKey;

    fn soft_authenticator(seed: u8) -> (SigningKey, CoseEc2Key) {
        let sk = SigningKey::from_slice(&[seed; 32]).expect("signing key");
        let vk = sk.verifying_key();
        let ep = vk.to_encoded_point(false);
        let x = ep.x().expect("x");
        let y = ep.y().expect("y");
        let cose = CoseEc2Key::from_coordinates(x, y).unwrap();
        (sk, cose)
    }

    #[test]
    fn cbor_roundtrip_and_limits() {
        let v = Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(2)),
            (Cbor::Int(-1), Cbor::Int(-7)),
            (Cbor::Text("k".into()), Cbor::Bytes(vec![1, 2, 3])),
            (Cbor::Int(4), Cbor::Array(vec![Cbor::Int(0), Cbor::Int(23), Cbor::Int(24), Cbor::Int(65536)])),
            (Cbor::Int(5), Cbor::Bool(true)),
            (Cbor::Int(6), Cbor::Null),
        ]);
        let enc = cbor_to_vec(&v);
        assert_eq!(cbor_decode_exact(&enc).unwrap(), v);
        // 截断
        assert!(cbor_decode_exact(&enc[..enc.len() - 1]).is_err());
        // 尾部多余
        let mut extra = enc.clone();
        extra.push(0);
        assert!(cbor_decode_exact(&extra).is_err());
        // 不定长编码拒绝（0x9f = 不定长数组起始）
        assert!(cbor_decode(&[0x9f, 0xff]).is_err());
        // 深度炸弹拒绝
        let mut deep = vec![0x81u8; 64];
        deep.push(0);
        assert!(cbor_decode(&deep).is_err());
        // 长度字段超出输入
        assert!(cbor_decode(&[0x44, 1, 2]).is_err());
    }

    #[test]
    fn cose_key_parse_and_reject_bad_points() {
        let (_, cose) = soft_authenticator(3);
        let enc = cose.to_cose();
        let parsed = CoseEc2Key::from_cose(&enc).unwrap();
        assert_eq!(parsed, cose);
        // x/y 不在曲线上：改一个字节 → 拒绝
        let mut bad = cose.clone();
        bad.y[0] ^= 0x01;
        assert!(CoseEc2Key::from_cose(&bad.to_cose()).is_err());
        // 非 EC2 kty
        let m = Cbor::Map(vec![(Cbor::Int(1), Cbor::Int(3))]);
        assert_eq!(CoseEc2Key::from_cose(&cbor_to_vec(&m)).unwrap_err().code, Code::Unsupported);
        // 缺字段
        assert!(CoseEc2Key::from_cose(&cbor_to_vec(&Cbor::Map(vec![]))).is_err());
    }

    /// 构造一次完整的软件 authenticator 断言（返回 client_data_json, auth_data, signature）
    fn make_assertion(
        sk: &SigningKey,
        rp_id: &str,
        origin: &str,
        challenge: &[u8],
        sign_count: u32,
        flags: u8,
        prf_first: Option<&[u8]>,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let cd = serde_json::json!({
            "type": "webauthn.get",
            "challenge": crate::util::b64url_encode(challenge),
            "origin": origin,
            "crossOrigin": false,
        });
        let cd_bytes = serde_json::to_vec(&cd).unwrap();
        let mut ad = Vec::new();
        ad.extend_from_slice(&Sha256::digest(rp_id.as_bytes()));
        ad.push(flags);
        ad.extend_from_slice(&sign_count.to_be_bytes());
        let mut eff_flags = flags;
        if let Some(first) = prf_first {
            // 扩展：{ "prf": { "results": { "first": h'..' } } }
            let ext = Cbor::Map(vec![(
                Cbor::Text("prf".into()),
                Cbor::Map(vec![(
                    Cbor::Text("results".into()),
                    Cbor::Map(vec![(Cbor::Text("first".into()), Cbor::Bytes(first.to_vec()))]),
                )]),
            )]);
            eff_flags |= FLAG_ED;
            ad[32] = eff_flags;
            ad.extend_from_slice(&cbor_to_vec(&ext));
        }
        let mut signed = ad.clone();
        signed.extend_from_slice(&Sha256::digest(&cd_bytes));
        let sig: Signature = sk.sign(&signed);
        (cd_bytes, ad, sig.to_der().as_bytes().to_vec())
    }

    #[test]
    fn assertion_verify_ok_and_prf() {
        let (sk, cose) = soft_authenticator(5);
        let cose_bytes = cose.to_cose();
        let challenge = [0xABu8; 32];
        let prf_out = [0x42u8; 32];
        let (cd, ad, sig) = make_assertion(
            &sk,
            "lfem.local",
            "https://lfem.local",
            &challenge,
            7,
            FLAG_UP | FLAG_UV,
            Some(&prf_out),
        );
        let input = AssertionInput {
            rp_id: "lfem.local",
            origin: "https://lfem.local",
            expected_challenge: &challenge,
            credential_public_key: &cose_bytes,
            stored_sign_count: 5,
            require_user_verification: true,
            client_data_json: &cd,
            authenticator_data: &ad,
            signature: &sig,
        };
        let res = verify_assertion(&input).unwrap();
        assert_eq!(res.new_sign_count, 7);
        assert!(res.user_present && res.user_verified);
        let prf = res.prf.unwrap();
        assert_eq!(prf.first.as_deref(), Some(&prf_out[..]));
        // PRF → KEK 确定性
        let k1 = derive_kek_from_prf(prf.first.as_deref().unwrap()).unwrap();
        let k2 = derive_kek_from_prf(&prf_out).unwrap();
        assert_eq!(k1, k2);
        assert_ne!(k1, [0u8; 32]);
        assert_ne!(prf_salt("a"), prf_salt("b"));
        assert_eq!(prf_salt("a"), prf_salt("a"));
        // 派生出的 KEK 可直接解 Vault 的 raw 封套
        let mut vault = crate::vault::Vault::create(b"pw", crate::crypto::kdf::KdfSpec::profile("fast").unwrap()).unwrap();
        vault.add_kek_wrap("webauthn-prf", &k1).unwrap();
        let bytes = vault.to_json().unwrap().into_bytes();
        let mut v2 = crate::vault::Vault::from_bytes(&bytes).unwrap();
        v2.unlock_with_kek(&k1).unwrap();
        assert!(!v2.is_locked());
    }

    #[test]
    fn assertion_rejects_tampering_and_policy_violations() {
        let (sk, cose) = soft_authenticator(9);
        let cose_bytes = cose.to_cose();
        let challenge = [1u8; 32];
        let (cd, ad, sig) = make_assertion(&sk, "lfem.local", "https://lfem.local", &challenge, 10, FLAG_UP | FLAG_UV, None);
        let base = AssertionInput {
            rp_id: "lfem.local",
            origin: "https://lfem.local",
            expected_challenge: &challenge,
            credential_public_key: &cose_bytes,
            stored_sign_count: 9,
            require_user_verification: true,
            client_data_json: &cd,
            authenticator_data: &ad,
            signature: &sig,
        };
        verify_assertion(&base).unwrap();

        // 挑战不匹配
        let other_chal = [2u8; 32];
        let mut bad = base.clone();
        bad.expected_challenge = &other_chal;
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Auth);
        // origin 不匹配
        let mut bad = base.clone();
        bad.origin = "https://evil.example";
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Trust);
        // rpId 不匹配
        let mut bad = base.clone();
        bad.rp_id = "other.local";
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Trust);
        // 签名被篡改
        let mut bad_sig = sig.clone();
        *bad_sig.last_mut().unwrap() ^= 0x01;
        let mut bad = base.clone();
        bad.signature = &bad_sig;
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Auth);
        // clientDataJSON 被改（type 不对）→ 验签也必然失败
        let cd2 = String::from_utf8(cd.clone()).unwrap().replace("webauthn.get", "webauthn.create");
        let mut bad = base.clone();
        bad.client_data_json = cd2.as_bytes();
        assert!(verify_assertion(&bad).is_err());
        // signCount 回退/相等 → 克隆告警
        let mut bad = base.clone();
        bad.stored_sign_count = 10;
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Trust);
        let mut bad = base.clone();
        bad.stored_sign_count = 11;
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Trust);
        // 双方都是 0：计数器未启用，允许
        let (cd0, ad0, sig0) = make_assertion(&sk, "lfem.local", "https://lfem.local", &challenge, 0, FLAG_UP, None);
        let zero = AssertionInput {
            rp_id: "lfem.local",
            origin: "https://lfem.local",
            expected_challenge: &challenge,
            credential_public_key: &cose_bytes,
            stored_sign_count: 0,
            require_user_verification: false,
            client_data_json: &cd0,
            authenticator_data: &ad0,
            signature: &sig0,
        };
        assert!(verify_assertion(&zero).is_ok());
        // 要求 UV 但没有 UV 标志
        let mut bad = zero.clone();
        bad.require_user_verification = true;
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Auth);
        // 没有 UP 标志
        let (cd1, ad1, sig1) = make_assertion(&sk, "lfem.local", "https://lfem.local", &challenge, 1, FLAG_UV, None);
        let m = AssertionInput {
            rp_id: "lfem.local",
            origin: "https://lfem.local",
            expected_challenge: &challenge,
            credential_public_key: &cose_bytes,
            stored_sign_count: 0,
            require_user_verification: false,
            client_data_json: &cd1,
            authenticator_data: &ad1,
            signature: &sig1,
        };
        assert_eq!(verify_assertion(&m).unwrap_err().code, Code::Auth);
        // 用另一把钥匙的签名（公钥不匹配）
        let (sk2, _) = soft_authenticator(11);
        let (cdx, adx, sigx) = make_assertion(&sk2, "lfem.local", "https://lfem.local", &challenge, 11, FLAG_UP, None);
        let mut bad = base.clone();
        bad.client_data_json = &cdx;
        bad.authenticator_data = &adx;
        bad.signature = &sigx;
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Auth);
        // 挑战过短（调用方误用）
        let mut bad = base.clone();
        bad.expected_challenge = b"short";
        assert_eq!(verify_assertion(&bad).unwrap_err().code, Code::Usage);
    }

    #[test]
    fn auth_data_parse_attested_credential_and_extensions() {
        let (_, cose) = soft_authenticator(13);
        let cose_bytes = cose.to_cose();
        let mut ad = Vec::new();
        ad.extend_from_slice(&[0u8; 32]);
        ad.push(FLAG_UP | FLAG_AT);
        ad.extend_from_slice(&0u32.to_be_bytes());
        ad.extend_from_slice(&[0xAAu8; 16]); // aaguid
        ad.extend_from_slice(&4u16.to_be_bytes());
        ad.extend_from_slice(b"cred"); // credential id
        ad.extend_from_slice(&cose_bytes);
        let parsed = AuthData::parse(&ad).unwrap();
        assert_eq!(parsed.aaguid, Some([0xAAu8; 16]));
        assert_eq!(parsed.credential_id.as_deref(), Some(&b"cred"[..]));
        assert_eq!(parsed.credential_public_key.as_deref(), Some(&cose_bytes[..]));
        assert!(parsed.extensions.is_none());
        // 多一个字节但没声明 ED → 拒绝
        let mut extra = ad.clone();
        extra.push(0);
        assert!(AuthData::parse(&extra).is_err());
        // 过短
        assert!(AuthData::parse(&ad[..20]).is_err());
    }

    /// 构造一次注册的 authenticatorData（含 attestedCredentialData 与可选扩展）
    fn make_attestation(rp_id: &str, cose: &[u8], cred_id: &[u8], flags: u8, ext_cbor: Option<&[u8]>) -> Vec<u8> {
        let mut ad = Vec::new();
        ad.extend_from_slice(&Sha256::digest(rp_id.as_bytes()));
        ad.push(flags | FLAG_AT | if ext_cbor.is_some() { FLAG_ED } else { 0 });
        ad.extend_from_slice(&0u32.to_be_bytes());
        ad.extend_from_slice(&[0x11u8; 16]); // aaguid
        ad.extend_from_slice(&(cred_id.len() as u16).to_be_bytes());
        ad.extend_from_slice(cred_id);
        ad.extend_from_slice(cose);
        if let Some(e) = ext_cbor {
            ad.extend_from_slice(e);
        }
        ad
    }

    #[test]
    fn registration_verify_ok_and_prf_variants() {
        let (_, cose) = soft_authenticator(21);
        let cose_bytes = cose.to_cose();
        let cred_id = b"credential-id-0001";
        let prf_out = [0x5Au8; 32];

        // 标准形态：{"prf":{"results":{"first":h'..'}}}
        let ext = Cbor::Map(vec![(
            Cbor::Text("prf".into()),
            Cbor::Map(vec![(
                Cbor::Text("results".into()),
                Cbor::Map(vec![(Cbor::Text("first".into()), Cbor::Bytes(prf_out.to_vec()))]),
            )]),
        )]);
        let ad = make_attestation("lfem.local", &cose_bytes, cred_id, FLAG_UP | FLAG_UV, Some(&cbor_to_vec(&ext)));
        let r = verify_registration("lfem.local", &ad, true).unwrap();
        assert_eq!(r.credential_id, cred_id);
        assert_eq!(r.cose_public_key, cose_bytes);
        assert_eq!(r.key, cose);
        assert_eq!(r.aaguid, Some([0x11u8; 16]));
        assert!(r.user_present && r.user_verified);
        let prf = r.prf.unwrap();
        assert_eq!(prf.first.as_deref(), Some(&prf_out[..]));
        let kek = derive_kek_from_prf(prf.first.as_deref().unwrap()).unwrap();

        // 旧版 hmac-secret 形态：{"hmac-secret": h'..'} → first
        let ext_hmac = Cbor::Map(vec![(Cbor::Text("hmac-secret".into()), Cbor::Bytes(prf_out.to_vec()))]);
        let ad2 = make_attestation("lfem.local", &cose_bytes, cred_id, FLAG_UP | FLAG_UV, Some(&cbor_to_vec(&ext_hmac)));
        let r2 = verify_registration("lfem.local", &ad2, true).unwrap();
        let prf2 = r2.prf.expect("hmac-secret 应解析出 PRF").first.expect("应有 first");
        assert_eq!(&prf2[..], &prf_out[..]);
        // 两种形态派生出同一 KEK
        let kek2 = derive_kek_from_prf(&prf2).unwrap();
        assert_eq!(kek, kek2);

        // prf 对象里直接放 first（省略 results 层）
        let ext_flat = Cbor::Map(vec![(
            Cbor::Text("prf".into()),
            Cbor::Map(vec![(Cbor::Text("first".into()), Cbor::Bytes(prf_out.to_vec()))]),
        )]);
        let ad3 = make_attestation("lfem.local", &cose_bytes, cred_id, FLAG_UP | FLAG_UV, Some(&cbor_to_vec(&ext_flat)));
        assert_eq!(verify_registration("lfem.local", &ad3, true).unwrap().prf.unwrap().first.as_deref(), Some(&prf_out[..]));

        // 无扩展：注册成功但 prf = None（可作普通 WebAuthn 凭证，不能派生 KEK）
        let ad4 = make_attestation("lfem.local", &cose_bytes, cred_id, FLAG_UP | FLAG_UV, None);
        let r4 = verify_registration("lfem.local", &ad4, true).unwrap();
        assert!(r4.prf.is_none());

        // 拒绝：rpId 不匹配
        let bad = verify_registration("other.local", &ad, true).unwrap_err();
        assert_eq!(bad.code, Code::Trust);
        // 拒绝：要求 UV 但只有 UP
        let ad5 = make_attestation("lfem.local", &cose_bytes, cred_id, FLAG_UP, None);
        assert_eq!(verify_registration("lfem.local", &ad5, true).unwrap_err().code, Code::Auth);
        assert!(verify_registration("lfem.local", &ad5, false).is_ok());
        // 拒绝：没有 UP
        let ad6 = make_attestation("lfem.local", &cose_bytes, cred_id, FLAG_UV, None);
        assert_eq!(verify_registration("lfem.local", &ad6, false).unwrap_err().code, Code::Auth);
        // 拒绝：公钥不是 P-256（改坏 y 坐标）
        let mut bad_cose = cose.clone();
        bad_cose.y[0] ^= 0x01;
        let ad7 = make_attestation("lfem.local", &bad_cose.to_cose(), cred_id, FLAG_UP, None);
        assert!(verify_registration("lfem.local", &ad7, false).is_err());
        // 拒绝：没有 AT（普通断言数据当注册结果）
        let mut ad8 = Vec::new();
        ad8.extend_from_slice(&Sha256::digest(b"lfem.local"));
        ad8.push(FLAG_UP | FLAG_UV);
        ad8.extend_from_slice(&0u32.to_be_bytes());
        assert!(verify_registration("lfem.local", &ad8, true).is_err());
    }

    #[test]
    fn prf_json_shapes() {
        let out = vec![0x77u8; 32];
        let b64 = crate::util::b64url_encode(&out);
        // W3C 形态（clientDataJSON 里的 base64url）
        let v = serde_json::json!({"prf": {"results": {"first": b64}}});
        assert_eq!(parse_prf_json(&v).unwrap().first.unwrap(), out);
        // 包在顶层 clientExtensionResults 里
        let v = serde_json::json!({"clientExtensionResults": {"prf": {"results": {"first": b64, "second": b64}}}});
        let r = parse_prf_json(&v).unwrap();
        assert_eq!(r.first.unwrap(), out);
        assert_eq!(r.second.unwrap(), out);
        // 字节数组形态
        let arr: Vec<u8> = out.clone();
        let v = serde_json::json!({"prf": {"results": {"first": arr}}});
        assert_eq!(parse_prf_json(&v).unwrap().first.unwrap(), out);
        // 旧 hmac-secret 形态
        let v = serde_json::json!({"hmac-secret": b64});
        assert_eq!(parse_prf_json(&v).unwrap().first.unwrap(), out);
        // 无 PRF / 过短 / 非 JSON 形态 → None
        assert!(parse_prf_json(&serde_json::json!({"prf": {"enabled": true}})).is_none());
        assert!(parse_prf_json(&serde_json::json!({})).is_none());
        assert!(parse_prf_json(&serde_json::json!({"prf": {"results": {"first": "AAAA"}}})).is_none());
        assert!(parse_prf_json(&serde_json::json!({"prf": {"results": {"first": [1, 2, 3]}}})).is_none());
        assert!(parse_prf_json(&serde_json::json!({"prf": {"results": {"first": 42}}})).is_none());
        // L-11：非 32 字节（过短/过长）一律拒绝
        let short = crate::util::b64url_encode(&[0x77u8; 16]);
        let long = crate::util::b64url_encode(&[0x77u8; 33]);
        assert!(parse_prf_json(&serde_json::json!({"prf": {"results": {"first": short}}})).is_none());
        assert!(parse_prf_json(&serde_json::json!({"prf": {"results": {"first": long}}})).is_none());
        assert!(parse_prf_json(&serde_json::json!({"prf": {"results": {"first": vec![7u8; 33]}}})).is_none());
    }

    #[test]
    fn prf_output_length_strictly_checked() {
        // L-11：HKDF 输入与 CBOR/JSON 扩展输出均要求精确 32 字节
        for bad_len in [0usize, 16, 31, 33, 1024] {
            assert_eq!(derive_kek_from_prf(&vec![0x42u8; bad_len]).unwrap_err().code, Code::Key);
            let ext = Cbor::Map(vec![(
                Cbor::Text("prf".into()),
                Cbor::Map(vec![(
                    Cbor::Text("results".into()),
                    Cbor::Map(vec![(Cbor::Text("first".into()), Cbor::Bytes(vec![0x42u8; bad_len]))]),
                )]),
            )]);
            let ad = AuthData {
                rp_id_hash: [0u8; 32],
                flags: FLAG_ED,
                sign_count: 0,
                aaguid: None,
                credential_id: None,
                credential_public_key: None,
                extensions: Some(cbor_to_vec(&ext)),
            };
            assert_eq!(extract_prf(&ad).unwrap_err().code, Code::Format);
            let ext_legacy = Cbor::Map(vec![(Cbor::Text("hmac-secret".into()), Cbor::Bytes(vec![0x42u8; bad_len]))]);
            let ad2 = AuthData { extensions: Some(cbor_to_vec(&ext_legacy)), ..ad };
            assert_eq!(extract_prf(&ad2).unwrap_err().code, Code::Format);
        }
        assert!(derive_kek_from_prf(&[0x42u8; 32]).is_ok());
    }
}
