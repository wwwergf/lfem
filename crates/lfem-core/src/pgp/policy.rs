//! OpenPGP 安全策略（审计 L-02 / L-03 / L-06）：
//! 默认拒绝 SHA-1 签名、弱化 RSA 公钥（<2048 位）与已过期密钥/签名。
//! 所有兼容旧材料的例外都必须由调用方显式传入，不使用全局可变状态。

use crate::error::{AppError, Code, Result};
use rsa::traits::PublicKeyParts;
use rsa::RsaPublicKey;

/// 导入 RSA 公钥/私钥的最小位数（生成侧白名单也为 2048/3072/4096）。
pub const MIN_RSA_BITS: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PgpPolicy {
    /// 允许 SHA-1 签名（自签 / 绑定 / 吊销 / 分离签名），默认拒绝
    pub allow_legacy_sha1: bool,
    /// 允许导入 <2048 位 RSA 密钥，默认拒绝
    pub allow_weak_rsa: bool,
    /// 强制检查密钥与签名过期时间，默认开启
    pub enforce_expiration: bool,
}

impl Default for PgpPolicy {
    fn default() -> Self {
        Self { allow_legacy_sha1: false, allow_weak_rsa: false, enforce_expiration: true }
    }
}

impl PgpPolicy {
    /// 哈希算法准入：2 = SHA-1，仅显式开启 legacy 时放行
    pub fn check_hash_alg(&self, alg: u8) -> Result<()> {
        if alg == 2 && !self.allow_legacy_sha1 {
            return Err(AppError::new(
                Code::Unsupported,
                "拒绝 SHA-1 签名（L-02）：如确需兼容旧密钥/旧签名，请显式启用 --allow-legacy-sha1",
            ));
        }
        Ok(())
    }

    /// RSA 公钥位数准入
    pub fn check_rsa(&self, pk: &RsaPublicKey) -> Result<()> {
        let bits = pk.size().saturating_mul(8);
        if !self.allow_weak_rsa && bits < MIN_RSA_BITS {
            return Err(AppError::new(
                Code::Key,
                format!("RSA 公钥仅 {bits} 位，低于最小要求 {MIN_RSA_BITS} 位（L-06）：如确需导入旧密钥，请显式启用 --allow-weak-rsa"),
            ));
        }
        Ok(())
    }

    pub fn check_rsa_bits(&self, bits: usize) -> Result<()> {
        if !self.allow_weak_rsa && bits < MIN_RSA_BITS {
            return Err(AppError::new(
                Code::Key,
                format!("RSA 密钥仅 {bits} 位，低于最小要求 {MIN_RSA_BITS} 位（L-06）"),
            ));
        }
        Ok(())
    }

    /// RFC 4880 §5.2.3.6：expiration=0 / 缺失表示永不过期。
    /// 返回 true 表示 `created + expiration <= now`。
    pub fn is_expired(&self, created: u32, expiration: Option<u32>, now: u64) -> bool {
        if !self.enforce_expiration {
            return false;
        }
        match expiration {
            None | Some(0) => false,
            Some(secs) => (created as u64).saturating_add(secs as u64) <= now,
        }
    }

    /// 分离签名过期检查（只有同时给出 creation 与 sig_expiration 才可判定）
    pub fn check_signature_expiration(&self, created: Option<u32>, expiration: Option<u32>, now: u64) -> Result<()> {
        if let (Some(c), Some(e)) = (created, expiration) {
            if self.is_expired(c, Some(e), now) {
                return Err(AppError::new(Code::Expired, "OpenPGP 签名已过期（L-03）"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_defaults_and_expiration_math() {
        let p = PgpPolicy::default();
        assert!(!p.allow_legacy_sha1);
        assert!(!p.allow_weak_rsa);
        assert!(p.enforce_expiration);
        assert_eq!(p.check_hash_alg(2).unwrap_err().code, Code::Unsupported);
        assert!(p.check_hash_alg(8).is_ok());
        assert_eq!(p.check_rsa_bits(1024).unwrap_err().code, Code::Key);
        assert!(p.check_rsa_bits(2048).is_ok());
        assert!(!p.is_expired(1000, None, 1_000_000));
        assert!(!p.is_expired(1000, Some(0), 1_000_000));
        assert!(p.is_expired(1000, Some(1), 1001));
        assert!(!p.is_expired(1000, Some(1), 1000));
        let lax = PgpPolicy { allow_legacy_sha1: true, allow_weak_rsa: true, enforce_expiration: false };
        assert!(lax.check_hash_alg(2).is_ok());
        assert!(lax.check_rsa_bits(1024).is_ok());
        assert!(!lax.is_expired(1000, Some(1), 1_000_000));
    }
}
