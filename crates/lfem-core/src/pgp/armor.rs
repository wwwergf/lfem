//! ASCII Armor（RFC 4880 §6）：CRC-24、编码/解码、流式编码器与流式解码器。
//! 流式版本让大文件 OpenPGP 消息也能以 Armor 形式传输而不必整份进内存。

use crate::error::{AppError, Code, Result};
use crate::util::ct_eq;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use std::io::{BufRead, Read, Write};

/// L-08：Armor 单行与整块 base64 总量上限，阻断恶意 armor 输入的内存放大。
/// RFC 4880 建议 64~76 列，1024 已留足兼容余量；16 MiB base64 ≈ 12 MiB 二进制，
/// 远大于密钥/签名/证书场景所需。
pub const MAX_ARMOR_LINE_BYTES: usize = 1024;
pub const MAX_ARMOR_B64_CHARS: usize = 16 << 20;

/// RFC 4880 §6.1 CRC-24：init 0xB704CE，poly 0x1864CFB
pub fn crc24(data: &[u8]) -> u32 {
    let mut crc: u32 = 0x00B7_04CE;
    for &b in data {
        crc ^= (b as u32) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x0100_0000 != 0 {
                crc ^= 0x0186_4CFB;
            }
        }
    }
    crc & 0x00FF_FFFF
}

fn crc24_b64(crc: u32) -> String {
    let bytes = [(crc >> 16) as u8, (crc >> 8) as u8, crc as u8];
    B64.encode(bytes)
}

pub fn is_armored(input: &[u8]) -> bool {
    let head = &input[..input.len().min(64)];
    if let Ok(s) = std::str::from_utf8(head) {
        let t = s.trim_start();
        t.starts_with("-----BEGIN PGP ")
    } else {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmorBlock {
    pub kind: String,
    pub headers: Vec<(String, String)>,
    pub data: Vec<u8>,
}

/// 整块编码（小数据：公钥/私钥/签名）
pub fn armor_encode(kind: &str, data: &[u8]) -> String {
    armor_encode_with_headers(kind, &[], data)
}

pub fn armor_encode_with_headers(kind: &str, headers: &[(&str, &str)], data: &[u8]) -> String {
    let mut s = String::new();
    s.push_str(&format!("-----BEGIN {kind}-----\n"));
    for (k, v) in headers {
        s.push_str(&format!("{k}: {v}\n"));
    }
    s.push('\n');
    let b64 = B64.encode(data);
    for line in b64.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(line).expect("base64 is ascii"));
        s.push('\n');
    }
    s.push('=');
    s.push_str(&crc24_b64(crc24(data)));
    s.push('\n');
    s.push_str(&format!("-----END {kind}-----\n"));
    s
}

/// 解码整块 armor 文本（忽略前后其他文本，如邮件正文包裹的签名）
pub fn armor_decode(text: &str) -> Result<ArmorBlock> {
    let mut kind: Option<String> = None;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut b64 = String::new();
    let mut crc_decl: Option<u32> = None;
    let mut in_body = false;
    let mut header_phase = false;
    for raw in text.lines() {
        if raw.len() > MAX_ARMOR_LINE_BYTES {
            return Err(AppError::new(Code::Size, "Armor 单行过长"));
        }
        let line = raw.trim();
        if kind.is_none() {
            if let Some(rest) = line.strip_prefix("-----BEGIN ") {
                if let Some(k) = rest.strip_suffix("-----") {
                    kind = Some(k.to_string());
                    header_phase = true;
                }
            }
            continue;
        }
        if header_phase {
            if line.is_empty() {
                header_phase = false;
                in_body = true;
                continue;
            }
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
            continue;
        }
        if !in_body {
            continue;
        }
        if let Some(rest) = line.strip_prefix("-----END ") {
            let end_kind = rest.strip_suffix("-----").unwrap_or("");
            let k = kind.clone().unwrap_or_default();
            if end_kind != k {
                return Err(AppError::new(Code::Format, format!("Armor 起止标记不一致: {k} / {end_kind}")));
            }
            let data = decode_b64_clean(&b64)?;
            if let Some(decl) = crc_decl {
                let calc = crc24(&data);
                let decl_bytes = [(decl >> 16) as u8, (decl >> 8) as u8, decl as u8];
                let calc_bytes = [(calc >> 16) as u8, (calc >> 8) as u8, calc as u8];
                if !ct_eq(&decl_bytes, &calc_bytes) {
                    return Err(AppError::new(Code::Format, "Armor CRC-24 校验失败"));
                }
            }
            return Ok(ArmorBlock { kind: k, headers, data });
        }
        if let Some(rest) = line.strip_prefix('=') {
            let raw = B64
                .decode(rest.as_bytes())
                .map_err(|_| AppError::new(Code::Format, "Armor CRC 行不是合法 base64"))?;
            if raw.len() != 3 {
                return Err(AppError::new(Code::Format, "Armor CRC 长度非法"));
            }
            crc_decl = Some(((raw[0] as u32) << 16) | ((raw[1] as u32) << 8) | raw[2] as u32);
            continue;
        }
        if b64.len().saturating_add(line.len()) > MAX_ARMOR_B64_CHARS {
            return Err(AppError::new(Code::Size, "Armor 数据总量超过上限"));
        }
        b64.push_str(line);
    }
    Err(AppError::new(Code::Format, "未找到完整的 Armor 块（缺少 END 行）"))
}

fn decode_b64_clean(b64: &str) -> Result<Vec<u8>> {
    B64.decode(b64.as_bytes()).map_err(|e| AppError::new(Code::Format, format!("Armor base64 解码失败: {e}")))
}

/// 输入可能是 armor 文本也可能是裸二进制包：统一取出 `(kind, data)`。
pub fn dearmor_or_raw(input: &[u8]) -> Result<(Option<String>, Vec<u8>)> {
    if is_armored(input) {
        let text = std::str::from_utf8(input)
            .map_err(|_| AppError::new(Code::Format, "Armor 文本不是合法 UTF-8"))?;
        let blk = armor_decode(text)?;
        Ok((Some(blk.kind), blk.data))
    } else {
        Ok((None, input.to_vec()))
    }
}

// ---------------------------------------------------------------------------
// 流式 Armor 编码器
// ---------------------------------------------------------------------------

/// 把任意字节流写成 armor 块：64 列换行，边写边算 CRC-24，结束补 `=XXXX` 与 END 行。
pub struct ArmorEncoder<W: Write> {
    w: W,
    kind: String,
    line: String,
    crc: u32,
    pending: [u8; 3],
    pending_len: usize,
    finished: bool,
}

impl<W: Write> ArmorEncoder<W> {
    pub fn new(mut w: W, kind: &str) -> Result<Self> {
        writeln!(w, "-----BEGIN {kind}-----")?;
        writeln!(w)?; // armor 头（可空）与数据之间的空行
        Ok(ArmorEncoder {
            w,
            kind: kind.to_string(),
            line: String::with_capacity(64),
            crc: 0x00B7_04CE,
            pending: [0; 3],
            pending_len: 0,
            finished: false,
        })
    }

    fn update_crc(&mut self, data: &[u8]) {
        for &b in data {
            self.crc ^= (b as u32) << 16;
            for _ in 0..8 {
                self.crc <<= 1;
                if self.crc & 0x0100_0000 != 0 {
                    self.crc ^= 0x0186_4CFB;
                }
            }
            self.crc &= 0x00FF_FFFF;
        }
    }

    fn push_b64(&mut self, b64: &str) -> Result<()> {
        let mut rest = b64;
        while !rest.is_empty() {
            let room = 64 - self.line.len();
            let take = room.min(rest.len());
            self.line.push_str(&rest[..take]);
            rest = &rest[take..];
            if self.line.len() == 64 {
                self.w.write_all(self.line.as_bytes())?;
                self.w.write_all(b"\n")?;
                self.line.clear();
            }
        }
        Ok(())
    }

    /// 追加明文数据
    pub fn write_data(&mut self, mut data: &[u8]) -> Result<()> {
        self.update_crc(data);
        // 先把上次残留的 1~2 字节补齐成 3 字节组
        if self.pending_len > 0 && !data.is_empty() {
            let need = 3 - self.pending_len;
            let take = need.min(data.len());
            self.pending[self.pending_len..self.pending_len + take].copy_from_slice(&data[..take]);
            self.pending_len += take;
            data = &data[take..];
            if self.pending_len == 3 {
                let p = self.pending;
                let enc = B64.encode(p);
                self.push_b64(&enc)?;
                self.pending_len = 0;
            }
        }
        let full = data.len() / 3 * 3;
        if full > 0 {
            let enc = B64.encode(&data[..full]);
            self.push_b64(&enc)?;
        }
        let rem = &data[full..];
        if !rem.is_empty() {
            self.pending[..rem.len()].copy_from_slice(rem);
            self.pending_len = rem.len();
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<W> {
        if self.finished {
            return Ok(self.w);
        }
        self.finished = true;
        if self.pending_len > 0 {
            let p = &self.pending[..self.pending_len];
            let enc = B64.encode(p);
            self.push_b64(&enc)?;
            self.pending_len = 0;
        }
        if !self.line.is_empty() {
            self.w.write_all(self.line.as_bytes())?;
            self.w.write_all(b"\n")?;
            self.line.clear();
        }
        let crc = self.crc & 0x00FF_FFFF;
        writeln!(self.w, "={}", crc24_b64(crc))?;
        writeln!(self.w, "-----END {}-----", self.kind)?;
        self.w.flush()?;
        Ok(self.w)
    }
}

impl<W: Write> Write for ArmorEncoder<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_data(buf)
            .map(|_| buf.len())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.w.flush()
    }
}

// ---------------------------------------------------------------------------
// 流式 Armor 解码器
// ---------------------------------------------------------------------------

/// 从 `BufRead` 流式解码 armor 数据；`Read` 产出解码后的二进制字节。
/// 结束时校验 CRC-24 与 END 标记；CRC 不符会在最后一次 read 返回错误。
pub struct ArmorReader<R: BufRead> {
    inner: R,
    kind: String,
    headers: Vec<(String, String)>,
    b64buf: String,
    out: Vec<u8>,
    out_pos: usize,
    crc: u32,
    crc_decl: Option<u32>,
    eof: bool,
    line_no: usize,
}

fn trim_line_end(s: &str) -> &str {
    s.trim_end_matches(['\r', '\n'])
}

/// 单行限长读取：最多读取 `max` 字节行内容；超长直接返回 `Code::Size`，
/// 不再继续吞入后续字节（避免 GB 级单行导致的内存放大）。
/// `Ok(None)` 表示 EOF。
fn read_line_bounded<R: BufRead>(inner: &mut R, max: usize) -> Result<Option<String>> {
    let mut raw = Vec::new();
    let n = (&mut *inner).take((max + 1) as u64).read_until(b'\n', &mut raw)?;
    if n == 0 {
        return Ok(None);
    }
    if !raw.ends_with(b"\n") && raw.len() > max {
        return Err(AppError::new(Code::Size, "Armor 单行过长"));
    }
    let s = String::from_utf8(raw).map_err(|_| AppError::new(Code::Format, "Armor 文本不是合法 UTF-8"))?;
    Ok(Some(s))
}

impl<R: BufRead> ArmorReader<R> {
    pub fn new(mut inner: R) -> Result<Self> {
        let mut headers = Vec::new();
        let mut n = 0usize;
        // 1) 找到 BEGIN 行（允许前面有邮件正文之类的文本）
        let kind = loop {
            let Some(line) = read_line_bounded(&mut inner, MAX_ARMOR_LINE_BYTES)? else {
                return Err(AppError::new(Code::Format, "未找到 Armor BEGIN 行"));
            };
            n += 1;
            if n > 4096 {
                return Err(AppError::new(Code::Format, "Armor BEGIN 行之前文本过长"));
            }
            let t = trim_line_end(&line).trim();
            if let Some(rest) = t.strip_prefix("-----BEGIN ") {
                if let Some(k) = rest.strip_suffix("-----") {
                    break k.to_string();
                }
            }
        };
        // 2) 读取 armor 头部直到空行
        let mut hdr_lines = 0usize;
        loop {
            let Some(line) = read_line_bounded(&mut inner, MAX_ARMOR_LINE_BYTES)? else {
                return Err(AppError::new(Code::Format, "Armor 头部之后缺少空行"));
            };
            hdr_lines += 1;
            if hdr_lines > 128 {
                return Err(AppError::new(Code::Format, "Armor 头部行数过多"));
            }
            let t = trim_line_end(&line).trim();
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            } else {
                return Err(AppError::new(Code::Format, "Armor 头部行格式非法"));
            }
        }
        Ok(ArmorReader {
            inner,
            kind,
            headers,
            b64buf: String::new(),
            out: Vec::new(),
            out_pos: 0,
            crc: 0x00B7_04CE,
            crc_decl: None,
            eof: false,
            line_no: n + hdr_lines,
        })
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    fn update_crc(&mut self, data: &[u8]) {
        for &b in data {
            self.crc ^= (b as u32) << 16;
            for _ in 0..8 {
                self.crc <<= 1;
                if self.crc & 0x0100_0000 != 0 {
                    self.crc ^= 0x0186_4CFB;
                }
            }
            self.crc &= 0x00FF_FFFF;
        }
    }

    /// 处理一行（已去空白）；可能向 `out` 追加解码数据
    fn feed_line(&mut self, line: &str) -> Result<()> {
        if line.is_empty() {
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix("-----END ") {
            let end_kind = rest.strip_suffix("-----").unwrap_or("");
            if end_kind != self.kind {
                return Err(AppError::new(Code::Format, format!("Armor END 标记不匹配: {}", self.kind)));
            }
            if !self.b64buf.is_empty() {
                return Err(AppError::new(Code::Format, "Armor 数据长度不是 4 的倍数"));
            }
            if let Some(decl) = self.crc_decl {
                if decl != self.crc & 0x00FF_FFFF {
                    return Err(AppError::new(Code::Format, "Armor CRC-24 校验失败"));
                }
            }
            self.eof = true;
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix('=') {
            let raw = B64
                .decode(rest.as_bytes())
                .map_err(|_| AppError::new(Code::Format, "Armor CRC 行不是合法 base64"))?;
            if raw.len() != 3 {
                return Err(AppError::new(Code::Format, "Armor CRC 长度非法"));
            }
            self.crc_decl = Some(((raw[0] as u32) << 16) | ((raw[1] as u32) << 8) | raw[2] as u32);
            return Ok(());
        }
        if self.crc_decl.is_some() {
            return Err(AppError::new(Code::Format, "Armor CRC 行之后出现多余数据"));
        }
        // 数据行只允许 ASCII（base64 字母表）。既是对畸形输入的正确拒绝，也保证下面按
        // 4 字节分组 drain 时字节索引一定落在字符边界上（fuzz 曾在此处对多字节 UTF-8 panic）。
        if !line.is_ascii() {
            return Err(AppError::new(Code::Format, "Armor 数据行包含非 ASCII 字符"));
        }
        self.b64buf.push_str(line);
        let groups = self.b64buf.len() / 4;
        if groups == 0 {
            return Ok(());
        }
        let take = groups * 4;
        debug_assert!(self.b64buf.is_char_boundary(take));
        let chunk: String = self.b64buf.drain(..take).collect();
        let decoded = B64
            .decode(chunk.as_bytes())
            .map_err(|e| AppError::new(Code::Format, format!("Armor base64 解码失败: {e}")))?;
        self.update_crc(&decoded);
        self.out.extend_from_slice(&decoded);
        Ok(())
    }

    fn fill(&mut self) -> Result<()> {
        while self.out_pos >= self.out.len() {
            self.out.clear();
            self.out_pos = 0;
            if self.eof {
                return Ok(());
            }
            let Some(line) = read_line_bounded(&mut self.inner, MAX_ARMOR_LINE_BYTES)? else {
                return Err(AppError::new(Code::Format, "Armor 数据在 END 行之前结束"));
            };
            self.line_no += 1;
            let t = trim_line_end(&line).trim().to_string();
            let prev = self.out.len();
            self.feed_line(&t)?;
            if self.out.len() == prev && self.eof {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl<R: BufRead> Read for ArmorReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.out_pos >= self.out.len() {
            self.fill().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
        }
        if self.out_pos >= self.out.len() {
            return Ok(0);
        }
        let avail = self.out.len() - self.out_pos;
        let take = avail.min(buf.len());
        buf[..take].copy_from_slice(&self.out[self.out_pos..self.out_pos + take]);
        self.out_pos += take;
        Ok(take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn crc24_rfc_vector() {
        // RFC 4880 §6.1 示例：空数据的 CRC-24 为 0xB704CE
        assert_eq!(crc24(&[]), 0xB704CE);
    }

    #[test]
    fn armor_roundtrip_and_crc_detect() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 37 % 256) as u8).collect();
        let s = armor_encode("PGP MESSAGE", &data);
        assert!(s.starts_with("-----BEGIN PGP MESSAGE-----\n\n"));
        let blk = armor_decode(&s).unwrap();
        assert_eq!(blk.kind, "PGP MESSAGE");
        assert_eq!(blk.data, data);
        // 篡改一个 base64 字符 → CRC 失败（除非恰好改到换行）
        let mut bad = s.clone();
        let pos = bad.find("\n\n").unwrap() + 2;
        let ch = bad.as_bytes()[pos];
        let repl = if ch == b'A' { 'B' } else { 'A' };
        bad.replace_range(pos..pos + 1, &repl.to_string());
        assert_eq!(armor_decode(&bad).unwrap_err().code, Code::Format);
    }

    #[test]
    fn streaming_armor_encoder_matches_block_encoder() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 11 % 256) as u8).collect();
        // 整块编码器不带空行头时格式相同：手工比较数据解码结果与 CRC
        let mut enc = ArmorEncoder::new(Vec::new(), "PGP MESSAGE").unwrap();
        for chunk in data.chunks(7) {
            enc.write_data(chunk).unwrap();
        }
        let out = enc.finish().unwrap();
        let text = String::from_utf8(out).unwrap();
        let blk = armor_decode(&text).unwrap();
        assert_eq!(blk.data, data);
        // 行宽不超过 64
        for line in text.lines() {
            assert!(line.len() <= 64 || line.starts_with("-----") || line.starts_with('='));
        }
    }

    #[test]
    fn streaming_armor_reader_decodes_and_verifies() {
        let data: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        let text = armor_encode("PGP MESSAGE", &data);
        let mut r = ArmorReader::new(Cursor::new(text.as_bytes())).unwrap();
        assert_eq!(r.kind(), "PGP MESSAGE");
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);

        // 篡改：把数据区某个字符改掉 → 读取到尾时 CRC 报错
        let mut bad = text.clone();
        let pos = bad.find("\n\n").unwrap() + 2;
        let ch = bad.as_bytes()[pos];
        let repl = if ch == b'A' { 'B' } else { 'A' };
        bad.replace_range(pos..pos + 1, &repl.to_string());
        let mut r = ArmorReader::new(Cursor::new(bad.as_bytes())).unwrap();
        let mut out = Vec::new();
        let e = r.read_to_end(&mut out).unwrap_err();
        assert!(e.to_string().contains("CRC"), "{e}");
    }

    #[test]
    fn armor_reader_rejects_non_ascii_body_without_panic() {
        // 回归：fuzz 曾在此处 panic（多字节 UTF-8 数据行按 4 字节分组 drain，索引不在字符边界）
        let text = "-----BEGIN PGP MESSAGE-----\n\nAAAA中中中中AAAA\n=AAAA\n-----END PGP MESSAGE-----\n";
        let mut r = ArmorReader::new(Cursor::new(text.as_bytes())).unwrap();
        let mut out = Vec::new();
        let e = r.read_to_end(&mut out).unwrap_err();
        assert!(e.to_string().contains("非 ASCII"), "{e}");
        // 整块解码路径同样只返回错误
        assert!(armor_decode(text).is_err());
        // 混合长度：多字节字符跨过 4 字节分组边界
        let text2 = "-----BEGIN PGP MESSAGE-----\n\nAAAAA中AAAA\n-----END PGP MESSAGE-----\n";
        let mut r = ArmorReader::new(Cursor::new(text2.as_bytes())).unwrap();
        let mut out = Vec::new();
        assert!(r.read_to_end(&mut out).is_err());
    }

    #[test]
    fn armor_reader_handles_preamble_text() {
        let data = b"hello armor".to_vec();
        let text = format!("some mail preamble\n\n{}\ntrailing text\n", armor_encode("PGP SIGNATURE", &data));
        let mut r = ArmorReader::new(Cursor::new(text.as_bytes())).unwrap();
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn armor_bounds_reject_oversized_line_and_total() {
        // L-08：单行超长 → E_SIZE（整块与流式两条路径）
        let long_line = "A".repeat(MAX_ARMOR_LINE_BYTES + 1);
        let text = format!("-----BEGIN PGP MESSAGE-----\n\n{long_line}\n-----END PGP MESSAGE-----\n");
        assert_eq!(armor_decode(&text).unwrap_err().code, Code::Size);
        let mut r = ArmorReader::new(Cursor::new(text.as_bytes())).unwrap();
        let mut out = Vec::new();
        let e = r.read_to_end(&mut out).unwrap_err();
        assert!(e.to_string().contains("单行过长"), "{e}");

        // 总 base64 字符超上限 → E_SIZE（每行合法长 1024，但总量越界）
        let many_lines = "A".repeat(MAX_ARMOR_LINE_BYTES);
        let mut big = String::from("-----BEGIN PGP MESSAGE-----\n\n");
        for _ in 0..=(MAX_ARMOR_B64_CHARS / MAX_ARMOR_LINE_BYTES) {
            big.push_str(&many_lines);
            big.push('\n');
        }
        big.push_str("-----END PGP MESSAGE-----\n");
        assert_eq!(armor_decode(&big).unwrap_err().code, Code::Size);
    }
}
