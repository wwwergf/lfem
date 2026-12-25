//! 信封密钥库（Vault）：主密钥随机生成，用多种"解封方式"各自封装一份主密钥；
//! 每个密钥条目的材料再用主密钥 AEAD 封装，并把条目元数据全部纳入 AAD——
//! 篡改名称、吊销标志、轮换关系都会让解封失败，而不是被悄悄接受。
//!
//! 解封方式（`KeyWrap.kind`）：
//! - `passphrase`：Argon2id/PBKDF2 从口令派生 KEK 封存主密钥；
//! - `raw`：调用方提供的 32 字节 KEK。用于 OS 凭据管理器/DPAPI 保护的随机 KEK，
//!   或 WebAuthn PRF 扩展的派生输出（`webauthn::derive_kek_from_prf`）。
//!
//! 运行期状态：`Vault` 解锁后持有主密钥（`Zeroizing`，`lock()` 即清零丢弃）；
//! `touch(now)` 刷新活动时间，`tick(now)` 做自动锁定判定。

use crate::audit::AuditAnchor;
use crate::crypto::aead::{open, seal};
use crate::crypto::kdf::{derive_key, KdfSpec};
use crate::error::{AppError, Code, Result};
use crate::file_lock::FileLock;
use crate::util::{b64_decode, b64_encode, now_unix, random_array, random_bytes};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use zeroize::Zeroizing;

pub const VAULT_VERSION: u32 = 1;
pub const DEFAULT_AUTO_LOCK_SECS: u64 = 900;
const WRAP_AAD_PREFIX: &str = "LFEM-VAULT-V1|wrap";
const KEY_AAD_PREFIX: &str = "LFEM-VAULT-V1|key";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeyWrap {
    pub id: String,
    /// "passphrase" | "raw"
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kdf: Option<KdfSpec>,
    /// 32 字节盐（passphrase 用于 KDF；raw 仅作随机标识）
    pub salt: String,
    /// 12 字节 nonce
    pub nonce: String,
    /// 主密钥（32B）+ GCM tag（16B）的 base64
    pub sealed: String,
    pub created: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct WrapInfo {
    pub id: String,
    pub kind: String,
    pub label: Option<String>,
    pub kdf: Option<String>,
    pub created: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredKey {
    pub id: String,
    pub name: String,
    /// "pgp" | "raw" | "symmetric" | ...（调用方定义，仅作分类）
    pub kind: String,
    pub created: u64,
    pub updated: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke_reason: Option<String>,
    /// 12 字节 nonce
    pub nonce: String,
    /// 材料 JSON（UTF-8）+ GCM tag 的 base64
    pub sealed: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub created: u64,
    pub updated: u64,
    pub rotated_from: Option<String>,
    pub replaced_by: Option<String>,
    pub revoked_at: Option<u64>,
    pub revoke_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultFile {
    pub version: u32,
    pub vault_id: String,
    pub created: u64,
    pub updated: u64,
    /// 每次修改递增，便于外部判断状态新鲜度
    pub generation: u64,
    pub auto_lock_secs: u64,
    pub wraps: Vec<KeyWrap>,
    pub keys: Vec<StoredKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_anchor: Option<AuditAnchor>,
}

fn aad_for_wrap(vault_id: &str, w: &KeyWrap) -> Vec<u8> {
    format!(
        "{}|{}|{}|{}|{}",
        WRAP_AAD_PREFIX,
        vault_id,
        w.id,
        w.kind,
        w.label.as_deref().unwrap_or("")
    )
    .into_bytes()
}

fn aad_for_key(vault_id: &str, k: &StoredKey) -> Vec<u8> {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        KEY_AAD_PREFIX,
        vault_id,
        k.id,
        k.name,
        k.kind,
        k.created,
        k.updated,
        k.rotated_from.as_deref().unwrap_or(""),
        k.replaced_by.as_deref().unwrap_or(""),
        k.revoked as u8,
        k.revoked_at.map(|v| v.to_string()).unwrap_or_default(),
        k.revoke_reason.as_deref().unwrap_or("")
    )
    .into_bytes()
}

fn decode_nonce(s: &str) -> Result<[u8; 12]> {
    let v = b64_decode(s)?;
    if v.len() != 12 {
        return Err(AppError::new(Code::Format, "Vault nonce 长度应为 12"));
    }
    let mut n = [0u8; 12];
    n.copy_from_slice(&v);
    Ok(n)
}

fn decode_salt(s: &str) -> Result<Vec<u8>> {
    let v = b64_decode(s)?;
    if v.len() != 32 {
        return Err(AppError::new(Code::Format, "Vault salt 长度应为 32"));
    }
    Ok(v)
}

fn open_master_with(vault_id: &str, w: &KeyWrap, kek: &[u8; 32]) -> Result<[u8; 32]> {
    let nonce = decode_nonce(&w.nonce)?;
    let sealed = b64_decode(&w.sealed)?;
    let aad = aad_for_wrap(vault_id, w);
    let pt = open(kek, &nonce, &aad, &sealed)?;
    if pt.len() != 32 {
        return Err(AppError::new(Code::Crypto, "Vault 主密钥封套解出的长度非法"));
    }
    let mut m = [0u8; 32];
    m.copy_from_slice(&pt);
    Ok(m)
}

fn new_wrap_id(existing: &[KeyWrap]) -> String {
    loop {
        let id = format!("w-{}", hex::encode(random_array::<4>()));
        if !existing.iter().any(|w| w.id == id) {
            return id;
        }
    }
}

fn new_key_id(existing: &[StoredKey]) -> String {
    loop {
        let id = format!("k-{}", hex::encode(random_array::<6>()));
        if !existing.iter().any(|k| k.id == id) {
            return id;
        }
    }
}

fn validate_name(name: &str, what: &str) -> Result<()> {
    if name.trim().is_empty() || name.len() > 128 {
        return Err(AppError::new(Code::Usage, format!("{what}长度应在 1..=128 字节")));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(AppError::new(Code::Usage, format!("{what}不能包含控制字符")));
    }
    Ok(())
}

fn validate_kind(kind: &str) -> Result<()> {
    if kind.is_empty()
        || kind.len() > 32
        || !kind.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::new(Code::Usage, "密钥类别只能是 1..=32 位字母/数字/-/_"));
    }
    Ok(())
}

/// 解封后的密钥库操作句柄（锁定时不持有任何秘密）
pub struct Vault {
    data: VaultFile,
    master: Option<Zeroizing<[u8; 32]>>,
    last_activity: u64,
    path: Option<std::path::PathBuf>,
    /// L-04：上次落盘/加载时的 generation，用于发现其他进程已修改而拒绝覆盖
    saved_generation: Option<u64>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 绝不打印主密钥；只给元信息
        f.debug_struct("Vault")
            .field("vault_id", &self.data.vault_id)
            .field("locked", &self.master.is_none())
            .field("generation", &self.data.generation)
            .field("keys", &self.data.keys.len())
            .finish()
    }
}

impl Vault {
    // -----------------------------------------------------------------------
    // 创建 / 持久化
    // -----------------------------------------------------------------------

    /// 用口令新建保险库（立即处于解锁态）
    pub fn create(passphrase: &[u8], kdf: KdfSpec) -> Result<Vault> {
        if passphrase.is_empty() {
            return Err(AppError::new(Code::Usage, "口令不能为空"));
        }
        kdf.validate()?;
        let now = now_unix();
        let master = random_array::<32>();
        let vault_id = hex::encode(random_array::<8>());
        let salt = b64_encode(&random_array::<32>());
        let nonce = b64_encode(&random_array::<12>());
        let mut w = KeyWrap {
            id: "w-1".to_string(),
            kind: "passphrase".to_string(),
            label: None,
            kdf: Some(kdf.clone()),
            salt: salt.clone(),
            nonce,
            sealed: String::new(),
            created: now,
        };
        let kek = derive_kek_passphrase(&kdf, passphrase, &salt)?;
        let aad = aad_for_wrap(&vault_id, &w);
        let n = decode_nonce(&w.nonce)?;
        let sealed = seal(&kek, &n, &aad, &master)?;
        w.sealed = b64_encode(&sealed);
        let data = VaultFile {
            version: VAULT_VERSION,
            vault_id,
            created: now,
            updated: now,
            generation: 0,
            auto_lock_secs: DEFAULT_AUTO_LOCK_SECS,
            wraps: vec![w],
            keys: Vec::new(),
            audit_anchor: None,
        };
        Ok(Vault {
            data,
            master: Some(Zeroizing::new(master)),
            last_activity: now,
            path: None,
            saved_generation: None,
        })
    }

    /// 从 JSON 字节加载（锁定态；不解析出任何秘密）
    pub fn from_bytes(bytes: &[u8]) -> Result<Vault> {
        let data: VaultFile = serde_json::from_slice(bytes)
            .map_err(|e| AppError::new(Code::Format, format!("Vault 文件不是合法 JSON: {e}")))?;
        data.validate()?;
        let now = now_unix();
        let saved_generation = Some(data.generation);
        Ok(Vault { data, master: None, last_activity: now, path: None, saved_generation })
    }

    /// 从磁盘加载（锁定态）
    pub fn load(path: &Path) -> Result<Vault> {
        let bytes = std::fs::read(path)?;
        let mut v = Self::from_bytes(&bytes)?;
        v.path = Some(path.to_path_buf());
        Ok(v)
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.data)
            .map_err(|e| AppError::new(Code::Internal, format!("Vault 序列化失败: {e}")))
    }

    /// 原子保存（跨进程协作锁 + 独占临时文件 + fsync + rename）到指定路径。
    /// L-04：若磁盘上 Vault 已被其他进程推进 generation，则拒绝覆盖并提示重新加载，避免静默丢条目。
    pub fn save(&mut self, path: &Path) -> Result<()> {
        let _lock = FileLock::acquire(path)?;
        if path.exists() {
            let disk_bytes = std::fs::read(path)?;
            let disk: VaultFile = serde_json::from_slice(&disk_bytes)
                .map_err(|e| AppError::new(Code::Format, format!("Vault 文件不是合法 JSON: {e}")))?;
            if disk.vault_id != self.data.vault_id
                || self.saved_generation.is_some_and(|g| disk.generation != g)
            {
                return Err(AppError::new(
                    Code::Locked,
                    "Vault 已被其他进程修改，请重新加载后再保存（避免覆盖丢失密钥条目）",
                ));
            }
        }
        let json = self.to_json()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("vault.json");
        let tmp = path.with_file_name(format!(".{fname}.lfem-tmp-{}-{}", std::process::id(), hex::encode(random_array::<8>())));
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)?;
        self.path = Some(path.to_path_buf());
        self.saved_generation = Some(self.data.generation);
        Ok(())
    }

    /// 保存到加载时的路径
    pub fn save_default(&mut self) -> Result<()> {
        let p = self.path.clone().ok_or_else(|| AppError::new(Code::Usage, "Vault 尚未绑定文件路径"))?;
        self.save(&p)
    }

    // -----------------------------------------------------------------------
    // 锁定 / 解锁 / 自动锁定
    // -----------------------------------------------------------------------

    pub fn is_locked(&self) -> bool {
        self.master.is_none()
    }

    pub fn vault_id(&self) -> &str {
        &self.data.vault_id
    }

    pub fn generation(&self) -> u64 {
        self.data.generation
    }

    pub fn created(&self) -> u64 {
        self.data.created
    }

    pub fn updated(&self) -> u64 {
        self.data.updated
    }

    pub fn auto_lock_secs(&self) -> u64 {
        self.data.auto_lock_secs
    }

    /// 0 表示禁用自动锁定
    pub fn set_auto_lock_secs(&mut self, secs: u64) {
        self.data.auto_lock_secs = secs;
        self.bump();
    }

    /// 锁定：清零并丢弃主密钥。返回是否确实从解锁态切到锁定态
    pub fn lock(&mut self) -> bool {
        let was = self.master.take().is_some();
        was
    }

    /// 刷新活动时间（任何需要主密钥的操作成功后也会自动刷新）
    pub fn touch(&mut self, now: u64) {
        if self.master.is_some() {
            self.last_activity = self.last_activity.max(now);
        }
    }

    pub fn last_activity(&self) -> u64 {
        self.last_activity
    }

    /// 自动锁定判定：已解锁且空闲时长 ≥ `auto_lock_secs`（且非 0）则锁定并返回 true
    pub fn tick(&mut self, now: u64) -> bool {
        let limit = self.data.auto_lock_secs;
        if self.master.is_some() && limit > 0 && now.saturating_sub(self.last_activity) >= limit {
            self.lock();
            true
        } else {
            false
        }
    }

    fn master(&self) -> Result<&[u8; 32]> {
        self.master
            .as_deref()
            .ok_or_else(|| AppError::new(Code::Locked, "Vault 已锁定：请先解锁"))
    }

    fn touch_now(&mut self) {
        self.last_activity = now_unix();
    }

    /// 用口令尝试解开所有 `passphrase` 封套
    pub fn unlock_with_passphrase(&mut self, passphrase: &[u8]) -> Result<()> {
        if passphrase.is_empty() {
            return Err(AppError::new(Code::Usage, "口令不能为空"));
        }
        let mut last_err: Option<AppError> = None;
        let mut attempts = 0usize;
        let mut total_cost = 0u64;
        for w in &self.data.wraps {
            if w.kind != "passphrase" {
                continue;
            }
            // L-12：恶意 vault 可塞 16 个 paranoid 封套放大 KDF；限制尝试次数与累计成本
            attempts += 1;
            if attempts > MAX_PASSPHRASE_KDF_ATTEMPTS {
                return Err(AppError::new(
                    Code::Size,
                    format!("口令封套过多（单次解锁最多尝试 {MAX_PASSPHRASE_KDF_ATTEMPTS} 次 KDF）"),
                ));
            }
            let Some(kdf) = &w.kdf else {
                return Err(AppError::new(Code::Format, "口令封套缺少 KDF 参数"));
            };
            kdf.validate()?;
            total_cost = total_cost.saturating_add(kdf_cost_units(kdf));
            if total_cost > MAX_TOTAL_KDF_COST {
                return Err(AppError::new(Code::Size, "口令封套 KDF 累计成本过高，拒绝解锁（疑似恶意 Vault）"));
            }
            let kek = match derive_kek_passphrase(kdf, passphrase, &w.salt) {
                Ok(k) => k,
                Err(e) => return Err(e),
            };
            match open_master_with(&self.data.vault_id, w, &kek) {
                Ok(m) => {
                    self.master = Some(Zeroizing::new(m));
                    self.touch_now();
                    return Ok(());
                }
                Err(e) => last_err = Some(e),
            }
        }
        let _ = last_err;
        Err(AppError::new(Code::Auth, "Vault 解锁失败：口令错误或封套被篡改"))
    }

    /// 用 32 字节 KEK（来自 OS 密钥链/DPAPI 或 WebAuthn PRF）尝试解开 `raw` 封套
    pub fn unlock_with_kek(&mut self, kek: &[u8; 32]) -> Result<()> {
        for w in &self.data.wraps {
            if w.kind != "raw" {
                continue;
            }
            if let Ok(m) = open_master_with(&self.data.vault_id, w, kek) {
                self.master = Some(Zeroizing::new(m));
                self.touch_now();
                return Ok(());
            }
        }
        Err(AppError::new(Code::Auth, "Vault 解锁失败：KEK 不匹配（密钥链/PRF 输出错误或封套被篡改）"))
    }

    /// 用 32 字节 KEK 只尝试解开指定的 `raw` 封套（例如硬件密钥的 `webauthn-prf` 封套）
    pub fn unlock_with_kek_wrap(&mut self, wrap_id: &str, kek: &[u8; 32]) -> Result<()> {
        let w = self
            .data
            .wraps
            .iter()
            .find(|w| w.id == wrap_id)
            .ok_or_else(|| AppError::new(Code::Usage, format!("解封方式不存在: {wrap_id}")))?;
        if w.kind != "raw" {
            return Err(AppError::new(Code::Usage, format!("{wrap_id} 不是 KEK 封套（kind={}）", w.kind)));
        }
        match open_master_with(&self.data.vault_id, w, kek) {
            Ok(m) => {
                self.master = Some(Zeroizing::new(m));
                self.touch_now();
                Ok(())
            }
            Err(_) => Err(AppError::new(
                Code::Auth,
                "Vault 解锁失败：PRF 派生的 KEK 不匹配（硬件密钥不同、凭证已重注册，或封套被篡改）",
            )),
        }
    }

    // -----------------------------------------------------------------------
    // 解封方式管理
    // -----------------------------------------------------------------------

    pub fn wraps(&self) -> Vec<WrapInfo> {
        self.data
            .wraps
            .iter()
            .map(|w| WrapInfo {
                id: w.id.clone(),
                kind: w.kind.clone(),
                label: w.label.clone(),
                kdf: w.kdf.as_ref().map(|k| k.describe()),
                created: w.created,
            })
            .collect()
    }

    fn add_wrap_raw_key(&mut self, kind: &str, label: Option<&str>, kdf: Option<KdfSpec>, kek: &[u8; 32], salt: Vec<u8>) -> Result<String> {
        let master = *self.master()?;
        let now = now_unix();
        let id = new_wrap_id(&self.data.wraps);
        let nonce = random_array::<12>();
        let mut w = KeyWrap {
            id: id.clone(),
            kind: kind.to_string(),
            label: label.map(|s| s.to_string()),
            kdf,
            salt: b64_encode(&salt),
            nonce: b64_encode(&nonce),
            sealed: String::new(),
            created: now,
        };
        let aad = aad_for_wrap(&self.data.vault_id, &w);
        let sealed = seal(kek, &nonce, &aad, &master)?;
        w.sealed = b64_encode(&sealed);
        self.data.wraps.push(w);
        self.bump();
        self.touch_now();
        Ok(id)
    }

    /// 追加/更换口令解封方式（需要已解锁）
    pub fn add_passphrase_wrap(&mut self, passphrase: &[u8], kdf: KdfSpec) -> Result<String> {
        if passphrase.is_empty() {
            return Err(AppError::new(Code::Usage, "口令不能为空"));
        }
        kdf.validate()?;
        let salt = random_bytes(32);
        let kek = derive_kek_passphrase(&kdf, passphrase, &b64_encode(&salt))?;
        self.add_wrap_raw_key("passphrase", None, Some(kdf), &kek, salt)
    }

    /// 追加 KEK 解封方式（KEK 由调用方保管：OS 密钥链/DPAPI 或 WebAuthn PRF 输出）
    pub fn add_kek_wrap(&mut self, label: &str, kek: &[u8; 32]) -> Result<String> {
        validate_name(label, "封套标签")?;
        let salt = random_bytes(32);
        self.add_wrap_raw_key("raw", Some(label), None, kek, salt)
    }

    /// 移除一个解封方式；最后一个解封方式不允许移除（否则保险库永久不可解封）
    pub fn remove_wrap(&mut self, wrap_id: &str) -> Result<()> {
        if !self.data.wraps.iter().any(|w| w.id == wrap_id) {
            return Err(AppError::new(Code::Usage, format!("解封方式不存在: {wrap_id}")));
        }
        if self.data.wraps.len() <= 1 {
            return Err(AppError::new(Code::Usage, "至少需要保留一个解封方式"));
        }
        self.data.wraps.retain(|w| w.id != wrap_id);
        self.bump();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 密钥条目
    // -----------------------------------------------------------------------

    pub fn keys(&self) -> Vec<KeyInfo> {
        self.data
            .keys
            .iter()
            .map(|k| {
                let status = if k.revoked {
                    "revoked"
                } else if k.replaced_by.is_some() {
                    "rotated"
                } else {
                    "active"
                };
                KeyInfo {
                    id: k.id.clone(),
                    name: k.name.clone(),
                    kind: k.kind.clone(),
                    status: status.to_string(),
                    created: k.created,
                    updated: k.updated,
                    rotated_from: k.rotated_from.clone(),
                    replaced_by: k.replaced_by.clone(),
                    revoked_at: k.revoked_at,
                    revoke_reason: k.revoke_reason.clone(),
                }
            })
            .collect()
    }

    /// 新增一条密钥材料（`material` 必须是 JSON 对象）
    pub fn add_key(&mut self, name: &str, kind: &str, material: &serde_json::Value) -> Result<String> {
        validate_name(name, "密钥名称")?;
        validate_kind(kind)?;
        if !material.is_object() {
            return Err(AppError::new(Code::Usage, "密钥材料必须是 JSON 对象"));
        }
        let master = *self.master()?;
        let now = now_unix();
        let id = new_key_id(&self.data.keys);
        let nonce = random_array::<12>();
        let mut k = StoredKey {
            id: id.clone(),
            name: name.to_string(),
            kind: kind.to_string(),
            created: now,
            updated: now,
            rotated_from: None,
            replaced_by: None,
            revoked: false,
            revoked_at: None,
            revoke_reason: None,
            nonce: b64_encode(&nonce),
            sealed: String::new(),
        };
        let pt = serde_json::to_vec(material)
            .map_err(|e| AppError::new(Code::Internal, format!("密钥材料序列化失败: {e}")))?;
        let aad = aad_for_key(&self.data.vault_id, &k);
        let sealed = seal(&master, &nonce, &aad, &pt)?;
        k.sealed = b64_encode(&sealed);
        self.data.keys.push(k);
        self.bump();
        self.touch_now();
        Ok(id)
    }

    fn open_material(&self, k: &StoredKey) -> Result<serde_json::Value> {
        let master = self.master()?;
        let nonce = decode_nonce(&k.nonce)?;
        let sealed = b64_decode(&k.sealed)?;
        let aad = aad_for_key(&self.data.vault_id, k);
        let pt = open(master, &nonce, &aad, &sealed)
            .map_err(|_| AppError::new(Code::Crypto, "密钥条目解封失败：元数据/密文被篡改或主密钥不匹配"))?;
        serde_json::from_slice(&pt)
            .map_err(|e| AppError::new(Code::Format, format!("密钥材料 JSON 损坏: {e}")))
    }

    fn index_of(&self, id: &str) -> Result<usize> {
        self.data
            .keys
            .iter()
            .position(|k| k.id == id)
            .ok_or_else(|| AppError::new(Code::Usage, format!("密钥条目不存在: {id}")))
    }

    /// 读取密钥材料（需要解锁；已吊销的条目拒绝导出/使用，已轮换的旧条目仍可读——旧文件还要靠它解）
    pub fn get_key_material(&mut self, id: &str) -> Result<serde_json::Value> {
        let idx = self.index_of(id)?;
        if self.is_locked() {
            return Err(AppError::new(Code::Locked, "Vault 已锁定：请先解锁"));
        }
        let k = self.data.keys[idx].clone();
        if k.revoked {
            return Err(AppError::new(Code::Revoked, format!("密钥条目 {id} 已被吊销，拒绝使用")));
        }
        let m = self.open_material(&k)?;
        self.touch_now();
        Ok(m)
    }

    /// 仅读取元信息（不需要解锁）
    pub fn key_info(&self, id: &str) -> Result<KeyInfo> {
        let idx = self.index_of(id)?;
        Ok(self.keys().swap_remove(idx))
    }

    /// 在保持材料不变的前提下改元数据：先用旧 AAD 解封，再用新 AAD 重新封装
    fn mutate_key(&mut self, id: &str, f: impl FnOnce(&mut StoredKey) -> Result<()>) -> Result<()> {
        let idx = self.index_of(id)?;
        let master = *self.master()?;
        let old = self.data.keys[idx].clone();
        let pt = self.open_material(&old)?;
        let mut k = old;
        f(&mut k)?;
        k.updated = now_unix();
        let nonce = random_array::<12>();
        k.nonce = b64_encode(&nonce);
        let pt_bytes = serde_json::to_vec(&pt)
            .map_err(|e| AppError::new(Code::Internal, format!("密钥材料序列化失败: {e}")))?;
        let aad = aad_for_key(&self.data.vault_id, &k);
        let sealed = seal(&master, &nonce, &aad, &pt_bytes)?;
        k.sealed = b64_encode(&sealed);
        self.data.keys[idx] = k;
        self.touch_now();
        Ok(())
    }

    /// 重命名条目
    pub fn rename_key(&mut self, id: &str, new_name: &str) -> Result<()> {
        validate_name(new_name, "密钥名称")?;
        self.mutate_key(id, |k| {
            k.name = new_name.to_string();
            Ok(())
        })?;
        self.bump();
        Ok(())
    }

    /// 轮换：旧条目标记为已轮换（`replaced_by` 指向新条目，旧材料保留以便解历史文件），
    /// 新条目带上 `rotated_from`。旧条目必须处于 active 状态。
    pub fn rotate_key(&mut self, old_id: &str, new_material: &serde_json::Value) -> Result<String> {
        if !new_material.is_object() {
            return Err(AppError::new(Code::Usage, "密钥材料必须是 JSON 对象"));
        }
        let old_idx = self.index_of(old_id)?;
        if self.is_locked() {
            return Err(AppError::new(Code::Locked, "Vault 已锁定：请先解锁"));
        }
        let old_info = self.key_info(old_id)?;
        if old_info.status == "revoked" {
            return Err(AppError::new(Code::Revoked, "已吊销的密钥不能再轮换，请直接新增密钥"));
        }
        if old_info.status == "rotated" {
            return Err(AppError::new(Code::Usage, format!("密钥 {old_id} 已轮换过，不能重复轮换")));
        }
        let master = *self.master()?;
        let now = now_unix();
        let new_id = new_key_id(&self.data.keys);
        // 旧条目：解封 → 改 replaced_by → 用新 AAD 重封
        let old = self.data.keys[old_idx].clone();
        let pt = self.open_material(&old)?;
        let mut old_new = old;
        old_new.replaced_by = Some(new_id.clone());
        old_new.updated = now;
        let ononce = random_array::<12>();
        old_new.nonce = b64_encode(&ononce);
        let opt = serde_json::to_vec(&pt)
            .map_err(|e| AppError::new(Code::Internal, format!("密钥材料序列化失败: {e}")))?;
        let aad = aad_for_key(&self.data.vault_id, &old_new);
        old_new.sealed = b64_encode(&seal(&master, &ononce, &aad, &opt)?);
        self.data.keys[old_idx] = old_new;
        // 新条目
        let nn = random_array::<12>();
        let mut nk = StoredKey {
            id: new_id.clone(),
            name: old_info.name.clone(),
            kind: old_info.kind.clone(),
            created: now,
            updated: now,
            rotated_from: Some(old_id.to_string()),
            replaced_by: None,
            revoked: false,
            revoked_at: None,
            revoke_reason: None,
            nonce: b64_encode(&nn),
            sealed: String::new(),
        };
        let npt = serde_json::to_vec(new_material)
            .map_err(|e| AppError::new(Code::Internal, format!("密钥材料序列化失败: {e}")))?;
        let naad = aad_for_key(&self.data.vault_id, &nk);
        nk.sealed = b64_encode(&seal(&master, &nn, &naad, &npt)?);
        self.data.keys.push(nk);
        self.bump();
        self.touch_now();
        Ok(new_id)
    }

    /// 吊销条目：此后拒绝导出/使用该密钥；不可恢复（新建条目才是新密钥）
    pub fn revoke_key(&mut self, id: &str, reason: Option<&str>) -> Result<()> {
        if let Some(r) = reason {
            if r.len() > 512 {
                return Err(AppError::new(Code::Usage, "吊销原因过长（上限 512 字节）"));
            }
        }
        let now = now_unix();
        self.mutate_key(id, |k| {
            if k.revoked {
                return Err(AppError::new(Code::Usage, "该密钥已经吊销"));
            }
            k.revoked = true;
            k.revoked_at = Some(now);
            k.revoke_reason = reason.map(|s| s.to_string());
            Ok(())
        })?;
        self.bump();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 审计锚点 / 内部
    // -----------------------------------------------------------------------

    pub fn audit_anchor(&self) -> Option<&AuditAnchor> {
        self.data.audit_anchor.as_ref()
    }

    /// 把外部审计日志的链头锚定进保险库文件（随 vault 保存，攻击者截断审计日志后难以同步改锚点）
    pub fn set_audit_anchor(&mut self, anchor: AuditAnchor) {
        if let Some(old) = &self.data.audit_anchor {
            // 防止锚点被回退：只允许条数不减少
            if anchor.entries < old.entries {
                return;
            }
        }
        self.data.audit_anchor = Some(anchor);
        self.bump();
    }

    fn bump(&mut self) {
        self.data.generation = self.data.generation.wrapping_add(1);
        self.data.updated = now_unix();
    }
}

/// L-10：派生出的 KEK 及中间 Vec 均以 `Zeroizing` 承接，drop 时清零。
fn derive_kek_passphrase(kdf: &KdfSpec, passphrase: &[u8], salt_b64: &str) -> Result<Zeroizing<[u8; 32]>> {
    let salt = decode_salt(salt_b64)?;
    let dk = Zeroizing::new(derive_key(kdf, passphrase, &salt, 32)?);
    let mut k = Zeroizing::new([0u8; 32]);
    k.copy_from_slice(&dk);
    Ok(k)
}

/// L-12：单次解锁允许尝试的 passphrase 封套数与累计 KDF 成本预算。
/// 成本单位近似「1 MiB × 1 轮 Argon2」：fast=16、default=192、paranoid=1024；
/// 预算 2048 允许至多 2 个 paranoid 或 10 个 default，配合次数上限 4 阻断恶意放大。
const MAX_PASSPHRASE_KDF_ATTEMPTS: usize = 4;
const MAX_TOTAL_KDF_COST: u64 = 2048;

fn kdf_cost_units(kdf: &KdfSpec) -> u64 {
    match *kdf {
        KdfSpec::Argon2id { m_kib, t, .. } => ((m_kib as u64 / 1024).max(1) * t as u64).max(1),
        KdfSpec::Pbkdf2Sha256 { iterations } => (iterations as u64 / 600_000).max(1),
    }
}

impl VaultFile {
    fn validate(&self) -> Result<()> {
        let bad = |m: &str| AppError::new(Code::Format, format!("Vault 文件非法：{m}"));
        // schema 版本高于本程序支持的版本 → E_UNSUPPORTED（需升级程序），不是文件损坏
        if self.version != VAULT_VERSION {
            return Err(AppError::new(
                Code::Unsupported,
                format!("Vault 文件不兼容：不支持的版本 {}（本程序支持 v{VAULT_VERSION}）", self.version),
            ));
        }
        if self.vault_id.is_empty() || self.vault_id.len() > 64 {
            return Err(bad("vault_id 非法"));
        }
        if self.wraps.is_empty() {
            return Err(bad("没有任何解封方式"));
        }
        if self.wraps.len() > 16 {
            return Err(bad("解封方式过多"));
        }
        let mut ids = std::collections::BTreeSet::new();
        for w in &self.wraps {
            if !ids.insert(w.id.clone()) {
                return Err(bad("解封方式 id 重复"));
            }
            match w.kind.as_str() {
                "passphrase" => {
                    let kdf = w.kdf.as_ref().ok_or_else(|| bad("口令封套缺少 kdf"))?;
                    kdf.validate()?;
                }
                "raw" => {}
                other => {
                    return Err(AppError::new(
                        Code::Unsupported,
                        format!("Vault 文件不兼容：未知解封方式类型 {other}（需要更新版本的 LFEM）"),
                    ))
                }
            }
            decode_salt(&w.salt).map_err(|_| bad("salt 非法"))?;
            decode_nonce(&w.nonce).map_err(|_| bad("nonce 非法"))?;
            let sealed = b64_decode(&w.sealed).map_err(|_| bad("sealed 非法 base64"))?;
            if sealed.len() != 48 {
                return Err(bad("封套密文长度应为 48（32 字节主密钥 + 16 字节 tag）"));
            }
        }
        if self.keys.len() > 10_000 {
            return Err(bad("密钥条目过多"));
        }
        let mut kids = std::collections::BTreeSet::new();
        for k in &self.keys {
            if !kids.insert(k.id.clone()) {
                return Err(bad("密钥 id 重复"));
            }
            // L-04 / CWE-150：与写入侧 validate_name 对称，拒绝含控制字符（如 ANSI 转义）的名称
            validate_name(&k.name, "密钥名称").map_err(|_| bad("密钥名称非法（空/过长/含控制字符）"))?;
            decode_nonce(&k.nonce).map_err(|_| bad("密钥 nonce 非法"))?;
            let sealed = b64_decode(&k.sealed).map_err(|_| bad("密钥密文非法 base64"))?;
            if sealed.len() < 17 || sealed.len() > (8 << 20) {
                return Err(bad("密钥密文长度非法"));
            }
        }
        Ok(())
    }
}

/// 由 Vault 生成一份随机的对称密钥材料（`{"key": "<base64 32B>"}`）
pub fn random_symmetric_material() -> serde_json::Value {
    serde_json::json!({ "key": b64_encode(&random_array::<32>()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast_kdf() -> KdfSpec {
        // 单测用 fast 档，避免每个用例都跑 64MiB Argon2
        KdfSpec::profile("fast").unwrap()
    }

    fn material(tag: &str) -> serde_json::Value {
        serde_json::json!({ "armor": format!("SECRET-{tag}"), "bits": 2048 })
    }

    #[test]
    fn create_save_load_unlock_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.json");
        let mut v = Vault::create(b"master-pw", fast_kdf()).unwrap();
        assert!(!v.is_locked());
        let id = v.add_key("OpenPGP 主密钥", "pgp", &material("a")).unwrap();
        assert_eq!(v.get_key_material(&id).unwrap(), material("a"));
        v.save(&path).unwrap();

        // 磁盘文件里不应出现明文材料
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("SECRET-a"));

        let mut loaded = Vault::load(&path).unwrap();
        assert!(loaded.is_locked());
        assert_eq!(loaded.keys().len(), 1);
        assert_eq!(loaded.get_key_material(&id).unwrap_err().code, Code::Locked);
        assert_eq!(loaded.unlock_with_passphrase(b"wrong").unwrap_err().code, Code::Auth);
        assert!(loaded.is_locked());
        loaded.unlock_with_passphrase(b"master-pw").unwrap();
        assert!(!loaded.is_locked());
        assert_eq!(loaded.get_key_material(&id).unwrap(), material("a"));
        assert_eq!(loaded.key_info(&id).unwrap().status, "active");
    }

    #[test]
    fn kek_wrap_works_and_can_replace_passphrase() {
        let kek = [7u8; 32];
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let id = v.add_key("k", "raw", &material("kek")).unwrap();
        let wid = v.add_kek_wrap("windows-credential-manager", &kek).unwrap();
        assert_eq!(v.wraps().len(), 2);
        let bytes = v.to_json().unwrap().into_bytes();

        // 错误 KEK 解不开
        let mut v2 = Vault::from_bytes(&bytes).unwrap();
        assert_eq!(v2.unlock_with_kek(&[8u8; 32]).unwrap_err().code, Code::Auth);
        v2.unlock_with_kek(&kek).unwrap();
        assert_eq!(v2.get_key_material(&id).unwrap(), material("kek"));

        // 移除口令封套后只能用 KEK 解；最后一个封套不能删
        let mut v3 = Vault::from_bytes(&bytes).unwrap();
        v3.unlock_with_kek(&kek).unwrap();
        v3.remove_wrap("w-1").unwrap();
        assert_eq!(v3.remove_wrap(&wid).unwrap_err().code, Code::Usage);
        let bytes3 = v3.to_json().unwrap().into_bytes();
        let mut v4 = Vault::from_bytes(&bytes3).unwrap();
        assert_eq!(v4.unlock_with_passphrase(b"pw").unwrap_err().code, Code::Auth);
        v4.unlock_with_kek(&kek).unwrap();
        assert!(!v4.is_locked());
    }

    #[test]
    fn webauthn_prf_wrap_unlocks_with_specific_wrap_only() {
        // 模拟「硬件密钥 PRF → HKDF → raw 封套」：只允许用指定封套 id 解，且与 OS KEK 封套互不串用
        let os_kek = [0x11u8; 32];
        let prf_out = [0x5Au8; 32];
        let prf_kek = crate::webauthn::derive_kek_from_prf(&prf_out).unwrap();
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let kid = v.add_key("k", "raw", &material("prf")).unwrap();
        let os_wid = v.add_kek_wrap("windows-credential-manager", &os_kek).unwrap();
        let prf_wid = v.add_kek_wrap("webauthn-prf", &prf_kek).unwrap();
        let bytes = v.to_json().unwrap().into_bytes();

        // 错误 PRF 输出 → KEK 不同 → 指定封套解不开
        let bad_kek = crate::webauthn::derive_kek_from_prf(&[0x5Bu8; 32]).unwrap();
        let mut v1 = Vault::from_bytes(&bytes).unwrap();
        assert_eq!(v1.unlock_with_kek_wrap(&prf_wid, &bad_kek).unwrap_err().code, Code::Auth);
        assert!(v1.is_locked());
        // OS KEK 不能解 webauthn-prf 封套（即使未限定 id 的全量 unlock_with_kek 会遍历 other raw 封套）
        assert_eq!(v1.unlock_with_kek_wrap(&prf_wid, &os_kek).unwrap_err().code, Code::Auth);
        // 非 raw 封套 id → Usage；不存在的 id → Usage
        assert_eq!(v1.unlock_with_kek_wrap("w-1", &prf_kek).unwrap_err().code, Code::Usage);
        assert_eq!(v1.unlock_with_kek_wrap("w-99", &prf_kek).unwrap_err().code, Code::Usage);

        // 正确 PRF 派生 KEK + 指定封套 → 解锁并可取材料
        let mut v2 = Vault::from_bytes(&bytes).unwrap();
        v2.unlock_with_kek_wrap(&prf_wid, &prf_kek).unwrap();
        assert!(!v2.is_locked());
        assert_eq!(v2.get_key_material(&kid).unwrap(), material("prf"));

        // 更换 PRF 封套（重注册）：先移除旧的再加新的，旧材料仍可用新封套解
        let new_prf_kek = crate::webauthn::derive_kek_from_prf(&[0x77u8; 32]).unwrap();
        v2.remove_wrap(&prf_wid).unwrap();
        let new_wid = v2.add_kek_wrap("webauthn-prf", &new_prf_kek).unwrap();
        let bytes2 = v2.to_json().unwrap().into_bytes();
        let mut v3 = Vault::from_bytes(&bytes2).unwrap();
        assert_eq!(v3.unlock_with_kek_wrap(&new_wid, &prf_kek).unwrap_err().code, Code::Auth);
        v3.unlock_with_kek_wrap(&new_wid, &new_prf_kek).unwrap();
        assert_eq!(v3.get_key_material(&kid).unwrap(), material("prf"));
        // OS KEK 封套不受影响
        let mut v4 = Vault::from_bytes(&bytes2).unwrap();
        v4.unlock_with_kek(&os_kek).unwrap();
        assert!(!v4.is_locked());
        // 封套列表里同时有口令 / OS KEK / webauthn-prf
        let labels: Vec<_> = v4.wraps().into_iter().map(|w| w.label.unwrap_or_default()).collect();
        assert!(labels.iter().any(|l| l == "webauthn-prf"));
        assert!(labels.iter().any(|l| l == "windows-credential-manager"));
        assert!(os_wid.starts_with("w-") && prf_wid.starts_with("w-") && os_wid != prf_wid);
    }

    #[test]
    fn auto_lock_after_idle_timeout() {
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let id = v.add_key("k", "raw", &material("lock")).unwrap();
        v.set_auto_lock_secs(60);
        let t0 = now_unix();
        v.touch(t0);
        assert!(!v.tick(t0 + 59));
        assert!(!v.is_locked());
        assert!(v.tick(t0 + 60));
        assert!(v.is_locked());
        assert_eq!(v.get_key_material(&id).unwrap_err().code, Code::Locked);
        // 重新解锁后计时重新开始
        v.unlock_with_passphrase(b"pw").unwrap();
        let t1 = now_unix();
        assert!(v.last_activity() >= t1);
        v.touch(t1);
        assert!(!v.tick(t1 + 30));
        assert!(v.tick(t1 + 61));
        // 禁用自动锁定（0）永不触发
        v.unlock_with_passphrase(b"pw").unwrap();
        v.set_auto_lock_secs(0);
        v.touch(0);
        assert!(!v.tick(u64::MAX / 2));
        assert!(!v.is_locked());
    }

    #[test]
    fn rotate_and_revoke_lifecycle() {
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let old = v.add_key("主密钥", "pgp", &material("v1")).unwrap();
        let new = v.rotate_key(&old, &material("v2")).unwrap();
        assert_ne!(old, new);
        let oi = v.key_info(&old).unwrap();
        assert_eq!(oi.status, "rotated");
        assert_eq!(oi.replaced_by.as_deref(), Some(new.as_str()));
        let ni = v.key_info(&new).unwrap();
        assert_eq!(ni.status, "active");
        assert_eq!(ni.rotated_from.as_deref(), Some(old.as_str()));
        // 旧密钥仍可解历史数据，新密钥是新材料
        assert_eq!(v.get_key_material(&old).unwrap(), material("v1"));
        assert_eq!(v.get_key_material(&new).unwrap(), material("v2"));
        // 已轮换的条目不能再轮换
        assert_eq!(v.rotate_key(&old, &material("v3")).unwrap_err().code, Code::Usage);

        // 吊销新密钥
        v.revoke_key(&new, Some("疑似泄露")).unwrap();
        let ri = v.key_info(&new).unwrap();
        assert_eq!(ri.status, "revoked");
        assert_eq!(ri.revoke_reason.as_deref(), Some("疑似泄露"));
        assert_eq!(v.get_key_material(&new).unwrap_err().code, Code::Revoked);
        assert_eq!(v.revoke_key(&new, None).unwrap_err().code, Code::Usage);
        assert_eq!(v.rotate_key(&new, &material("v3")).unwrap_err().code, Code::Revoked);

        // 锁定后不能轮换/吊销
        v.lock();
        assert_eq!(v.rotate_key(&old, &material("x")).unwrap_err().code, Code::Locked);
        assert_eq!(v.revoke_key(&new, None).unwrap_err().code, Code::Locked);
    }

    #[test]
    fn locked_vault_refuses_mutations() {
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let id = v.add_key("k", "raw", &material("m")).unwrap();
        let bytes = v.to_json().unwrap().into_bytes();
        let mut locked = Vault::from_bytes(&bytes).unwrap();
        assert_eq!(locked.add_key("x", "raw", &material("x")).unwrap_err().code, Code::Locked);
        assert_eq!(locked.rotate_key(&id, &material("x")).unwrap_err().code, Code::Locked);
        assert_eq!(locked.revoke_key(&id, None).unwrap_err().code, Code::Locked);
        assert_eq!(locked.add_kek_wrap("l", &[1u8; 32]).unwrap_err().code, Code::Locked);
        // rename 在锁定时也是 Locked
        assert_eq!(locked.rename_key(&id, "y").unwrap_err().code, Code::Locked);
    }

    #[test]
    fn tampering_with_metadata_or_ciphertext_is_detected() {
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let id = v.add_key("k", "raw", &material("tamper")).unwrap();
        let json = v.to_json().unwrap();

        // 1) 改密钥名称（元数据在 AAD 里）→ 解锁成功但解封失败
        let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        doc["keys"][0]["name"] = serde_json::json!("改名了");
        let mut t = Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap();
        t.unlock_with_passphrase(b"pw").unwrap();
        assert_eq!(t.get_key_material(&id).unwrap_err().code, Code::Crypto);

        // 2) 反转吊销标志 → 解封失败（不会把吊销悄悄变成未吊销）
        let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        doc["keys"][0]["revoked"] = serde_json::json!(true);
        let mut t = Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap();
        t.unlock_with_passphrase(b"pw").unwrap();
        assert_eq!(t.get_key_material(&id).unwrap_err().code, Code::Revoked); // 直接按吊销拒绝
        // 3) 改密文一个字节 → Crypto 失败
        let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        let sealed = doc["keys"][0]["sealed"].as_str().unwrap().to_string();
        let mut raw = b64_decode(&sealed).unwrap();
        raw[0] ^= 0x01;
        doc["keys"][0]["sealed"] = serde_json::json!(b64_encode(&raw));
        let mut t = Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap();
        t.unlock_with_passphrase(b"pw").unwrap();
        assert_eq!(t.get_key_material(&id).unwrap_err().code, Code::Crypto);

        // 4) 改封套密文 → 口令解锁失败（Auth）
        let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        let sealed = doc["wraps"][0]["sealed"].as_str().unwrap().to_string();
        let mut raw = b64_decode(&sealed).unwrap();
        raw[5] ^= 0x10;
        doc["wraps"][0]["sealed"] = serde_json::json!(b64_encode(&raw));
        let mut t = Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap();
        assert_eq!(t.unlock_with_passphrase(b"pw").unwrap_err().code, Code::Auth);
    }

    #[test]
    fn rename_persists_and_reseals() {
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let id = v.add_key("旧名字", "raw", &material("r")).unwrap();
        v.rename_key(&id, "新名字").unwrap();
        assert_eq!(v.key_info(&id).unwrap().name, "新名字");
        assert_eq!(v.get_key_material(&id).unwrap(), material("r"));
        let bytes = v.to_json().unwrap().into_bytes();
        let mut v2 = Vault::from_bytes(&bytes).unwrap();
        v2.unlock_with_passphrase(b"pw").unwrap();
        assert_eq!(v2.get_key_material(&id).unwrap(), material("r"));
        assert_eq!(v2.rename_key(&id, "  ").unwrap_err().code, Code::Usage);
    }

    #[test]
    fn audit_anchor_cannot_move_backwards() {
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        v.set_audit_anchor(AuditAnchor { entries: 5, head_hash: "a".repeat(64) });
        v.set_audit_anchor(AuditAnchor { entries: 3, head_hash: "b".repeat(64) });
        assert_eq!(v.audit_anchor().unwrap().entries, 5);
        v.set_audit_anchor(AuditAnchor { entries: 6, head_hash: "c".repeat(64) });
        assert_eq!(v.audit_anchor().unwrap().entries, 6);
    }

    #[test]
    fn rejects_malformed_vault_files() {
        assert_eq!(Vault::from_bytes(b"not json").unwrap_err().code, Code::Format);
        let mut v = Vault::create(b"pw", fast_kdf()).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&v.to_json().unwrap()).unwrap();
        doc["wraps"] = serde_json::json!([]);
        assert_eq!(Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap_err().code, Code::Format);
        let mut doc: serde_json::Value = serde_json::from_str(&v.to_json().unwrap()).unwrap();
        doc["version"] = serde_json::json!(99);
        assert_eq!(Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap_err().code, Code::Unsupported);
        // 未知解封方式类型（未来版本新增）→ E_UNSUPPORTED 而非 E_FORMAT
        let mut doc: serde_json::Value = serde_json::from_str(&v.to_json().unwrap()).unwrap();
        doc["wraps"][0]["kind"] = serde_json::json!("future-kind");
        assert_eq!(Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap_err().code, Code::Unsupported);
        // 口令封套缺 kdf
        v.add_key("k", "raw", &material("x")).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&v.to_json().unwrap()).unwrap();
        doc["wraps"][0]["kdf"] = serde_json::Value::Null;
        assert_eq!(Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap_err().code, Code::Format);
        // L-04：加载侧拒绝含 ANSI 转义/控制字符的密钥名称（终端输出注入）
        let mut v2 = Vault::create(b"pw", fast_kdf()).unwrap();
        v2.add_key("normal", "raw", &material("m")).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&v2.to_json().unwrap()).unwrap();
        doc["keys"][0]["name"] = serde_json::json!("\u{001b}[31mFAKE ERROR\u{001b}[0m");
        assert_eq!(Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap_err().code, Code::Format);
    }

    /// L-04：两个句柄指向同一文件时，后保存者必须发现外部 generation 推进并拒绝覆盖
    #[test]
    fn concurrent_save_refuses_to_overwrite_other_process_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.json");
        let mut a = Vault::create(b"pw", fast_kdf()).unwrap();
        a.save(&path).unwrap();
        let mut b = Vault::load(&path).unwrap();
        b.unlock_with_passphrase(b"pw").unwrap();

        a.add_key("from-a", "raw", &material("a")).unwrap();
        a.save(&path).unwrap();
        b.add_key("from-b", "raw", &material("b")).unwrap();
        let e = match b.save(&path) { Err(e) => e, Ok(_) => panic!("应拒绝覆盖其他进程的修改") };
        assert_eq!(e.code, Code::Locked, "{e}");
        // 磁盘上仍保留 A 的条目，无锁文件残留
        let disk = Vault::load(&path).unwrap();
        assert_eq!(disk.keys().len(), 1);
        assert_eq!(disk.keys()[0].name, "from-a");
        assert!(!path.with_file_name(".vault.json.lfem-lock").exists());
    }

    /// L-12：恶意 Vault 塞入 16 个口令封套时，解锁在 4 次 KDF 内快速拒绝
    #[test]
    fn unlock_with_passphrase_caps_kdf_attempts() {
        let v = Vault::create(b"pw", fast_kdf()).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&v.to_json().unwrap()).unwrap();
        let wrap = doc["wraps"][0].clone();
        let mut wraps = Vec::new();
        for i in 0..16 {
            let mut w = wrap.clone();
            w["id"] = serde_json::json!(format!("w-{i}"));
            wraps.push(w);
        }
        doc["wraps"] = serde_json::Value::Array(wraps);
        let mut malicious = Vault::from_bytes(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap();
        let start = std::time::Instant::now();
        let e = match malicious.unlock_with_passphrase(b"wrong") {
            Err(e) => e,
            Ok(_) => panic!("不应通过解锁"),
        };
        assert_eq!(e.code, Code::Size, "{e}");
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "KDF 放大未被及时阻断");
        // 预算换算：fast=16 / default=192 / paranoid=1024，预算 2048
        assert_eq!(kdf_cost_units(&fast_kdf()), 16);
        assert_eq!(kdf_cost_units(&KdfSpec::argon2id_default()), 192);
        assert_eq!(kdf_cost_units(&KdfSpec::profile("paranoid").unwrap()), 1024);
    }
}
