use crate::error::{AppError, Code, Result};
use aes_gcm::aead::{Aead, AeadInPlace, KeyInit, Payload};
use aes_gcm::aes::Aes192;
use aes_gcm::aead::consts::U12;
use aes_gcm::{Aes128Gcm, Aes256Gcm, AesGcm, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;

/// AES-GCM（16 → AES-128，24 → AES-192，32 → AES-256），tag 恒为 16 字节、nonce 12 字节。
/// aes-gcm 0.10 只为 128/256 起了别名，AES-192 直接用泛型 `AesGcm<Aes192, U12>`。
type Aes192Gcm = AesGcm<Aes192, U12>;

/// 原地加密（任意 AES-GCM 密钥长度：16/24/32 字节），返回 16 字节 tag。
pub fn seal_detached_in_place_for(key: &[u8], nonce: &[u8; 12], aad: &[u8], buf: &mut [u8]) -> Result<[u8; 16]> {
    let n = Nonce::from(*nonce);
    let err = |_| AppError::new(Code::Internal, "AES-GCM key 初始化失败");
    let e2 = |_| AppError::new(Code::Crypto, "AEAD 加密失败");
    let tag = match key.len() {
        16 => Aes128Gcm::new_from_slice(key).map_err(err)?.encrypt_in_place_detached(&n, aad, buf).map_err(e2)?,
        24 => Aes192Gcm::new_from_slice(key).map_err(err)?.encrypt_in_place_detached(&n, aad, buf).map_err(e2)?,
        32 => Aes256Gcm::new_from_slice(key).map_err(err)?.encrypt_in_place_detached(&n, aad, buf).map_err(e2)?,
        k => return Err(AppError::new(Code::Internal, format!("AES-GCM 密钥长度非法: {k}"))),
    };
    let mut out = [0u8; 16];
    out.copy_from_slice(&tag);
    Ok(out)
}

/// 原地解密并校验 tag（任意 AES-GCM 密钥长度）；失败时 buf 内容未定义。
pub fn open_detached_in_place_for(key: &[u8], nonce: &[u8; 12], aad: &[u8], buf: &mut [u8], tag: &[u8; 16]) -> Result<()> {
    let n = Nonce::from(*nonce);
    let err = |_| AppError::new(Code::Internal, "AES-GCM key 初始化失败");
    let e2 = |_| AppError::new(Code::Crypto, "AEAD 认证失败：密文被篡改或密钥不匹配");
    match key.len() {
        16 => Aes128Gcm::new_from_slice(key).map_err(err)?.decrypt_in_place_detached(&n, aad, buf, tag.into()).map_err(e2),
        24 => Aes192Gcm::new_from_slice(key).map_err(err)?.decrypt_in_place_detached(&n, aad, buf, tag.into()).map_err(e2),
        32 => Aes256Gcm::new_from_slice(key).map_err(err)?.decrypt_in_place_detached(&n, aad, buf, tag.into()).map_err(e2),
        k => Err(AppError::new(Code::Internal, format!("AES-GCM 密钥长度非法: {k}"))),
    }
}

/// 组合式加密（任意 AES-GCM 密钥长度）：返回 `ciphertext || tag(16B)`。
pub fn seal_for(key: &[u8], nonce: &[u8; 12], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut buf = plaintext.to_vec();
    let tag = seal_detached_in_place_for(key, nonce, aad, &mut buf)?;
    buf.extend_from_slice(&tag);
    Ok(buf)
}

/// 组合式解密（输入 `ciphertext || tag(16B)`）。
pub fn open_for(key: &[u8], nonce: &[u8; 12], aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < 16 {
        return Err(AppError::new(Code::Crypto, "AEAD 密文过短"));
    }
    let (body, tag_slice) = ciphertext.split_at(ciphertext.len() - 16);
    let mut tag = [0u8; 16];
    tag.copy_from_slice(tag_slice);
    let mut out = body.to_vec();
    open_detached_in_place_for(key, nonce, aad, &mut out, &tag)?;
    Ok(out)
}

/// 12 字节 nonce + 16 字节 tag 的 AES-256-GCM（兼容旧调用方）。
/// 所有调用方必须保证同一密钥下 nonce 唯一：容器层用 7B 前缀 + 4B 计数器 + 1B 末块标志。
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| AppError::new(Code::Internal, "AES key 初始化失败"))?;
    let n = Nonce::from(*nonce);
    cipher
        .encrypt(&n, Payload { msg: plaintext, aad })
        .map_err(|_| AppError::new(Code::Crypto, "AEAD 加密失败"))
}

pub fn open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < 16 {
        return Err(AppError::new(Code::Crypto, "AEAD 密文过短"));
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| AppError::new(Code::Internal, "AES key 初始化失败"))?;
    let n = Nonce::from(*nonce);
    cipher
        .decrypt(&n, Payload { msg: ciphertext, aad })
        .map_err(|_| AppError::new(Code::Crypto, "AEAD 认证失败：密文被篡改或密钥不匹配"))
}

/// 原地加密（AES-256-GCM）：`buf` 长度即明文长度，返回 16 字节 tag（避免为每个分块再分配一份密文）。
pub fn seal_detached_in_place(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], buf: &mut [u8]) -> Result<[u8; 16]> {
    seal_detached_in_place_for(key, nonce, aad, buf)
}

/// 原地解密并校验 tag（AES-256-GCM）；失败时 buf 内容未定义（调用方应丢弃）。
pub fn open_detached_in_place(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], buf: &mut [u8], tag: &[u8; 16]) -> Result<()> {
    open_detached_in_place_for(key, nonce, aad, buf, tag)
}

pub fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8], out: &mut [u8]) -> Result<()> {
    if out.is_empty() || out.len() > 255 * 32 {
        return Err(AppError::new(Code::Internal, "HKDF 输出长度非法"));
    }
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    hk.expand(info, out).map_err(|_| AppError::new(Code::Internal, "HKDF 扩展失败"))
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    // Hmac::new_from_slice 对任意长度 key 都不会失败（内部哈希），此处用 expect 表达该不变量
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
    mac.update(data);
    let out = mac.finalize().into_bytes();
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&out);
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aead_roundtrip_and_tamper() {
        let key = [7u8; 32];
        let nonce = [9u8; 12];
        let ct = seal(&key, &nonce, b"aad", b"hello world").unwrap();
        assert_eq!(open(&key, &nonce, b"aad", &ct).unwrap(), b"hello world");
        assert!(open(&key, &nonce, b"aad2", &ct).is_err());
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(open(&key, &nonce, b"aad", &bad).is_err());
    }

    #[test]
    fn aes128_aes192_aes256_gcm_variants_are_distinct() {
        let nonce = [3u8; 12];
        for len in [16usize, 24, 32] {
            let key = vec![0x5Au8; len];
            let ct = seal_for(&key, &nonce, b"aad", b"payload-123").unwrap();
            assert_eq!(ct.len(), 11 + 16);
            assert_eq!(open_for(&key, &nonce, b"aad", &ct).unwrap(), b"payload-123");
            assert!(open_for(&key, &nonce, b"other", &ct).is_err());
            // 换成长度不同的密钥不能解开（同一前缀但长度不同 → 不同算法）
            let wrong = vec![0x5Au8; if len == 32 { 16 } else { 32 }];
            assert!(open_for(&wrong, &nonce, b"aad", &ct).is_err());
        }
        // NIST AES-128-GCM 测试用例（key=0、nonce=0、空明文、空 AAD → tag 58e2fccefa7e3061367f1d57a4e7455a）
        let key = [0u8; 16];
        let nonce = [0u8; 12];
        let ct = seal_for(&key, &nonce, &[], &[]).unwrap();
        assert_eq!(hex::encode(&ct), "58e2fccefa7e3061367f1d57a4e7455a");
        // 非法长度
        assert!(seal_detached_in_place_for(&[0u8; 20], &nonce, &[], &mut [0u8; 1]).is_err());
    }

    #[test]
    fn hkdf_matches_rfc5869_case1() {
        // RFC 5869 Test Case 1
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0..13).collect();
        let info: Vec<u8> = (0xf0u8..0xfa).collect();
        let mut okm = [0u8; 42];
        hkdf_sha256(&ikm, &salt, &info, &mut okm).unwrap();
        assert_eq!(
            hex::encode(okm),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
    }
}
