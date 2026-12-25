//! 哈希链审计日志（防篡改、可离线校验）。
//!
//! 每条记录：`seq` 从 0 递增；`hash = SHA-256("LFEM-AUDIT-V1" || 规范化字段...)`，
//! 其中 `prev_hash` 指向上一条记录的 `hash`（首条为 64 个 `0`）。任何一条记录被改动、
//! 删除或调换顺序，都会让其后所有记录的链校验失败。
//!
//! 已知边界（写进威胁模型）：本地攻击者若拥有整个文件，可以**截断尾部**并重算整条链；
//! 因此把链头 `head_hash` 另存到 Vault 封套 / OS 凭据管理器 / 外部见证（如打印/邮件）即可
//! 检测截断。`AuditLog::anchor()` 给出当前的链头与条数供外部锚定。

use crate::error::{AppError, Code, Result};
use crate::file_lock::FileLock;
use crate::util::now_unix;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const DOMAIN: &str = "LFEM-AUDIT-V1";
/// 审计条目 schema 版本。与 `DOMAIN` 的 v1 一起构成「审计格式代际」；
/// 该字段**不参与哈希**（`compute_hash` 仍只覆盖 6 个 v1 字段），因此旧日志可以原样读入，
/// 新增字段（带 serde 默认值）不会破坏既有哈希链。
pub const AUDIT_SCHEMA_VERSION: u32 = 1;
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// 安全（M-02）：单个日志文件的最大条数。超出即拒绝，防止恶意超大文件造成内存放大。
pub const MAX_ENTRIES: usize = 2_000_000;
/// 安全（M-02）：单行 JSON 的最大字节数。正常条目远小于此值；details 超大的写入在 append 侧同样受限。
pub const MAX_LINE_BYTES: usize = 64 * 1024;
/// 安全（M-02）：整个日志文件的最大字节数（条数上限 × 行上限的保守乘积，先于读取检查）。
pub const MAX_FILE_BYTES: u64 = MAX_ENTRIES as u64 * MAX_LINE_BYTES as u64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuditEntry {
    /// schema 版本：缺省为 1（v1 旧日志没有这个字段，`#[serde(default)]` 补 1）。
    /// **不参与哈希**，仅用于让读取方判断条目的字段布局代际。
    #[serde(default = "default_schema_version")]
    pub schema: u32,
    pub seq: u64,
    pub time: u64,
    /// 事件名，如 `vault.unlock` / `vault.key.rotate` / `container.encrypt`
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// 结构化细节（JSON 对象；序列化时键按字典序，保证哈希可复现）
    #[serde(default)]
    pub details: serde_json::Value,
    pub prev_hash: String,
    pub hash: String,
}

fn default_schema_version() -> u32 {
    AUDIT_SCHEMA_VERSION
}

/// 对外锚点：链头哈希 + 记录条数
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditAnchor {
    pub entries: u64,
    pub head_hash: String,
}

/// 规范化写出 JSON：对象键按字典序排序、无多余空白，与 serde_json 的紧凑输出格式一致。
/// 不能依赖 `serde_json::Map` 的迭代顺序——工作区里任一 crate 打开 `preserve_order`
/// 都会把 Map 变成插入序（feature 统一），导致同一份详情因键顺序不同而算出不同哈希。
fn canonical_write(v: &serde_json::Value, out: &mut String) {
    match v {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(true) => out.push_str("true"),
        serde_json::Value::Bool(false) => out.push_str("false"),
        serde_json::Value::Number(n) => out.push_str(&n.to_string()),
        serde_json::Value::String(s) => {
            if let Ok(t) = serde_json::to_string(s) {
                out.push_str(&t);
            }
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_write(x, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if let Ok(t) = serde_json::to_string(*k) {
                    out.push_str(&t);
                }
                out.push(':');
                canonical_write(&map[*k], out);
            }
            out.push('}');
        }
    }
}

fn canonical_details(v: &serde_json::Value) -> Result<String> {
    let mut out = String::new();
    canonical_write(v, &mut out);
    Ok(out)
}

fn compute_hash(
    seq: u64,
    time: u64,
    event: &str,
    actor: Option<&str>,
    details: &serde_json::Value,
    prev: &str,
) -> Result<String> {
    let mut h = Sha256::new();
    h.update(DOMAIN.as_bytes());
    // 各字段带长度前缀，杜绝字段拼接歧义
    for part in [
        seq.to_string(),
        time.to_string(),
        event.to_string(),
        actor.unwrap_or("").to_string(),
        canonical_details(details)?,
        prev.to_string(),
    ] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    Ok(hex::encode(h.finalize()))
}

impl AuditEntry {
    pub fn compute_hash(&self) -> Result<String> {
        compute_hash(self.seq, self.time, &self.event, self.actor.as_deref(), &self.details, &self.prev_hash)
    }
}

/// 校验一组连续记录的链完整性（seq 从 0 递增、prev_hash 衔接、hash 正确）
pub fn verify_entries(entries: &[AuditEntry]) -> Result<()> {
    let mut prev = GENESIS_HASH.to_string();
    for (i, e) in entries.iter().enumerate() {
        verify_one(e, i as u64, &prev)?;
        prev = e.hash.clone();
    }
    Ok(())
}

#[derive(Debug)]
/// 内存中的审计日志；`path` 为 `Some` 时每次追加都同步落盘（append + flush + sync_data）
pub struct AuditLog {
    entries: Vec<AuditEntry>,
    path: Option<PathBuf>,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditLog {
    pub fn new() -> Self {
        AuditLog { entries: Vec::new(), path: None }
    }

    /// 解析 JSONL 文本并校验整条链。
    /// 安全（M-02）：条数在 push 之前检查；单行字节数受限，防内存放大。
    pub fn from_jsonl(text: &str) -> Result<Self> {
        let mut entries = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line.len() > MAX_LINE_BYTES {
                return Err(AppError::new(Code::Size, format!("审计日志第 {} 行过长（> {} 字节）", i + 1, MAX_LINE_BYTES)));
            }
            if entries.len() >= MAX_ENTRIES {
                return Err(AppError::new(Code::Size, format!("审计日志记录过多（> {MAX_ENTRIES} 条）")));
            }
            let e: AuditEntry = serde_json::from_str(line)
                .map_err(|e| AppError::new(Code::Format, format!("审计日志第 {} 行不是合法 JSON: {e}", i + 1)))?;
            entries.push(e);
        }
        verify_entries(&entries)?;
        Ok(AuditLog { entries, path: None })
    }

    /// 打开（或创建）日志文件：文件存在则加载并校验，不存在则从空日志开始。
    /// 安全（M-02）：读取前先按文件元数据检查大小上限，避免把超大文件整份读进内存。
    pub fn open(path: &Path) -> Result<Self> {
        if path.exists() {
            let meta = std::fs::metadata(path)?;
            if meta.len() > MAX_FILE_BYTES {
                return Err(AppError::new(
                    Code::Size,
                    format!("审计日志文件过大（{} 字节，上限 {MAX_FILE_BYTES}）", meta.len()),
                ));
            }
            let text = std::fs::read_to_string(path)?;
            let mut l = Self::from_jsonl(&text)?;
            l.path = Some(path.to_path_buf());
            Ok(l)
        } else {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            // 先以追加模式创建文件，确保目录可写（后续写入失败能尽早暴露）
            OpenOptions::new().create(true).append(true).open(path)?;
            Ok(AuditLog { entries: Vec::new(), path: Some(path.to_path_buf()) })
        }
    }

    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn head_hash(&self) -> String {
        self.entries.last().map(|e| e.hash.clone()).unwrap_or_else(|| GENESIS_HASH.to_string())
    }

    pub fn anchor(&self) -> AuditAnchor {
        AuditAnchor { entries: self.entries.len() as u64, head_hash: self.head_hash() }
    }

    /// 追加一条记录（时间取当前 Unix 秒）；落盘失败时内存状态不前进
    pub fn append(&mut self, event: &str, actor: Option<&str>, details: serde_json::Value) -> Result<&AuditEntry> {
        self.append_at(now_unix(), event, actor, details)
    }

    /// O(1) 从文件尾部读取最后一条完整记录的链头哈希（L-04 并发写一致性检查）
    fn disk_head_hash(path: &Path) -> Result<String> {
        let len = std::fs::metadata(path)?.len();
        if len == 0 {
            return Ok(GENESIS_HASH.to_string());
        }
        let take = len.min((MAX_LINE_BYTES + 1) as u64);
        let mut f = File::open(path)?;
        f.seek(SeekFrom::End(-(take as i64)))?;
        let mut buf = Vec::with_capacity(take as usize);
        f.take(take).read_to_end(&mut buf)?;
        let end = buf.iter().rposition(|&b| b == b'\n').unwrap_or(buf.len());
        let start = buf[..end].iter().rposition(|&b| b == b'\n').map(|p| p + 1).unwrap_or(0);
        let last = &buf[start..end];
        if last.is_empty() {
            return Ok(GENESIS_HASH.to_string());
        }
        let e: AuditEntry = serde_json::from_slice(last)
            .map_err(|e| AppError::new(Code::Format, format!("审计日志尾部记录损坏: {e}")))?;
        Ok(e.hash)
    }

    /// 追加一条带显式时间戳的记录（测试/导入历史用）
    pub fn append_at(
        &mut self,
        time: u64,
        event: &str,
        actor: Option<&str>,
        details: serde_json::Value,
    ) -> Result<&AuditEntry> {
        if event.is_empty() || event.len() > 128 {
            return Err(AppError::new(Code::Usage, "审计事件名长度应在 1..=128"));
        }
        if !details.is_object() && !details.is_null() {
            return Err(AppError::new(Code::Usage, "审计详情必须是 JSON 对象"));
        }
        let seq = self.entries.len() as u64;
        let prev_hash = self.head_hash();
        let details = if details.is_null() { serde_json::json!({}) } else { details };
        let hash = compute_hash(seq, time, event, actor, &details, &prev_hash)?;
        let entry = AuditEntry {
            schema: AUDIT_SCHEMA_VERSION,
            seq,
            time,
            event: event.to_string(),
            actor: actor.map(|s| s.to_string()),
            details,
            prev_hash: prev_hash.clone(),
            hash,
        };
        if let Some(path) = &self.path {
            // L-04：跨进程协作锁 + 链头一致性检查，避免并发追加造成 seq 冲突/断链
            let _lock = FileLock::acquire(path)?;
            let disk_head = Self::disk_head_hash(path)?;
            if disk_head != prev_hash {
                return Err(AppError::new(
                    Code::Trust,
                    "审计日志已被其他进程追加（链头不一致），请重新加载后再写",
                ));
            }
            let line = serde_json::to_string(&entry)
                .map_err(|e| AppError::new(Code::Internal, format!("审计记录序列化失败: {e}")))?;
            // 安全（M-02）：写入侧同样限制单行大小，保证自己产出的文件永远能被读取侧接受
            if line.len() > MAX_LINE_BYTES {
                return Err(AppError::new(
                    Code::Size,
                    format!("审计详情过大：单条记录 {} 字节，上限 {MAX_LINE_BYTES}（请精简 details）", line.len()),
                ));
            }
            let mut f: File = OpenOptions::new().create(true).append(true).open(path)?;
            f.write_all(line.as_bytes())?;
            f.write_all(b"\n")?;
            f.sync_data()?;
        }
        self.entries.push(entry);
        Ok(self.entries.last().expect("just pushed"))
    }

    /// 校验磁盘上的日志文件，返回记录条数与链头哈希（调用方无需再 open 一遍）。
    /// 安全（M-02）：流式逐行校验，内存 O(1)——不再把全部条目收进 Vec；
    /// 条数/单行长度/文件总大小均有上限，恶意超大文件只会得到 E_SIZE 而非 OOM。
    pub fn verify_file(path: &Path) -> Result<(usize, String)> {
        let meta = std::fs::metadata(path)?;
        if meta.len() > MAX_FILE_BYTES {
            return Err(AppError::new(
                Code::Size,
                format!("审计日志文件过大（{} 字节，上限 {MAX_FILE_BYTES}）", meta.len()),
            ));
        }
        let f = File::open(path)?;
        let mut reader = BufReader::new(f);
        let mut prev = GENESIS_HASH.to_string();
        let mut count = 0usize;
        let mut line = String::new();
        let mut line_no = 0usize;
        loop {
            line.clear();
            // take 限制单行读取量：超长行读满上限+1 字节即拒绝，不会整行吞进内存
            let n = (&mut reader).take(MAX_LINE_BYTES as u64 + 1).read_line(&mut line)?;
            if n == 0 {
                break;
            }
            line_no += 1;
            if !line.ends_with('\n') && n > MAX_LINE_BYTES {
                return Err(AppError::new(
                    Code::Size,
                    format!("审计日志第 {line_no} 行过长（> {MAX_LINE_BYTES} 字节）"),
                ));
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if count >= MAX_ENTRIES {
                return Err(AppError::new(Code::Size, format!("审计日志记录过多（> {MAX_ENTRIES} 条）")));
            }
            let e: AuditEntry = serde_json::from_str(trimmed)
                .map_err(|err| AppError::new(Code::Format, format!("审计日志第 {line_no} 行不是合法 JSON: {err}")))?;
            verify_one(&e, count as u64, &prev)?;
            prev = e.hash;
            count += 1;
        }
        Ok((count, prev))
    }
}

/// 校验单条记录与链的衔接（seq 位置、prev_hash、schema 代际、记录哈希）。
/// `verify_entries` 与流式 `verify_file` 共用，保证两条路径判据完全一致。
fn verify_one(e: &AuditEntry, expect_seq: u64, prev: &str) -> Result<()> {
    if e.seq != expect_seq {
        return Err(AppError::new(
            Code::Format,
            format!("审计日志序号断裂：位置 {expect_seq} 处期望 seq={expect_seq}，实际 {}", e.seq),
        ));
    }
    if e.prev_hash != prev {
        return Err(AppError::new(
            Code::Format,
            format!("审计日志哈希链断裂：seq={} 的 prev_hash 不匹配", e.seq),
        ));
    }
    // schema 版本：高于本程序支持 → E_UNSUPPORTED（需升级 LFEM）；0 是非法值 → E_FORMAT。
    // schema 不参与哈希，所以它只做「代际提示」，不构成防篡改字段。
    if e.schema == 0 {
        return Err(AppError::new(
            Code::Format,
            format!("审计日志 seq={} 的 schema 版本非法（0）", e.seq),
        ));
    }
    if e.schema > AUDIT_SCHEMA_VERSION {
        return Err(AppError::new(
            Code::Unsupported,
            format!(
                "审计日志 seq={} 的 schema 版本为 v{}，本程序只支持到 v{}（请升级 LFEM）",
                e.seq, e.schema, AUDIT_SCHEMA_VERSION
            ),
        ));
    }
    let calc = e.compute_hash()?;
    if calc != e.hash {
        return Err(AppError::new(
            Code::Format,
            format!("审计日志被篡改：seq={} 的记录哈希不匹配", e.seq),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn chain_appends_and_verifies() {
        let mut log = AuditLog::new();
        log.append_at(100, "vault.create", Some("user"), serde_json::json!({"algo": "argon2id"})).unwrap();
        log.append_at(101, "vault.key.add", Some("user"), serde_json::json!({"id": "k1"})).unwrap();
        log.append_at(102, "vault.lock", None, serde_json::json!({})).unwrap();
        assert_eq!(log.len(), 3);
        verify_entries(log.entries()).unwrap();
        assert_eq!(log.entries()[0].prev_hash, GENESIS_HASH);
        assert_eq!(log.entries()[1].prev_hash, log.entries()[0].hash);
        assert_eq!(log.head_hash(), log.entries()[2].hash);
        // 详情键顺序不影响哈希（规范化）
        let mut log2 = AuditLog::new();
        log2.append_at(100, "x", None, serde_json::json!({"b": 1, "a": 2})).unwrap();
        let mut log3 = AuditLog::new();
        log3.append_at(100, "x", None, serde_json::json!({"a": 2, "b": 1})).unwrap();
        assert_eq!(log2.head_hash(), log3.head_hash());
    }

    #[test]
    fn tamper_is_detected() {
        let mut log = AuditLog::new();
        for i in 0..5 {
            log.append_at(1000 + i, "evt", Some("a"), serde_json::json!({"i": i})).unwrap();
        }
        // 改事件名
        let mut bad = log.entries().to_vec();
        bad[2].event = "evt2".into();
        assert!(verify_entries(&bad).is_err());
        // 改详情
        let mut bad = log.entries().to_vec();
        bad[1].details = serde_json::json!({"i": 99});
        assert!(verify_entries(&bad).is_err());
        // 改时间
        let mut bad = log.entries().to_vec();
        bad[0].time += 1;
        assert!(verify_entries(&bad).is_err());
        // 删除中间一条
        let mut bad = log.entries().to_vec();
        bad.remove(2);
        assert!(verify_entries(&bad).is_err());
        // 调换两条
        let mut bad = log.entries().to_vec();
        bad.swap(1, 3);
        assert!(verify_entries(&bad).is_err());
        // 原样校验通过
        verify_entries(log.entries()).unwrap();
    }

    #[test]
    fn file_append_reload_and_verify() {
        let dir = tmpdir();
        let path = dir.path().join("audit.jsonl");
        {
            let mut log = AuditLog::open(&path).unwrap();
            log.append("vault.create", Some("alice"), serde_json::json!({"n": 1})).unwrap();
            log.append("vault.unlock", Some("alice"), serde_json::json!({})).unwrap();
            let a = log.anchor();
            assert_eq!(a.entries, 2);
        }
        // 重新打开：链校验通过且 head 一致
        let mut again = AuditLog::open(&path).unwrap();
        assert_eq!(again.len(), 2);
        again.append("vault.key.rotate", Some("alice"), serde_json::json!({"id": "k1"})).unwrap();
        assert_eq!(AuditLog::verify_file(&path).unwrap().0, 3);
        // 直接改文件内容 → 校验失败
        let text = std::fs::read_to_string(&path).unwrap();
        let tampered = text.replacen("vault.unlock", "vault.unlok", 1);
        std::fs::write(&path, tampered).unwrap();
        let e = AuditLog::open(&path).unwrap_err();
        assert_eq!(e.code, Code::Format);
        assert!(AuditLog::verify_file(&path).is_err());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(AuditLog::from_jsonl("not json").is_err());
        let mut log = AuditLog::new();
        assert!(log.append("", None, serde_json::json!({})).is_err());
        assert!(log.append("evt", None, serde_json::json!([1, 2])).is_err());
        assert_eq!(log.len(), 0);
    }

    #[test]
    fn schema_version_is_forward_compatible_and_not_hashed() {
        // 新写入的条目带 schema=1
        let mut log = AuditLog::new();
        log.append_at(100, "vault.create", Some("u"), serde_json::json!({"a": 1})).unwrap();
        assert_eq!(log.entries()[0].schema, AUDIT_SCHEMA_VERSION);

        // 去掉 schema 字段（模拟 v1 旧日志）仍能读、能验，且默认补 1
        let jsonl = serde_json::to_string(&log.entries()[0]).unwrap();
        let legacy_line = jsonl.replace("\"schema\":1,", "");
        assert!(!legacy_line.contains("\"schema\""));
        let parsed: AuditEntry = serde_json::from_str(&legacy_line).unwrap();
        assert_eq!(parsed.schema, AUDIT_SCHEMA_VERSION);
        assert_eq!(parsed.hash, log.entries()[0].hash, "schema 不参与哈希，旧日志哈希必须保持一致");
        let restored = AuditLog::from_jsonl(&legacy_line).unwrap();
        assert_eq!(restored.len(), 1);

        // schema 被改成更高版本（未来日志）→ E_UNSUPPORTED，而不是 E_FORMAT
        let future_line = jsonl.replace("\"schema\":1,", "\"schema\":99,");
        let e = AuditLog::from_jsonl(&future_line).unwrap_err();
        assert_eq!(e.code, Code::Unsupported);
        // schema=0 是非法值 → E_FORMAT
        let zero_line = jsonl.replace("\"schema\":1,", "\"schema\":0,");
        let e0 = AuditLog::from_jsonl(&zero_line).unwrap_err();
        assert_eq!(e0.code, Code::Format);
    }

    /// 安全回归（M-02）：超长单行必须快速拒绝（E_SIZE），不得整份吞进内存。
    #[test]
    fn oversized_line_is_rejected_with_size() {
        let dir = tmpdir();
        let path = dir.path().join("audit.jsonl");
        // 1 MiB 的垃圾行（> 64 KiB 上限）
        let huge = "x".repeat(1 << 20);
        std::fs::write(&path, format!("{huge}\n")).unwrap();
        let e = AuditLog::verify_file(&path).unwrap_err();
        assert_eq!(e.code, Code::Size, "{e}");
        let e2 = AuditLog::open(&path).unwrap_err();
        assert_eq!(e2.code, Code::Size, "{e2}");
        let e3 = AuditLog::from_jsonl(&huge).unwrap_err();
        assert_eq!(e3.code, Code::Size, "{e3}");
        // 合法首条 + 超长第二行：同样拒绝
        let mut log = AuditLog::new();
        log.append_at(100, "evt", None, serde_json::json!({})).unwrap();
        let first = serde_json::to_string(&log.entries()[0]).unwrap();
        std::fs::write(&path, format!("{first}\n{huge}\n")).unwrap();
        assert_eq!(AuditLog::verify_file(&path).unwrap_err().code, Code::Size);
    }

    /// 安全回归（M-02）：写入侧限制单条大小——details 过大时 append 拒绝且内存/磁盘不前进。
    #[test]
    fn append_rejects_oversized_details_without_advancing() {
        let dir = tmpdir();
        let path = dir.path().join("audit.jsonl");
        let mut log = AuditLog::open(&path).unwrap();
        let big = serde_json::json!({ "blob": "a".repeat(MAX_LINE_BYTES) });
        let e = log.append("evt", None, big).unwrap_err();
        assert_eq!(e.code, Code::Size, "{e}");
        assert_eq!(log.len(), 0);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0, "拒绝后不得写盘");
        // 正常大小仍可追加
        log.append("evt", None, serde_json::json!({ "ok": 1 })).unwrap();
        assert_eq!(log.len(), 1);
    }

    /// 安全回归（M-02）：流式 verify_file 与内存 verify_entries 判据一致，
    /// 且返回的链头与 open 后 head_hash 相同（调用方无需二次读取）。
    #[test]
    fn streaming_verify_matches_in_memory_and_returns_head() {
        let dir = tmpdir();
        let path = dir.path().join("audit.jsonl");
        let mut log = AuditLog::open(&path).unwrap();
        for i in 0..50u64 {
            log.append_at(1000 + i, "evt", Some("u"), serde_json::json!({ "i": i })).unwrap();
        }
        let (n, head) = AuditLog::verify_file(&path).unwrap();
        assert_eq!(n, 50);
        assert_eq!(head, log.head_hash());
        // 篡改中间一条 → 流式校验同样失败（E_FORMAT）
        let text = std::fs::read_to_string(&path).unwrap();
        let tampered = text.replacen("\"i\":25", "\"i\":26", 1);
        std::fs::write(&path, tampered).unwrap();
        assert_eq!(AuditLog::verify_file(&path).unwrap_err().code, Code::Format);
        // 空文件 → (0, GENESIS)
        let empty = dir.path().join("empty.jsonl");
        std::fs::write(&empty, "").unwrap();
        assert_eq!(AuditLog::verify_file(&empty).unwrap(), (0, GENESIS_HASH.to_string()));
    }

    /// 安全回归（L-04）：并发句柄写同一日志时，链头不一致者必须拒绝追加，不得破坏哈希链
    #[test]
    fn append_detects_other_writer_head_change() {
        let dir = tmpdir();
        let path = dir.path().join("audit.jsonl");
        let mut log1 = AuditLog::open(&path).unwrap();
        let mut log2 = AuditLog::open(&path).unwrap();
        log1.append_at(1000, "first", None, serde_json::json!({})).unwrap();
        let e = match log2.append_at(1001, "second", None, serde_json::json!({})) {
            Err(e) => e,
            Ok(_) => panic!("应拒绝在过期链头上追加"),
        };
        assert_eq!(e.code, Code::Trust, "{e}");
        assert_eq!(log2.len(), 0, "拒绝后内存状态不得前进");
        let (n, head) = AuditLog::verify_file(&path).unwrap();
        assert_eq!(n, 1);
        assert_eq!(head, log1.head_hash());
        assert!(!path.with_file_name(".audit.jsonl.lfem-lock").exists());
    }
}
