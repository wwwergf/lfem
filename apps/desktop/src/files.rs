//! 文件队列的数据模型与纯逻辑（不依赖 GPUI）：条目状态、类型识别、路径工具、输出路径解析、资源管理器定位。

use lfem_core::util::human_bytes;
use std::path::{Path, PathBuf};
use crate::i18n::{t, ts};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Pending,
    Running,
    Done,
    Failed,
    Canceled,
}

impl ItemStatus {
    pub fn label(self) -> &'static str {
        match self {
            ItemStatus::Pending => ts("files.status.pending"),
            ItemStatus::Running => ts("files.status.running"),
            ItemStatus::Done => ts("files.status.done"),
            ItemStatus::Failed => ts("files.status.failed"),
            ItemStatus::Canceled => ts("files.status.canceled"),
        }
    }
}

#[derive(Clone)]
pub struct FileItem {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    /// 文件类型词条 key（`files.kind.*`）；渲染时按当前语言取译文，切语言即时生效
    pub kind: &'static str,
    pub size: u64,
    pub selected: bool,
    pub status: ItemStatus,
    /// 0.0 ..= 1.0
    pub progress: f32,
    pub bytes_done: u64,
    pub rate_bps: f64,
    pub eta_secs: Option<u64>,
    pub stage: String,
    pub message: String,
    pub output: Option<PathBuf>,
    pub result_text: Option<String>,
}

impl FileItem {
    pub fn new(id: u64, path: PathBuf) -> FileItem {
        let meta = std::fs::metadata(&path).ok();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let kind = detect_kind(&path);
        FileItem {
            id,
            path,
            name,
            kind,
            size,
            selected: false,
            status: ItemStatus::Pending,
            progress: 0.0,
            bytes_done: 0,
            rate_bps: 0.0,
            eta_secs: None,
            stage: String::new(),
            message: String::new(),
            output: None,
            result_text: None,
        }
    }

    pub fn reset_for_run(&mut self, output: Option<PathBuf>) {
        self.status = ItemStatus::Pending;
        self.progress = 0.0;
        self.bytes_done = 0;
        self.rate_bps = 0.0;
        self.eta_secs = None;
        self.stage.clear();
        self.message.clear();
        self.output = output;
        self.result_text = None;
    }

    /// 文件名下方的一行说明：待处理显示识别类型，处理中显示阶段，成功显示输出，失败显示原因。
    pub fn detail(&self) -> String {
        match self.status {
            ItemStatus::Pending => ts(self.kind).to_string(),
            ItemStatus::Running => {
                if self.stage.is_empty() {
                    ts("files.running_more").to_string()
                } else {
                    format!("{} · {}", stage_text(&self.stage), ts(self.kind))
                }
            }
            ItemStatus::Done => match &self.output {
                Some(p) => format!("→ {}", p.display()),
                None => self
                    .message
                    .lines()
                    .next()
                    .filter(|l| !l.is_empty())
                    .unwrap_or(ts("files.done"))
                    .to_string(),
            },
            ItemStatus::Failed => self.message.clone(),
            ItemStatus::Canceled => ts("files.cancel_detail").to_string(),
        }
    }
}

/// 读取文件头 + 后缀，粗略识别文件类型，返回词条 key（仅用于列表展示，不参与任何安全判断）。
pub fn detect_kind(path: &Path) -> &'static str {
    use std::io::Read;
    let mut buf = [0u8; 96];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
    let head = &buf[..n];
    if head.starts_with(b"LFEM3STR") {
        return "files.kind.lfem_v3";
    }
    if head.starts_with(b"-----BEGIN PGP ") {
        let s = String::from_utf8_lossy(head);
        if s.contains("MESSAGE") {
            return "files.kind.pgp_msg";
        }
        if s.contains("PUBLIC KEY BLOCK") {
            return "files.kind.pgp_pub";
        }
        if s.contains("PRIVATE KEY BLOCK") {
            return "files.kind.pgp_sec";
        }
        if s.contains("SIGNATURE") {
            return "files.kind.pgp_sig";
        }
        return "files.kind.armor";
    }
    if head.starts_with(b"-----BEGIN ") {
        let s = String::from_utf8_lossy(head);
        if s.contains("PUBLIC KEY") {
            return "files.kind.pem_pub";
        }
        if s.contains("PRIVATE KEY") {
            return "files.kind.pem_sec";
        }
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "lfem" => "files.kind.lfem",
        "asc" => "files.kind.armor",
        "pgp" | "gpg" => "files.kind.pgp_raw",
        "sig" => "files.kind.pgp_sig",
        "zip" => "files.kind.zip",
        _ => "files.kind.plain",
    }
}

/// 核心库进度阶段标识（`encrypt` / `pgp-decrypt` 等语言无关标记）→ 当前语言词条。
/// 未知标识原样返回（core 未来新增阶段时不至于显示 ⟦key⟧）。
pub fn stage_text(stage: &str) -> &str {
    let key = match stage {
        "encrypt" => "files.stage.encrypt",
        "decrypt" => "files.stage.decrypt",
        "sha256" => "files.stage.sha256",
        "merkle" => "files.stage.merkle",
        "pgp-encrypt" => "files.stage.pgp_encrypt",
        "pgp-decrypt" => "files.stage.pgp_decrypt",
        "pgp-sign" => "files.stage.pgp_sign",
        "pgp-verify" => "files.stage.pgp_verify",
        _ => return stage,
    };
    ts(key)
}

/// 在文件名后追加后缀（不替换已有扩展名）：`a.txt` + `.lfem` → `a.txt.lfem`。
pub fn with_suffix(input: &Path, suffix: &str) -> PathBuf {
    let mut s = input.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// 目标已存在时在文件名后加序号：`report.txt.lfem` → `report.txt (1).lfem`、`report.txt` → `report (1).txt`。
/// 以扩展名前的文件名为主体插入 ` (n)`（Windows 资源管理器习惯），从 1 递增直到不冲突。
pub fn unique_path(path: &Path) -> PathBuf {
    unique_path_avoiding(path, None)
}

/// 同 [`unique_path`]，但把 `ignore` 视为「不存在」——用于刚写到临时命名的文件再改名到内嵌文件名时，
/// 避免把自己算进占用序号（否则会出现 `pgp.txt` 已存在却产出 `pgp (2).txt` 的跳号）。
pub fn unique_path_avoiding(path: &Path, ignore: Option<&Path>) -> PathBuf {
    let taken = |p: &Path| p.exists() && ignore != Some(p);
    if !taken(path) {
        return path.to_path_buf();
    }
    let Some(fname) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
        return path.to_path_buf();
    };
    let (stem, ext) = match fname.rfind('.') {
        Some(i) if i > 0 => (&fname[..i], &fname[i..]),
        _ => (fname.as_str(), ""),
    };
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    for n in 1..=9999u32 {
        let cand = parent.join(format!("{stem} ({n}){ext}"));
        if !taken(&cand) {
            return cand;
        }
    }
    // 极端情况：9999 个重名 → 退回时间戳，绝不覆盖
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    parent.join(format!("{stem} ({ts}){ext}"))
}

/// 默认浏览/保存目录：文档 → 桌面 → 主目录 → 当前目录。
pub fn default_output_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    if let Some(h) = home {
        for sub in ["Documents", "Desktop"] {
            let p = h.join(sub);
            if p.is_dir() {
                return p;
            }
        }
        return h;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// 多个路径的输入框：按分号 / 换行分割，去掉引号与空白（用于多收件人公钥、多验签公钥）。
pub fn split_paths(s: &str) -> Vec<PathBuf> {
    s.split([';', '\n', '\r'])
        .map(|p| p.trim().trim_matches('"').trim())
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// 展开拖入/选择的路径：文件原样保留，文件夹递归收集其中的文件（上限 3000 个，按名称排序）。
pub fn collect_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    const LIMIT: usize = 3000;
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if out.len() >= LIMIT {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if out.len() >= LIMIT {
                return;
            }
            if p.is_dir() {
                walk(&p, out);
            } else if p.is_file() {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for p in paths {
        if out.len() >= LIMIT {
            break;
        }
        if p.is_dir() {
            walk(p, &mut out);
        } else if p.is_file() {
            out.push(p.clone());
        }
    }
    out
}

pub fn fmt_eta(secs: Option<u64>) -> String {
    match secs {
        Some(s) => format!("{:02}:{:02}", s / 60, s % 60),
        None => "—".to_string(),
    }
}

pub fn fmt_rate(bps: f64) -> String {
    if !(bps > 1.0) {
        "—".to_string()
    } else {
        format!("{}/s", human_bytes(bps as u64))
    }
}

/// 截掉路径后面的详情括注：全角 `（` 直接截；半角 ` (` 视为详情起点，
/// 但「同名自动编号」后缀 ` (1)` / ` (12)`（括号内纯数字）属于文件名本身，跳过。
fn cut_detail(s: &str) -> &str {
    if let Some(i) = s.find('（') {
        return &s[..i];
    }
    let mut from = 0;
    while let Some(pos) = s[from..].find(" (") {
        let at = from + pos;
        let after = &s[at + 2..];
        if let Some(close) = after.find(')') {
            let inner = &after[..close];
            if !inner.is_empty() && inner.bytes().all(|c| c.is_ascii_digit()) {
                from = at + 2;
                continue;
            }
        }
        return &s[..at];
    }
    s
}

/// 从作业返回的文案里解析输出文件路径（`已解密 A → B` / `已加密 A → B（…）` / `已生成分离签名 B（…）`）。
/// 语言无关：` → ` 分隔符各语言一致；分离签名前缀遍历全部语言的词条逐一尝试
/// （消息可能产自切换语言之前的工作线程）。
pub fn parse_output_path(msg: &str) -> Option<PathBuf> {
    let first = msg.lines().next()?;
    if let Some((_, rest)) = first.split_once(" → ") {
        let p = cut_detail(rest).trim();
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    for l in lfem_i18n::Locale::ALL {
        if let Some(rest) = first.strip_prefix(lfem_i18n::ts(l, "job.sign_done_prefix")) {
            let p = cut_detail(rest).trim();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

/// 在 Windows 资源管理器中定位文件（选中）或打开文件夹。
pub fn reveal(path: &Path) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use std::process::Command;
        let arg = if path.is_file() {
            format!("/select,{}", path.display())
        } else if path.is_dir() {
            path.display().to_string()
        } else {
            return Err(t("files.err.path_missing", &[("path", &path.display().to_string())]));
        };
        Command::new("explorer")
            .arg(&arg)
            .spawn()
            .map(|_| t("files.log.revealed", &[("path", &path.display().to_string())]))
            .map_err(|e| t("files.err.explorer_fail", &[("e", &e.to_string())]))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err(ts("files.err.reveal_windows_only").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffix_split_and_message_parsing() {
        assert_eq!(with_suffix(Path::new("C:/a/report.docx"), ".lfem"), PathBuf::from("C:/a/report.docx.lfem"));
        let ps = split_paths(" a.asc ; \"b.asc\"\n c.asc ; ; ");
        assert_eq!(ps, vec![PathBuf::from("a.asc"), PathBuf::from("b.asc"), PathBuf::from("c.asc")]);
        assert!(split_paths("  ").is_empty());

        let m = "已解密 C:/x/a.lfem → C:/x/a.txt\n明文 1.2 KB";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a.txt")));
        let m = "已加密 C:/x/a.txt → C:/x/a.txt.lfem（2.0 KB，Armor 开，压缩 ZIP）";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a.txt.lfem")));
        let m = "已生成分离签名 C:/x/a.txt.sig.asc（128 字节，签名者 A，密钥 X，SHA-256）";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a.txt.sig.asc")));
        // 英文模板同样可解析（语言无关）；自动编号 " (1)" 属于文件名
        let m = "Decrypted C:/x/a.lfem → C:/x/a (1).txt\nPlaintext 1.2 KB";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a (1).txt")));
        let m = "Detached signature written: C:/x/a.txt.sig.asc (128 bytes, signer A, key X, SHA-256)";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a.txt.sig.asc")));
        let m = "Detached signature written: C:/x/a (1).sig.asc (128 bytes, signer A, key X, SHA-256)";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a (1).sig.asc")));
        let m = "Encrypted C:/x/a.txt → C:/x/a.txt.pgp (mode passphrase, AES-256, Armor off, compression none)";
        assert_eq!(parse_output_path(m), Some(PathBuf::from("C:/x/a.txt.pgp")));
        assert_eq!(parse_output_path("SHA-256(C:/x/a.txt) = abcd"), None);
    }

    #[test]
    fn formatting_helpers() {
        assert_eq!(fmt_eta(Some(65)), "01:05");
        assert_eq!(fmt_eta(None), "—");
        assert_eq!(fmt_rate(0.0), "—");
        assert_eq!(fmt_rate(2048.0), "2.0 KB/s");
    }

    #[test]
    fn unique_path_appends_sequence_before_extension() {
        let base = std::env::var("LFEM_WORK_DIR").unwrap_or_else(|_| "E:/lfem-build".to_string());
        let dir = PathBuf::from(base).join("desktop-it").join(format!("unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 不存在 → 原样
        let p = dir.join("report.txt.lfem");
        assert_eq!(unique_path(&p), p);
        // 已存在 → report.txt (1).lfem；再建一个 → (2)
        std::fs::write(&p, b"x").unwrap();
        let p1 = unique_path(&p);
        assert_eq!(p1, dir.join("report.txt (1).lfem"));
        std::fs::write(&p1, b"x").unwrap();
        let p2 = unique_path(&p);
        assert_eq!(p2, dir.join("report.txt (2).lfem"));
        // 解密目标：report.txt → report (1).txt；无扩展名 → name (1)
        std::fs::write(dir.join("report.txt"), b"x").unwrap();
        assert_eq!(unique_path(&dir.join("report.txt")), dir.join("report (1).txt"));
        std::fs::write(dir.join("noext"), b"x").unwrap();
        assert_eq!(unique_path(&dir.join("noext")), dir.join("noext (1)"));
        // 只有真实存在才改名：任意其他文件不受影响
        assert_eq!(unique_path(&dir.join("other.bin")), dir.join("other.bin"));
        // 跳过自己：pgp.txt 已存在、pgp (1).txt 就是刚写的 dest → 应停在 (1)，不跳到 (2)
        let d1 = dir.join("pgp (1).txt");
        std::fs::write(dir.join("pgp.txt"), b"x").unwrap();
        std::fs::write(&d1, b"x").unwrap();
        assert_eq!(unique_path_avoiding(&dir.join("pgp.txt"), Some(&d1)), d1);
        // ignore 存在与否不影响其他已存在文件：pgp.txt 与 d1 都占用时，别的文件仍取 (2)
        std::fs::write(dir.join("other (1).txt"), b"x").unwrap();
        let other = dir.join("other.txt");
        std::fs::write(&other, b"x").unwrap();
        assert_eq!(unique_path_avoiding(&other, Some(&d1)), dir.join("other (2).txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
