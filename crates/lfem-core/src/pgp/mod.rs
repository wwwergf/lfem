//! OpenPGP（RFC 4880 子集）实现：
//! - `armor`：ASCII Armor + CRC-24（整块与流式编解码）
//! - `wire`：MPI、包长度（含部分长度流式读取）、S2K、哈希、v4 签名包
//! - `key`：RSA 公/私钥包、传输密钥块解析与自签名/绑定验证、密钥生成与导出
//! - `message`：PKESK v3 / SKESK v4 / SEIPD v1 + MDC、字面量、ZIP 压缩、分离签名
//! - `policy`：默认安全策略（拒绝 SHA-1 / 弱 RSA / 过期密钥与签名）

pub mod armor;
pub mod key;
pub mod message;
pub mod policy;
pub mod wire;

pub use armor::{armor_decode, armor_encode, crc24, is_armored};
pub use policy::{PgpPolicy, MIN_RSA_BITS};
pub use key::{
    generate_rsa_key, parse_public_key_bytes, parse_public_key_bytes_with_policy, parse_public_key_text,
    parse_public_key_text_with_policy, parse_secret_key_bytes_lenient, parse_secret_key_bytes_lenient_with_policy,
    parse_secret_key_text, parse_secret_key_text_lenient, parse_secret_key_text_lenient_with_policy,
    parse_secret_key_text_with_policy, KeyGenOptions, PgpKey, PgpSubkey, PublicKey, SecretKeyPacket, SecretKeyMaterial,
};
pub use message::{
    decrypt_message, encrypt_symmetric, encrypt_to_keys, sign_detached, verify_detached, verify_detached_with_policy,
    DecryptOutcome, EncryptOptions, PgpEncryptResult, SignOptions, VerifyOutcome,
};
