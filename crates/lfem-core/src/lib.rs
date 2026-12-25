//! LFEM（Rust）核心库。
//!
//! 分层（依赖方向严格单向，见 docs/AUDIT.md）：
//! - `error` / `util`：错误码与无状态工具
//! - `crypto`：KDF / AEAD / HKDF / OpenPGP CFB
//! - `stream`：有界内存流式管道、取消令牌、进度事件、工作线程
//! - `merkle`：分块增量哈希与 Merkle 包含证明
//! - `container`：LFEM v3 流式认证容器
//! - `pgp`：RFC 4880 子集（Armor / 包 / S2K / 公钥包 / PKESK / SEIPD+MDC / 签名）
//! - `asym`：非对称密钥文件桥接（OpenPGP / PEM → 收件人公钥或私钥，P-256 密钥生成）
//! - `webauthn`：CBOR / COSE / 断言校验 / PRF 解封
//! - `audit` / `vault`：哈希链审计日志、信封密钥库、自动锁定、轮换与吊销
//! - `file_lock`：跨进程协作锁（Vault / 审计写入串行化）

pub mod asym;
pub mod audit;
pub mod container;
pub mod crypto;
pub mod error;
pub mod file_lock;
pub mod merkle;
pub mod pgp;
pub mod stream;
pub mod util;
pub mod vault;
pub mod webauthn;

pub use error::{AppError, Code, Result};
pub use zeroize::Zeroizing;
