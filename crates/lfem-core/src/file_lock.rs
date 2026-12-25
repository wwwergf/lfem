//! 跨进程协作锁（审计 L-04）：基于目标文件同目录的独占锁文件，纯 std 实现、零 unsafe。
//!
//! - 正常并发写入通过 `create_new(true)` 串行化，避免 Vault 覆盖丢条目与审计链交错；
//! - 锁文件写入 `pid-hex` 令牌，Drop 时仅在令牌仍属于自己时删除，避免误删后继者；
//! - 进程被强杀时锁文件会残留，超过 30 秒按 stale 回收，不会永久堵塞；
//! - 注意：这是用户态协作锁，不防御恶意绕过锁文件直接改写目标文件的攻击者（威胁模型 B1 已可直改文件）。

use crate::error::{AppError, Code, Result};
use crate::util::{hex_encode, random_array};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

/// 崩溃残留锁的回收时间
pub const STALE_LOCK_SECS: u64 = 30;
const RETRY_TIMES: usize = 20;
const RETRY_INTERVAL_MS: u64 = 50;

/// 持有期间阻止其他协作者写入同一目标文件；Drop 自动释放。
#[derive(Debug)]
pub struct FileLock {
    lock_path: PathBuf,
    token: String,
}

impl FileLock {
    /// 获取目标文件的协作锁；超时返回 `Code::Locked`。
    pub fn acquire(target: &Path) -> Result<Self> {
        let lock_path = lock_file_for(target);
        if let Some(parent) = lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let token = format!("{}-{}", std::process::id(), hex_encode(&random_array::<8>()));
        for _ in 0..RETRY_TIMES {
            match OpenOptions::new().write(true).create_new(true).open(&lock_path) {
                Ok(mut f) => {
                    if let Err(e) = writeln!(f, "{token}") {
                        let _ = std::fs::remove_file(&lock_path);
                        return Err(e.into());
                    }
                    return Ok(Self { lock_path, token });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if is_stale(&lock_path) {
                        let _ = std::fs::remove_file(&lock_path);
                        continue;
                    }
                    thread::sleep(Duration::from_millis(RETRY_INTERVAL_MS));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(AppError::new(
            Code::Locked,
            format!("文件 {} 正被其他操作占用，请稍后重试", target.display()),
        ))
    }
}

fn lock_file_for(target: &Path) -> PathBuf {
    let fname = target.file_name().and_then(|s| s.to_str()).unwrap_or("target");
    target.with_file_name(format!(".{fname}.lfem-lock"))
}

fn is_stale(lock_path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(lock_path) else { return false };
    let Ok(modified) = meta.modified() else { return false };
    SystemTime::now()
        .duration_since(modified)
        .map(|d| d.as_secs() > STALE_LOCK_SECS)
        .unwrap_or(false)
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if let Ok(cur) = std::fs::read_to_string(&self.lock_path) {
            if cur.trim() == self.token {
                let _ = std::fs::remove_file(&self.lock_path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str) -> PathBuf {
        let base = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".into());
        let dir = PathBuf::from(base).join("file-lock-it").join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("target.json")
    }

    #[test]
    fn file_lock_serializes_and_releases() {
        let target = sandbox("serialize");
        let _ = std::fs::remove_file(lock_file_for(&target));
        let g = FileLock::acquire(&target).unwrap();
        assert!(lock_file_for(&target).exists());
        // 同一进程内第二个获取会超时（1 秒）
        let start = std::time::Instant::now();
        assert_eq!(FileLock::acquire(&target).unwrap_err().code, Code::Locked);
        assert!(start.elapsed() >= Duration::from_millis(900));
        drop(g);
        assert!(!lock_file_for(&target).exists());
        let g2 = FileLock::acquire(&target).unwrap();
        drop(g2);
        assert!(!lock_file_for(&target).exists());
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let target = sandbox("stale");
        let lp = lock_file_for(&target);
        std::fs::write(&lp, "9999999-deadbeef").unwrap();
        // 把 mtime 调到 31 秒前
        let old = std::time::UNIX_EPOCH + Duration::from_secs(
            SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - STALE_LOCK_SECS - 1,
        );
        OpenOptions::new().write(true).open(&lp).unwrap().set_modified(old).unwrap();
        assert!(is_stale(&lp));
        let g = FileLock::acquire(&target).unwrap();
        drop(g);
        assert!(!lp.exists());
    }
}
