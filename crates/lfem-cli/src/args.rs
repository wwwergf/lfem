//! 极简命令行参数解析：`--name value` / `--name=value` / 布尔开关 / 位置参数。
//! 不引入第三方依赖，保证 CLI 体积与供应链面最小。

use lfem_core::{AppError, Code, Result};
use std::collections::{HashMap, HashSet};

pub fn usage(msg: impl Into<String>) -> AppError {
    AppError::new(Code::Usage, msg)
}

pub struct Args {
    pub positional: Vec<String>,
    values: HashMap<String, Vec<String>>,
    bools: HashSet<String>,
}

impl Args {
    /// `value_opts`：需要取值的选项名（不带 `--`）；`bool_opts`：开关型选项名。
    /// `-o` / `-f` / `-h` 分别归一化为 `--out` / `--file` / `--help`。
    pub fn parse(raw: &[String], value_opts: &[&str], bool_opts: &[&str]) -> Result<Args> {
        let mut positional = Vec::new();
        let mut values: HashMap<String, Vec<String>> = HashMap::new();
        let mut bools = HashSet::new();
        let mut i = 0usize;
        while i < raw.len() {
            let tok = raw[i].as_str();
            let normalized = match tok {
                "-o" => Some("out"),
                "-f" => Some("file"),
                "-h" => Some("help"),
                _ => None,
            };
            let (name, inline): (String, Option<String>) = if let Some(n) = normalized {
                (n.to_string(), None)
            } else if let Some(rest) = tok.strip_prefix("--") {
                match rest.split_once('=') {
                    Some((n, v)) => (n.to_string(), Some(v.to_string())),
                    None => (rest.to_string(), None),
                }
            } else {
                positional.push(tok.to_string());
                i += 1;
                continue;
            };
            if bool_opts.contains(&name.as_str()) {
                if inline.is_some() {
                    return Err(usage(format!("选项 --{name} 是开关，不接受参数")));
                }
                bools.insert(name);
            } else if value_opts.contains(&name.as_str()) {
                let v = match inline {
                    Some(v) => v,
                    None => {
                        i += 1;
                        raw.get(i)
                            .cloned()
                            .ok_or_else(|| usage(format!("选项 --{name} 缺少参数")))? 
                    }
                };
                values.entry(name).or_default().push(v);
            } else {
                return Err(usage(format!("未知选项 --{name}（运行 `lfem help` 查看用法）")));
            }
            i += 1;
        }
        Ok(Args { positional, values, bools })
    }

    pub fn has(&self, name: &str) -> bool {
        self.bools.contains(name)
    }

    /// 取选项的第一个值
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).and_then(|v| v.first()).map(|s| s.as_str())
    }

    /// 取可重复选项的全部值（如多个 `--to` / `--key`）
    pub fn all(&self, name: &str) -> &[String] {
        self.values.get(name).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn req(&self, name: &str) -> Result<&str> {
        self.get(name).ok_or_else(|| usage(format!("缺少必需选项 --{name}")))
    }

    pub fn pos(&self, idx: usize, what: &str) -> Result<&str> {
        self.positional
            .get(idx)
            .map(|s| s.as_str())
            .ok_or_else(|| usage(format!("缺少参数：{what}")))
    }
}

/// 把 `-f x --flag <子命令> 余下参数` 拆成（子命令前的选项, 子命令, 余下参数）。
/// 只要跳过前导选项（含 `-f/--vault/--passphrase*` 等带值选项的值）就能找到子命令。
pub fn split_sub<'a>(raw: &'a [String], leading_value_opts: &[&str]) -> (Vec<String>, Option<String>, Vec<String>) {
    let mut pre: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < raw.len() {
        let t = raw[i].as_str();
        if t.starts_with('-') && t != "-" {
            pre.push(t.to_string());
            let name = t.trim_start_matches('-');
            let name = name.split('=').next().unwrap_or("");
            let name = match name {
                "f" => "file",
                "o" => "out",
                _ => name,
            };
            if leading_value_opts.contains(&name) && !t.contains('=') {
                if let Some(v) = raw.get(i + 1) {
                    pre.push(v.clone());
                    i += 1;
                }
            }
            i += 1;
        } else {
            break;
        }
    }
    let sub = raw.get(i).cloned();
    let tail: Vec<String> = raw.iter().skip(i + 1).cloned().collect();
    (pre, sub, tail)
}

pub fn parse_u64(s: &str, what: &str) -> Result<u64> {
    s.trim()
        .parse::<u64>()
        .map_err(|_| usage(format!("{what} 需要非负整数，得到 `{s}`")))
}

pub fn parse_usize(s: &str, what: &str) -> Result<usize> {
    let v = parse_u64(s, what)?;
    usize::try_from(v).map_err(|_| usage(format!("{what} 超出范围: {s}")))
}
