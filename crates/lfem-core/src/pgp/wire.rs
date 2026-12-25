//! OpenPGP 线格式：MPI、包头（新旧格式 + 部分长度流式读取）、S2K、哈希、签名包解析。

use crate::error::{AppError, Code, Result};
use rsa::BigUint;
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};
use std::io::{self, Read};

// ---------------------------------------------------------------------------
// 游标与 MPI
// ---------------------------------------------------------------------------

pub struct Cursor<'a> {
    d: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Cursor { d, pos: 0 }
    }
    pub fn pos(&self) -> usize {
        self.pos
    }
    pub fn remaining(&self) -> usize {
        self.d.len() - self.pos
    }
    pub fn rest(&self) -> &'a [u8] {
        &self.d[self.pos..]
    }
    pub fn read_u8(&mut self) -> Result<u8> {
        if self.remaining() < 1 {
            return Err(AppError::new(Code::Format, "OpenPGP 数据意外结束（u8）"));
        }
        let b = self.d[self.pos];
        self.pos += 1;
        Ok(b)
    }
    pub fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn read_u32(&mut self) -> Result<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn read_bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(AppError::new(Code::Format, format!("OpenPGP 数据意外结束（需要 {n} 字节）")));
        }
        let s = &self.d[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub fn read_vec(&mut self, n: usize) -> Result<Vec<u8>> {
        Ok(self.read_bytes(n)?.to_vec())
    }
    /// 读取 MPI 的数值字节（大端，去掉 bit 计数前缀）。bits=0 时返回空。
    pub fn read_mpi_bytes(&mut self) -> Result<Vec<u8>> {
        let bits = self.read_u16()? as usize;
        let len = bits.div_ceil(8);
        if len > 1 << 16 {
            return Err(AppError::new(Code::Format, format!("MPI 过大: {bits} bits")));
        }
        let bytes = self.read_bytes(len)?;
        Ok(bytes.to_vec())
    }
    pub fn read_mpi(&mut self) -> Result<BigUint> {
        Ok(BigUint::from_bytes_be(&self.read_mpi_bytes()?))
    }
}

pub fn write_mpi(out: &mut Vec<u8>, v: &BigUint) {
    let bytes = v.to_bytes_be();
    // BigUint 对 0 返回 [0]；OpenPGP 中 0 编码为 bits=0、无数据字节
    let bytes: &[u8] = if v.bits() == 0 { &[] } else { &bytes };
    let bits: u16 = if bytes.is_empty() {
        0
    } else {
        let first = bytes[0];
        ((bytes.len() - 1) * 8 + (8 - first.leading_zeros() as usize)) as u16
    };
    out.extend_from_slice(&bits.to_be_bytes());
    out.extend_from_slice(bytes);
}

pub fn mpi_bytes_to_biguint(bytes: &[u8]) -> BigUint {
    BigUint::from_bytes_be(bytes)
}

// ---------------------------------------------------------------------------
// 包长度与包体流式读取
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyLen {
    Fixed(u64),
    /// 部分长度：第一段长度；后续段在段边界再读长度头
    Partial(u64),
    /// 旧格式不定长：读到流末尾
    Indeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    pub tag: u8,
    pub len: BodyLen,
}

pub fn read_byte_opt<R: Read + ?Sized>(r: &mut R) -> io::Result<Option<u8>> {
    loop {
        let mut b = [0u8; 1];
        match r.read(&mut b) {
            Ok(0) => return Ok(None),
            Ok(_) => return Ok(Some(b[0])),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn need_byte<R: Read + ?Sized>(r: &mut R, what: &str) -> Result<u8> {
    match read_byte_opt(r)? {
        Some(b) => Ok(b),
        None => Err(AppError::new(Code::Format, format!("OpenPGP 包在读取{what}时意外结束"))),
    }
}

/// 解析新格式长度头中"首字节之后"的部分（首字节已读出）
pub fn parse_new_len<R: Read + ?Sized>(first: u8, r: &mut R) -> Result<BodyLen> {
    if first < 192 {
        Ok(BodyLen::Fixed(first as u64))
    } else if first < 224 {
        let b2 = need_byte(r, "两字节长度")? as u64;
        Ok(BodyLen::Fixed(((first as u64 - 192) << 8) + b2 + 192))
    } else if first == 255 {
        let b = [
            need_byte(r, "五字节长度")?,
            need_byte(r, "五字节长度")?,
            need_byte(r, "五字节长度")?,
            need_byte(r, "五字节长度")?,
        ];
        Ok(BodyLen::Fixed(u32::from_be_bytes(b) as u64))
    } else {
        Ok(BodyLen::Partial(1u64 << (first & 0x1F)))
    }
}

/// 读取下一个包的头。EOF 返回 `Ok(None)`。
pub fn read_packet_header<R: Read + ?Sized>(r: &mut R) -> Result<Option<PacketHeader>> {
    let b = match read_byte_opt(r)? {
        Some(b) => b,
        None => return Ok(None),
    };
    if b & 0x80 == 0 {
        return Err(AppError::new(Code::Format, format!("OpenPGP 包头最高位未置位: 0x{b:02x}")));
    }
    if b & 0x40 != 0 {
        // 新格式（11xxxxxx）：bit5..0 为 tag
        let tag = b & 0x3F;
        let l = need_byte(r, "新格式长度")?;
        let len = parse_new_len(l, r)?;
        Ok(Some(PacketHeader { tag, len }))
    } else {
        // 旧格式（10xxxxxx）：bit5..2 为 tag，bit1..0 为长度类型
        let tag = (b >> 2) & 0x0F;
        let lt = b & 0x03;
        let len = match lt {
            0 => BodyLen::Fixed(need_byte(r, "旧格式 1 字节长度")? as u64),
            1 => {
                let hi = need_byte(r, "旧格式 2 字节长度")? as u64;
                let lo = need_byte(r, "旧格式 2 字节长度")? as u64;
                BodyLen::Fixed((hi << 8) | lo)
            }
            2 => {
                let mut b4 = [0u8; 4];
                for x in b4.iter_mut() {
                    *x = need_byte(r, "旧格式 4 字节长度")?;
                }
                BodyLen::Fixed(u32::from_be_bytes(b4) as u64)
            }
            _ => BodyLen::Indeterminate,
        };
        Ok(Some(PacketHeader { tag, len }))
    }
}

/// 流式包体读取器：把 Fixed / Partial（多段）/ Indeterminate 统一成连续字节流。
pub struct BodyReader<'a, R: Read + ?Sized> {
    r: &'a mut R,
    cur_remaining: u64,
    partial: bool,
    done: bool,
}

impl<'a, R: Read + ?Sized> BodyReader<'a, R> {
    pub fn new(r: &'a mut R, len: BodyLen) -> Self {
        match len {
            BodyLen::Fixed(n) => BodyReader { r, cur_remaining: n, partial: false, done: false },
            BodyLen::Partial(n) => BodyReader { r, cur_remaining: n, partial: true, done: false },
            BodyLen::Indeterminate => BodyReader { r, cur_remaining: u64::MAX, partial: false, done: false },
        }
    }

    /// 是否已经读到包体末尾
    pub fn is_done(&self) -> bool {
        self.done
    }

    fn next_chunk_len(&mut self) -> io::Result<Option<(u64, bool)>> {
        let b = match read_byte_opt(self.r)? {
            Some(b) => b,
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "pgp: 部分长度包体缺少结束段")),
        };
        if b < 192 {
            Ok(Some((b as u64, false)))
        } else if b < 224 {
            let b2 = match read_byte_opt(self.r)? {
                Some(x) => x as u64,
                None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "pgp: 长度头截断")),
            };
            Ok(Some((((b as u64 - 192) << 8) + b2 + 192, false)))
        } else if b == 255 {
            let mut b4 = [0u8; 4];
            for x in b4.iter_mut() {
                *x = read_byte_opt(self.r)?
                    .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "pgp: 长度头截断"))?;
            }
            Ok(Some((u32::from_be_bytes(b4) as u64, false)))
        } else {
            Ok(Some((1u64 << (b & 0x1F), true)))
        }
    }
}

impl<R: Read + ?Sized> Read for BodyReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.cur_remaining == 0 {
            if !self.partial {
                self.done = true;
                return Ok(0);
            }
            // 当前部分段读完，读下一段长度头（可能仍是部分长度，也可能是结束段）
            match self.next_chunk_len()? {
                Some((len, is_partial)) => {
                    self.cur_remaining = len;
                    self.partial = is_partial;
                    if len == 0 && !is_partial {
                        self.done = true;
                        return Ok(0);
                    }
                }
                None => {
                    self.done = true;
                    return Ok(0);
                }
            }
        }
        let take = (buf.len() as u64).min(self.cur_remaining) as usize;
        let n = self.r.read(&mut buf[..take])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "pgp: 包体被截断"));
        }
        self.cur_remaining -= n as u64;
        Ok(n)
    }
}

/// 读取一个小包（固定长度、不超过 `max` 字节）
pub fn read_small_body<R: Read + ?Sized>(r: &mut R, len: BodyLen, max: usize) -> Result<Vec<u8>> {
    match len {
        BodyLen::Fixed(n) => {
            if n as usize > max {
                return Err(AppError::new(Code::Format, format!("OpenPGP 包体过大: {n} 字节（上限 {max}）")));
            }
            let mut v = vec![0u8; n as usize];
            r.read_exact(&mut v)?;
            Ok(v)
        }
        BodyLen::Partial(_) => Err(AppError::new(Code::Format, "该类型 OpenPGP 包不支持部分长度")),
        BodyLen::Indeterminate => Err(AppError::new(Code::Format, "该类型 OpenPGP 包不支持不定长")),
    }
}

/// 新格式长度编码（不含部分长度）
pub fn encode_len(len: u64, out: &mut Vec<u8>) {
    if len < 192 {
        out.push(len as u8);
    } else if len < 8384 {
        let v = len - 192;
        out.push(((v >> 8) + 192) as u8);
        out.push((v & 0xFF) as u8);
    } else {
        out.push(0xFF);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

/// 部分长度头字节：chunk 必须是 2 的幂且 ≤ 2^30
pub fn partial_octet(chunk: usize) -> Result<u8> {
    if chunk == 0 || !chunk.is_power_of_two() || chunk > (1 << 30) {
        return Err(AppError::new(Code::Internal, "部分长度块必须是 ≤1GiB 的 2 的幂"));
    }
    Ok(224 + chunk.trailing_zeros() as u8)
}

/// 编码一个完整的小包（新格式头）
pub fn encode_packet(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 6);
    out.push(0xC0 | (tag & 0x3F));
    encode_len(body.len() as u64, &mut out);
    out.extend_from_slice(body);
    out
}

// ---------------------------------------------------------------------------
// 哈希
// ---------------------------------------------------------------------------

pub enum PgpHasher {
    Sha1(Sha1),
    Sha224(Sha224),
    Sha256(Sha256),
    Sha384(Sha384),
    Sha512(Sha512),
}

impl PgpHasher {
    pub fn new(alg: u8) -> Result<Self> {
        match alg {
            2 => Ok(PgpHasher::Sha1(Sha1::new())),
            8 => Ok(PgpHasher::Sha256(Sha256::new())),
            9 => Ok(PgpHasher::Sha384(Sha384::new())),
            10 => Ok(PgpHasher::Sha512(Sha512::new())),
            11 => Ok(PgpHasher::Sha224(Sha224::new())),
            other => Err(AppError::new(Code::Unsupported, format!("不支持的 OpenPGP 哈希算法编号: {other}"))),
        }
    }
    pub fn alg_name(alg: u8) -> &'static str {
        match alg {
            2 => "SHA-1",
            8 => "SHA-256",
            9 => "SHA-384",
            10 => "SHA-512",
            11 => "SHA-224",
            _ => "?",
        }
    }
    pub fn output_len(alg: u8) -> Result<usize> {
        Ok(match alg {
            2 => 20,
            8 => 32,
            9 => 48,
            10 => 64,
            11 => 28,
            other => return Err(AppError::new(Code::Unsupported, format!("不支持的哈希算法编号: {other}"))),
        })
    }
    pub fn update(&mut self, data: &[u8]) {
        match self {
            PgpHasher::Sha1(h) => Digest::update(h, data),
            PgpHasher::Sha224(h) => Digest::update(h, data),
            PgpHasher::Sha256(h) => Digest::update(h, data),
            PgpHasher::Sha384(h) => Digest::update(h, data),
            PgpHasher::Sha512(h) => Digest::update(h, data),
        }
    }
    pub fn finalize(self) -> Vec<u8> {
        match self {
            PgpHasher::Sha1(h) => Digest::finalize(h).to_vec(),
            PgpHasher::Sha224(h) => Digest::finalize(h).to_vec(),
            PgpHasher::Sha256(h) => Digest::finalize(h).to_vec(),
            PgpHasher::Sha384(h) => Digest::finalize(h).to_vec(),
            PgpHasher::Sha512(h) => Digest::finalize(h).to_vec(),
        }
    }
}

pub fn hash_digest(alg: u8, data: &[u8]) -> Result<Vec<u8>> {
    let mut h = PgpHasher::new(alg)?;
    h.update(data);
    Ok(h.finalize())
}

// ---------------------------------------------------------------------------
// S2K（RFC 4880 §3.7）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S2k {
    pub mode: u8,
    pub hash_alg: u8,
    pub salt: Option<[u8; 8]>,
    pub count: Option<u8>,
}

impl S2k {
    pub fn parse(c: &mut Cursor) -> Result<Self> {
        let mode = c.read_u8()?;
        let hash_alg = c.read_u8()?;
        PgpHasher::output_len(hash_alg)?;
        match mode {
            0 => Ok(S2k { mode, hash_alg, salt: None, count: None }),
            1 | 3 => {
                let s = c.read_bytes(8)?;
                let mut salt = [0u8; 8];
                salt.copy_from_slice(s);
                let count = if mode == 3 { Some(c.read_u8()?) } else { None };
                Ok(S2k { mode, hash_alg, salt: Some(salt), count })
            }
            other => Err(AppError::new(Code::Unsupported, format!("不支持的 S2K 类型: {other}"))),
        }
    }

    pub fn iterated_salted(hash_alg: u8, salt: [u8; 8], coded_count: u8) -> Self {
        S2k { mode: 3, hash_alg, salt: Some(salt), count: Some(coded_count) }
    }

    pub fn encoded(&self) -> Vec<u8> {
        let mut v = vec![self.mode, self.hash_alg];
        if let Some(s) = &self.salt {
            v.extend_from_slice(s);
        }
        if let Some(c) = self.count {
            v.push(c);
        }
        v
    }

    pub fn encoded_len(&self) -> usize {
        self.encoded().len()
    }

    /// 迭代计数：count = (16 + (c & 15)) << ((c >> 4) + 6)
    pub fn octets(&self) -> usize {
        match self.count {
            Some(c) => (16usize + (c as usize & 15)) << ((c as usize >> 4) + 6),
            None => 0,
        }
    }

    /// 派生 `key_len` 字节密钥（多哈希上下文用 0,1,2… 个前导零字节区分）
    pub fn derive(&self, passphrase: &[u8], key_len: usize) -> Result<Vec<u8>> {
        let mut unit: Vec<u8> = Vec::new();
        if let Some(s) = &self.salt {
            unit.extend_from_slice(s);
        }
        unit.extend_from_slice(passphrase);
        let total = if self.mode == 3 { self.octets().max(unit.len()) } else { unit.len() };
        let mut out = Vec::with_capacity(key_len + 64);
        let mut i = 0usize;
        while out.len() < key_len {
            if i > 64 {
                return Err(AppError::new(Code::Internal, "S2K 派生异常"));
            }
            let mut h = PgpHasher::new(self.hash_alg)?;
            for _ in 0..i {
                h.update(&[0u8]);
            }
            if self.mode == 3 {
                let mut left = total;
                while left > 0 {
                    let take = left.min(unit.len());
                    h.update(&unit[..take]);
                    left -= take;
                }
            } else if !unit.is_empty() {
                h.update(&unit);
            }
            out.extend_from_slice(&h.finalize());
            i += 1;
        }
        out.truncate(key_len);
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// 签名子包与签名包（v4）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Subpacket {
    pub typ: u8,
    pub critical: bool,
    pub data: Vec<u8>,
}

pub fn parse_subpackets(data: &[u8]) -> Result<Vec<Subpacket>> {
    let mut c = Cursor::new(data);
    let mut out = Vec::new();
    if out.len() > 1024 {
        return Err(AppError::new(Code::Format, "子包数量过多"));
    }
    while c.remaining() > 0 {
        let first = c.read_u8()?;
        let len: usize = if first < 192 {
            first as usize
        } else if first < 255 {
            let b2 = c.read_u8()? as usize;
            ((first as usize - 192) << 8) + b2 + 192
        } else {
            c.read_u32()? as usize
        };
        if len == 0 || len > c.remaining() {
            return Err(AppError::new(Code::Format, "签名子包长度非法"));
        }
        let tb = c.read_u8()?;
        let typ = tb & 0x7F;
        let critical = tb & 0x80 != 0;
        let body = c.read_vec(len - 1)?;
        out.push(Subpacket { typ, critical, data: body });
        if out.len() > 1024 {
            return Err(AppError::new(Code::Format, "签名子包数量过多"));
        }
    }
    Ok(out)
}

pub fn encode_subpacket(out: &mut Vec<u8>, typ: u8, data: &[u8]) {
    encode_len(1 + data.len() as u64, out);
    out.push(typ & 0x7F);
    out.extend_from_slice(data);
}

#[derive(Debug, Clone)]
pub struct Signature {
    pub version: u8,
    pub sig_type: u8,
    pub pk_alg: u8,
    pub hash_alg: u8,
    pub hashed: Vec<Subpacket>,
    pub unhashed: Vec<Subpacket>,
    pub left16: [u8; 2],
    pub sig_mpi: Vec<u8>,
    pub raw: Vec<u8>,
    /// 被哈希的签名数据长度（version 到 hashed subpackets 末尾）
    pub hashed_end: usize,
}

impl Signature {
    pub fn parse(body: &[u8]) -> Result<Signature> {
        let mut c = Cursor::new(body);
        let version = c.read_u8()?;
        if version != 4 {
            return Err(AppError::new(Code::Unsupported, format!("不支持的 OpenPGP 签名版本: {version}（仅支持 v4）")));
        }
        let sig_type = c.read_u8()?;
        let pk_alg = c.read_u8()?;
        let hash_alg = c.read_u8()?;
        let hashed_len = c.read_u16()? as usize;
        let hashed_raw = c.read_bytes(hashed_len)?;
        let hashed = parse_subpackets(hashed_raw)?;
        let unhashed_len = c.read_u16()? as usize;
        let unhashed_raw = c.read_bytes(unhashed_len)?;
        let unhashed = parse_subpackets(unhashed_raw)?;
        let left = c.read_bytes(2)?;
        let sig_mpi = c.read_mpi_bytes()?;
        let hashed_end = 6 + hashed_len;
        Ok(Signature {
            version,
            sig_type,
            pk_alg,
            hash_alg,
            hashed,
            unhashed,
            left16: [left[0], left[1]],
            sig_mpi,
            raw: body.to_vec(),
            hashed_end,
        })
    }

    /// 进入哈希的签名头（version..hashed subpackets）
    pub fn header_bytes(&self) -> &[u8] {
        &self.raw[..self.hashed_end]
    }

    fn find(&self, typ: u8) -> Option<&Subpacket> {
        // 规范建议冲突时取最后一个；先查 hashed 再查 unhashed（unhashed 不可信，仅用于 issuer 提示）
        self.hashed.iter().rev().find(|s| s.typ == typ).or_else(|| self.unhashed.iter().rev().find(|s| s.typ == typ))
    }

    pub fn creation(&self) -> Option<u32> {
        self.find(2).and_then(|s| s.data.get(..4)).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn sig_expiration(&self) -> Option<u32> {
        self.find(3).and_then(|s| s.data.get(..4)).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn key_expiration(&self) -> Option<u32> {
        self.find(9).and_then(|s| s.data.get(..4)).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn key_flags(&self) -> Option<u8> {
        self.hashed.iter().rev().find(|s| s.typ == 27).and_then(|s| s.data.first().copied())
    }
    pub fn primary_uid(&self) -> bool {
        self.hashed.iter().rev().any(|s| s.typ == 25 && s.data.first().copied().unwrap_or(0) != 0)
    }
    pub fn issuer_key_id(&self) -> Option<[u8; 8]> {
        let s = self.find(16)?;
        if s.data.len() < 8 {
            return None;
        }
        let mut id = [0u8; 8];
        id.copy_from_slice(&s.data[..8]);
        Some(id)
    }
    /// 签发者指纹（子包 33：1 字节版本 + 指纹）；返回 (version, fp)
    pub fn issuer_fingerprint(&self) -> Option<(u8, Vec<u8>)> {
        let s = self.find(33)?;
        if s.data.len() < 2 {
            return None;
        }
        Some((s.data[0], s.data[1..].to_vec()))
    }
}

/// v4 签名尾部：0x04 0xFF || u32be(签名头长度)
pub fn v4_trailer(hashed_len: u32) -> [u8; 6] {
    let mut t = [0u8; 6];
    t[0] = 0x04;
    t[1] = 0xFF;
    t[2..].copy_from_slice(&hashed_len.to_be_bytes());
    t
}

/// 密钥包进入哈希的前缀：0x99 || u16be(len) || 包体
pub fn key_hash_prefix(body: &[u8]) -> Result<Vec<u8>> {
    if body.len() > 0xFFFF {
        return Err(AppError::new(Code::Format, "v4 公钥包体超过 65535 字节"));
    }
    let mut v = Vec::with_capacity(body.len() + 3);
    v.push(0x99);
    v.extend_from_slice(&(body.len() as u16).to_be_bytes());
    v.extend_from_slice(body);
    Ok(v)
}

/// User ID 进入哈希的前缀：0xB4 || u32be(len) || uid
pub fn uid_hash_prefix(uid: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(uid.len() + 5);
    v.push(0xB4);
    v.extend_from_slice(&(uid.len() as u32).to_be_bytes());
    v.extend_from_slice(uid);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpi_roundtrip() {
        for hexv in ["", "01", "ff", "0100", "deadbeefcafe"] {
            let bytes = hex::decode(hexv).unwrap();
            let v = BigUint::from_bytes_be(&bytes);
            let mut out = Vec::new();
            write_mpi(&mut out, &v);
            let mut c = Cursor::new(&out);
            let got = c.read_mpi().unwrap();
            assert_eq!(got, v, "hex={hexv}");
            assert_eq!(c.remaining(), 0);
        }
        let mut out = Vec::new();
        write_mpi(&mut out, &BigUint::from(0u32));
        assert_eq!(out, vec![0, 0]);
    }

    #[test]
    fn packet_header_roundtrip_and_partial_body() {
        // 小包
        let p = encode_packet(6, &[1, 2, 3, 4, 5]);
        let mut c = &p[..];
        let h = read_packet_header(&mut c).unwrap().unwrap();
        assert_eq!(h.tag, 6);
        assert_eq!(read_small_body(&mut c, h.len, 100).unwrap(), vec![1, 2, 3, 4, 5]);
        // 两字节长度
        let body: Vec<u8> = (0..300u32).map(|i| i as u8).collect();
        let p = encode_packet(11, &body);
        let mut c = &p[..];
        let h = read_packet_header(&mut c).unwrap().unwrap();
        assert_eq!(h.len, BodyLen::Fixed(300));
        assert_eq!(read_small_body(&mut c, h.len, 1000).unwrap(), body);
        // 部分长度：段 4+4+3
        let mut p = vec![0xC0 | 11, partial_octet(4).unwrap()];
        p.extend_from_slice(b"abcd");
        p.push(partial_octet(4).unwrap());
        p.extend_from_slice(b"efgh");
        p.push(3);
        p.extend_from_slice(b"ijk");
        let mut c = &p[..];
        let h = read_packet_header(&mut c).unwrap().unwrap();
        assert_eq!(h.len, BodyLen::Partial(4));
        let mut br = BodyReader::new(&mut c, h.len);
        let mut out = Vec::new();
        br.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcdefghijk");
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn s2k_known_vectors() {
        // 简单 S2K：SHA-256("password")
        let s = S2k { mode: 0, hash_alg: 8, salt: None, count: None };
        let k = s.derive(b"password", 32).unwrap();
        assert_eq!(hex::encode(&k), hex::encode(hash_digest(8, b"password").unwrap()));
        // 迭代计数公式
        let s = S2k::iterated_salted(8, [0u8; 8], 0x60);
        assert_eq!(s.octets(), (16 + 0) << (6 + 6));
        // RFC 4880 无官方向量；用 gpg 互操作测试兜底（tests/pgp_gpg.rs）
        let s = S2k::iterated_salted(2, *b"saltsalt", 0x10);
        let k1 = s.derive(b"pw", 16).unwrap();
        let k2 = s.derive(b"pw", 16).unwrap();
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), 16);
    }

    #[test]
    fn subpacket_and_signature_parse() {
        let mut hashed = Vec::new();
        encode_subpacket(&mut hashed, 2, &1_700_000_000u32.to_be_bytes());
        encode_subpacket(&mut hashed, 27, &[0x0F]);
        let mut body = vec![4, 0x13, 1, 8];
        body.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
        body.extend_from_slice(&hashed);
        body.extend_from_slice(&0u16.to_be_bytes());
        body.extend_from_slice(&[0xAA, 0xBB]);
        write_mpi(&mut body, &BigUint::from(12345u32));
        let sig = Signature::parse(&body).unwrap();
        assert_eq!(sig.sig_type, 0x13);
        assert_eq!(sig.key_flags(), Some(0x0F));
        assert_eq!(sig.creation(), Some(1_700_000_000));
        assert_eq!(sig.hashed_end, 6 + hashed.len());
        assert_eq!(sig.header_bytes(), &body[..6 + hashed.len()]);
        assert_eq!(sig.sig_mpi, vec![0x30, 0x39]);
    }
}
