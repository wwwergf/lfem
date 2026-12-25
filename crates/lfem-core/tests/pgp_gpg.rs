//! 与 GnuPG 2.4 的真实互操作测试（需要本机有 `gpg`，可用 `LFEM_GPG` 指定路径）。
//!
//! 覆盖：GPG 生成的密钥块被我方解析/加密、我方密钥块被 GPG 导入并加密、对称口令双向、
//! 分离签名双向。所有临时文件都在 `LFEM_WORK_DIR`（默认系统临时目录）下的 `gpg-it/` 里。

use lfem_core::pgp::{
    decrypt_message, encrypt_symmetric, encrypt_to_keys, generate_rsa_key, parse_public_key_text,
    sign_detached, verify_detached, EncryptOptions, KeyGenOptions, SignOptions,
};
use lfem_core::stream::CancelToken;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

static SEQ: AtomicU32 = AtomicU32::new(0);

/// 多个测试并行同时调 gpg / 拉起 agent 在这台机器的 MSYS 环境里偶发互相卡死，
/// 这里用进程内互斥锁把所有 gpg 调用串行化（测试仍然很快：总共几秒）。
fn gpg_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn gpg_exe() -> String {
    std::env::var("LFEM_GPG").unwrap_or_else(|_| "gpg".to_string())
}

fn posix_path(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        return format!("/{}/{}", (b[0] as char).to_ascii_lowercase(), s[2..].trim_start_matches('/'));
    }
    s
}

fn work_root() -> PathBuf {
    let base = std::env::var_os("LFEM_WORK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("gpg-it");
    std::fs::create_dir_all(&dir).expect("create gpg-it dir");
    dir
}

/// Git-for-Windows 自带的 gpg 是 MSYS 程序，GNUPGHOME 必须是 `/e/...` 形式；
/// 原生 Windows gpg 则需要 `E:\...`。用一个探针目录实测判断。
/// 在 Windows 上，本机 PATH 里的 gpg 往往是 Git-for-Windows（MSYS）版本；
/// 由 cargo test 直接 spawn 时，MSYS 运行时在缺少 MSYS 终端/进程组的场景下表现异常
/// （锁文件/agent 握手失败），经 `bash -c 'exec gpg "$@"'` 启动则稳定。若 PATH 里有 bash 就走它。
fn bash_wrapper() -> Option<PathBuf> {
    static CELL: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    CELL.get_or_init(|| {
        if std::env::var_os("LFEM_GPG").is_some() {
            return None;
        }
        let mut cands: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::var("EXEPATH") {
            cands.push(Path::new(&exe).join("bash.exe"));
            cands.push(Path::new(&exe).join("bash"));
        }
        if let Ok(b) = std::env::var("LFEM_BASH") {
            cands.insert(0, PathBuf::from(b));
        }
        cands.push(PathBuf::from("bash"));
        for cand in cands {
            let ok = Command::new(&cand)
                .args(["-c", "exit 0"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                return Some(cand);
            }
        }
        None
    })
    .clone()
}

fn gpg_is_msys() -> bool {
    static CELL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CELL.get_or_init(|| {
        if let Ok(v) = std::env::var("LFEM_GPG_STYLE") {
            return v == "msys";
        }
        // 通过 MSYS bash 启动 gpg 时，GNUPGHOME 必须是 POSIX 风格路径
        bash_wrapper().is_some()
    })
}

fn to_gpg_path(p: &Path) -> String {
    if gpg_is_msys() {
        posix_path(p)
    } else {
        p.to_string_lossy().replace('/', "\\")
    }
}

struct Gpg {
    home: PathBuf,
}

impl Gpg {
    fn new(tag: &str) -> Gpg {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let home = work_root().join(format!("{}-{}-{}", tag, std::process::id(), n));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("create gnupghome");
        Gpg { home }
    }

    fn cmd(&self) -> Command {
        let mut c = match bash_wrapper() {
            Some(b) => {
                let mut c = Command::new(b);
                c.arg("-c").arg("exec gpg \"$@\"").arg("gpg");
                c
            }
            None => Command::new(gpg_exe()),
        };
        c.env("GNUPGHOME", to_gpg_path(&self.home));
        c.args(["--batch", "--yes", "--no-tty", "--pinentry-mode", "loopback"]);
        c.stdin(Stdio::null());
        c.stderr(Stdio::piped());
        c.stdout(Stdio::piped());
        c
    }

    fn run(&self, args: &[&str], passphrase: Option<&str>) -> Output {
        let _g = gpg_lock();
        let mut c = self.cmd();
        if let Some(pw) = passphrase {
            c.args(["--passphrase", pw]);
        }
        c.args(args);
        let out = c.output().expect("spawn gpg");
        out
    }

    fn run_ok(&self, args: &[&str], passphrase: Option<&str>) -> Output {
        let out = self.run(args, passphrase);
        assert!(
            out.status.success(),
            "gpg {:?} failed: {}\n{}",
            args,
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    /// 生成 RSA-2048 主密钥（cert+sign）并追加 RSA-2048 加密子密钥；返回主密钥指纹
    fn make_key(&self, uid: &str) -> String {
        let arg = format!("{}", uid);
        let out = self.run_ok(
            &["--quick-generate-key", &arg, "rsa2048", "cert,sign", "never"],
            Some(""),
        );
        let _ = out;
        let list = self.run_ok(&["--with-colons", "--list-keys"], None);
        let text = String::from_utf8_lossy(&list.stdout).to_string();
        let fpr = text
            .lines()
            .find(|l| l.starts_with("fpr:"))
            .and_then(|l| l.split(':').nth(9))
            .expect("primary fpr")
            .to_string();
        self.run_ok(&["--quick-add-key", &fpr, "rsa2048", "encr", "never"], Some(""));
        fpr
    }

    fn export_pub(&self, fpr: &str) -> String {
        let out = self.run_ok(&["--armor", "--export", fpr], None);
        String::from_utf8(out.stdout).expect("utf8 pubkey")
    }

    fn import(&self, data: &[u8]) {
        let _g = gpg_lock();
        let mut c = self.cmd();
        c.args(["--import"]);
        c.stdin(Stdio::piped());
        c.stderr(Stdio::piped());
        c.stdout(Stdio::piped());
        let mut child = c.spawn().expect("spawn gpg --import");
        child.stdin.as_mut().unwrap().write_all(data).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "gpg --import failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// 用 gpg 加密（stdin 进，stdout 出）；`recipient` 为 None 时走对称口令
    fn encrypt(&self, recipient: Option<&str>, passphrase: Option<&str>, plain: &[u8], extra: &[&str]) -> Vec<u8> {
        let _g = gpg_lock();
        let mut c = self.cmd();
        if let Some(pw) = passphrase {
            c.args(["--passphrase", pw]);
        }
        if let Some(r) = recipient {
            c.args(["--encrypt", "--trust-model", "always", "--recipient", r, "--armor"]);
        } else {
            c.args(["--symmetric", "--cipher-algo", "AES256", "--s2k-digest-algo", "SHA256", "--s2k-mode", "3"]);
        }
        c.args(extra);
        c.stdin(Stdio::piped());
        c.stderr(Stdio::piped());
        c.stdout(Stdio::piped());
        let mut child = c.spawn().expect("spawn gpg encrypt");
        // 必须并发写 stdin + 读 stdout：管道缓冲只有几十 KB，先写完再读会在数据量大时死锁
        let mut stdin = child.stdin.take().unwrap();
        let plain = plain.to_vec();
        let writer = std::thread::spawn(move || {
            // gpg 可能因参数问题提前退出：忽略 BrokenPipe，统一用 stderr 报错
            let _ = stdin.write_all(&plain);
        });
        let out = child.wait_with_output().unwrap();
        let _ = writer.join();
        assert!(
            out.status.success(),
            "gpg encrypt failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    /// 用 gpg 解密（stdin 进，stdout 出）
    fn decrypt(&self, passphrase: Option<&str>, cipher: &[u8], extra: &[&str]) -> Vec<u8> {
        let _g = gpg_lock();
        let mut c = self.cmd();
        if let Some(pw) = passphrase {
            c.args(["--passphrase", pw]);
        }
        c.arg("--decrypt");
        c.args(extra);
        c.stdin(Stdio::piped());
        c.stderr(Stdio::piped());
        c.stdout(Stdio::piped());
        let mut child = c.spawn().expect("spawn gpg decrypt");
        let mut stdin = child.stdin.take().unwrap();
        let cipher = cipher.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&cipher);
        });
        let out = child.wait_with_output().unwrap();
        let _ = writer.join();
        assert!(
            out.status.success(),
            "gpg decrypt failed: {}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }
}

impl Drop for Gpg {
    fn drop(&mut self) {
        // 尽量停掉 agent，避免锁住目录
        let _ = Command::new("gpgconf")
            .env("GNUPGHOME", to_gpg_path(&self.home))
            .args(["--kill", "gpg-agent"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn sample_data(n: usize) -> Vec<u8> {
    // 带一点可压缩结构和随机尾巴，覆盖压缩/分块路径
    let mut v = Vec::with_capacity(n);
    let mut x: u32 = 0x1234_5678;
    while v.len() < n {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        if v.len() % 7 == 0 {
            v.extend_from_slice(b"LFEM-interop-");
        } else {
            v.push((x >> 24) as u8);
        }
    }
    v.truncate(n);
    v
}

#[test]
fn gpg_exported_key_is_parsed_and_encrypts_for_gpg() {
    let gpg = Gpg::new("pub-to-gpg");
    let fpr = gpg.make_key("GPG User <gpg@example.test>");
    let pub_text = gpg.export_pub(&fpr);
    let key = parse_public_key_text(&pub_text).expect("parse gpg public key");
    assert_eq!(key.primary_uid(), "GPG User <gpg@example.test>");
    assert_eq!(key.fingerprint_hex(), fpr);
    assert!(!key.revoked);
    assert!(key.encryption_key().is_some(), "gpg key must have encryption subkey");

    let data = sample_data(200_000);
    for (armor, compress) in [(true, true), (true, false), (false, true), (false, false)] {
        let opts = EncryptOptions { armor, compress, filename: Some("报告-数据.bin".into()), ..Default::default() };
        let mut ct = Vec::new();
        let mut r = &data[..];
        encrypt_to_keys(&mut r, &[&key], &opts, &CancelToken::new(), &mut |_| {}, &mut ct).expect("lfem encrypt");
        let pt = gpg.decrypt(None, &ct, &[]);
        assert_eq!(pt, data, "gpg decrypt mismatch armor={armor} compress={compress}");
    }
}

#[test]
fn lfem_key_imported_by_gpg_and_gpg_encrypts_back() {
    let gpg = Gpg::new("gpg-to-lfem");
    let key = generate_rsa_key(&KeyGenOptions {
        user_id: "LFEM Test <lfem@example.test>".into(),
        bits: 2048,
        passphrase: None,
        created: 1_700_000_000,
    })
    .expect("keygen");
    gpg.import(key.armor_public.as_bytes());
    let kid = key.key_id_hex();

    let data = sample_data(350_000);
    for extra in [&[][..], &["--compress-algo", "none"][..], &["--compress-algo", "ZLIB"][..]] {
        let ct = gpg.encrypt(Some(&kid), None, &data, extra);
        let mut pt = Vec::new();
        let mut cin = &ct[..];
        let out = decrypt_message(&mut cin, &[&key], None, &CancelToken::new(), &mut |_| {}, &mut pt)
            .unwrap_or_else(|e| panic!("lfem decrypt gpg message failed (extra={extra:?}): {e}"));
        assert_eq!(pt, data, "extra={extra:?}");
        assert!(out.mdc_ok);
        assert!(out.via.starts_with("pkesk:"), "via={}", out.via);
    }
}

#[test]
fn symmetric_passphrase_both_directions() {
    let gpg = Gpg::new("sym");
    let data = sample_data(120_000);
    let opts = EncryptOptions { armor: false, compress: false, ..Default::default() };

    // 我方 → gpg
    let mut ct = Vec::new();
    let mut r = &data[..];
    encrypt_symmetric(&mut r, b"correct horse", &opts, &CancelToken::new(), &mut |_| {}, &mut ct).expect("lfem sym encrypt");
    let pt = gpg.decrypt(Some("correct horse"), &ct, &["--pinentry-mode", "loopback"]);
    assert_eq!(pt, data, "gpg symmetric decrypt of lfem message");

    // gpg → 我方
    for extra in [&[][..], &["--compress-algo", "none"][..]] {
        let ct = gpg.encrypt(None, Some("correct horse"), &data, extra);
        let mut pt = Vec::new();
        let mut cin = &ct[..];
        let out = decrypt_message(&mut cin, &[], Some(b"correct horse"), &CancelToken::new(), &mut |_| {}, &mut pt)
            .unwrap_or_else(|e| panic!("lfem sym decrypt failed: {e}"));
        assert_eq!(pt, data);
        assert_eq!(out.via, "skesk");
    }
}

#[test]
fn detached_signature_both_directions() {
    let gpg = Gpg::new("sig");
    let data = sample_data(50_000);

    // gpg 签名 → 我方验签
    let fpr = gpg.make_key("GPG Signer <signer@example.test>");
    let gpg_pub = parse_public_key_text(&gpg.export_pub(&fpr)).expect("parse gpg pub");
    let sig_file = gpg.home.join("data.sig");
    let data_file = gpg.home.join("data.bin");
    std::fs::write(&data_file, &data).unwrap();
    gpg.run_ok(
        &["--armor", "--detach-sign", "--output", &to_gpg_path(&sig_file), &to_gpg_path(&data_file)],
        Some(""),
    );
    let gpg_sig = std::fs::read(&sig_file).expect("read gpg sig");
    let mut r = &data[..];
    let v = verify_detached(&mut r, &gpg_sig, &gpg_pub, &CancelToken::new(), &mut |_| {})
        .unwrap_or_else(|e| panic!("verify gpg signature failed: {e}; sig head={:?}", String::from_utf8_lossy(&gpg_sig[..gpg_sig.len().min(40)])));
    assert_eq!(v.signer_fp, fpr);
    assert_eq!(v.sig_type, 0x00);

    // 我方签名 → gpg 验签
    let ours = generate_rsa_key(&KeyGenOptions {
        user_id: "LFEM Signer <lfem@example.test>".into(),
        bits: 2048,
        passphrase: None,
        created: 1_700_000_000,
    })
    .unwrap();
    gpg.import(ours.armor_public.as_bytes());
    for armor in [true, false] {
        let mut r = &data[..];
        let sig = sign_detached(&mut r, &ours, &SignOptions { armor, ..Default::default() }, &CancelToken::new(), &mut |_| {})
            .expect("lfem sign");
        let sf = gpg.home.join(format!("ours-{armor}.sig"));
        std::fs::write(&sf, &sig).unwrap();
        let out = gpg.run(
            &["--status-fd", "1", "--verify", &to_gpg_path(&sf), &to_gpg_path(&data_file)],
            None,
        );
        let status = String::from_utf8_lossy(&out.stdout).to_string();
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(out.status.success(), "gpg verify failed: {status}\n{err}");
        assert!(status.contains("GOODSIG"), "status={status}\n{err}");
    }
}
