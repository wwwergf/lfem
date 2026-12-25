//! `lfem audit`：哈希链审计日志的追加、展示与整链校验。

use crate::args::{usage, Args};
use lfem_core::audit::AuditLog;
use lfem_core::util::format_rfc3339;
use lfem_core::{AppError, Code, Result};
use std::path::PathBuf;

fn audit_path(a: &Args) -> PathBuf {
    a.get("file").or_else(|| a.get("audit")).map(PathBuf::from).unwrap_or_else(lfem_platform::paths::audit_path)
}

pub fn dispatch(raw: &[String]) -> Result<()> {
    let (pre, sub, tail) = crate::args::split_sub(raw, &["file", "audit"]);
    let sub = sub.unwrap_or_else(|| "help".to_string());
    let rest: Vec<String> = tail.into_iter().chain(pre).collect();
    match sub.as_str() {
        "verify" => verify(&rest),
        "show" | "list" => show(&rest),
        "log" | "append" => append(&rest),
        "help" | "--help" | "-h" => {
            println!("{AUDIT_HELP}");
            Ok(())
        }
        other => Err(usage(format!("未知 audit 子命令 `{other}`（lfem audit help 查看用法）"))),
    }
}

const AUDIT_HELP: &str = "\
lfem audit [-f 日志文件] <子命令>        （默认路径：平台配置目录下的 audit.jsonl）
  verify                                校验整条哈希链（任何字段被改、记录被删/插/换序都会失败）
  show [--json]                         列出全部记录
  log <事件名> [--actor 主体] [--details JSON对象]   追加一条记录（写穿 + fsync）
  help";

fn verify(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["file", "audit"], &["json"])?;
    let path = audit_path(&a);
    // verify_file 现在流式校验并直接返回 (条数, 链头)，无需再 open 一遍（M-02）
    let (n, head) = AuditLog::verify_file(&path)
        .map_err(|e| AppError::new(e.code, format!("审计日志校验失败（{}）: {}", path.display(), e.msg)))?;
    if a.has("json") {
        let v = serde_json::json!({"ok": true, "file": path.display().to_string(), "entries": n, "head_hash": head});
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        println!("审计日志校验通过: {} 条记录，链头 {}", n, head);
    }
    Ok(())
}

fn show(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["file", "audit"], &["json"])?;
    let path = audit_path(&a);
    let log = AuditLog::open(&path)?;
    let entries = log.entries();
    if a.has("json") {
        println!("{}", serde_json::to_string_pretty(&entries).unwrap_or_default());
        return Ok(());
    }
    if entries.is_empty() {
        println!("(审计日志为空：{})", path.display());
        return Ok(());
    }
    println!("{:<5} {:<20} {:<24} {:<10} {:<16} 详情", "序号", "时间", "事件", "主体", "哈希");
    for e in entries {
        let hash12: String = e.hash.chars().take(12).collect();
        println!(
            "{:<5} {:<20} {:<24} {:<10} {:<16} {}",
            e.seq,
            format_rfc3339(e.time),
            e.event,
            e.actor.as_deref().unwrap_or("-"),
            hash12,
            e.details
        );
    }
    Ok(())
}

fn append(raw: &[String]) -> Result<()> {
    let a = Args::parse(raw, &["file", "audit", "actor", "details"], &["json"])?;
    let event = a.pos(0, "<事件名>")?;
    let text = a.get("details").unwrap_or("{}");
    let details: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| AppError::new(Code::Format, format!("--details 不是合法 JSON: {e}")))?;
    if !details.is_object() && !details.is_null() {
        return Err(usage("--details 必须是 JSON 对象"));
    }
    let path = audit_path(&a);
    let mut log = AuditLog::open(&path)?;
    let entry = log.append(event, a.get("actor"), details)?.clone();
    if a.has("json") {
        println!("{}", serde_json::to_string_pretty(&entry).unwrap_or_default());
    } else {
        println!("已追加审计记录 #{} {}（hash {}）", entry.seq, entry.event, entry.hash);
    }
    Ok(())
}
