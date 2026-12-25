use crate::error::{AppError, Code, Result};
use aes::cipher::{BlockEncrypt, KeyInit};
use aes::{Aes128, Aes192, Aes256};

enum Aes {
    K128(Aes128),
    K192(Aes192),
    K256(Aes256),
}

impl Aes {
    fn encrypt_block(&self, block: &mut [u8; 16]) {
        match self {
            Aes::K128(c) => c.encrypt_block(block.into()),
            Aes::K192(c) => c.encrypt_block(block.into()),
            Aes::K256(c) => c.encrypt_block(block.into()),
        }
    }
}

/// CFB-128（shift = 块大小 = 16 字节），任意长度输入按字节流处理。
///
/// - SEIPD v1 / SKESK v4：IV 全零、连续 CFB（无重同步）——直接使用本类型。
/// - OpenPGP 私钥包（RFC 4880 §3.9 / §13.9）：先加密 BS+2 字节前缀再"重同步"。
///   连续处理 BS+2 字节后，反馈寄存器里恰好是密文 C[3..BS+2]，
///   因此直接继续调用 `apply` 就等价于文档里的第 7 步重同步，无需额外代码。
pub struct Cfb128 {
    cipher: Aes,
    feedback: [u8; 16],
    keystream: [u8; 16],
    pos: usize,
}

impl Cfb128 {
    pub fn new(key: &[u8], iv: &[u8; 16]) -> Result<Self> {
        let cipher = match key.len() {
            16 => Aes::K128(Aes128::new_from_slice(key).map_err(|_| AppError::new(Code::Internal, "AES-128 key"))?),
            24 => Aes::K192(Aes192::new_from_slice(key).map_err(|_| AppError::new(Code::Internal, "AES-192 key"))?),
            32 => Aes::K256(Aes256::new_from_slice(key).map_err(|_| AppError::new(Code::Internal, "AES-256 key"))?),
            n => return Err(AppError::new(Code::Usage, format!("OpenPGP CFB 不支持的 AES 密钥长度: {n}"))),
        };
        Ok(Cfb128 { cipher, feedback: *iv, keystream: [0u8; 16], pos: 16 })
    }

    /// 原地加/解密。`encrypt = false` 时要求输入是密文（反馈寄存器记录密文字节）。
    pub fn apply(&mut self, data: &mut [u8], encrypt: bool) {
        for byte in data.iter_mut() {
            if self.pos == 16 {
                self.keystream = self.feedback;
                self.cipher.encrypt_block(&mut self.keystream);
                self.pos = 0;
            }
            let ks = self.keystream[self.pos];
            if encrypt {
                let c = *byte ^ ks;
                self.feedback[self.pos] = c;
                *byte = c;
            } else {
                let c = *byte;
                self.feedback[self.pos] = c;
                *byte = c ^ ks;
            }
            self.pos += 1;
        }
    }
}

/// OpenPGP 对称算法编号（RFC 4880 §9.2）中我们支持的 AES 族。
pub fn pgp_sym_key_len(alg: u8) -> Result<usize> {
    match alg {
        7 => Ok(16), // AES-128
        8 => Ok(24), // AES-192
        9 => Ok(32), // AES-256
        other => Err(AppError::new(Code::Unsupported, format!("不支持的 OpenPGP 对称算法编号: {other}"))),
    }
}

pub fn pgp_sym_block_size(alg: u8) -> Result<usize> {
    match alg {
        7 | 8 | 9 => Ok(16),
        other => Err(AppError::new(Code::Unsupported, format!("不支持的 OpenPGP 对称算法编号: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NIST SP 800-38A CFB128-AES128 测试向量（前 3 个块）
    #[test]
    fn cfb128_aes128_nist_vector() {
        let key: [u8; 16] = hex::decode("2b7e151628aed2a6abf7158809cf4f3c").unwrap().try_into().unwrap();
        let iv: [u8; 16] = hex::decode("000102030405060708090a0b0c0d0e0f").unwrap().try_into().unwrap();
        let pt = hex::decode("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52ef").unwrap();
        let expect = "3b3fd92eb72dad20333449f8e83cfb4ac8a64537a0b3a93fcde3cdad9f1ce58b26751f67a3cbb140b1808cf187a4f4df";
        let mut buf = pt.clone();
        let mut enc = Cfb128::new(&key, &iv).unwrap();
        enc.apply(&mut buf, true);
        assert_eq!(hex::encode(&buf), expect);
        let mut dec = Cfb128::new(&key, &iv).unwrap();
        dec.apply(&mut buf, false);
        assert_eq!(buf, pt);
    }

    #[test]
    fn cfb_partial_updates_match_one_shot() {
        let key = [3u8; 32];
        let iv = [5u8; 16];
        let pt: Vec<u8> = (0..100u8).collect();
        let mut one = pt.clone();
        Cfb128::new(&key, &iv).unwrap().apply(&mut one, true);
        let mut step = pt.clone();
        let mut c = Cfb128::new(&key, &iv).unwrap();
        for chunk in step.chunks_mut(7) {
            c.apply(chunk, true);
        }
        assert_eq!(one, step);
        let mut back = step.clone();
        let mut d = Cfb128::new(&key, &iv).unwrap();
        for chunk in back.chunks_mut(13) {
            d.apply(chunk, false);
        }
        assert_eq!(back, pt);
    }
}
