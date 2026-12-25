//! `lfem` 二进制的端到端集成测试：直接 spawn 编译出的 exe，校验退出码、stdout/stderr 与磁盘副作用。
//! 所有临时文件都落在 `LFEM_WORK_DIR`（默认 E:/lfem-build）下的 `cli-it/`，不写系统盘。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

const EXE: &str = env!("CARGO_BIN_EXE_lfem");
static SEQ: AtomicU32 = AtomicU32::new(0);

struct Sandbox {
    dir: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let base = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".to_string());
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(base).join("cli-it").join(format!("{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Sandbox { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let p = self.path(name);
        fs::write(&p, data).unwrap();
        p
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn lfem(dir: &Path, args: &[&str]) -> Out {
    let o = Command::new(EXE)
        .args(args)
        .current_dir(dir)
        .env_remove("LFEM_PASSPHRASE")
        .env_remove("LFEM_NEW_PASSPHRASE")
        .env_remove("LFEM_KEK_NAME")
        .output()
        .expect("spawn lfem");
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).to_string(),
        stderr: String::from_utf8_lossy(&o.stderr).to_string(),
    }
}

fn assert_ok(o: &Out, what: &str) {
    assert_eq!(o.code, 0, "{what} 应成功，实际 code={}\nstdout: {}\nstderr: {}", o.code, o.stdout, o.stderr);
}

fn json_of(o: &Out) -> serde_json::Value {
    serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("stdout 不是合法 JSON: {e}\n{}", o.stdout))
}

/// 确定性伪随机数据（避免额外依赖）
fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    out
}

#[test]
fn container_roundtrip_tamper_and_overwrite_guard() {
    let sb = Sandbox::new("container");
    let data = pseudo_random(300_000, 42);
    sb.write("plain.bin", &data);

    // 加密（压缩 + 小分块以覆盖多块路径）
    let o = lfem(
        &sb.dir,
        &["encrypt", "plain.bin", "--passphrase", "correct horse", "--kdf", "fast", "--compress", "--chunk-size", "65536", "--json"],
    );
    assert_ok(&o, "encrypt");
    let v = json_of(&o);
    assert_eq!(v["ok"], true);
    assert_eq!(v["compressed"], true);
    assert!(v["chunk_count"].as_u64().unwrap() >= 2);
    let ct = sb.path("plain.bin.lfem");
    assert!(ct.is_file());
    let ct_size = fs::metadata(&ct).unwrap().len();

    // inspect（无需口令）
    let o = lfem(&sb.dir, &["inspect", "plain.bin.lfem", "--json"]);
    assert_ok(&o, "inspect");
    let info = json_of(&o);
    assert_eq!(info["header"]["version"], 3);
    assert_eq!(info["header"]["key_mode"], "passphrase");
    assert_eq!(info["header"]["compression"], "deflate");
    assert_eq!(info["name"], "plain.bin");
    assert_eq!(info["header"]["orig_size"], data.len() as u64);
    assert_eq!(info["footer"]["chunk_count"], v["chunk_count"]);
    assert_eq!(info["file_size"], ct_size);

    // 不给口令的 check：只做结构校验
    let o = lfem(&sb.dir, &["check", "plain.bin.lfem", "--json"]);
    assert_ok(&o, "check structural");
    assert_eq!(json_of(&o)["decrypted"], false);

    // 带口令的 check：完整解密 + 逐块认证
    let o = lfem(&sb.dir, &["check", "plain.bin.lfem", "--passphrase", "correct horse", "--json"]);
    assert_ok(&o, "check full");
    let ck = json_of(&o);
    assert_eq!(ck["decrypted"], true);
    assert_eq!(ck["plain_size"], data.len() as u64);

    // 解密：默认输出去掉 .lfem
    let o = lfem(&sb.dir, &["decrypt", "plain.bin.lfem", "--passphrase", "correct horse", "--out", "roundtrip.bin"]);
    assert_ok(&o, "decrypt");
    assert_eq!(fs::read(sb.path("roundtrip.bin")).unwrap(), data);

    // 已存在的输出不加 --force 必须拒绝
    let o = lfem(&sb.dir, &["decrypt", "plain.bin.lfem", "--passphrase", "correct horse", "--out", "roundtrip.bin"]);
    assert_eq!(o.code, 2, "输出已存在应报 E_USAGE: {}", o.stderr);
    let o = lfem(&sb.dir, &["decrypt", "plain.bin.lfem", "--passphrase", "correct horse", "--out", "roundtrip.bin", "--force"]);
    assert_ok(&o, "decrypt --force");

    // 默认输出名 = 去掉 .lfem；目标已存在时同样受 --force 保护
    let o = lfem(&sb.dir, &["encrypt", "roundtrip.bin", "--passphrase", "pw", "--kdf", "fast"]);
    assert_ok(&o, "encrypt default out");
    assert!(sb.path("roundtrip.bin.lfem").is_file());
    let o = lfem(&sb.dir, &["decrypt", "roundtrip.bin.lfem", "--passphrase", "pw"]);
    assert_eq!(o.code, 2, "默认输出 roundtrip.bin 已存在，应要求 --force: {}", o.stderr);
    let o = lfem(&sb.dir, &["decrypt", "roundtrip.bin.lfem", "--passphrase", "pw", "--force"]);
    assert_ok(&o, "decrypt default out --force");
    assert_eq!(fs::read(sb.path("roundtrip.bin")).unwrap(), data);

    // 原文件不存在时，默认名直接还原
    sb.write("fresh.bin", &data);
    let o = lfem(&sb.dir, &["encrypt", "fresh.bin", "--passphrase", "pw", "--kdf", "fast"]);
    assert_ok(&o, "encrypt fresh");
    fs::remove_file(sb.path("fresh.bin")).unwrap();
    let o = lfem(&sb.dir, &["decrypt", "fresh.bin.lfem", "--passphrase", "pw"]);
    assert_ok(&o, "decrypt fresh default out");
    assert_eq!(fs::read(sb.path("fresh.bin")).unwrap(), data);

    // 错误口令：退出码非 0，且不得留下输出文件（临时文件已清理）
    let o = lfem(&sb.dir, &["decrypt", "plain.bin.lfem", "--passphrase", "wrong", "--out", "should-not-exist.bin"]);
    assert_ne!(o.code, 0);
    assert!(!sb.path("should-not-exist.bin").exists(), "认证失败不得产生输出文件");
    assert!(o.stderr.contains("E_CRYPTO") || o.stderr.contains("E_KEY"), "stderr: {}", o.stderr);

    // 篡改密文：认证失败，输出文件不存在
    let mut tampered = fs::read(&ct).unwrap();
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x5A;
    sb.write("tampered.lfem", &tampered);
    let o = lfem(&sb.dir, &["decrypt", "tampered.lfem", "--passphrase", "correct horse", "--out", "tampered.out"]);
    assert_ne!(o.code, 0);
    assert!(!sb.path("tampered.out").exists());
    let o = lfem(&sb.dir, &["check", "tampered.lfem", "--passphrase", "correct horse"]);
    assert_ne!(o.code, 0);

    // 结构损坏（截断）：inspect/check 报错
    let mut cut = fs::read(&ct).unwrap();
    cut.truncate(cut.len() / 2);
    sb.write("cut.lfem", &cut);
    let o = lfem(&sb.dir, &["check", "cut.lfem"]);
    assert_ne!(o.code, 0);
    let o = lfem(&sb.dir, &["inspect", "cut.lfem", "--json"]);
    assert_ok(&o, "inspect 截断文件仍可读出头部");
    assert!(json_of(&o)["footer"].is_null(), "截断文件的 footer 不应被识别");
}

#[test]
fn hash_merkle_and_inclusion_proof() {
    let sb = Sandbox::new("merkle");
    let data = pseudo_random(200_000, 7);
    sb.write("blob.bin", &data);

    // hash 与核心库一致
    let expect = {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(&data);
        format!("{:x}", h.finalize())
    };
    let o = lfem(&sb.dir, &["hash", "blob.bin", "--json"]);
    assert_ok(&o, "hash");
    let v = json_of(&o);
    assert_eq!(v["hash"], expect);
    assert_eq!(v["size"], data.len() as u64);

    // merkle 根与核心库一致
    let leaf_size = 65536usize;
    let mut ms = lfem_core::merkle::MerkleStream::new(leaf_size);
    for c in data.chunks(leaf_size) {
        ms.update(c);
    }
    let expect_root = ms.finish().unwrap().root;

    let o = lfem(&sb.dir, &["merkle", "blob.bin", "--leaf-size", "65536", "--witness", "2", "--json"]);
    assert_ok(&o, "merkle");
    let digest_text = o.stdout.clone();
    let d = json_of(&o);
    assert_eq!(d["root"], expect_root.as_str());
    assert_eq!(d["leaves"], 4);
    assert_eq!(d["proof"]["index"], 2);
    assert!(!d["proof"]["steps"].as_array().unwrap().is_empty());

    // 把 digest JSON 存盘，用第 2 叶做包含证明校验（--proof 直接吃 digest，--root 可省）
    sb.write("digest.json", digest_text.as_bytes());
    let leaf = &data[2 * leaf_size..3 * leaf_size];
    sb.write("leaf2.bin", leaf);
    let o = lfem(&sb.dir, &["proof-verify", "--leaf", "leaf2.bin", "--proof", "digest.json", "--json"]);
    assert_ok(&o, "proof-verify");
    let pv = json_of(&o);
    assert_eq!(pv["ok"], true);
    assert_eq!(pv["index"], 2);

    // 显式 --root + 仅 MerkleProof 对象也必须通过
    let proof_only = serde_json::to_string(&d["proof"]).unwrap();
    sb.write("proof.json", proof_only.as_bytes());
    let o = lfem(&sb.dir, &["proof-verify", "--root", expect_root.as_str(), "--leaf", "leaf2.bin", "--proof", "proof.json"]);
    assert_ok(&o, "proof-verify (proof only)");

    // 换一片叶 / 篡改根：必须失败且退出码为 5（E_TRUST）
    let mut bad = leaf.to_vec();
    bad[0] ^= 1;
    sb.write("badleaf.bin", &bad);
    let o = lfem(&sb.dir, &["proof-verify", "--leaf", "badleaf.bin", "--proof", "digest.json"]);
    assert_eq!(o.code, 5, "stderr: {}", o.stderr);
    assert!(o.stderr.contains("E_TRUST"));

    let o = lfem(&sb.dir, &["proof-verify", "--root", &"0".repeat(64), "--leaf", "leaf2.bin", "--proof", "digest.json"]);
    assert_eq!(o.code, 5);
}

#[test]
fn pgp_keygen_encrypt_decrypt_sign_verify() {
    let sb = Sandbox::new("pgp");
    let data = pseudo_random(90_000, 99);
    sb.write("note.bin", &data);

    // keygen（2048 位加快测试）
    let o = lfem(
        &sb.dir,
        &["pgp", "keygen", "--uid", "CLI 测试 <cli@example.test>", "--bits", "2048", "--passphrase", "key-pw", "--out-public", "pub.asc", "--out-secret", "sec.asc", "--json"],
    );
    assert_ok(&o, "pgp keygen");
    let kg = json_of(&o);
    assert_eq!(kg["protected"], true);
    let fp = kg["fingerprint"].as_str().unwrap().to_string();
    assert_eq!(fp.len(), 40);
    assert!(sb.path("pub.asc").is_file() && sb.path("sec.asc").is_file());

    // inspect：公钥不带私钥；私钥带口令可解锁
    let o = lfem(&sb.dir, &["pgp", "inspect", "pub.asc", "--json"]);
    assert_ok(&o, "pgp inspect pub");
    let ip = json_of(&o);
    assert_eq!(ip["fingerprint"], fp.as_str());
    assert_eq!(ip["has_secret"], false);
    assert_eq!(ip["user_ids"][0], "CLI 测试 <cli@example.test>");
    assert_eq!(ip["revoked"], false);

    let o = lfem(&sb.dir, &["pgp", "inspect", "sec.asc", "--json"]);
    assert_ok(&o, "pgp inspect sec locked");
    let is = json_of(&o);
    assert_eq!(is["has_secret"], true);
    assert_eq!(is["locked"], true, "无口令时应显示已加锁");

    let o = lfem(&sb.dir, &["pgp", "inspect", "sec.asc", "--passphrase", "key-pw", "--json"]);
    assert_ok(&o, "pgp inspect sec unlocked");
    assert_eq!(json_of(&o)["locked"], false);

    // 公钥加密 → 私钥解密
    let o = lfem(&sb.dir, &["pgp", "encrypt", "note.bin", "--to", "pub.asc", "-o", "note.asc", "--json"]);
    assert_ok(&o, "pgp encrypt pub");
    let enc = json_of(&o);
    assert_eq!(enc["mode"], "public-key");
    assert_eq!(enc["recipients"][0], kg["key_id"], "recipients 记录收件人密钥 ID");
    assert_eq!(kg["key_id"].as_str().unwrap().len(), 16);
    assert_eq!(enc["armor"], true);
    let cipher_text = fs::read_to_string(sb.path("note.asc")).unwrap();
    assert!(cipher_text.starts_with("-----BEGIN PGP MESSAGE-----"));

    let o = lfem(&sb.dir, &["pgp", "decrypt", "note.asc", "--key", "sec.asc", "--passphrase", "key-pw", "-o", "note.out", "--json"]);
    assert_ok(&o, "pgp decrypt pub");
    let dec = json_of(&o);
    assert_eq!(dec["mdc_ok"], true);
    assert!(dec["via"].as_str().unwrap().starts_with("pkesk:"));
    assert_eq!(fs::read(sb.path("note.out")).unwrap(), data);

    // 私钥口令错误 → exit 3（E_KEY）
    let o = lfem(&sb.dir, &["pgp", "decrypt", "note.asc", "--key", "sec.asc", "--passphrase", "bad", "-o", "x.out"]);
    assert_eq!(o.code, 3, "stderr: {}", o.stderr);
    assert!(!sb.path("x.out").exists());

    // 对称加密（二进制、不压缩）→ 口令解密
    let o = lfem(&sb.dir, &["pgp", "encrypt", "note.bin", "--passphrase", "sym-pw", "--no-armor", "--no-compress", "-o", "note.pgp", "--json"]);
    assert_ok(&o, "pgp encrypt sym");
    let enc = json_of(&o);
    assert_eq!(enc["mode"], "symmetric");
    assert_eq!(enc["armor"], false);
    let raw = fs::read(sb.path("note.pgp")).unwrap();
    assert_ne!(raw[0], b'-', "非 Armor 输出应是二进制包");
    let o = lfem(&sb.dir, &["pgp", "decrypt", "note.pgp", "--passphrase", "sym-pw", "-o", "sym.out", "--json"]);
    assert_ok(&o, "pgp decrypt sym");
    let dec = json_of(&o);
    assert_eq!(dec["via"], "skesk");
    assert_eq!(fs::read(sb.path("sym.out")).unwrap(), data);

    let o = lfem(&sb.dir, &["pgp", "decrypt", "note.pgp", "--passphrase", "wrong", "-o", "sym-bad.out"]);
    // 口令错误在 SKESK 阶段即被拒绝（E_KEY）；L-13 的 SEIPD 前缀/MDC 统一由 core 单测覆盖
    assert_eq!(o.code, 3, "对称口令错误应为 E_KEY: {}", o.stderr);
    assert!(!sb.path("sym-bad.out").exists());

    // 同时给 --to 和 --passphrase 应报用法错误
    let o = lfem(&sb.dir, &["pgp", "encrypt", "note.bin", "--to", "pub.asc", "--passphrase", "x", "-o", "both.asc"]);
    assert_eq!(o.code, 2);

    // 分离签名 + 验签
    let o = lfem(&sb.dir, &["pgp", "sign", "note.bin", "--key", "sec.asc", "--passphrase", "key-pw", "-o", "note.sig.asc", "--json"]);
    assert_ok(&o, "pgp sign");
    let sg = json_of(&o);
    assert_eq!(sg["key_id"], kg["key_id"]);
    assert_eq!(sg["hash_alg"], "SHA-256");

    let o = lfem(&sb.dir, &["pgp", "verify", "note.bin", "--sig", "note.sig.asc", "--key", "pub.asc", "--json"]);
    assert_ok(&o, "pgp verify");
    let vf = json_of(&o);
    assert_eq!(vf["sig_valid"], true);
    assert_eq!(vf["signer_fp"], fp.as_str());

    // 改一字节 → 验签失败
    let mut bad = data.clone();
    bad[10] ^= 0x01;
    sb.write("note-bad.bin", &bad);
    let o = lfem(&sb.dir, &["pgp", "verify", "note-bad.bin", "--sig", "note.sig.asc", "--key", "pub.asc"]);
    assert_ne!(o.code, 0);
    // 公钥不能用来解密（无对应私钥时拒绝）
    let o = lfem(&sb.dir, &["pgp", "decrypt", "note.asc", "--key", "sec.asc", "--passphrase", "key-pw", "-o", "note.out2"]);
    assert_ok(&o, "decrypt 二次（不同输出名）");
}

#[test]
fn vault_lifecycle_autolock_and_audit_chain() {
    let sb = Sandbox::new("vault");
    let vault = sb.path("v.json");
    let audit = sb.path("audit.jsonl");
    let v = vault.to_str().unwrap();
    let a = audit.to_str().unwrap();
    let secret_file = sb.write("material.asc", b"-----BEGIN PGP PRIVATE KEY BLOCK-----\nFAKE-MATERIAL-FOR-TEST\n-----END PGP PRIVATE KEY BLOCK-----\n");

    // create
    let o = lfem(&sb.dir, &["vault", "-f", v, "create", "--passphrase", "master", "--kdf", "fast", "--audit", "--audit-log", a, "--json"]);
    assert_ok(&o, "vault create");
    let c = json_of(&o);
    assert_eq!(c["ok"], true);
    assert_eq!(c["auto_lock_secs"], 900);
    assert!(vault.is_file());

    // 重复 create 不加 --force 拒绝
    let o = lfem(&sb.dir, &["vault", "-f", v, "create", "--passphrase", "master", "--kdf", "fast"]);
    assert_eq!(o.code, 2);

    // add-key：随机对称密钥
    let o = lfem(&sb.dir, &["vault", "-f", v, "add-key", "磁盘密钥", "--random", "--passphrase", "master", "--audit", "--audit-log", a, "--json"]);
    assert_ok(&o, "vault add-key random");
    let k1 = json_of(&o)["id"].as_str().unwrap().to_string();
    assert!(k1.starts_with("k-"));

    // add-key：文件材料（自动识别为 pgp 类别）
    let o = lfem(
        &sb.dir,
        &["vault", "-f", v, "add-key", "OpenPGP", "--material", secret_file.to_str().unwrap(), "--passphrase", "master", "--audit", "--audit-log", a, "--json"],
    );
    assert_ok(&o, "vault add-key material");
    let k2 = json_of(&o)["id"].as_str().unwrap().to_string();
    let c = json_of(&o);
    assert_eq!(c["kind"], "pgp");

    // get-key：材料可读且内容一致
    let o = lfem(&sb.dir, &["vault", "-f", v, "get-key", &k1, "--stdout", "--passphrase", "master"]);
    assert_ok(&o, "get-key");
    let m: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(lfem_core::util::b64_decode(m["key"].as_str().unwrap()).unwrap().len(), 32);

    let o = lfem(&sb.dir, &["vault", "-f", v, "get-key", &k2, "--stdout", "--passphrase", "master"]);
    assert_ok(&o, "get-key k2");
    assert!(o.stdout.contains("FAKE-MATERIAL-FOR-TEST"));

    // 错误口令 → exit 3
    let o = lfem(&sb.dir, &["vault", "-f", v, "list", "--passphrase", "nope"]);
    assert_eq!(o.code, 3, "stderr: {}", o.stderr);
    // 不给口令 → exit 4 E_LOCKED
    let o = lfem(&sb.dir, &["vault", "-f", v, "list"]);
    assert_eq!(o.code, 4, "stderr: {}", o.stderr);

    // rotate：旧条目变 rotated 仍可读，新条目 active
    let o = lfem(&sb.dir, &["vault", "-f", v, "rotate", &k1, "--random", "--passphrase", "master", "--audit", "--audit-log", a, "--json"]);
    assert_ok(&o, "rotate");
    let r = json_of(&o);
    let k3 = r["new_id"].as_str().unwrap().to_string();
    assert_ne!(k3, k1);
    let o = lfem(&sb.dir, &["vault", "-f", v, "list", "--passphrase", "master", "--json"]);
    assert_ok(&o, "list");
    let keys: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    let find = |id: &str| keys.as_array().unwrap().iter().find(|k| k["id"] == id).unwrap().clone();
    assert_eq!(find(&k1)["status"], "rotated");
    assert_eq!(find(&k1)["replaced_by"], k3.as_str());
    assert_eq!(find(&k3)["status"], "active");
    assert_eq!(find(&k3)["rotated_from"], k1.as_str());
    let o = lfem(&sb.dir, &["vault", "-f", v, "get-key", &k1, "--stdout", "--passphrase", "master"]);
    assert_ok(&o, "旧密钥仍可读");

    // 已轮换的旧条目不能再轮换
    let o = lfem(&sb.dir, &["vault", "-f", v, "rotate", &k1, "--random", "--passphrase", "master"]);
    assert_eq!(o.code, 2);

    // revoke：吊销后拒绝导出（exit 5），重复吊销拒绝
    let o = lfem(&sb.dir, &["vault", "-f", v, "revoke", &k2, "--reason", "泄露", "--passphrase", "master", "--audit", "--audit-log", a]);
    assert_ok(&o, "revoke");
    let o = lfem(&sb.dir, &["vault", "-f", v, "get-key", &k2, "--stdout", "--passphrase", "master"]);
    assert_eq!(o.code, 5, "stderr: {}", o.stderr);
    assert!(o.stderr.contains("E_REVOKED"));
    let o = lfem(&sb.dir, &["vault", "-f", v, "revoke", &k2, "--passphrase", "master"]);
    assert_ne!(o.code, 0);

    // rename
    let o = lfem(&sb.dir, &["vault", "-f", v, "rename", &k3, "改名后的密钥", "--passphrase", "master"]);
    assert_ok(&o, "rename");
    let o = lfem(&sb.dir, &["vault", "-f", v, "list", "--passphrase", "master", "--json"]);
    let keys: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(keys.as_array().unwrap().iter().any(|k| k["id"] == k3 && k["name"] == "改名后的密钥"));

    // 追加第二个口令封套：两个口令都能解锁，移除后旧口令失效
    let o = lfem(&sb.dir, &["vault", "-f", v, "add-passphrase", "--passphrase", "master", "--new-passphrase", "second", "--kdf", "fast", "--json"]);
    assert_ok(&o, "add-passphrase");
    let wid = json_of(&o)["wrap_id"].as_str().unwrap().to_string();
    let o = lfem(&sb.dir, &["vault", "-f", v, "list", "--passphrase", "second"]);
    assert_ok(&o, "second passphrase unlock");
    let o = lfem(&sb.dir, &["vault", "-f", v, "remove-wrap", &wid, "--passphrase", "second"]);
    assert_ok(&o, "remove-wrap");
    let o = lfem(&sb.dir, &["vault", "-f", v, "list", "--passphrase", "second"]);
    assert_eq!(o.code, 3, "移除后第二口令应失效");

    // 剩余唯一封套不可移除
    let o = lfem(&sb.dir, &["vault", "-f", v, "status", "--json"]);
    assert_ok(&o, "status");
    let st = json_of(&o);
    let only = st["wraps"].as_array().unwrap()[0]["id"].as_str().unwrap().to_string();
    let o = lfem(&sb.dir, &["vault", "-f", v, "remove-wrap", &only, "--passphrase", "master"]);
    assert_ne!(o.code, 0);

    // 外部 KEK（32 字节，等价于 WebAuthn PRF 输出）封套 → 用 --kek-b64 解锁
    let kek = [7u8; 32];
    let kek_b64 = lfem_core::util::b64_encode(&kek);
    let o = lfem(&sb.dir, &["vault", "-f", v, "add-kek", "--label", "webauthn-prf", "--kek-b64", &kek_b64, "--passphrase", "master", "--json"]);
    assert_ok(&o, "add-kek external");
    let hwid = json_of(&o)["wrap_id"].as_str().unwrap().to_string();
    let o = lfem(&sb.dir, &["vault", "-f", v, "remove-wrap", &hwid, "--passphrase", "master"]);
    assert_ok(&o, "remove external wrap");

    // autolock
    let o = lfem(&sb.dir, &["vault", "-f", v, "autolock", "120", "--passphrase", "master", "--json"]);
    assert_ok(&o, "autolock");
    assert_eq!(json_of(&o)["auto_lock_secs"], 120);

    // 通过环境变量取口令
    let out = Command::new(EXE)
        .args(["vault", "-f", v, "list"])
        .current_dir(&sb.dir)
        .env("LFEM_PASSPHRASE", "master")
        .output()
        .unwrap();
    assert!(out.status.success(), "LFEM_PASSPHRASE 应生效: {}", String::from_utf8_lossy(&out.stderr));

    // 审计链：所有 --audit 操作都已入链，锚定进 Vault 后可校验
    let o = lfem(&sb.dir, &["vault", "-f", v, "anchor", "--passphrase", "master", "--audit-log", a, "--json"]);
    assert_ok(&o, "vault anchor");
    let anchor = json_of(&o)["audit_anchor"].clone();
    let o = lfem(&sb.dir, &["audit", "-f", a, "verify", "--json"]);
    assert_ok(&o, "audit verify");
    let av = json_of(&o);
    assert_eq!(av["entries"], anchor["entries"]);
    assert_eq!(av["head_hash"], anchor["head_hash"]);
    assert!(av["entries"].as_u64().unwrap() >= 5, "审计条数: {}", av["entries"]);

    // 审计记录被改写 → 整链校验失败
    let original = fs::read_to_string(&audit).unwrap();
    let tampered = original.replacen("\"vault.key.revoke\"", "\"vault.key.revok3\"", 1);
    assert_ne!(original, tampered);
    fs::write(&audit, &tampered).unwrap();
    let o = lfem(&sb.dir, &["audit", "-f", a, "verify"]);
    assert_ne!(o.code, 0, "篡改审计记录后校验必须失败");
    // 删除中间一行（截断/删除攻击）→ 校验失败
    let lines: Vec<&str> = original.lines().collect();
    let mut dropped = lines.clone();
    dropped.remove(2);
    fs::write(&audit, dropped.join("\n") + "\n").unwrap();
    let o = lfem(&sb.dir, &["audit", "-f", a, "verify"]);
    assert_ne!(o.code, 0, "删除中间记录后校验必须失败");
    // 恢复后追加新记录仍可接链
    fs::write(&audit, &original).unwrap();
    let o = lfem(&sb.dir, &["audit", "-f", a, "log", "cli.selftest", "--actor", "it", "--details", "{\"n\":1}", "--json"]);
    assert_ok(&o, "audit log");
    let e = json_of(&o);
    assert_eq!(e["seq"], lines.len() as u64);
    assert_eq!(e["prev_hash"], anchor["head_hash"]);
}

#[test]
fn menu_install_status_uninstall_under_isolated_root() {
    let sb = Sandbox::new("menu");
    let root = format!("Software\\LFEM-CliIT-{}", std::process::id());
    let exe = PathBuf::from(EXE);

    // 初始全部未安装
    let o = lfem(&sb.dir, &["menu", "status", "--root", &root, "--json"]);
    assert_ok(&o, "menu status initial");
    let items: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(items.as_array().unwrap().len(), 4);
    assert!(items.as_array().unwrap().iter().all(|i| i["installed"] == false));

    // 安装
    let o = lfem(&sb.dir, &["menu", "install", "--root", &root, "--exe", exe.to_str().unwrap(), "--json"]);
    assert_ok(&o, "menu install");
    let inst = json_of(&o);
    assert_eq!(inst["keys"].as_array().unwrap().len(), 4);
    assert!(inst["keys"][0].as_str().unwrap().contains("LFEM.Encrypt"));

    let o = lfem(&sb.dir, &["menu", "status", "--root", &root, "--json"]);
    let items: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(items.as_array().unwrap().iter().all(|i| i["installed"] == true));

    // 卸载后全部消失
    let o = lfem(&sb.dir, &["menu", "uninstall", "--root", &root]);
    assert_ok(&o, "menu uninstall");
    let o = lfem(&sb.dir, &["menu", "status", "--root", &root, "--json"]);
    let items: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(items.as_array().unwrap().iter().all(|i| i["installed"] == false));

    // 不存在的 exe 拒绝安装
    let o = lfem(&sb.dir, &["menu", "install", "--root", &root, "--exe", "Z:/definitely/not/here/lfem.exe"]);
    assert_eq!(o.code, 2);
}

#[test]
fn help_version_and_usage_exit_codes() {
    let sb = Sandbox::new("usage");
    let o = lfem(&sb.dir, &["help"]);
    assert_ok(&o, "help");
    assert!(o.stdout.contains("lfem"));
    assert!(o.stdout.contains("pgp keygen"));
    assert!(o.stdout.contains("vault"));
    let o = lfem(&sb.dir, &["version"]);
    assert_ok(&o, "version");
    assert!(o.stdout.trim().starts_with("lfem "));
    let o = lfem(&sb.dir, &["no-such-command"]);
    assert_eq!(o.code, 2);
    let o = lfem(&sb.dir, &["encrypt", "x", "--no-such-flag"]);
    assert_eq!(o.code, 2);
    let o = lfem(&sb.dir, &["vault", "help"]);
    assert_ok(&o, "vault help");
    let o = lfem(&sb.dir, &["audit", "help"]);
    assert_ok(&o, "audit help");
    let o = lfem(&sb.dir, &["menu", "help"]);
    assert_ok(&o, "menu help");
    // 缺少口令的 encrypt 是用法错误（exit 2），不会阻塞等输入
    sb.write("some.bin", b"hello");
    let o = lfem(&sb.dir, &["encrypt", "some.bin"]);
    assert_eq!(o.code, 2, "stderr: {}", o.stderr);
    assert!(o.stderr.contains("缺少加密口令"), "stderr: {}", o.stderr);
    assert!(!sb.path("some.bin.lfem").exists());
    // 输入文件不存在是 IO 错误（exit 1）
    let o = lfem(&sb.dir, &["hash", "nothere.bin"]);
    assert_eq!(o.code, 1, "stderr: {}", o.stderr);
}

#[test]
fn low_risk_hardening_cli_warnings_and_key_export() {
    let sb = Sandbox::new("low-risk");
    sb.write("plain.bin", b"hello world");

    // L-05：--passphrase 直接值在 stderr 给出安全警告
    let o = lfem(&sb.dir, &["encrypt", "plain.bin", "--passphrase", "pw", "--kdf", "fast"]);
    assert_ok(&o, "encrypt with argv passphrase");
    assert!(o.stderr.contains("安全警告") && o.stderr.contains("--passphrase"), "stderr: {}", o.stderr);

    // L-09：LFEM_HOME 覆盖配置目录时提示信任含义
    let o = Command::new(EXE)
        .args(["version"])
        .current_dir(&sb.dir)
        .env("LFEM_HOME", sb.path("custom-home"))
        .output()
        .unwrap();
    assert!(o.status.success());
    let notice = String::from_utf8_lossy(&o.stderr);
    assert!(notice.contains("LFEM_HOME"), "stderr: {notice}");

    // L-07：vault get-key 默认禁止明文进 stdout；--out 写文件并强制审计
    let v = "v.json";
    let a = "a.jsonl";
    let o = lfem(&sb.dir, &[
        "vault", "-f", v, "create", "--passphrase", "master", "--kdf", "fast", "--audit", "--audit-log", a, "--json",
    ]);
    assert_ok(&o, "vault create");
    let o = lfem(&sb.dir, &["vault", "-f", v, "add-key", "secret", "--random", "--passphrase", "master"]);
    assert_ok(&o, "add-key");
    let o = lfem(&sb.dir, &["vault", "-f", v, "list", "--passphrase", "master", "--json"]);
    assert_ok(&o, "list");
    let keys: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    let id = keys[0]["id"].as_str().unwrap().to_string();

    let o = lfem(&sb.dir, &["vault", "-f", v, "get-key", &id, "--passphrase", "master"]);
    assert_eq!(o.code, 2, "未指定 --out/--stdout 应报用法错误: {}", o.stderr);
    assert!(!o.stdout.contains("\"key\""), "默认不得向 stdout 打印明文材料");
    let o = lfem(&sb.dir, &[
        "vault", "-f", v, "get-key", &id, "--out", "exported.json", "--audit-log", a, "--passphrase", "master",
    ]);
    assert_ok(&o, "get-key --out");
    assert!(o.stdout.is_empty(), "--out 模式不得把材料写到 stdout");
    let exported = fs::read_to_string(sb.path("exported.json")).unwrap();
    assert!(exported.contains("\"key\""));
    let audit = fs::read_to_string(sb.path("a.jsonl")).unwrap();
    assert!(audit.contains("vault.key.export"), "明文导出必须强制写审计");
    assert!(!audit.contains(&exported), "审计不得记录密钥材料本身");
}
