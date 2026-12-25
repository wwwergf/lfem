use crate::error::{AppError, Code, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use serde::{Deserialize, Serialize};

/// 口令派生参数。头部来自不可信输入，`derive_key` 会先做上下界校验，防止用超大 m/t 拖垮本机。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "algo", rename_all = "kebab-case")]
pub enum KdfSpec {
    Argon2id { m_kib: u32, t: u32, p: u32 },
    Pbkdf2Sha256 { iterations: u32 },
}

impl KdfSpec {
    /// 默认参数：Argon2id 64 MiB / t=3 / p=1（内存困难，显著强于 PBKDF2 档）。
    pub fn argon2id_default() -> Self {
        KdfSpec::Argon2id { m_kib: 64 * 1024, t: 3, p: 1 }
    }

    /// 交互式场景可指定的档位（CLI `--kdf`）
    pub fn profile(name: &str) -> Result<Self> {
        match name {
            "fast" => Ok(KdfSpec::Argon2id { m_kib: 16 * 1024, t: 1, p: 1 }),
            "default" | "argon2id" => Ok(KdfSpec::argon2id_default()),
            "paranoid" => Ok(KdfSpec::Argon2id { m_kib: 256 * 1024, t: 4, p: 2 }),
            "compat" | "pbkdf2" => Ok(KdfSpec::Pbkdf2Sha256 { iterations: 600_000 }),
            other => Err(AppError::new(
                Code::Usage,
                format!("未知 KDF 档位 `{other}`（可选 fast / default / paranoid / compat）"),
            )),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            KdfSpec::Argon2id { m_kib, t, p } => format!("argon2id(m={m_kib}KiB,t={t},p={p})"),
            KdfSpec::Pbkdf2Sha256 { iterations } => format!("pbkdf2-sha256(iter={iterations})"),
        }
    }

    pub fn validate(&self) -> Result<()> {
        match *self {
            KdfSpec::Argon2id { m_kib, t, p } => {
                if !(8 * 1024..=1024 * 1024).contains(&m_kib) {
                    return Err(AppError::new(Code::Format, format!("Argon2 内存参数越界: {m_kib} KiB")));
                }
                if !(1..=16).contains(&t) {
                    return Err(AppError::new(Code::Format, format!("Argon2 迭代参数越界: {t}")));
                }
                if !(1..=8).contains(&p) {
                    return Err(AppError::new(Code::Format, format!("Argon2 并行度越界: {p}")));
                }
                Ok(())
            }
            KdfSpec::Pbkdf2Sha256 { iterations } => {
                if !(10_000..=20_000_000).contains(&iterations) {
                    return Err(AppError::new(Code::Format, format!("PBKDF2 迭代次数越界: {iterations}")));
                }
                Ok(())
            }
        }
    }
}

/// 从口令派生 `out_len` 字节密钥。
pub fn derive_key(spec: &KdfSpec, passphrase: &[u8], salt: &[u8], out_len: usize) -> Result<Vec<u8>> {
    spec.validate()?;
    if salt.len() < 8 || salt.len() > 64 {
        return Err(AppError::new(Code::Format, format!("KDF salt 长度非法: {}", salt.len())));
    }
    if out_len == 0 || out_len > 128 {
        return Err(AppError::new(Code::Format, format!("KDF 输出长度非法: {out_len}")));
    }
    match *spec {
        KdfSpec::Argon2id { m_kib, t, p } => {
            let params = Params::new(m_kib, t, p, Some(out_len))
                .map_err(|e| AppError::new(Code::Format, format!("Argon2 参数无效: {e}")))?;
            let a2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
            let mut out = vec![0u8; out_len];
            a2.hash_password_into(passphrase, salt, &mut out)
                .map_err(|e| AppError::new(Code::Crypto, format!("Argon2 派生失败: {e}")))?;
            Ok(out)
        }
        KdfSpec::Pbkdf2Sha256 { iterations } => {
            let mut out = vec![0u8; out_len];
            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(passphrase, salt, iterations, &mut out);
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2_bounds_rejected() {
        let bad = KdfSpec::Argon2id { m_kib: 1024 * 1024 * 4, t: 3, p: 1 };
        assert_eq!(derive_key(&bad, b"pw", &[0u8; 16], 32).unwrap_err().code, Code::Format);
        let bad2 = KdfSpec::Argon2id { m_kib: 16384, t: 99, p: 1 };
        assert!(derive_key(&bad2, b"pw", &[0u8; 16], 32).is_err());
        let bad3 = KdfSpec::Pbkdf2Sha256 { iterations: 5 };
        assert!(derive_key(&bad3, b"pw", &[0u8; 16], 32).is_err());
    }

    #[test]
    fn derive_is_deterministic_and_salt_bound() {
        let spec = KdfSpec::argon2id_default();
        let a = derive_key(&spec, b"passphrase", &[1u8; 16], 32).unwrap();
        let b = derive_key(&spec, b"passphrase", &[1u8; 16], 32).unwrap();
        let c = derive_key(&spec, b"passphrase", &[2u8; 16], 32).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 32);
    }
}
