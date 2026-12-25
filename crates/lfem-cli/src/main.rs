//! LFEM 命令行（`lfem`）：
//! - 容器：encrypt / decrypt / inspect / check / open
//! - 完整性：hash（流式 SHA-256）/ merkle（分块 Merkle 根与包含证明）/ proof-verify
//! - OpenPGP：pgp keygen / inspect / encrypt / decrypt / sign / verify（与 GnuPG 双向互通）
//! - 密钥库：vault ...（信封加密、轮换、吊销、自动锁定、OS 凭据管理器 KEK）
//! - 审计：audit verify / show / log（哈希链）
//! - 系统集成：menu install / uninstall / status（HKCU 右键菜单）

mod args;
mod cli_util;
mod cmd_audit;
mod cmd_container;
mod cmd_pgp;
mod cmd_system;
mod cmd_vault;

use args::usage;
use lfem_core::{Code, Result};

const HELP: &str = "\
lfem — LFEM 本地文件加密管理器命令行

用法: lfem <命令> [选项]

容器（LFEM v3 流式认证加密，Argon2id 口令派生 + AES-256-GCM 分块）
  encrypt <输入> [-o <输出>] [--kdf fast|default|paranoid|compat] [--compress] [--chunk-size N] [--name 名称]
          口令: --passphrase <值> | --passphrase-file <文件> | --passphrase-env <变量> | 环境变量 LFEM_PASSPHRASE
          默认输出 <输入>.lfem
  decrypt <输入> [-o <输出>] [口令选项] [--force]       默认输出去掉 .lfem 后缀（或容器内原始文件名）
  inspect <文件> [--json]                                查看头部与尾部摘要（无需密钥）
  check <文件> [口令选项]                                结构校验；带口令则完整解密并逐块认证
  open <文件或文件夹>                                    同 inspect；文件夹则列出其中 .lfem 摘要

完整性
  hash <文件> [--json]                                   流式 SHA-256
  merkle <文件> [--leaf-size N] [--witness 叶序号] [--json]   分块 Merkle 根（可带单叶包含证明）
  proof-verify --root <hex> --leaf <叶文件> --proof <证明 JSON 文件>   校验包含证明

OpenPGP（RFC 4880 子集；可与 GnuPG 2.x 互相收发）
  pgp keygen --uid \"姓名 <邮箱>\" [--bits 3072] [--passphrase ..] [--out-public 公钥.asc] [--out-secret 私钥.asc]
  pgp inspect <密钥文件> [--passphrase ..] [--json]
  pgp encrypt <输入> [-o 输出] --to <公钥.asc>... [--no-armor] [--no-compress] [--filename 名称] [--cipher aes256]
  pgp encrypt <输入> [-o 输出] --passphrase <口令>       对称加密（SKESK + SEIPD/MDC）
  pgp decrypt <输入> [-o 输出] --key <私钥.asc>... [--passphrase ..]   公钥/对称消息均可
  pgp sign <输入> [-o 签名] --key <私钥.asc> [--passphrase ..] [--no-armor] [--hash sha256|sha384|sha512]
  pgp verify <输入> --sig <签名> --key <公钥.asc>... [--json]

密钥库（Vault，信封加密）
  vault help                                             查看 vault 全部子命令

审计日志（SHA-256 哈希链）
  audit help

系统集成（Windows 右键菜单，写入 HKCU 无需管理员）
  menu install [--exe <lfem.exe>] | menu uninstall | menu status

通用
  --force 覆盖已存在输出；--json 机器可读输出；--quiet 关闭进度
  退出码: 0 成功；2 用法错误；3 认证/口令错误；4 已锁定；5 吊销/信任失败；1 其他

示例
  lfem encrypt report.docx --passphrase-file pw.txt            → report.docx.lfem
  lfem inspect report.docx.lfem --json
  lfem merkle big.iso --leaf-size 1048576 --witness 3 --json > proof.json
  lfem pgp keygen --uid \"王同学 <wang@example.com>\" --passphrase s3cret --out-public wang.pub.asc --out-secret wang.sec.asc
  lfem pgp encrypt note.txt --to wang.pub.asc -o note.txt.asc
";

fn exit_code(c: Code) -> i32 {
    match c {
        Code::Usage => 2,
        Code::Auth | Code::Key => 3,
        Code::Locked => 4,
        Code::Revoked | Code::Trust => 5,
        Code::Cancel => 130,
        _ => 1,
    }
}

fn run(raw: &[String]) -> Result<()> {
    let first = match raw.first() {
        Some(s) => s.as_str(),
        None => {
            println!("{HELP}");
            return Ok(());
        }
    };
    let rest = &raw[1..];
    match first {
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            Ok(())
        }
        "--version" | "-V" | "version" => {
            println!("lfem {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "encrypt" => cmd_container::encrypt(rest),
        "decrypt" => cmd_container::decrypt(rest),
        "inspect" => cmd_container::inspect(rest),
        "check" | "verify" => cmd_container::check(rest),
        "open" => cmd_container::inspect(rest),
        "hash" => cmd_container::hash(rest),
        "merkle" => cmd_container::merkle(rest),
        "proof-verify" => cmd_container::proof_verify(rest),
        "pgp" => {
            let sub = rest.first().map(|s| s.as_str()).ok_or_else(|| {
                usage("pgp 需要子命令：keygen / inspect / encrypt / decrypt / sign / verify")
            })?;
            let r = &rest[1..];
            match sub {
                "keygen" | "gen-key" => cmd_pgp::keygen(r),
                "inspect" | "show" => cmd_pgp::inspect(r),
                "encrypt" => cmd_pgp::encrypt(r),
                "decrypt" => cmd_pgp::decrypt(r),
                "sign" => cmd_pgp::sign(r),
                "verify" => cmd_pgp::verify(r),
                "help" | "--help" | "-h" => {
                    println!("lfem pgp <keygen|inspect|encrypt|decrypt|sign|verify> [选项]（详见 lfem help）");
                    Ok(())
                }
                other => Err(usage(format!("未知 pgp 子命令 `{other}`（lfem help 查看用法）"))),
            }
        }
        "vault" => cmd_vault::dispatch(rest),
        "audit" => cmd_audit::dispatch(rest),
        "menu" => cmd_system::dispatch(rest),
        other => Err(usage(format!("未知命令 `{other}`（运行 `lfem help` 查看用法）"))),
    }
}

fn main() {
    // L-09：显式提示 LFEM_HOME 覆盖配置目录的信任含义
    if let Some(notice) = lfem_platform::paths::config_dir_notice() {
        eprintln!("{notice}");
    }
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&raw) {
        eprintln!("错误: {e}");
        std::process::exit(exit_code(e.code));
    }
}
