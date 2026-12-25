//! 非对称密钥文件辅助（容器收件人 / 解密用）：
//! - OpenPGP 密钥（`.asc`，RSA）或 PEM（SPKI 公钥 / PKCS#8、PKCS#1 私钥）→ [`WrapKey`] / [`SecretKey`]
//! - 生成 ECDH P-256 密钥对（PKCS#8 PEM 私钥 + SPKI PEM 公钥）
//!
//! PGP 密钥的 OpenPGP 语义（吊销、子密钥绑定、S2K 解锁）由 `pgp` 模块负责；这里只做格式桥接。

use crate::container::{p256_fingerprint, rsa_fingerprint, WrapKey, RECIPIENT_ECDH_P256, RECIPIENT_RSA_OAEP};
use crate::error::{AppError, Code, Result};
use crate::pgp::{
    parse_public_key_text_with_policy, parse_secret_key_text_lenient_with_policy, parse_secret_key_text_with_policy,
    PgpKey, PgpPolicy,
};
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rand::rngs::OsRng;
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};

/// 已解析的非对称私钥（容器解密用）。
#[derive(Clone)]
pub enum SecretKey {
    Rsa(RsaPrivateKey),
    P256(p256::SecretKey),
}

impl SecretKey {
    /// 对应的收件人封装算法标识（与 `container::RECIPIENT_*` 一致）。
    pub fn alg(&self) -> &'static str {
        match self {
            SecretKey::Rsa(_) => RECIPIENT_RSA_OAEP,
            SecretKey::P256(_) => RECIPIENT_ECDH_P256,
        }
    }
    pub fn fingerprint(&self) -> Result<String> {
        match self {
            SecretKey::Rsa(sk) => rsa_fingerprint(&RsaPublicKey::from(sk)),
            SecretKey::P256(sk) => p256_fingerprint(&sk.public_key()),
        }
    }
}

fn is_pgp_public(t: &str) -> bool {
    t.contains("BEGIN PGP PUBLIC KEY BLOCK")
}

fn is_pgp_secret(t: &str) -> bool {
    t.contains("BEGIN PGP PRIVATE KEY BLOCK") || t.contains("BEGIN PGP SECRET KEY BLOCK")
}

fn pgp_encryption_key(text: &str, policy: &PgpPolicy) -> Result<WrapKey> {
    // 公钥块直接解析；私钥块（未加锁或仅需公钥部分）用宽松解析取公钥组件
    let key: PgpKey = if is_pgp_public(text) {
        parse_public_key_text_with_policy(text, policy)?
    } else {
        parse_secret_key_text_lenient_with_policy(text, None, policy)?
    };
    if key.revoked || key.expired {
        return Err(AppError::new(Code::Trust, "拒绝使用已吊销或已过期的 OpenPGP 密钥"));
    }
    let pk = key
        .encryption_key()
        .ok_or_else(|| AppError::new(Code::Key, "该 OpenPGP 密钥没有可用的加密组件（RSA）"))?;
    Ok(WrapKey::from_rsa(pk.rsa_with_policy(policy)?))
}

/// 从文件文本解析非对称公钥（用于加密），默认安全策略（L-06：RSA ≥2048 位）。
pub fn parse_public_key_any(text: &str) -> Result<WrapKey> {
    parse_public_key_any_with_policy(text, &PgpPolicy::default())
}

/// 按策略从文件文本解析非对称公钥：
/// 支持 OpenPGP 公钥/私钥块（取 RSA 加密子密钥）以及 PEM：SPKI `PUBLIC KEY`、PKCS#1 `RSA PUBLIC KEY`、P-256。
pub fn parse_public_key_any_with_policy(text: &str, policy: &PgpPolicy) -> Result<WrapKey> {
    let t = text.trim();
    if t.is_empty() {
        return Err(AppError::new(Code::Usage, "公钥文件为空"));
    }
    if is_pgp_public(t) || is_pgp_secret(t) {
        return pgp_encryption_key(t, policy);
    }
    if t.contains("BEGIN RSA PUBLIC KEY") {
        let pk = RsaPublicKey::from_pkcs1_pem(t)
            .map_err(|e| AppError::new(Code::Format, format!("PKCS#1 RSA 公钥解析失败: {e}")))?;
        policy.check_rsa(&pk)?;
        return Ok(WrapKey::from_rsa(pk));
    }
    if t.contains("BEGIN PUBLIC KEY") {
        if let Ok(pk) = RsaPublicKey::from_public_key_pem(t) {
            policy.check_rsa(&pk)?;
            return Ok(WrapKey::from_rsa(pk));
        }
        if let Ok(pk) = p256::PublicKey::from_public_key_pem(t) {
            return Ok(WrapKey::from_p256(pk));
        }
        return Err(AppError::new(Code::Format, "PEM 公钥既不是 RSA 也不是 P-256（SPKI）"));
    }
    Err(AppError::new(
        Code::Usage,
        "不是可识别的公钥文件：支持 OpenPGP 公钥（.asc）或 PEM 公钥（-----BEGIN PUBLIC KEY-----）",
    ))
}

/// 从文件文本解析非对称私钥（用于解密），默认安全策略（L-06：RSA ≥2048 位）。
pub fn parse_secret_key_any(text: &str, passphrase: Option<&[u8]>) -> Result<SecretKey> {
    parse_secret_key_any_with_policy(text, passphrase, &PgpPolicy::default())
}

/// 按策略从文件文本解析非对称私钥：
/// 支持 OpenPGP 私钥块（RSA，口令保护时需传口令解锁）以及 PEM：PKCS#8 `PRIVATE KEY`（RSA / P-256）、PKCS#1 `RSA PRIVATE KEY`。
pub fn parse_secret_key_any_with_policy(
    text: &str,
    passphrase: Option<&[u8]>,
    policy: &PgpPolicy,
) -> Result<SecretKey> {
    let t = text.trim();
    if t.is_empty() {
        return Err(AppError::new(Code::Usage, "私钥文件为空"));
    }
    if is_pgp_secret(t) {
        let key = parse_secret_key_text_with_policy(t, passphrase, policy)?;
        if key.revoked {
            return Err(AppError::new(Code::Trust, "拒绝使用已吊销的 OpenPGP 私钥"));
        }
        let ids = key.decryption_key_ids();
        for id in &ids {
            if let Some(sk) = key.private_key_for(id) {
                return Ok(SecretKey::Rsa(sk));
            }
        }
        // 没有加密子密钥标识时退回主密钥
        if let Some(sk) = key.private_key_for(&key.primary.key_id()) {
            return Ok(SecretKey::Rsa(sk));
        }
        return Err(AppError::new(Code::Key, "OpenPGP 私钥里没有可用的 RSA 解密组件"));
    }
    if t.contains("BEGIN RSA PRIVATE KEY") {
        let sk = RsaPrivateKey::from_pkcs1_pem(t)
            .map_err(|e| AppError::new(Code::Format, format!("PKCS#1 RSA 私钥解析失败: {e}")))?;
        policy.check_rsa_bits(sk.size().saturating_mul(8))?;
        return Ok(SecretKey::Rsa(sk));
    }
    if t.contains("BEGIN PRIVATE KEY") {
        if let Ok(sk) = RsaPrivateKey::from_pkcs8_pem(t) {
            policy.check_rsa_bits(sk.size().saturating_mul(8))?;
            return Ok(SecretKey::Rsa(sk));
        }
        if let Ok(sk) = p256::SecretKey::from_pkcs8_pem(t) {
            return Ok(SecretKey::P256(sk));
        }
        return Err(AppError::new(Code::Format, "PEM 私钥既不是 RSA 也不是 P-256（PKCS#8 PRIVATE KEY）"));
    }
    Err(AppError::new(
        Code::Usage,
        "不是可识别的私钥文件：支持 OpenPGP 私钥（.asc）或 PEM 私钥（-----BEGIN PRIVATE KEY-----）",
    ))
}

/// 生成 ECDH P-256 密钥对：返回 `(SPKI 公钥 PEM, PKCS#8 私钥 PEM)`。
pub fn generate_p256_keypair_pem() -> Result<(String, String)> {
    let sk = p256::SecretKey::random(&mut OsRng);
    let pk_pem = sk
        .public_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| AppError::new(Code::Internal, format!("P-256 公钥 PEM 编码失败: {e}")))?;
    let sk_pem = sk
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| AppError::new(Code::Internal, format!("P-256 私钥 PEM 编码失败: {e}")))?;
    Ok((pk_pem, sk_pem.to_string()))
}

/// 密钥的一行算法描述（给日志 / 对话框用）。
pub fn alg_label(alg: &str) -> &'static str {
    match alg {
        RECIPIENT_RSA_OAEP => "RSA-OAEP-SHA256",
        RECIPIENT_ECDH_P256 => "ECDH-P256",
        _ => "未知算法",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container::{ContainerReader, KeyMode};
    use crate::pgp::KeyGenOptions;
    use crate::stream::CancelToken;

    #[test]
    fn p256_pem_roundtrip_and_fingerprint_matches_wrap_key() {
        let (pub_pem, sec_pem) = generate_p256_keypair_pem().unwrap();
        assert!(pub_pem.starts_with("-----BEGIN PUBLIC KEY-----"));
        assert!(sec_pem.starts_with("-----BEGIN PRIVATE KEY-----"));
        let wk = parse_public_key_any(&pub_pem).unwrap();
        let sk = parse_secret_key_any(&sec_pem, None).unwrap();
        assert_eq!(wk.alg(), RECIPIENT_ECDH_P256);
        assert_eq!(sk.alg(), RECIPIENT_ECDH_P256);
        assert_eq!(wk.fingerprint().unwrap(), sk.fingerprint().unwrap());
        assert_eq!(wk.fingerprint().unwrap().len(), 32);
    }

    #[test]
    fn rsa_pem_and_openpgp_keys_bridge_to_wrap_key_and_secret() {
        // OpenPGP 私钥（带口令）→ 公钥可由私钥块提取；错误/缺失口令必须报 E_KEY
        let k = crate::pgp::generate_rsa_key(&KeyGenOptions {
            user_id: "asym-test <t@example.test>".into(),
            bits: 2048,
            passphrase: Some("kpw".into()),
            created: 0,
        })
        .unwrap();
        let pub_asc = k.armor_public.clone();
        let sec_asc = k.armor_secret.clone().unwrap();
        let wk = parse_public_key_any(&pub_asc).unwrap();
        assert_eq!(wk.alg(), RECIPIENT_RSA_OAEP);
        let sk = parse_secret_key_any(&sec_asc, Some(b"kpw")).unwrap();
        assert_eq!(sk.alg(), RECIPIENT_RSA_OAEP);
        assert_eq!(wk.fingerprint().unwrap(), sk.fingerprint().unwrap());
        // 也允许把私钥块当公钥来源
        assert_eq!(parse_public_key_any(&sec_asc).unwrap().fingerprint().unwrap(), wk.fingerprint().unwrap());
        // 缺失 / 错误口令
        assert!(parse_secret_key_any(&sec_asc, None).is_err());
        assert!(parse_secret_key_any(&sec_asc, Some(b"bad")).is_err());

        // PEM：PKCS#8 RSA 私钥 → SPKI 公钥
        let (pub_pem, sec_pem) = {
            let sk = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
            let pk = RsaPublicKey::from(&sk);
            (pk.to_public_key_pem(LineEnding::LF).unwrap(), sk.to_pkcs8_pem(LineEnding::LF).unwrap().to_string())
        };
        let wk = parse_public_key_any(&pub_pem).unwrap();
        let sk = parse_secret_key_any(&sec_pem, None).unwrap();
        assert_eq!(wk.alg(), RECIPIENT_RSA_OAEP);
        assert_eq!(wk.fingerprint().unwrap(), sk.fingerprint().unwrap());

        // 非法输入
        assert!(parse_public_key_any("hello").is_err());
        assert!(parse_secret_key_any("hello", None).is_err());
    }

    #[test]
    fn rsa_1024_pem_rejected_by_default() {
        let sk = RsaPrivateKey::new(&mut OsRng, 1024).unwrap();
        let pk = RsaPublicKey::from(&sk);
        let pub_pem = pk.to_public_key_pem(LineEnding::LF).unwrap();
        let sec_pem = sk.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
        // L-06：默认拒绝 <2048 位 RSA 导入（WrapKey/SecretKey 不实现 Debug，用 match 取错误码）
        let pub_err = match parse_public_key_any(&pub_pem) { Err(e) => e, Ok(_) => panic!("应拒绝 1024 位公钥") };
        assert_eq!(pub_err.code, Code::Key);
        let sec_err = match parse_secret_key_any(&sec_pem, None) { Err(e) => e, Ok(_) => panic!("应拒绝 1024 位私钥") };
        assert_eq!(sec_err.code, Code::Key);
        // 显式开关放行
        let lax = crate::pgp::PgpPolicy { allow_weak_rsa: true, ..Default::default() };
        assert_eq!(parse_public_key_any_with_policy(&pub_pem, &lax).unwrap().alg(), RECIPIENT_RSA_OAEP);
        assert_eq!(parse_secret_key_any_with_policy(&sec_pem, None, &lax).unwrap().alg(), RECIPIENT_RSA_OAEP);
    }

    #[test]
    fn p256_recipient_container_encrypts_with_public_pem_and_decrypts_with_private_pem() {
        let (pub_pem, sec_pem) = generate_p256_keypair_pem().unwrap();
        let wk = parse_public_key_any(&pub_pem).unwrap();
        let sk = parse_secret_key_any(&sec_pem, None).unwrap();
        let data = b"pem -> wrapkey -> container".repeat(200);
        let opts = crate::container::EncryptOptions { chunk_size: 4096, ..Default::default() };
        let mut ct = Vec::new();
        let mut r = &data[..];
        crate::container::encrypt_stream(
            &mut r,
            &mut ct,
            KeyMode::Recipients(&[wk]),
            &opts,
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        let mut cur: &[u8] = &ct;
        let reader = ContainerReader::open(&mut cur).unwrap();
        let comp = reader.header().compression.clone();
        let SecretKey::P256(ref sk) = sk else { panic!("应为 P-256") };
        let mut dec = reader.unlock_p256(sk).unwrap();
        let mut out = Vec::new();
        crate::container::decrypt_to_writer(&mut dec, &comp, &mut out, &CancelToken::new(), None, &mut |_| {}).unwrap();
        dec.finish().unwrap();
        assert_eq!(out, data);
    }
}
