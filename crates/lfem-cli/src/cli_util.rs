//! CLI 公共设施：口令来源解析、原子输出文件、进度显示。

use crate::args::{usage, Args};
use lfem_core::stream::Progress;
use lfem_core::util::{hex_encode, human_bytes, random_array};
use lfem_core::{AppError, Code, Result};
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use zeroize::Zeroizing;

/// 解析口令类选项（不把口令放进进程命令行之外的任何地方；支持文件/环境变量）：
/// 1. `--{name} <值>`
/// 2. `--{name}-file <文件>`（去掉末尾换行）
/// 3. `--{name}-env <变量名>`
/// 4. `env_default`（可选的环境变量回退，如 `LFEM_PASSPHRASE`）
/// 5. 仍没有且 `required` → `E_USAGE`
pub fn secret_arg(
    a: &Args,
    name: &str,
    env_default: Option<&str>,
    required: bool,
    what: &str,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    if let Some(v) = a.get(name) {
        // L-05：口令直接出现在 argv 中会被同机进程列表/事件日志/EDR 捕获
        eprintln!(
            "[安全警告] --{name} 在命令行中明文传递，同机用户与审计系统可能可见；建议改用 --{name}-file、--{name}-env 或环境变量"
        );
        return Ok(Some(Zeroizing::new(v.as_bytes().to_vec())));
    }
    let file_opt = format!("{name}-file");
    if let Some(p) = a.get(&file_opt) {
        let mut b = std::fs::read(p)
            .map_err(|e| AppError::new(Code::Io, format!("读取{what}文件失败（{p}）: {e}")))?;
        while matches!(b.last(), Some(b'\n') | Some(b'\r')) {
            b.pop();
        }
        return Ok(Some(Zeroizing::new(b)));
    }
    let env_opt = format!("{name}-env");
    if let Some(var) = a.get(&env_opt) {
        let v = std::env::var(var)
            .map_err(|_| usage(format!("环境变量 `{var}` 未设置（选项 --{env_opt}）")))?;
        return Ok(Some(Zeroizing::new(v.into_bytes())));
    }
    if let Some(var) = env_default {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                return Ok(Some(Zeroizing::new(v.into_bytes())));
            }
        }
    }
    if required {
        let hint = match env_default {
            Some(v) => format!("，或设置环境变量 {v}"),
            None => String::new(),
        };
        return Err(usage(format!(
            "缺少{what}：请用 --{name} <值>、--{name}-file <文件> 或 --{name}-env <变量名>{hint}"
        )));
    }
    Ok(None)
}

/// 同目录临时文件 + 成功后 rename 的原子输出；`Drop` 时未提交则清理临时文件。
/// 解密/验签类流程必须用它：只有完整性校验通过后才会出现在目标路径上。
pub struct AtomicOut {
    dest: PathBuf,
    tmp: PathBuf,
    file: Option<File>,
    done: bool,
}

impl AtomicOut {
    pub fn create(dest: &Path, force: bool) -> Result<AtomicOut> {
        if dest.is_dir() {
            return Err(usage(format!("输出路径是目录：{}", dest.display())));
        }
        if dest.exists() && !force {
            return Err(usage(format!(
                "输出文件已存在：{}（加 --force 覆盖，或换个 --out）",
                dest.display()
            )));
        }
        let parent = match dest.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        std::fs::create_dir_all(&parent)?;
        let fname = dest
            .file_name()
            .ok_or_else(|| usage("输出路径缺少文件名"))?
            .to_string_lossy()
            .to_string();
        // 安全（M-01）：临时名带 CSPRNG 随机后缀，攻击者无法预测/预占；
        // create_new 独占创建，路径已被占用（含符号链接占位）时直接报错，
        // 绝不截断或跟随既有文件，消除 TOCTOU/链接竞态。
        let rnd: [u8; 8] = random_array();
        let tmp = parent.join(format!(
            ".{fname}.lfem-tmp-{}-{}",
            std::process::id(),
            hex_encode(&rnd)
        ));
        let file = open_tmp_exclusive(&tmp)?;
        Ok(AtomicOut { dest: dest.to_path_buf(), tmp, file: Some(file), done: false })
    }

    pub fn file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("AtomicOut 文件句柄在 commit 前始终有效")
    }

    pub fn commit(mut self) -> Result<()> {
        if let Some(f) = self.file.take() {
            f.sync_all()?;
            drop(f);
        }
        // 安全（M-01）：std::fs::rename 本身即原子替换——Windows 底层是
        // MoveFileExW(MOVEFILE_REPLACE_EXISTING)，Unix 是 rename(2)。
        // 绝不能先 remove_file(dest)：那会制造「旧文件已删、新文件未就位」的
        // 竞态窗口，且 remove 成功而 rename 失败时原目标文件直接丢失。
        std::fs::rename(&self.tmp, &self.dest)?;
        self.done = true;
        Ok(())
    }
}

/// 安全（M-01）：独占创建临时文件。create_new 拒绝任何已存在路径（普通文件、
/// 目录、符号链接占位一律失败），不会截断或写入攻击者预置的目标。
fn open_tmp_exclusive(tmp: &Path) -> Result<File> {
    OpenOptions::new().write(true).create_new(true).open(tmp).map_err(|e| {
        AppError::new(
            Code::Io,
            format!("无法独占创建临时文件 {}（路径可能已被占用）: {e}", tmp.display()),
        )
    })
}

impl Drop for AtomicOut {
    fn drop(&mut self) {
        if !self.done {
            self.file.take();
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// 进度回调：仅在 stderr 是终端且未指定 `--json`/`--quiet` 时以 `\r` 覆盖输出一行。
pub fn progress_printer(json: bool, quiet: bool) -> impl FnMut(Progress) {
    let enabled = !json && !quiet && std::io::stderr().is_terminal();
    let mut last: Option<Instant> = None;
    move |p: Progress| {
        if !enabled {
            return;
        }
        let now = Instant::now();
        let finished = matches!(p.total, Some(t) if t > 0 && p.bytes >= t);
        let due = match last {
            None => true,
            Some(t) => now.duration_since(t).as_millis() >= 150,
        };
        if !due && !finished {
            return;
        }
        last = Some(now);
        let rate = human_bytes(p.rate_bps.max(0.0) as u64);
        match p.percent() {
            Some(pct) => {
                eprint!("\r  [{}] {:5.1}%  {}/s   ", p.stage, pct, rate);
                if pct >= 100.0 {
                    eprintln!();
                }
            }
            None => eprint!("\r  [{}] {}  {}/s   ", p.stage, human_bytes(p.bytes), rate),
        }
        let _ = std::io::stderr().flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn sandbox(tag: &str) -> PathBuf {
        let base = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".to_string());
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(base).join("cli-it").join(format!("{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tmp_leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("lfem-tmp"))
            .collect()
    }

    /// 安全回归（M-01）：独占创建必须拒绝任何已存在路径（文件/目录/符号链接占位），
    /// 且绝不截断或写入既有内容。
    #[test]
    fn open_tmp_exclusive_rejects_preexisting_paths_without_touching_them() {
        let dir = sandbox("tmp-exclusive");
        // 1) 已存在的普通文件：报错且内容分毫不动（旧实现 create+truncate 会清空它）
        let occupied = dir.join("occupied.tmp");
        std::fs::write(&occupied, b"sentinel-data").unwrap();
        let err = open_tmp_exclusive(&occupied).unwrap_err();
        assert_eq!(err.code, Code::Io);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"sentinel-data");
        // 2) 已存在的目录：同样拒绝
        let as_dir = dir.join("dir.tmp");
        std::fs::create_dir(&as_dir).unwrap();
        assert!(open_tmp_exclusive(&as_dir).is_err());
        // 3) 符号链接占位（Windows 上创建链接可能因权限失败，失败则跳过该分支）：
        //    必须报错，且链接指向的受害者文件不被截断/写入
        let victim = dir.join("victim.bin");
        std::fs::write(&victim, b"victim-sentinel").unwrap();
        let link = dir.join("link.tmp");
        #[cfg(windows)]
        let link_res = std::os::windows::fs::symlink_file(&victim, &link);
        #[cfg(unix)]
        let link_res = std::os::unix::fs::symlink(&victim, &link);
        if link_res.is_ok() {
            assert!(open_tmp_exclusive(&link).is_err(), "符号链接占位必须被拒绝");
            assert_eq!(std::fs::read(&victim).unwrap(), b"victim-sentinel");
            let _ = std::fs::remove_file(&link);
        }
        // 4) 全新路径：正常创建
        let fresh = dir.join("fresh.tmp");
        let f = open_tmp_exclusive(&fresh).unwrap();
        drop(f);
        assert!(fresh.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 安全回归（M-01）：临时名必须随机唯一（同进程同目标也不碰撞）、
    /// commit 原子替换既有目标、失败/未提交不残留 tmp、force=false 不覆盖。
    #[test]
    fn atomic_out_unique_tmp_atomic_commit_and_cleanup() {
        let dir = sandbox("atomic-out");
        let dest = dir.join("out.bin");
        // 同一进程、同一目标连续创建两个 AtomicOut：tmp 路径必须不同
        // （旧实现仅用 PID 命名，第二个会截断第一个的 tmp）
        let a = AtomicOut::create(&dest, false).unwrap();
        let b = AtomicOut::create(&dest, false).unwrap();
        assert_ne!(a.tmp, b.tmp, "临时名必须含随机后缀，不得仅凭 PID");
        let suffix = a.tmp.file_name().unwrap().to_string_lossy().to_string();
        assert!(suffix.starts_with(".out.bin.lfem-tmp-") && suffix.len() > ".out.bin.lfem-tmp-".len() + 8);
        // b 未提交直接 Drop：tmp 清理，dest 不受影响
        let b_tmp = b.tmp.clone();
        drop(b);
        assert!(!b_tmp.exists());
        assert!(!dest.exists());
        // a 提交：dest 出现完整内容，tmp 不残留
        let mut a = a;
        a.file_mut().write_all(b"payload-A").unwrap();
        let a_tmp = a.tmp.clone();
        a.commit().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload-A");
        assert!(!a_tmp.exists());
        assert!(tmp_leftovers(&dir).is_empty());
        // force=false 且 dest 已存在：Usage 拒绝，原内容不动，无 tmp 残留
        let err = match AtomicOut::create(&dest, false) {
            Err(e) => e,
            Ok(_) => panic!("force=false 且目标已存在时必须拒绝"),
        };
        assert_eq!(err.code, Code::Usage);
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload-A");
        assert!(tmp_leftovers(&dir).is_empty());
        // force=true：commit 一步原子替换（不得先删旧文件）
        let mut c = AtomicOut::create(&dest, true).unwrap();
        c.file_mut().write_all(b"payload-B-longer").unwrap();
        c.commit().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload-B-longer");
        assert!(tmp_leftovers(&dir).is_empty());
        // commit 失败路径：create 之后把 dest 换成目录 → rename 必败；
        // 原目录（含哨兵文件）必须原样保留，tmp 由 Drop 清理
        let sentinel_dir = dir.join("now-a-dir");
        std::fs::create_dir(&sentinel_dir).unwrap();
        std::fs::write(sentinel_dir.join("keep.txt"), b"keep").unwrap();
        let d_err = match AtomicOut::create(&sentinel_dir, true) {
            Err(e) => e, // is_dir 先拒
            Ok(_) => panic!("目标是目录时必须拒绝"),
        };
        assert_eq!(d_err.code, Code::Usage);
        let dest2 = dir.join("out2.bin");
        let mut e = AtomicOut::create(&dest2, false).unwrap();
        e.file_mut().write_all(b"payload-C").unwrap();
        std::fs::create_dir(&dest2).unwrap(); // 模拟竞态：目标被换成目录
        std::fs::write(dest2.join("inner.txt"), b"inner").unwrap();
        assert!(e.commit().is_err(), "rename 到目录必须失败");
        assert!(dest2.is_dir() && dest2.join("inner.txt").exists(), "失败不得破坏既有目标");
        assert!(tmp_leftovers(&dir).is_empty(), "commit 失败后 tmp 必须清理");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 安全回归（M-01）：并发写同一目标不得产生半截/混合文件，结束后无 tmp 残留。
    #[test]
    fn atomic_out_concurrent_commit_never_yields_partial_file() {
        let dir = sandbox("atomic-concurrent");
        let dest = dir.join("shared.bin");
        const LEN: usize = 64 * 1024;
        std::thread::scope(|s| {
            for fill in 0u8..8 {
                let dest = &dest;
                s.spawn(move || {
                    let payload = vec![fill; LEN];
                    for _ in 0..5 {
                        let mut o = AtomicOut::create(dest, true).unwrap();
                        o.file_mut().write_all(&payload).unwrap();
                        o.commit().unwrap();
                    }
                });
            }
        });
        let got = std::fs::read(&dest).unwrap();
        assert_eq!(got.len(), LEN, "最终文件必须是完整长度");
        assert!(got.iter().all(|&b| b == got[0]), "最终内容必须恰好是某一份完整 payload，不得混合");
        assert!(tmp_leftovers(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
