//! 密码学原语封装：KDF、AES-GCM（128/192/256）、HKDF/HMAC、OpenPGP CFB。

pub mod aead;
pub mod cfb;
pub mod kdf;

pub use aead::{
    hkdf_sha256, hmac_sha256, open, open_detached_in_place, open_detached_in_place_for, open_for, seal,
    seal_detached_in_place, seal_detached_in_place_for, seal_for,
};
pub use cfb::{pgp_sym_block_size, pgp_sym_key_len, Cfb128};
pub use kdf::{derive_key, KdfSpec};
