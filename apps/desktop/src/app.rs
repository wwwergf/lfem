//! LFEM 桌面壳（GPUI）主模块：应用状态、后台任务队列、菜单动作、密钥库 / 审计 / 工具 / 弹窗逻辑。
//!
//! 界面是「极简 + 弹窗」结构（`views.rs` 渲染）：
//! - 主窗口只有：菜单栏 → 两个页签（加密 / 解密）+ 主按钮 → 一行参数（只放当前方式必需的字段，专有名词旁有 `?`）
//!   → 文件队列（拖放 / 原生对话框添加 / 可取消重试定位复制）→ 状态栏；
//! - 其余全部进弹窗：加密选项、生成密钥、查看密钥、密钥库、审计日志、操作日志、工具（签名/验签/摘要/Merkle/容器检查/信息）、结果、关于、名词解释。
//! - 文件添加走 Windows 系统自带对话框（`dialog.rs`：comdlg32 GetOpenFileNameW / GetSaveFileNameW）。
//! - 所有写文件的作业都经 `jobs.rs`：原子输出 + 同名自动编号（不覆盖已有文件）。

use crate::dialog;
use crate::files::{self, FileItem, ItemStatus};
use crate::jobs::{self, EncReqMode, EncryptReq, PgpEncryptReq};
use crate::webauthn as ws;
use crate::text_input::TextInput;
use crate::theme::*;
use gpui::{
    actions, div, prelude::*, px, rgb, ClickEvent, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle,
    MouseDownEvent, Render, ScrollHandle, Window,
};
use lfem_core::asym;
use lfem_core::audit::{AuditEntry, AuditLog};
use lfem_core::container::{WrapKey, SYM_ALGS};
use lfem_core::crypto::KdfSpec;
use lfem_core::stream::{CancelToken, Progress};
use lfem_core::util::now_unix;
use lfem_core::vault::{random_symmetric_material, Vault};
use lfem_core::{AppError, Code};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use crate::i18n::{t, ts};

actions!(lfem_app, [OpenPicker, Escape, TabNext, TabPrev, OpenFileMenu]);

/// 首次引导的键盘动作（← 上一步 / → Enter 下一步 / 跳过）
#[derive(Clone, Copy, PartialEq, Eq, gpui::Action)]
#[action(namespace = lfem_app)]
pub struct GuideNextAction;
#[derive(Clone, Copy, PartialEq, Eq, gpui::Action)]
#[action(namespace = lfem_app)]
pub struct GuidePrevAction;

/// 容器 KDF 档位（与 `KdfSpec::profile` 对应）
pub(crate) const KDF_NAMES: [&str; 4] = ["default", "fast", "paranoid", "compat"];
/// OpenPGP RSA 位数
pub(crate) const KEY_BITS: [usize; 3] = [2048, 3072, 4096];
/// 容器分块大小 (64 KB / 256 KB / 1 MB / 4 MB)
pub(crate) const CHUNK_SIZES: [usize; 4] = [64 << 10, 256 << 10, 1 << 20, 4 << 20];
/// OpenPGP 对称算法编号（RFC 4880）：AES-256 / AES-192 / AES-128
pub(crate) const PGP_CIPHERS: [u8; 3] = [9, 8, 7];
pub(crate) const KEK_NAME: &str = "lfem-vault";
pub(crate) const AUTOLOCK_STEPS: [u64; 5] = [60, 300, 900, 3600, 0];

/// 首次引导总步数（P1 精简为 1 屏「选择加密方式 + 一句话本地承诺」；界面见 `views::render_guide`）
pub(crate) const GUIDE_STEPS: usize = 1;

/// 首次引导「已看过」标记文件：与密钥库 / 审计日志同目录（`LFEM_HOME` → `%APPDATA%\LFEM` → `.lfem`）
pub(crate) fn guide_marker_path() -> PathBuf {
    lfem_platform::paths::config_dir().join("onboarding.json")
}

/// 纯解析：只有 `{"seen": true, ...}` 才算看过；文件缺失、损坏或其它值都当作首次启动
pub(crate) fn guide_seen_in(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("seen").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

pub(crate) fn guide_seen() -> bool {
    std::fs::read_to_string(guide_marker_path()).map(|t| guide_seen_in(&t)).unwrap_or(false)
}

fn mark_guide_seen() -> Result<(), String> {
    lfem_platform::paths::ensure_config_dir().map_err(|e| e.to_string())?;
    let body = serde_json::json!({ "seen": true, "version": 1, "at": now_unix() }).to_string();
    std::fs::write(guide_marker_path(), body).map_err(|e| e.to_string())
}

/// 外观设置持久化文件（主题 / 密度 / 缩放 / 减少动效），与引导标记同目录
pub(crate) fn appearance_path() -> PathBuf {
    lfem_platform::paths::config_dir().join("appearance.json")
}

/// 外观设置快照：`(dark_mode, density_idx, scale_idx, reduce_motion, language, sidebar_collapsed)`
#[derive(Clone)]
pub(crate) struct Appearance {
    pub(crate) dark_mode: u8,
    pub(crate) density_idx: u8,
    pub(crate) scale_idx: u8,
    pub(crate) reduce_motion: bool,
    /// 界面语言：`"system"`（跟随系统）/ `"zh-CN"` / `"en-US"`
    pub(crate) language: String,
    /// 左侧栏是否收起为纯图标窄栏
    pub(crate) sidebar_collapsed: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self { dark_mode: 0, density_idx: 1, scale_idx: 1, reduce_motion: false, language: lfem_i18n::SETTING_SYSTEM.to_string(), sidebar_collapsed: false }
    }
}

/// 纯解析：缺字段 / 损坏 / 越界都回退到默认值（不 panic、不阻断启动）
pub(crate) fn appearance_from_json(text: &str) -> Appearance {
    let v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Appearance::default(),
    };
    let n = |key: &str, fallback: u8, max: u8| -> u8 {
        v.get(key).and_then(|x| x.as_u64()).map(|x| x as u8).filter(|x| *x <= max).unwrap_or(fallback)
    };
    Appearance {
        dark_mode: n("dark_mode", 0, 1),
        density_idx: n("density_idx", 1, 2),
        scale_idx: n("scale_idx", 1, 3),
        reduce_motion: v.get("reduce_motion").and_then(|x| x.as_bool()).unwrap_or(false),
        language: v
            .get("language")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| s.eq_ignore_ascii_case(lfem_i18n::SETTING_SYSTEM) || lfem_i18n::Locale::from_tag(s).is_some())
            .map(|s| s.to_string())
            .unwrap_or_else(|| lfem_i18n::SETTING_SYSTEM.to_string()),
        sidebar_collapsed: v.get("sidebar_collapsed").and_then(|x| x.as_bool()).unwrap_or(false),
    }
}

pub(crate) fn load_appearance() -> Appearance {
    std::fs::read_to_string(appearance_path())
        .map(|t| appearance_from_json(&t))
        .unwrap_or_default()
}

fn save_appearance(a: &Appearance) {
    if lfem_platform::paths::ensure_config_dir().is_err() {
        return;
    }
    let body = serde_json::json!({
        "dark_mode": a.dark_mode,
        "density_idx": a.density_idx,
        "scale_idx": a.scale_idx,
        "reduce_motion": a.reduce_motion,
        "language": a.language,
        "sidebar_collapsed": a.sidebar_collapsed,
    })
    .to_string();
    let _ = std::fs::write(appearance_path(), body);
}

// ---------------------------------------------------------------------------
// 枚举：页签 / 加密选项 / 弹窗 / 菜单 / 工具
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Encrypt,
    Decrypt,
}

impl View {
    pub fn action_label(self) -> &'static str {
        match self {
            View::Encrypt => ts("app.view.encrypt"),
            View::Decrypt => ts("app.view.decrypt"),
        }
    }
    pub fn audit_key(self) -> &'static str {
        match self {
            View::Encrypt => "encrypt",
            View::Decrypt => "decrypt",
        }
    }
}

/// 加密方式：口令（对称）/ 公钥（非对称）/ 混合（口令 + 公钥）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EncMode {
    Passphrase,
    PublicKey,
    Hybrid,
}

impl EncMode {
    pub fn label(self) -> &'static str {
        match self {
            EncMode::Passphrase => ts("app.mode.passphrase"),
            EncMode::PublicKey => ts("app.mode.public_key"),
            EncMode::Hybrid => ts("app.mode.hybrid"),
        }
    }
    pub fn uses_pass(self) -> bool {
        matches!(self, EncMode::Passphrase | EncMode::Hybrid)
    }
    pub fn uses_keys(self) -> bool {
        matches!(self, EncMode::PublicKey | EncMode::Hybrid)
    }
}

/// 加密格式：LFEM 容器（.lfem）或 OpenPGP 报文（.asc / .pgp）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EncFormat {
    Container,
    OpenPgp,
}

impl EncFormat {
    pub fn label(self) -> &'static str {
        match self {
            EncFormat::Container => ts("app.format.container"),
            EncFormat::OpenPgp => "OpenPGP",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolKind {
    Sign,
    Verify,
    Hash,
    Merkle,
    Check,
    Inspect,
}

impl ToolKind {
    pub fn title(self) -> &'static str {
        match self {
            ToolKind::Sign => ts("app.tool.sign"),
            ToolKind::Verify => ts("app.tool.verify"),
            ToolKind::Hash => ts("app.tool.hash"),
            ToolKind::Merkle => ts("app.tool.merkle"),
            ToolKind::Check => ts("app.tool.check"),
            ToolKind::Inspect => ts("app.tool.inspect"),
        }
    }
    pub fn subtitle(self) -> &'static str {
        match self {
            ToolKind::Sign => ts("app.tool.sign_sub"),
            ToolKind::Verify => ts("app.tool.verify_sub"),
            ToolKind::Hash => ts("app.tool.hash_sub"),
            ToolKind::Merkle => ts("app.tool.merkle_sub"),
            ToolKind::Check => ts("app.tool.check_sub"),
            ToolKind::Inspect => ts("app.tool.inspect_sub"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeygenKind {
    OpenPgpRsa,
    EcdhP256,
}

/// 当前打开的弹窗（同一时刻最多一个；名词解释 `help` 是独立浮层，可叠在弹窗上）
#[derive(Clone, Debug)]
pub enum Modal {
    Settings,
    Keygen,
    KeyInspect,
    Tool(ToolKind),
    About,
    /// MIT 许可证全文（关于页底部入口）
    License,
    /// 不可逆操作的确认弹窗：文案带具体对象与后果，不用泛化「确定吗」；关闭后回到来源弹窗
    Confirm(ConfirmModal),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MenuId {
    File,
    Key,
    Tools,
    View,
    Help,
}

type MenuHandler = fn(&mut LfemApp, &ClickEvent, &mut Window, &mut Context<LfemApp>);
type FileMenuHandler = fn(&mut LfemApp, u64, &ClickEvent, &mut Window, &mut Context<LfemApp>);

pub(crate) enum MenuRow {
    Item(&'static str, &'static str, MenuHandler),
    Sep,
}

/// 文件行右键菜单的锚点：目标文件 id + 窗口内逻辑坐标（已按视口夹取，不会溢出窗口）
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct FileMenuAnchor {
    pub(crate) id: u64,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

/// 右键菜单专用行：带目标文件 id，复用与行内链接相同的 `LfemApp` 命令方法（动词/结果一致）
pub(crate) enum FileMenuRow {
    Item(&'static str, FileMenuHandler),
    Sep,
}

/// 队列可逆删除的快照：直接执行并在文件面板提供「撤销」
#[derive(Clone)]
pub(crate) enum QueueUndo {
    Clear(Vec<FileItem>),
    Remove { at: usize, item: FileItem },
    RemoveDone(Vec<(usize, FileItem)>),
}

impl QueueUndo {
    pub(crate) fn label(&self) -> String {
        match self {
            QueueUndo::Clear(v) => t("app.undo.cleared", &[("n", &v.len().to_string())]),
            QueueUndo::Remove { item, .. } => t("app.undo.removed", &[("name", &item.name)]),
            QueueUndo::RemoveDone(v) => t("app.undo.removed_done", &[("n", &v.len().to_string())]),
        }
    }
}

/// 确认弹窗：携带来源弹窗（如在密钥库里点「吊销所选」→ 取消 / 执行后仍回密钥库）
#[derive(Clone, Debug)]
pub(crate) struct ConfirmModal {
    pub(crate) kind: ConfirmKind,
    pub(crate) back: Option<Box<Modal>>,
}

/// 不可逆操作：确认后才执行，文案说出具体对象与后果
#[derive(Clone, Debug)]
pub(crate) enum ConfirmKind {
    RevokeKey { id: String },
    ClearLog { count: usize },
    ResetAppearance,
    ResetParams,
}

impl ConfirmKind {
    pub(crate) fn title(&self) -> &'static str {
        match self {
            ConfirmKind::RevokeKey { .. } => ts("app.confirm.revoke.title"),
            ConfirmKind::ClearLog { .. } => ts("app.confirm.clear_log.title"),
            ConfirmKind::ResetAppearance => ts("app.confirm.reset_appearance.title"),
            ConfirmKind::ResetParams => ts("app.confirm.reset_params.title"),
        }
    }
    pub(crate) fn sub(&self) -> &'static str {
        match self {
            ConfirmKind::RevokeKey { .. } => ts("app.confirm.revoke.sub"),
            ConfirmKind::ClearLog { .. } => ts("app.confirm.clear_log.sub"),
            ConfirmKind::ResetAppearance => ts("app.confirm.reset_appearance.sub"),
            ConfirmKind::ResetParams => ts("app.confirm.reset_params.sub"),
        }
    }
    pub(crate) fn body(&self) -> String {
        match self {
            ConfirmKind::RevokeKey { id } => t("app.confirm.revoke.body", &[("id", id)]),
            ConfirmKind::ClearLog { count } => t("app.confirm.clear_log.body", &[("n", &count.to_string())]),
            ConfirmKind::ResetAppearance => ts("app.confirm.reset_appearance.body").to_string(),
            ConfirmKind::ResetParams => ts("app.confirm.reset_params.body").to_string(),
        }
    }
    pub(crate) fn action(&self) -> String {
        match self {
            ConfirmKind::RevokeKey { id } => t("app.confirm.revoke.action", &[("id", id)]),
            ConfirmKind::ClearLog { count } => t("app.confirm.clear_log.action", &[("n", &count.to_string())]),
            ConfirmKind::ResetAppearance => ts("app.confirm.reset_appearance.action").to_string(),
            ConfirmKind::ResetParams => ts("app.confirm.reset_params.action").to_string(),
        }
    }
}

/// 对话框回填目标
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Recips,
    DecKey,
    KgPub,
    KgSec,
    KiFile,
    TFile,
    TKey,
    TSig,
}

// ---------------------------------------------------------------------------
// 日志 / 后台任务
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Err,
}

pub struct LogEntry {
    pub time: String,
    pub level: Level,
    pub text: String,
}

/// 关于页「获取更新」的状态机（RUI6：默认 Idle，仅用户点击后查询 GitHub Releases 最新版本）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        tag: String,
    },
    Available {
        tag: String,
        url: String,
    },
    Failed {
        kind: UpdateFail,
        detail: String,
    },
}

/// 获取更新失败的分类（决定界面用哪条词条与提示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateFail {
    /// 401/403/404：仓库不存在、访问受限、限流或 Token 无效
    Auth,
    /// 响应不是预期 JSON（字段缺失 / 非法）
    Parse,
    /// 网络错误、HTTP 5xx、线程启动失败等
    Other,
}

/// 「获取更新」查询的仓库：默认 `lfem_platform::update::DEFAULT_REPO`，可用 `LFEM_UPDATE_REPO` 覆盖（测试 / 分支构建）。
pub(crate) fn update_repo() -> String {
    std::env::var("LFEM_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| lfem_platform::update::DEFAULT_REPO.to_string())
}

/// 查询用的可选只读 Token（公开仓库无需，私有 / 限流时使用）：`LFEM_GITHUB_TOKEN` 优先，其次 `GITHUB_TOKEN`；只被本次请求使用，不落盘、不进日志。
fn update_token() -> Option<String> {
    ["LFEM_GITHUB_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .find_map(|k| std::env::var(k).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

#[derive(Clone, Copy, PartialEq)]
pub enum LogFilter {
    All,
    Info,
    Ok,
    Warn,
    Err,
}

impl LogFilter {
    pub fn label(self) -> &'static str {
        match self {
            LogFilter::All => ts("app.logfilter.all"),
            LogFilter::Info => ts("app.logfilter.info"),
            LogFilter::Ok => ts("app.logfilter.ok"),
            LogFilter::Warn => ts("app.logfilter.warn"),
            LogFilter::Err => ts("app.logfilter.err"),
        }
    }
    pub fn next(self) -> Self {
        match self {
            LogFilter::All => LogFilter::Info,
            LogFilter::Info => LogFilter::Ok,
            LogFilter::Ok => LogFilter::Warn,
            LogFilter::Warn => LogFilter::Err,
            LogFilter::Err => LogFilter::All,
        }
    }
    pub fn matches(self, l: Level) -> bool {
        match self {
            LogFilter::All => true,
            LogFilter::Info => l == Level::Info,
            LogFilter::Ok => l == Level::Ok,
            LogFilter::Warn => l == Level::Warn,
            LogFilter::Err => l == Level::Err,
        }
    }
}

type TaskFn = Box<dyn FnOnce(&CancelToken, &mut dyn FnMut(Progress)) -> Result<String, AppError> + Send>;

/// 后台作业的失败：保留错误码（界面据此判断是否闪「口令错误」）与展示文本。
#[derive(Clone, Debug)]
struct JobFailure {
    code: Code,
    text: String,
}

impl From<AppError> for JobFailure {
    fn from(e: AppError) -> Self {
        Self { code: e.code, text: e.to_string() }
    }
}

/// 构建任务失败时指出要轻闪的字段（口令为空 / 两次不一致 / 解密缺凭据）：
/// 让「为什么失败」在对应输入框上被看见（整改项 D：口令错误一次性轻闪）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CueField {
    Pass,
    Pass2,
    DecPass,
}

/// `build_tasks` 的错误：展示文本 + 需要轻闪的字段（无字段级错误时为 `None`）
pub(crate) struct TaskBuildError {
    msg: String,
    cue: Option<CueField>,
}

impl TaskBuildError {
    fn plain(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), cue: None }
    }
    fn cue(msg: impl Into<String>, field: CueField) -> Self {
        Self { msg: msg.into(), cue: Some(field) }
    }
}

enum JobMsg {
    Begin { id: Option<u64>, index: usize, total: usize },
    Progress { id: Option<u64>, p: Progress },
    Done { id: Option<u64>, result: Result<String, JobFailure>, canceled: bool, ms: u64 },
    Finished,
}

pub(crate) struct RunningBatch {
    pub(crate) title: String,
    rx: Receiver<JobMsg>,
    cancel: CancelToken,
    /// Some(n) = 文件队列批处理；None = 单个后台作业（生成密钥 / 工具）
    pub(crate) total: Option<usize>,
    target_ids: Vec<u64>,
    audit_key: &'static str,
    pub(crate) done: usize,
    ok: usize,
    fail: usize,
    canceled: usize,
    current_id: Option<u64>,
    progress: Option<Progress>,
    started: Instant,
    cancel_requested: bool,
}

struct TaskSpec {
    id: u64,
    output: Option<PathBuf>,
    task: TaskFn,
}

// ---------------------------------------------------------------------------
// 应用状态
// ---------------------------------------------------------------------------

pub struct LfemApp {
    pub(crate) view: View,
    pub(crate) open_menu: Option<MenuId>,
    /// 正在退场的下拉菜单：状态已收起，画面再淡出 `dur_exit()`（120ms），到点由 `on_tick` 清掉
    pub(crate) leaving_menu: Option<crate::motion::Leaving<MenuId>>,
    /// 文件行右键菜单（§7-2/§7-3：作用于当前文件的命令进右键菜单）
    pub(crate) file_menu: Option<FileMenuAnchor>,
    pub(crate) leaving_file_menu: Option<crate::motion::Leaving<FileMenuAnchor>>,
    pub(crate) modal: Option<Modal>,
    /// 正在退场的弹窗：同上。`Modal` 的渲染是纯函数，存快照即可重画
    pub(crate) leaving_modal: Option<crate::motion::Leaving<Modal>>,
    /// `Some(None)` = 名词解释目录；`Some(Some(i))` = 显示第 i 个词条；`None` = 未打开
    pub(crate) help: Option<Option<usize>>,
    /// 首次启动引导：`Some(step)` = 正在显示第 step 步（0 起，共 `GUIDE_STEPS` 步）；`None` = 不显示
    pub(crate) guide: Option<usize>,
    // 加密页
    pub(crate) pass: Entity<TextInput>,
    pub(crate) pass2: Entity<TextInput>,
    pub(crate) recips: Entity<TextInput>,
    pub(crate) enc_mode: EncMode,
    pub(crate) enc_format: EncFormat,
    pub(crate) sym_idx: usize,
    pub(crate) kdf_idx: usize,
    pub(crate) compress: bool,
    pub(crate) chunk_idx: usize,
    pub(crate) armor: bool,
    pub(crate) pgp_compress: bool,
    // 解密页
    pub(crate) dec_pass: Entity<TextInput>,
    pub(crate) dec_key: Entity<TextInput>,
    // 生成密钥弹窗
    pub(crate) kg_kind: KeygenKind,
    pub(crate) uid: Entity<TextInput>,
    pub(crate) kg_pub: Entity<TextInput>,
    pub(crate) kg_sec: Entity<TextInput>,
    pub(crate) kg_pass: Entity<TextInput>,
    pub(crate) bits_idx: usize,
    // 查看密钥弹窗
    pub(crate) ki_file: Entity<TextInput>,
    pub(crate) ki_pass: Entity<TextInput>,
    pub(crate) inspect_result: Option<String>,
    // 工具弹窗
    pub(crate) t_file: Entity<TextInput>,
    pub(crate) t_key: Entity<TextInput>,
    pub(crate) t_sig: Entity<TextInput>,
    pub(crate) t_pass: Entity<TextInput>,
    pub(crate) t_leaf: Entity<TextInput>,
    pub(crate) t_witness: Entity<TextInput>,
    // 密钥库弹窗
    pub(crate) vault: Option<Vault>,
    pub(crate) vault_path: PathBuf,
    pub(crate) vault_sel: Option<String>,
    pub(crate) vault_pass: Entity<TextInput>,
    pub(crate) use_os_kek: bool,
    pub(crate) key_name: Entity<TextInput>,
    /// 硬件密钥（WebAuthn）已绑定凭证记录（`webauthn.json`）
    pub(crate) wa_cred: Option<ws::CredRecord>,
    /// 本机 WebAuthn 能力探测结果（API 版本 / Windows Hello 可用性）
    pub(crate) wa_status: lfem_platform::webauthn::WebauthnStatus,
    /// 进行中的 WebAuthn 操作文案（`None` = 空闲；工作线程阻塞在系统弹窗上时显示）
    pub(crate) wa_busy: Option<&'static str>,
    /// 最近一次 WebAuthn 操作的结果文本（成功 / 失败原因，显示在弹窗状态行）
    pub(crate) wa_msg: Option<(bool, String)>,
    /// WebAuthn 工作线程回传通道（`on_tick` 轮询）
    pub(crate) ws_rx: Option<Receiver<ws::WsOutcome>>,
    // 审计弹窗
    pub(crate) audit_entries: Vec<AuditEntry>,
    pub(crate) audit_head: String,
    // 文件队列
    pub(crate) files: Vec<FileItem>,
    next_id: u64,
    /// 最近一次可逆删除的快照（`None` = 无可撤销操作）；新文件入队 / 开始任务即失效
    pub(crate) undo_queue: Option<QueueUndo>,
    pub(crate) running: Option<RunningBatch>,
    pending_audit: Option<(&'static str, serde_json::Value)>,
    // 操作日志弹窗
    pub(crate) log: Vec<LogEntry>,
    pub(crate) log_filter: LogFilter,
    /// 进行中的原生文件对话框（工作线程回传结果，`on_tick` 轮询）
    pub(crate) dialog_rx: Option<Receiver<dialog::DialogOutcome>>,
    /// 根节点焦点句柄：无控件聚焦时由心跳把焦点拉回根节点，保证 Esc / Ctrl+O 全局生效
    pub(crate) root_focus: FocusHandle,
    /// 弹窗层容器焦点句柄：弹窗打开时 Tab / Shift+Tab 被限制在层内循环（P1-8 焦点困住）
    pub(crate) modal_focus: FocusHandle,
    /// 名词解释层容器焦点句柄（同上）
    pub(crate) help_focus: FocusHandle,
    /// 首次引导层容器焦点句柄（同上）
    pub(crate) guide_focus: FocusHandle,
    /// 文件队列滚动句柄：Tab 落到某行勾选框时把该行滚进可视区（P1-8 `scroll_to`）
    pub(crate) file_scroll: ScrollHandle,
    /// 表单区（参数卡）滚动句柄：展开高级参数时卡内滚动，右缘细滚动条按它绘制
    pub(crate) params_scroll: ScrollHandle,
    /// 文件队列每行勾选框的稳定焦点句柄（按行下标复用；行渲染时 `ensure` 扩容）
    pub(crate) row_focus: RefCell<Vec<FocusHandle>>,
    /// 密钥库弹窗每行的稳定焦点句柄（按行下标复用；行本身可被 Tab 聚焦并回车选择）
    pub(crate) vault_row_focus: RefCell<Vec<FocusHandle>>,
    /// 弹窗 / 名词解释层发生切换后置位：下一拍把焦点收回根节点（旧输入框已随弹窗卸载）
    pub(crate) need_root_focus: bool,
    /// 外观：0=亮色 1=暗色（镜像 `theme::mode()`，供设置页选中态使用）
    pub(crate) dark_mode: u8,
    /// 外观：0=紧凑 1=标准 2=宽松（镜像 `theme::density()`）
    pub(crate) density_idx: u8,
    /// 外观：0=90% 1=100% 2=110% 3=125%（镜像 `theme::scale()`）
    pub(crate) scale_idx: u8,
    /// 减少动效（镜像 `App::reduce_motion()`，设置页开关）
    pub(crate) reduce_motion: bool,
    /// 界面语言设置：0=跟随系统 1=简体中文 2=English（持久化到 appearance.json 的 language）
    pub(crate) lang_idx: u8,
    /// 左侧栏当前选中的入口（`Nav::Work` 为默认的加解密工作区，方向见 `view`）
    pub(crate) nav: Nav,
    /// 左侧栏是否收起为纯图标窄栏（持久化到 appearance.json 的 sidebar_collapsed）
    pub(crate) sidebar_collapsed: bool,
    /// 外部文件正拖拽悬停在队列区上方（`drag_over` 高亮 + 有效/无效原因提示）
    pub(crate) drag_hover: Option<DragHover>,
    /// 加密页「高级」折叠区是否展开（P1 参数渐进披露；仅本次运行，不持久化）
    pub(crate) adv_open: bool,
    /// 底部结果抽屉（P1 结果就地呈现）：`Some(ResultDrawer)` 展开，`None` 收起
    pub(crate) drawer: Option<ResultDrawer>,
    /// 结果抽屉的离场幽灵（与 `leaving_menu` / `leaving_modal` 同机制）
    pub(crate) leaving_drawer: Option<crate::motion::Leaving<ResultDrawer>>,
    /// 结果抽屉世代号：每次 `show_result` 递增 → 抽屉动画槽位换键 → 替换内容时重新上浮入场
    pub(crate) drawer_seq: u64,
    /// 「返回焦点」栈：弹窗 / 名词解释 / 抽屉打开时压入触发控件，关闭时弹回（§7-6 浮层关闭后焦点回到触发控件）
    focus_return: Vec<FocusHandle>,
    /// 顶栏菜单打开瞬间捕获的触发器句柄（菜单项点击后自身会被卸载，必须在打开时记下）
    menu_focus: Option<FocusHandle>,
    /// 口令字段错误轻闪的世代号（0 = 从未出错；递增即播放一次 `motion::Slot::cue`）
    pub(crate) pass_cue: u64,
    pub(crate) pass2_cue: u64,
    /// 解密口令错误（后台任务返回口令 / 私钥不匹配时递增）
    pub(crate) dec_cue: u64,
    /// 密钥库解锁失败提示（显示在解锁行下方；成功 / 锁定 / 重新打开时清空）
    pub(crate) vault_error: Option<String>,
    /// 密钥库解锁失败世代号（主口令框一次性轻闪）
    pub(crate) vault_fail_seq: u64,
    /// 打开外观设置弹窗前的快照：取消 / Esc / × 时回滚，应用时清空（R08/R09）
    pub(crate) settings_orig: Option<Appearance>,
    /// 关于页「算法与实现细节」是否展开（R10：默认收起）
    pub(crate) about_details_open: bool,
    /// 关于页「获取更新」状态（RUI6：用户点击后查询 GitHub Releases 最新版本）
    pub(crate) about_update: UpdateState,
    /// 获取更新工作线程回传通道（`on_tick` 轮询）
    pub(crate) update_rx: Option<Receiver<std::result::Result<lfem_platform::update::ReleaseInfo, AppError>>>,
    /// 文件队列按状态筛选（R06）
    pub(crate) file_filter: FileFilter,
}

/// 左侧栏入口（持久导航）：「加解密」父项下的加密 / 解密子项 + 三个常驻主面板视图。
/// 工作区方向由 `View` 唯一决定（侧栏子项与菜单「加密 / 解密」共用 `switch_view`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Nav {
    /// 加解密工作区（文件队列 + 参数 + 结果；方向见 `self.view`）
    #[default]
    Work,
    /// 密钥库（主内容面板常驻视图，不再用弹窗）
    Vault,
    /// 审计日志（主内容面板常驻视图）
    Audit,
    /// 日志（本次运行；主内容面板常驻视图）
    Log,
}

impl Nav {
    /// 是否为加解密工作区（侧栏「加解密」父项高亮 = 任一工作区方向）
    pub fn is_work(self) -> bool {
        matches!(self, Nav::Work)
    }
}

/// 底部结果抽屉数据（P1 结果就地呈现：批处理结果 / 容器检查等就地显示，不再弹 Modal::Result）
#[derive(Clone, PartialEq, Debug)]
pub struct ResultDrawer {
    pub title: String,
    pub text: String,
}

/// 语言设置字符串 → 三段下标（0=system 1=zh-CN 2=en-US；未知标签按 system）
fn lang_idx_of(language: &str) -> u8 {
    if language.eq_ignore_ascii_case(lfem_i18n::SETTING_SYSTEM) || language.trim().is_empty() {
        return 0;
    }
    match lfem_i18n::Locale::from_tag(language) {
        Some(lfem_i18n::Locale::ZhCn) => 1,
        Some(lfem_i18n::Locale::EnUs) => 2,
        None => 0,
    }
}

/// 三段下标 → 持久化字符串
fn lang_setting(idx: u8) -> &'static str {
    match idx {
        1 => "zh-CN",
        2 => "en-US",
        _ => lfem_i18n::SETTING_SYSTEM,
    }
}

/// 口令强度三档（R03）：只做本地评估，不写入磁盘、不上传
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PassStrength {
    Weak,
    Medium,
    Strong,
}

impl PassStrength {
    pub(crate) fn level(self) -> u8 {
        match self {
            PassStrength::Weak => 0,
            PassStrength::Medium => 1,
            PassStrength::Strong => 2,
        }
    }
    pub(crate) fn key(self) -> &'static str {
        match self {
            PassStrength::Weak => "ui.pass.level.0",
            PassStrength::Medium => "ui.pass.level.1",
            PassStrength::Strong => "ui.pass.level.2",
        }
    }
}

/// 纯评估：返回 `(档位, 具体原因词条 key)`。
/// 长度 < 8 或只含单一字符类型 → 弱；长度 ≥ 12 且 ≥ 3 类字符 → 强；其余 → 中。
pub(crate) fn passphrase_strength(s: &str) -> (PassStrength, Option<&'static str>) {
    let len = s.chars().count();
    if len == 0 {
        return (PassStrength::Weak, None);
    }
    let lower = s.chars().any(|c| c.is_ascii_lowercase());
    let upper = s.chars().any(|c| c.is_ascii_uppercase());
    let digit = s.chars().any(|c| c.is_ascii_digit());
    let symbol = s.chars().any(|c| !c.is_ascii_alphanumeric());
    let kinds = [lower, upper, digit, symbol].iter().filter(|x| **x).count();
    if len < 8 {
        return (PassStrength::Weak, Some("ui.pass.reason.len"));
    }
    if kinds <= 1 {
        return (PassStrength::Weak, Some("ui.pass.reason.kind"));
    }
    if len >= 12 && kinds >= 3 {
        (PassStrength::Strong, None)
    } else {
        (PassStrength::Medium, Some("ui.pass.reason.medium"))
    }
}

/// 弱组合（R04）：fast 档 KDF + 较短口令 → 告知风险但不拦截
pub(crate) fn weak_kdf_pass_combo(kdf_idx: usize, pass: &str) -> bool {
    KDF_NAMES.get(kdf_idx) == Some(&"fast") && !pass.is_empty() && pass.chars().count() < 12
}

/// 单文件大小上限（R05 无效拖入反馈）；实际流式加解密仍按本工具的分块能力处理
pub(crate) const MAX_DROP_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// 文件队列按状态筛选（R06）
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum FileFilter {
    #[default]
    All,
    Pending,
    Running,
    Done,
    Failed,
}

impl FileFilter {
    pub(crate) fn matches(self, s: ItemStatus) -> bool {
        match self {
            FileFilter::All => true,
            FileFilter::Pending => s == ItemStatus::Pending || s == ItemStatus::Canceled,
            FileFilter::Running => s == ItemStatus::Running,
            FileFilter::Done => s == ItemStatus::Done,
            FileFilter::Failed => s == ItemStatus::Failed,
        }
    }
    pub(crate) fn from_idx(i: usize) -> Self {
        match i {
            1 => FileFilter::Pending,
            2 => FileFilter::Running,
            3 => FileFilter::Done,
            4 => FileFilter::Failed,
            _ => FileFilter::All,
        }
    }
    pub(crate) fn key(self) -> &'static str {
        match self {
            FileFilter::All => "ui.filter.all",
            FileFilter::Pending => "ui.filter.pending",
            FileFilter::Running => "ui.filter.running",
            FileFilter::Done => "ui.filter.done",
            FileFilter::Failed => "ui.filter.failed",
        }
    }
}

/// 拖拽悬停态（R05 四态）：数量 + 无效原因（None = 有效落点）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct DragHover {
    pub(crate) count: usize,
    pub(crate) reason: Option<&'static str>,
}

impl DragHover {
    pub(crate) fn valid(&self) -> bool {
        self.reason.is_none()
    }
}

/// 检查外部拖入路径：不可访问 / 超出单文件大小上限 → 给出具体原因词条 key
pub(crate) fn inspect_drop_paths(paths: &[PathBuf]) -> DragHover {
    let reason = paths.iter().find_map(|p| {
        let meta = std::fs::metadata(p).ok();
        match meta {
            None => Some("ui.drop.reason.missing"),
            Some(m) if m.is_file() && m.len() > MAX_DROP_FILE_BYTES => Some("ui.drop.reason.size"),
            Some(_) => None,
        }
    });
    DragHover { count: paths.len(), reason }
}

fn make_input(cx: &mut Context<LfemApp>, placeholder_key: &'static str, masked: bool) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(placeholder_key, masked, cx))
}

fn make_input_prefilled(cx: &mut Context<LfemApp>, placeholder_key: &'static str, masked: bool, text: &str) -> Entity<TextInput> {
    cx.new(|cx| {
        let mut i = TextInput::new(placeholder_key, masked, cx);
        i.set_plain(text);
        i
    })
}

fn hms() -> String {
    let s = now_unix() % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

pub(crate) fn short_time(ts: u64) -> String {
    let s = ts % 86_400;
    let days = ts / 86_400;
    format!("d{days} {:02}:{:02}", s / 3600, (s % 3600) / 60)
}

pub(crate) fn mmss(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn keygen_defaults(kind: KeygenKind) -> (String, String) {
    match kind {
        KeygenKind::OpenPgpRsa => ("lfem-key.pub.asc".to_string(), "lfem-key.sec.asc".to_string()),
        KeygenKind::EcdhP256 => ("lfem-key-p256.pub.pem".to_string(), "lfem-key-p256.sec.pem".to_string()),
    }
}

impl LfemApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let vault_path = lfem_platform::paths::vault_path();
        let vault = Vault::load(&vault_path).ok();
        let root_focus = cx.focus_handle();
        let modal_focus = cx.focus_handle();
        let help_focus = cx.focus_handle();
        let guide_focus = cx.focus_handle();
        let guide = if guide_seen() { None } else { Some(0) };
        let saved = load_appearance();
        // 界面语言：显式设置优先，否则 LFEM_LANG / LC_ALL / LANG → 系统 UI 语言 → zh-CN。
        // 必须在构造输入框与首条日志之前写入 thread_local，主线程后续渲染 / 消息全部用它。
        let locale = lfem_i18n::detect(Some(&saved.language));
        crate::i18n::set_locale(locale);
        let mut wa_load_error: Option<String> = None;
        let mut app = LfemApp {
            view: View::Encrypt,
            open_menu: None,
            leaving_menu: None,
            file_menu: None,
            leaving_file_menu: None,
            modal: None,
            leaving_modal: None,
            help: None,
            guide,
            pass: make_input(cx, "app.ph.pass", true),
            pass2: make_input(cx, "app.ph.pass2", true),
            recips: make_input(cx, "app.ph.recips", false),
            enc_mode: EncMode::Passphrase,
            enc_format: EncFormat::Container,
            sym_idx: 0,
            kdf_idx: 0,
            compress: false,
            chunk_idx: 2,
            armor: true,
            pgp_compress: true,
            dec_pass: make_input(cx, "app.ph.dec_pass", true),
            dec_key: make_input(cx, "app.ph.dec_key", false),
            kg_kind: KeygenKind::OpenPgpRsa,
            uid: make_input(cx, "app.ph.uid", false),
            kg_pub: make_input(cx, "app.ph.kg_pub", false),
            kg_sec: make_input(cx, "app.ph.kg_sec", false),
            kg_pass: make_input(cx, "app.ph.kg_pass", true),
            bits_idx: 1,
            ki_file: make_input(cx, "app.ph.ki_file", false),
            ki_pass: make_input(cx, "app.ph.ki_pass", true),
            inspect_result: None,
            t_file: make_input(cx, "app.ph.t_file", false),
            t_key: make_input(cx, "app.ph.t_key", false),
            t_sig: make_input(cx, "app.ph.t_sig", false),
            t_pass: make_input(cx, "app.ph.t_pass", true),
            t_leaf: make_input_prefilled(cx, "app.ph.t_leaf", false, "65536"),
            t_witness: make_input(cx, "app.ph.t_witness", false),
            vault,
            vault_path,
            vault_sel: None,
            vault_pass: make_input(cx, "app.ph.vault_pass", true),
            use_os_kek: false,
            key_name: make_input(cx, "app.ph.key_name", false),
            // 安全（M-03）：损坏/被篡改的凭证记录不再静默当作「未注册」，启动即提示
            wa_cred: match ws::load_record() {
                Ok(r) => r,
                Err(e) => {
                    wa_load_error = Some(t("app.wa.record_load_error", &[("e", &e.to_string())]));
                    None
                }
            },
            wa_status: lfem_platform::webauthn::webauthn_status(),
            wa_busy: None,
            wa_msg: None,
            ws_rx: None,
            audit_entries: Vec::new(),
            audit_head: String::new(),
            files: Vec::new(),
            next_id: 1,
            undo_queue: None,
            running: None,
            pending_audit: None,
            log: Vec::new(),
            log_filter: LogFilter::All,
            dialog_rx: None,
            root_focus,
            modal_focus,
            help_focus,
            guide_focus,
            file_scroll: ScrollHandle::new(),
            params_scroll: ScrollHandle::new(),
            row_focus: RefCell::new(Vec::new()),
            vault_row_focus: RefCell::new(Vec::new()),
            need_root_focus: false,
            dark_mode: saved.dark_mode,
            density_idx: saved.density_idx,
            scale_idx: saved.scale_idx,
            reduce_motion: saved.reduce_motion,
            lang_idx: lang_idx_of(&saved.language),
            nav: Nav::Work,
            sidebar_collapsed: saved.sidebar_collapsed,
            drag_hover: None,
            adv_open: false,
            drawer: None,
            leaving_drawer: None,
            drawer_seq: 0,
            focus_return: Vec::new(),
            menu_focus: None,
            pass_cue: 0,
            pass2_cue: 0,
            dec_cue: 0,
            vault_error: None,
            vault_fail_seq: 0,
            settings_orig: None,
            about_details_open: false,
            about_update: UpdateState::Idle,
            update_rx: None,
            file_filter: FileFilter::All,
        };
        // R03：口令强度条与二次确认错误随输入实时刷新（TextInput 的每次修改都会 notify 自身）
        cx.observe(&app.pass, |_, _, cx| cx.notify()).detach();
        cx.observe(&app.pass2, |_, _, cx| cx.notify()).detach();
        // 启动即套用上次保存的外观（令牌是进程级 thread_local，在首次渲染前写入）
        {
            use crate::theme::{set_density, set_mode, set_scale, Density, Mode};
            set_mode(if app.dark_mode == 1 { Mode::Dark } else { Mode::Light });
            set_density(match app.density_idx {
                0 => Density::Compact,
                2 => Density::Comfortable,
                _ => Density::Standard,
            });
            set_scale(match app.scale_idx {
                0 => 90,
                2 => 110,
                3 => 125,
                _ => 100,
            });
            cx.set_reduce_motion(app.reduce_motion);
        }
        app.refresh_audit();
        // L-09：LFEM_HOME 覆盖配置目录时在操作日志留痕（提示语走词条，随界面语言）
        if let Some(dir) = lfem_platform::paths::config_dir_override() {
            app.push_log(Level::Warn, t("app.warn.lfem_home", &[("path", &dir.display().to_string())]));
        }
        if let Some(m) = wa_load_error {
            app.wa_msg = Some((false, m.clone()));
            app.push_log(Level::Warn, m);
        }
        match &app.vault {
            Some(v) => app.push_log(Level::Info, t("app.log.vault_loaded", &[("path", &app.vault_path.display().to_string()), ("id", v.vault_id())])),
            None => app.push_log(Level::Info, t("app.log.vault_absent", &[("path", &app.vault_path.display().to_string())])),
        }
        if guide.is_some() {
            app.push_log(Level::Info, ts("app.log.first_run"));
        } else {
            app.push_log(Level::Info, ts("app.log.ready"));
        }
        // 120ms 心跳：收进度 + Vault 自动锁定
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let alive = this
                .update_in(cx, |app, window, cx| {
                    if app.on_tick(window, cx) {
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
        app
    }

    // -----------------------------------------------------------------------
    // 日志与审计
    // -----------------------------------------------------------------------

    pub(crate) fn push_log(&mut self, level: Level, text: impl AsRef<str>) {
        let time = hms();
        for line in text.as_ref().split('\n') {
            self.log.push(LogEntry { time: time.clone(), level, text: line.to_string() });
        }
        let overflow = self.log.len().saturating_sub(500);
        if overflow > 0 {
            self.log.drain(0..overflow);
        }
    }

    pub(crate) fn audit(&mut self, event: &str, details: serde_json::Value) {
        let p = lfem_platform::paths::audit_path();
        match jobs::audit_append(&p, event, "desktop", details) {
            Ok(line) => self.push_log(Level::Info, line),
            Err(e) => self.push_log(Level::Warn, t("app.log.audit_write_fail", &[("e", &e.to_string())])),
        }
        self.refresh_audit();
    }

    pub(crate) fn refresh_audit(&mut self) {
        let p = lfem_platform::paths::audit_path();
        match AuditLog::open(&p) {
            Ok(l) => {
                self.audit_head = l.head_hash();
                self.audit_entries = l.entries().to_vec();
            }
            Err(e) => {
                self.audit_entries.clear();
                self.audit_head.clear();
                self.push_log(Level::Err, t("app.log.audit_load_fail", &[("e", &e.to_string())]));
            }
        }
    }

    // -----------------------------------------------------------------------
    // 输入框读取
    // -----------------------------------------------------------------------

    pub(crate) fn text(&self, e: &Entity<TextInput>, cx: &Context<Self>) -> String {
        e.read(cx).value().trim().to_string()
    }

    /// 口令类字段：原样读取（不裁剪空白），空串 → None
    pub(crate) fn opt_text(&self, e: &Entity<TextInput>, cx: &Context<Self>) -> Option<String> {
        let v = e.read(cx).value();
        if v.is_empty() {
            None
        } else {
            Some(v)
        }
    }

    /// 加密口令：必须非空且两次输入一致（失败时指出该轻闪哪个输入框）
    pub(crate) fn confirm_pass(&self, cx: &Context<Self>) -> Result<String, TaskBuildError> {
        let p = self.pass.read(cx).value();
        let p2 = self.pass2.read(cx).value();
        if p.is_empty() {
            Err(TaskBuildError::cue(ts("app.err.pass_empty").to_string(), CueField::Pass))
        } else if p != p2 {
            Err(TaskBuildError::cue(ts("app.err.pass_mismatch").to_string(), CueField::Pass2))
        } else {
            Ok(p)
        }
    }

    fn set_field_text(&mut self, f: Field, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let e = match f {
            Field::Recips => self.recips.clone(),
            Field::DecKey => self.dec_key.clone(),
            Field::KgPub => self.kg_pub.clone(),
            Field::KgSec => self.kg_sec.clone(),
            Field::KiFile => self.ki_file.clone(),
            Field::TFile => self.t_file.clone(),
            Field::TKey => self.t_key.clone(),
            Field::TSig => self.t_sig.clone(),
        };
        e.update(cx, |i, cx| i.set_value(text, w, cx));
    }

    // -----------------------------------------------------------------------
    // 弹窗 / 菜单 / 名词解释
    // -----------------------------------------------------------------------

    pub(crate) fn toggle_menu(&mut self, id: MenuId, w: &mut Window, cx: &mut Context<Self>) {
        if self.guide.is_some() {
            return;
        }
        if self.open_menu == Some(id) {
            self.open_menu = None;
            self.snapshot_menu();
            self.restore_menu_focus(w, cx);
        } else {
            // 打开瞬间记住触发器：鼠标按下已把焦点移到它（键盘 Enter 激活亦然）；
            // 菜单项点击后自身会卸载，不能等到那时才取 `w.focused(cx)`。
            let prev = self.menu_focus.take();
            self.menu_focus = w.focused(cx).or(prev);
            self.open_menu = Some(id);
            self.leaving_menu = None;
        }
        cx.notify();
    }

    /// 根节点点击：点在菜单以外的地方（菜单项本身不会冒泡到这里）→ 收起菜单，焦点回触发器
    pub(crate) fn on_root_click(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_menu.is_some() {
            self.dismiss_file_menu(w, cx);
            cx.notify();
            return;
        }
        if self.open_menu.is_some() {
            self.snapshot_menu();
            self.restore_menu_focus(w, cx);
            cx.notify();
        }
    }

    /// 点击菜单面板以外的区域（透明遮罩 `menu-backdrop` 的左 / 右键按下）：
    /// 收起顶栏下拉菜单或文件行右键菜单，焦点回到打开它的触发器。
    /// 遮罩会消费这次点击，不穿透到底层控件（与系统菜单行为一致）。
    pub(crate) fn dismiss_menu_backdrop(&mut self, _: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_menu.is_some() {
            self.dismiss_file_menu(w, cx);
            cx.notify();
        } else if self.open_menu.is_some() {
            self.snapshot_menu();
            self.restore_menu_focus(w, cx);
            cx.notify();
        }
    }

    pub(crate) fn appearance_snapshot(&self) -> Appearance {
        Appearance {
            dark_mode: self.dark_mode,
            density_idx: self.density_idx,
            scale_idx: self.scale_idx,
            reduce_motion: self.reduce_motion,
            language: lang_setting(self.lang_idx).to_string(),
            sidebar_collapsed: self.sidebar_collapsed,
        }
    }

    fn restore_appearance_snapshot(&mut self, a: &Appearance) {
        self.dark_mode = a.dark_mode;
        self.density_idx = a.density_idx;
        self.scale_idx = a.scale_idx;
        self.reduce_motion = a.reduce_motion;
        self.lang_idx = lang_idx_of(&a.language);
        self.sidebar_collapsed = a.sidebar_collapsed;
    }

    /// 把当前外观镜像写入令牌层，并立即触发窗口重绘。
    /// `save = false` 用于设置弹窗草稿预览（应用 / 取消时才落盘），`save = true` 持久化。
    fn apply_appearance_inner(&mut self, window: &mut Window, cx: &mut Context<Self>, save: bool) {
        use crate::theme::{set_density, set_mode, set_scale, Density, Mode};
        set_mode(if self.dark_mode == 1 { Mode::Dark } else { Mode::Light });
        set_density(match self.density_idx {
            0 => Density::Compact,
            2 => Density::Comfortable,
            _ => Density::Standard,
        });
        set_scale(match self.scale_idx {
            0 => 90,
            2 => 110,
            3 => 125,
            _ => 100,
        });
        cx.set_reduce_motion(self.reduce_motion);
        // 界面语言：写入 thread_local（词条 / 占位提示 / 文件类型即时按新语言渲染），
        // 任务栏 / Alt+Tab 窗口名同步；工作线程在各自入口继承当时的 locale。
        let language = lang_setting(self.lang_idx);
        let locale = lfem_i18n::detect(Some(language));
        crate::i18n::set_locale(locale);
        window.set_window_title(ts("ui.window.title"));
        if save {
            save_appearance(&self.appearance_snapshot());
        }
        cx.notify();
    }

    pub(crate) fn apply_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_appearance_inner(window, cx, true);
    }

    /// 外观草稿预览：即时可见但不落盘，取消时回滚
    pub(crate) fn preview_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_appearance_inner(window, cx, false);
    }

    /// R09：外观设置「应用」——提交草稿并落盘，随后关窗
    pub(crate) fn settings_apply(&mut self, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.settings_orig = None;
        self.apply_appearance(w, cx);
        self.push_log(Level::Info, ts("app.log.settings_applied"));
        self.close_modal(e, w, cx);
    }

    /// R09：外观设置「取消」——回滚到打开前的快照并落盘，随后关窗
    pub(crate) fn settings_cancel(&mut self, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(orig) = self.settings_orig.take() {
            self.restore_appearance_snapshot(&orig);
            self.apply_appearance(w, cx);
            self.push_log(Level::Info, ts("app.log.settings_reverted"));
        }
        self.close_modal(e, w, cx);
    }

    /// R09：外观「恢复默认」须二次确认；确认后回到设置弹窗（由 `back` 承担）
    pub(crate) fn request_reset_appearance(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(
            Modal::Confirm(ConfirmModal { kind: ConfirmKind::ResetAppearance, back: Some(Box::new(Modal::Settings)) }),
            w,
            cx,
        );
    }

    pub(crate) fn do_reset_appearance(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.restore_appearance_snapshot(&Appearance::default());
        self.settings_orig = None;
        self.apply_appearance(w, cx);
        self.push_log(Level::Info, ts("app.log.settings_reset"));
    }

    /// 左侧栏收起 / 展开（纯图标窄栏 ↔ 完整导航），状态持久化到 appearance.json
    pub(crate) fn toggle_sidebar(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        save_appearance(&Appearance {
            dark_mode: self.dark_mode,
            density_idx: self.density_idx,
            scale_idx: self.scale_idx,
            reduce_motion: self.reduce_motion,
            language: lang_setting(self.lang_idx).to_string(),
            sidebar_collapsed: self.sidebar_collapsed,
        });
        let _ = w;
        cx.notify();
    }

    // ---- 返回焦点（§7-6：浮层关闭后焦点回到触发控件）----

    /// 记录「返回焦点」：浮层（弹窗 / 名词解释 / 抽屉）关闭后把焦点还给它。
    /// 优先用菜单触发器（`menu_focus`）——从菜单项打开弹窗时当前焦点是即将卸载的菜单项。
    fn take_return(&mut self, w: &Window, cx: &Context<Self>) {
        let h = self.menu_focus.take().or_else(|| w.focused(cx));
        if let Some(h) = h {
            self.focus_return.push(h);
        }
    }

    /// 弹出最近的「返回焦点」并聚焦；句柄已不在当前帧（控件被卸载）则继续弹，
    /// 直到找到仍渲染的控件，否则回落根节点。清掉 `need_root_focus`，避免下一拍心跳把焦点抢回根。
    fn pop_return(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        while let Some(h) = self.focus_return.pop() {
            if h.is_rendered(w) {
                w.focus(&h, cx);
                self.need_root_focus = false;
                return;
            }
        }
        w.focus(&self.root_focus, cx);
        self.need_root_focus = false;
    }

    /// 菜单关闭（点同一触发器 / Esc / 点空白）：焦点回到打开菜单的那个触发器。
    fn restore_menu_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.menu_focus.take() {
            if h.is_rendered(w) {
                w.focus(&h, cx);
            }
        }
    }

    /// 菜单收起时把旧的 `MenuId` 存进离场幽灵（画面再淡出 90ms）
    pub(crate) fn snapshot_menu(&mut self) {
        if let Some(old) = self.open_menu.take() {
            self.leaving_menu = Some(crate::motion::Leaving::start(old));
        }
    }

    /// 把右键坐标夹取到窗口内（为菜单宽高留 8px 边距），纯函数便于单测
    pub(crate) fn clamp_file_menu(x: f32, y: f32, vp_w: f32, vp_h: f32) -> (f32, f32) {
        const MW: f32 = 196.;
        const MH: f32 = 220.;
        let max_x = (vp_w - MW - 8.).max(8.);
        let max_y = (vp_h - MH - 8.).max(8.);
        (x.clamp(8., max_x), y.clamp(8., max_y))
    }

    /// 打开文件行右键菜单：记住当前焦点（行勾选框），关闭后焦点回该行；旧菜单/幽灵立即让位
    pub(crate) fn open_file_menu(&mut self, id: u64, x: f32, y: f32, w: &mut Window, cx: &mut Context<Self>) {
        if self.guide.is_some() || self.modal.is_some() || self.help.is_some() {
            return;
        }
        if !self.files.iter().any(|f| f.id == id) {
            return;
        }
        let vp = w.viewport_size();
        let (x, y) = Self::clamp_file_menu(x, y, vp.width.as_f32(), vp.height.as_f32());
        let prev = self.menu_focus.take();
        self.menu_focus = w.focused(cx).or(prev);
        self.open_menu = None;
        self.leaving_menu = None;
        self.file_menu = Some(FileMenuAnchor { id, x, y });
        self.leaving_file_menu = None;
        cx.notify();
    }

    pub(crate) fn snapshot_file_menu(&mut self) {
        if let Some(old) = self.file_menu.take() {
            self.leaving_file_menu = Some(crate::motion::Leaving::start(old));
        }
    }

    /// 右键菜单关闭（Esc / 点空白 / 菜单项执行）：焦点回到触发它的文件行
    pub(crate) fn dismiss_file_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_file_menu();
        self.restore_menu_focus(w, cx);
    }

    /// Shift+F10：键盘打开右键菜单（优先当前选中的第一行，否则第一行），锚点落在队列区中部
    pub(crate) fn on_open_file_menu(&mut self, _: &OpenFileMenu, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_menu.is_some() {
            self.dismiss_file_menu(w, cx);
            cx.notify();
            return;
        }
        let Some(it) = self.files.iter().find(|f| f.selected).or_else(|| self.files.first()) else { return };
        let id = it.id;
        let vp = w.viewport_size();
        // 锚点随侧栏实际宽度走（收起态 56 / 展开态 232），不再写死展开宽度
        let side = if self.sidebar_collapsed { crate::theme::sidebar_collapsed_w() } else { crate::theme::sidebar_w() };
        let x = side + 48.;
        let y = (vp.height.as_f32() * 0.45).max(120.);
        self.open_file_menu(id, x, y, w, cx);
    }

    /// 弹窗收起时把旧的 `Modal` 存进离场幽灵（画面再淡出 120ms）
    pub(crate) fn snapshot_modal(&mut self) {
        if let Some(old) = self.modal.take() {
            self.leaving_modal = Some(crate::motion::Leaving::start(old));
        }
    }

    /// 切换弹窗层（统一入口：标记焦点需回收，见 `on_tick`）
    pub(crate) fn set_modal(&mut self, m: Option<Modal>) {
        if m.is_none() {
            self.snapshot_modal();
            // 密钥库 / 审计 / 日志已是主面板常驻视图：关弹窗不再改写侧栏选中态
            // 关窗即弃栈：焦点回到工作区（显式关闭入口 close_modal / on_escape 会先保存再恢复）
            self.focus_return.clear();
            self.menu_focus = None;
        } else {
            self.leaving_modal = None;
            self.snapshot_file_menu();
            self.file_menu = None;
            self.leaving_file_menu = None;
        }
        self.modal = m;
        self.need_root_focus = true;
    }

    /// 切换名词解释层（统一入口）
    pub(crate) fn set_help(&mut self, h: Option<Option<usize>>) {
        self.help = h;
        self.need_root_focus = true;
    }

    pub(crate) fn open_modal(&mut self, m: Modal, w: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_menu();
        self.leaving_menu = None;
        self.file_menu = None;
        self.leaving_file_menu = None;
        // 顶层弹窗：重置返回焦点栈并记住触发控件（优先菜单触发器）
        self.focus_return.clear();
        self.take_return(w, cx);
        // R08/R09：外观设置是草稿态，打开时留快照，取消 / Esc / × 时回滚
        if matches!(m, Modal::Settings) {
            self.settings_orig = Some(self.appearance_snapshot());
        }
        self.set_modal(Some(m));
        cx.notify();
    }

    pub(crate) fn close_modal_now(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(orig) = self.settings_orig.take() {
            self.restore_appearance_snapshot(&orig);
            self.apply_appearance(w, cx);
            self.push_log(Level::Info, ts("app.log.settings_reverted"));
        }
        self.set_modal(None);
        self.inspect_result = None;
        cx.notify();
    }

    /// 确认弹窗的来源弹窗（取消或执行完确认后回到它，如密钥库）
    fn confirm_back(&self) -> Option<Box<Modal>> {
        match &self.modal {
            Some(Modal::Confirm(c)) => c.back.clone(),
            _ => None,
        }
    }

    pub(crate) fn close_modal(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        // set_modal(None) 会清空返回栈 → 先取出，关窗后再弹回触发控件
        let back = self.confirm_back();
        let ret = std::mem::take(&mut self.focus_return);
        if let Some(back) = back {
            self.leaving_modal = None;
            self.modal = Some(*back);
            self.focus_return = ret;
            self.pop_return(w, cx);
            cx.notify();
            return;
        }
        self.close_modal_now(w, cx);
        self.focus_return = ret;
        // 弹窗里的输入框随弹窗一起卸载：焦点回到触发控件（触发器已卸载则回落根节点），
        // 保证随后 Esc / Ctrl+O 仍有派发目标
        self.pop_return(w, cx);
    }

    /// 打开名词解释词条（`?` 帮助点 / 目录点击）：记住触发控件，关闭词条后焦点回去
    pub(crate) fn open_term(&mut self, term: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.take_return(w, cx);
        self.set_help(Some(Some(term)));
    }

    /// 名词解释词条 → 目录：仍在同一层内切视图，保留最初的返回焦点（关闭后回到打开名词解释的控件）。
    /// 已在目录时无动作（按钮只在词条面板出现）。
    pub(crate) fn open_help_index(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.help, Some(Some(_))) {
            return;
        }
        self.set_help(Some(None));
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 结果抽屉（P1 结果就地呈现）：批处理结果 / 容器检查 / 工具结果在底部抽屉展开，
    // 不再用 Modal::Result 盖住队列。`Esc` 逐层关闭时，抽屉在弹窗之后、下拉菜单之前。
    // -----------------------------------------------------------------------

    /// 展开结果抽屉（同一时刻只保留一份结果；再次展开替换旧内容并重新入场）
    pub(crate) fn show_result(&mut self, title: String, text: String, cx: &mut Context<Self>) {
        self.leaving_drawer = None;
        self.drawer_seq += 1;
        self.drawer = Some(ResultDrawer { title, text });
        self.need_root_focus = true;
        cx.notify();
    }

    /// 收起结果抽屉（把当前内容存进离场幽灵，画面淡出 120ms）
    pub(crate) fn snapshot_drawer(&mut self) {
        if let Some(old) = self.drawer.take() {
            self.leaving_drawer = Some(crate::motion::Leaving::start(old));
        }
    }

    /// 抽屉右上角关闭按钮：收起后焦点回到触发它的控件（如文件行的「查看」链接）
    pub(crate) fn close_drawer(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_drawer();
        self.pop_return(w, cx);
        cx.notify();
    }

    /// 引导「下一步」：最后一步等价于完成
    pub(crate) fn guide_next(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        match self.guide {
            Some(s) if s + 1 < GUIDE_STEPS => {
                self.guide = Some(s + 1);
                cx.notify();
            }
            Some(_) => self.finish_guide(cx),
            None => {}
        }
    }

    /// 引导「跳过引导」/ Esc
    pub(crate) fn guide_skip(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.guide.is_some() {
            self.finish_guide(cx);
            w.focus(&self.root_focus, cx);
        }
    }

    /// 键盘：引导内 ← / → / Enter（Enter 在最后一步 = 开始使用）
    pub(crate) fn on_guide_next(&mut self, _: &GuideNextAction, _w: &mut Window, cx: &mut Context<Self>) {
        match self.guide {
            Some(s) if s + 1 < GUIDE_STEPS => {
                self.guide = Some(s + 1);
                cx.notify();
            }
            Some(_) => self.finish_guide(cx),
            None => {}
        }
    }

    pub(crate) fn on_guide_prev(&mut self, _: &GuidePrevAction, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.guide {
            if s > 0 {
                self.guide = Some(s - 1);
                cx.notify();
            }
        }
    }

    /// 关闭引导并写入「已看过」标记（之后启动不再自动弹出；「帮助 → 使用引导…」可随时重看）
    pub(crate) fn finish_guide(&mut self, cx: &mut Context<Self>) {
        if self.guide.take().is_none() {
            return;
        }
        self.need_root_focus = true;
        match mark_guide_seen() {
            Ok(()) => self.push_log(Level::Info, ts("app.log.guide_closed")),
            Err(e) => self.push_log(Level::Warn, t("app.log.guide_save_fail", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    /// Esc：按层关闭（引导 → 名词解释 → 弹窗 → 结果抽屉 → 下拉菜单）
    pub(crate) fn on_escape(&mut self, _: &Escape, w: &mut Window, cx: &mut Context<Self>) {
        if self.guide.is_some() {
            self.finish_guide(cx);
            w.focus(&self.root_focus, cx);
            return;
        }
        if self.help.take().is_some() {
            // 关闭词条：焦点回到触发它的 `?`（弹窗内则回弹窗内那个 `?`）
            self.pop_return(w, cx);
            cx.notify();
            return;
        }
        if self.modal.is_some() {
            // 走 `set_modal(None)` 而不是直接 `snapshot_modal()`：关窗即弃栈，
            // 焦点由下方 pop_return 弹回触发控件（密钥库 / 审计 / 日志已是主面板视图，不受影响）。
            let back = self.confirm_back();
            let ret = std::mem::take(&mut self.focus_return);
            self.close_modal_now(w, cx);
            if let Some(back) = back {
                self.leaving_modal = None;
                self.modal = Some(*back);
            }
            self.focus_return = ret;
            self.open_menu = None;
            self.leaving_menu = None;
            self.pop_return(w, cx);
            cx.notify();
            return;
        }
        // P1：结果抽屉在弹窗之下、下拉菜单之上（Esc 逐层关闭）
        if self.drawer.is_some() {
            self.snapshot_drawer();
            self.pop_return(w, cx);
            cx.notify();
            return;
        }
        if self.file_menu.is_some() {
            self.dismiss_file_menu(w, cx);
            cx.notify();
            return;
        }
        if self.open_menu.is_some() {
            self.snapshot_menu();
            self.restore_menu_focus(w, cx);
            cx.notify();
        }
    }

    pub(crate) fn close_help(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.set_help(None);
        // 名词解释层关闭后焦点回到触发它的控件（如弹窗里的 `?`）；触发器已卸载则回落根节点
        self.pop_return(w, cx);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 键盘 Tab 序列（P1-8：KeyStop 键盘停靠 + 浮层内 Tab 困住 + 行滚动追随）
    // -----------------------------------------------------------------------

    /// 当前活动浮层的焦点容器（引导 > 名词解释 > 弹窗）；主界面或仅下拉菜单时为 `None`
    fn active_layer_focus(&self) -> Option<&FocusHandle> {
        if self.guide.is_some() {
            Some(&self.guide_focus)
        } else if self.help.is_some() {
            Some(&self.help_focus)
        } else if self.modal.is_some() {
            Some(&self.modal_focus)
        } else {
            None
        }
    }

    pub(crate) fn on_tab_next(&mut self, _: &TabNext, w: &mut Window, cx: &mut Context<Self>) {
        self.move_tab(true, w, cx);
    }

    pub(crate) fn on_tab_prev(&mut self, _: &TabPrev, w: &mut Window, cx: &mut Context<Self>) {
        self.move_tab(false, w, cx);
    }

    /// Tab / Shift+Tab 移动焦点：
    /// - 主界面：按全窗口 Tab 序列走一步（gpui 的 `window.focus_next/prev` 本身会首尾循环）；
    /// - 有浮层（引导 / 名词解释 / 弹窗）时：焦点被限制在浮层内循环（等价 Arke 的 `next_within/prev_within`，
    ///   gpui 0.3 没有内建的「层内困住」，这里用容器 `FocusHandle` 的 `contains_focused` 判定自己实现）。
    fn move_tab(&self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.active_layer_focus() else {
            if forward {
                w.focus_next(cx);
            } else {
                w.focus_prev(cx);
            }
            self.scroll_focused_row_into_view(w);
            return;
        };
        // 焦点已在层内某个控件上：先走一步；若没跨出层边界就结束
        if scope.contains_focused(w, cx) && !scope.is_focused(w) {
            if forward {
                w.focus_next(cx);
            } else {
                w.focus_prev(cx);
            }
            if scope.contains_focused(w, cx) {
                self.scroll_focused_row_into_view(w);
                return;
            }
        }
        if forward {
            // 正向落位：先聚焦层容器，再进入层内第一个可停靠控件
            w.focus(scope, cx);
            w.focus_next(cx);
            if !scope.contains_focused(w, cx) {
                w.focus(scope, cx);
            }
        } else {
            // 反向落位：层容器在 Tab 序列里排在层内子控件之前，直接 prev 会走到层外；
            // 改为从容器正向扫一遍层内停靠点，记住最后一个再聚焦过去（只扫层内，代价很小）
            let mut last: Option<FocusHandle> = None;
            w.focus(scope, cx);
            for _ in 0..64 {
                let before = w.focused(cx);
                w.focus_next(cx);
                let now = w.focused(cx);
                if now == before {
                    break;
                }
                if scope.contains_focused(w, cx) {
                    last = now;
                } else {
                    break;
                }
            }
            match last {
                Some(h) => w.focus(&h, cx),
                None => w.focus(scope, cx),
            }
        }
        self.scroll_focused_row_into_view(w);
    }

    /// 文件队列「滚入视口」：Tab 落到某行勾选框时，把该行滚进可视区（对应 Arke `KeyStop::scroll_to`）。
    /// 仅在队列滚动容器上调用过 `track_scroll(&file_scroll)` 后才有效果。
    fn scroll_focused_row_into_view(&self, w: &Window) {
        if let Some(ix) = self.row_focus.borrow().iter().position(|h| h.is_focused(w)) {
            self.file_scroll.scroll_to_item(ix);
        }
    }

    pub(crate) fn switch_view(&mut self, v: View, cx: &mut Context<Self>) {
        // 可打断优先：切方向时旧菜单直接让位（不留离场幽灵、不排队）；参数卡由槽位换键重新入场
        self.open_menu = None;
        self.leaving_menu = None;
        self.file_menu = None;
        self.leaving_file_menu = None;
        self.menu_focus = None;
        // 从密钥库 / 审计 / 日志视图切方向时回到工作区（侧栏「加解密」父项高亮）
        if self.modal.is_some() {
            self.set_modal(None);
        }
        self.nav = Nav::Work;
        self.view = v;
        // 切方向后表单回到顶部（避免把加密页的滚动位置带进解密页）
        self.params_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.need_root_focus = true;
        // 切方向后旧口令错误的轻闪不再重播（轻闪属于对应方向的那一次提交）
        self.pass_cue = 0;
        self.pass2_cue = 0;
        self.dec_cue = 0;
        cx.notify();
    }

    /// 切换加密格式：OpenPGP 没有混合模式，自动退回口令
    pub(crate) fn set_format(&mut self, f: EncFormat, cx: &mut Context<Self>) {
        self.enc_format = f;
        if f == EncFormat::OpenPgp && self.enc_mode == EncMode::Hybrid {
            self.enc_mode = EncMode::Passphrase;
        }
        cx.notify();
    }

    /// 「添加文件…」：把原生打开对话框交给工作线程（不能在点击回调里同步弹，见 `dialog.rs` 模块注释）
    pub(crate) fn pick_add_files(&mut self, cx: &mut Context<Self>) {
        self.start_dialog(dialog::DialogJob::AddFiles, cx);
    }

    /// 启动原生对话框工作线程；同一时刻只允许一个对话框
    fn start_dialog(&mut self, job: dialog::DialogJob, cx: &mut Context<Self>) {
        if self.dialog_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let owner = dialog::active_owner();
        let locale = crate::i18n::locale();
        let spawned = std::thread::Builder::new().name("lfem-dialog".to_string()).spawn(move || {
            crate::i18n::set_locale(locale); // 工作线程不继承 thread_local：入口显式带入界面语言
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dialog::run_job(owner, job)))
                .unwrap_or(dialog::DialogOutcome::Failed);
            let _ = tx.send(out);
        });
        if let Err(e) = spawned {
            self.dialog_rx = None;
            self.push_log(Level::Err, t("app.log.dialog_open_fail", &[("e", &e.to_string())]));
        }
        cx.notify();
    }

    /// 原生文件对话框回填（浏览… / 选择…）
    pub(crate) fn browse(&mut self, f: Field, _w: &mut Window, cx: &mut Context<Self>) {
        let job = match f {
            Field::Recips => dialog::DialogJob::Pick { field: f, title: ts("dlg.pick_recips"), filter: dialog::filter_pubkey() },
            Field::DecKey => dialog::DialogJob::Pick { field: f, title: ts("dlg.pick_privkey"), filter: dialog::filter_privkey() },
            Field::KiFile => dialog::DialogJob::Pick { field: f, title: ts("dlg.pick_key_any"), filter: dialog::filter_privkey() },
            Field::TFile => dialog::DialogJob::Pick { field: f, title: ts("dlg.pick_file"), filter: dialog::filter_all() },
            Field::TKey => dialog::DialogJob::Pick { field: f, title: ts("dlg.pick_tool_key"), filter: dialog::filter_privkey() },
            Field::TSig => dialog::DialogJob::Pick { field: f, title: ts("dlg.pick_sig"), filter: dialog::filter_all() },
            Field::KgPub | Field::KgSec => {
                let is_pub = f == Field::KgPub;
                let cur = if is_pub { self.text(&self.kg_pub, cx) } else { self.text(&self.kg_sec, cx) };
                let cur_path = PathBuf::from(&cur);
                let name = cur_path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| if is_pub { "lfem-key.pub.asc".into() } else { "lfem-key.sec.asc".into() });
                let ext = if name.ends_with(".pem") {
                    "pem"
                } else if name.ends_with(".asc") {
                    "asc"
                } else {
                    "key"
                };
                dialog::DialogJob::Save {
                    field: f,
                    title: if is_pub { ts("dlg.save_pub") } else { ts("dlg.save_sec") },
                    filter: if is_pub { dialog::filter_pubkey() } else { dialog::filter_privkey() },
                    name,
                    ext,
                }
            }
        };
        self.start_dialog(job, cx);
    }

    /// 应用工作线程回传的对话框结果
    fn apply_dialog(&mut self, out: dialog::DialogOutcome, w: &mut Window, cx: &mut Context<Self>) {
        match out {
            dialog::DialogOutcome::AddFiles(picked) => {
                if !picked.is_empty() {
                    self.add_paths(&picked, cx);
                    // 与拖放同规：队列只在工作区可见，添加后切回工作区让新行立即可见
                    if !self.nav.is_work() {
                        self.goto_page(Nav::Work, cx);
                    }
                }
            }
            dialog::DialogOutcome::Picked(f, picked) => match f {
                Field::Recips => {
                    if picked.is_empty() {
                        return;
                    }
                    let cur = self.text(&self.recips, cx);
                    let add: Vec<String> = picked.iter().map(|p| p.display().to_string()).collect();
                    let joined = if cur.is_empty() { add.join("; ") } else { format!("{cur}; {}", add.join("; ")) };
                    self.set_field_text(Field::Recips, &joined, w, cx);
                    self.push_log(Level::Info, t("app.log.recips_picked", &[("n", &picked.len().to_string())]));
                }
                Field::DecKey => {
                    if let Some(p) = picked.first() {
                        self.set_field_text(Field::DecKey, &p.display().to_string(), w, cx);
                        self.push_log(Level::Info, t("app.log.privkey_picked", &[("path", &p.display().to_string())]));
                    }
                }
                Field::KiFile => {
                    if let Some(p) = picked.first() {
                        self.set_field_text(Field::KiFile, &p.display().to_string(), w, cx);
                        self.inspect_result = None;
                    }
                }
                Field::TFile | Field::TKey | Field::TSig => {
                    if let Some(p) = picked.first() {
                        self.set_field_text(f, &p.display().to_string(), w, cx);
                    }
                }
                Field::KgPub | Field::KgSec => {}
            },
            dialog::DialogOutcome::Saved(f, Some(p)) => {
                self.set_field_text(f, &p.display().to_string(), w, cx);
            }
            dialog::DialogOutcome::Saved(_, None) => {}
            dialog::DialogOutcome::Failed => {
                self.push_log(Level::Err, ts("app.log.dialog_crash"));
            }
        }
    }

    fn open_keygen(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let dir = files::default_output_dir();
        let (pub_name, sec_name) = keygen_defaults(self.kg_kind);
        if self.text(&self.kg_pub, cx).is_empty() {
            let t = dir.join(pub_name).display().to_string();
            let _ = self.kg_pub.update(cx, |i, cx| i.set_value(&t, w, cx));
        }
        if self.text(&self.kg_sec, cx).is_empty() {
            let t = dir.join(sec_name).display().to_string();
            let _ = self.kg_sec.update(cx, |i, cx| i.set_value(&t, w, cx));
        }
        self.open_modal(Modal::Keygen, w, cx);
    }

    /// 生成密钥弹窗里切换类型：把仍是默认命名的路径换成新类型对应的默认名
    pub(crate) fn set_keygen_kind(&mut self, kind: KeygenKind, w: &mut Window, cx: &mut Context<Self>) {
        if self.kg_kind == kind {
            return;
        }
        let (old_pub, old_sec) = keygen_defaults(self.kg_kind);
        self.kg_kind = kind;
        let (new_pub, new_sec) = keygen_defaults(kind);
        let dir = files::default_output_dir();
        let cur_pub = self.text(&self.kg_pub, cx);
        let cur_sec = self.text(&self.kg_sec, cx);
        if PathBuf::from(&cur_pub).file_name().map(|s| s.to_string_lossy().to_string()).as_deref() == Some(old_pub.as_str()) {
            let t = dir.join(&new_pub).display().to_string();
            let _ = self.kg_pub.update(cx, |i, cx| i.set_value(&t, w, cx));
        }
        if PathBuf::from(&cur_sec).file_name().map(|s| s.to_string_lossy().to_string()).as_deref() == Some(old_sec.as_str()) {
            let t = dir.join(&new_sec).display().to_string();
            let _ = self.kg_sec.update(cx, |i, cx| i.set_value(&t, w, cx));
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 菜单动作
    // -----------------------------------------------------------------------

    /// 菜单项动作结束后收起菜单，焦点回到打开菜单的触发器（§7-6）
    fn dismiss_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_menu();
        self.restore_menu_focus(w, cx);
    }

    fn m_add_files(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        cx.stop_propagation();
        self.pick_add_files(cx);
        cx.notify();
    }

    fn m_remove_done(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        self.remove_done(cx);
    }

    fn m_clear_files(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        cx.stop_propagation();
        self.clear_files(cx);
    }

    fn m_quit(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        cx.quit();
    }

    fn m_keygen(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.open_keygen(w, cx);
    }

    fn m_key_inspect(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.inspect_result = None;
        self.open_modal(Modal::KeyInspect, w, cx);
    }

    fn m_vault(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_vault(cx);
    }

    fn m_audit(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_audit(cx);
    }

    fn m_settings(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Settings, w, cx);
    }

    pub(crate) fn m_log(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_log(cx);
    }

    // ---- P1 左侧栏入口（与菜单动作共用同一套加载 / 刷新逻辑）----

    /// 打开密钥库（菜单「密钥库…」与侧栏入口共用）：刷新凭证记录与能力探测后切到主面板视图
    pub(crate) fn open_vault(&mut self, cx: &mut Context<Self>) {
        self.vault_error = None;
        self.vault_fail_seq = 0;
        if self.vault.is_none() {
            self.vault = Vault::load(&self.vault_path).ok();
        }
        // 进入密钥库视图时刷新 WebAuthn 凭证记录与能力探测（记录可能被手工替换/系统刚配置好 Hello）
        // 安全（M-03）：加载失败（损坏/篡改/DPAPI 校验不过）必须显式提示，不得静默当作未注册
        self.wa_msg = None;
        match ws::load_record() {
            Ok(r) => self.wa_cred = r,
            Err(e) => {
                self.wa_cred = None;
                self.wa_msg = Some((false, t("app.wa.record_load_fail", &[("e", &e.to_string())])));
            }
        }
        self.wa_status = lfem_platform::webauthn::webauthn_status();
        self.goto_page(Nav::Vault, cx);
    }

    /// 打开审计日志（菜单「审计日志…」与侧栏入口共用）：刷新后切到主面板视图
    pub(crate) fn open_audit(&mut self, cx: &mut Context<Self>) {
        self.refresh_audit();
        self.goto_page(Nav::Audit, cx);
    }

    /// 打开日志（菜单「日志…」与侧栏入口共用）：切到主面板视图
    pub(crate) fn open_log(&mut self, cx: &mut Context<Self>) {
        self.goto_page(Nav::Log, cx);
    }

    /// 切到主面板常驻视图（密钥库 / 审计 / 日志）：收掉打开的菜单与弹窗层，
    /// 选中态常显在侧栏；不压返回焦点栈（视图不是浮层，Esc 不关它）。
    fn goto_page(&mut self, n: Nav, cx: &mut Context<Self>) {
        self.snapshot_menu();
        self.leaving_menu = None;
        self.file_menu = None;
        self.leaving_file_menu = None;
        self.menu_focus = None;
        if self.modal.is_some() {
            self.set_modal(None);
        }
        self.nav = n;
        self.need_root_focus = true;
        cx.notify();
    }

    /// 左侧栏入口点击：
    /// - `Work`：回到加解密工作区（方向保持 `self.view`）；
    /// - `Vault` / `Audit` / `Log`：切到对应主面板常驻视图（加载 / 刷新逻辑与菜单入口共用）。
    pub(crate) fn nav_to(&mut self, n: Nav, _w: &mut Window, cx: &mut Context<Self>) {
        if self.guide.is_some() {
            return;
        }
        match n {
            Nav::Work => {
                self.snapshot_menu();
                self.leaving_menu = None;
                self.file_menu = None;
                self.leaving_file_menu = None;
                self.menu_focus = None;
                if self.modal.is_some() {
                    self.set_modal(None);
                }
                self.nav = Nav::Work;
                self.need_root_focus = true;
            }
            Nav::Vault => self.open_vault(cx),
            Nav::Audit => self.open_audit(cx),
            Nav::Log => self.open_log(cx),
        }
        cx.notify();
    }

    /// 加密页「高级」折叠区开关（P1 参数渐进披露）
    pub(crate) fn toggle_adv(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.adv_open = !self.adv_open;
        // 展开 / 收起后内容高度变化：回到顶部，并补一帧重绘让卡内滚动条按新的最大偏移重算
        self.params_scroll.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
        cx.on_next_frame(w, |_, _, cx| cx.notify());
    }

    /// R02/R09：加密参数属于本次任务的临时配置，恢复默认值须二次确认
    pub(crate) fn request_reset_params(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Confirm(ConfirmModal { kind: ConfirmKind::ResetParams, back: None }), w, cx);
    }

    pub(crate) fn do_reset_params(&mut self, cx: &mut Context<Self>) {
        self.enc_format = EncFormat::Container;
        self.sym_idx = 0;
        self.kdf_idx = 0;
        self.chunk_idx = 2;
        self.compress = false;
        self.armor = true;
        self.pgp_compress = true;
        self.push_log(Level::Info, ts("app.log.params_reset"));
        cx.notify();
    }

    /// R10：关于页算法细节折叠开关（默认收起）
    pub(crate) fn toggle_about_details(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.about_details_open = !self.about_details_open;
        cx.notify();
    }

    /// R10：关于页「打开项目主页」——外部跳转，不是本地操作
    pub(crate) fn about_open_home(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(ts("ui.about.github_value"));
    }

    /// R10：关于页「复制版本信息」——方便反馈问题时直接粘贴
    pub(crate) fn about_copy_ver(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let text = t("ui.about.ver_copy", &[("version", env!("CARGO_PKG_VERSION"))]);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.push_log(Level::Info, ts("ui.about.copied"));
        cx.notify();
    }

    /// RUI6：关于页「获取更新」——用户主动点击后查询 GitHub Releases 最新版本。
    /// 这是应用内唯一的网络请求；同一时刻只跑一个工作线程（结果由 `on_tick` 轮询回填）。
    pub(crate) fn about_check_update(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.update_rx.is_some() {
            return;
        }
        self.about_update = UpdateState::Checking;
        let repo = update_repo();
        let token = update_token();
        let agent = format!("LFEM-Desktop/{}", env!("CARGO_PKG_VERSION"));
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let spawned = std::thread::Builder::new().name("lfem-update".to_string()).spawn(move || {
            let out = lfem_platform::update::latest_release(&repo, token.as_deref(), &agent);
            let _ = tx.send(out);
        });
        if let Err(e) = spawned {
            self.update_rx = None;
            let detail = e.to_string();
            let msg = t("ui.about.update_failed", &[("detail", &detail)]);
            self.push_log(Level::Warn, msg);
            self.about_update = UpdateState::Failed { kind: UpdateFail::Other, detail };
        }
        cx.notify();
    }

    /// RUI6：关于页「查看 Release」——打开最新 Release 页面（地址已在平台层限定为 github.com 的 https 链接）
    pub(crate) fn about_open_release(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if let UpdateState::Available { url, .. } = &self.about_update {
            let url = url.clone();
            if url.starts_with("https://github.com/") {
                cx.open_url(&url);
            }
        }
    }

    /// RUI6：把「获取更新」工作线程的结果落成界面状态并写日志
    fn apply_update(
        &mut self,
        res: std::result::Result<lfem_platform::update::ReleaseInfo, AppError>,
        cx: &mut Context<Self>,
    ) {
        let current = env!("CARGO_PKG_VERSION");
        self.about_update = match res {
            Ok(info) => {
                let tag = info.tag.clone();
                if lfem_platform::update::version_is_newer(&tag, current) {
                    let url = info.page_url(&update_repo());
                    self.push_log(Level::Ok, t("ui.about.update_available", &[("tag", &tag), ("version", current)]));
                    UpdateState::Available { tag, url }
                } else {
                    self.push_log(Level::Info, t("ui.about.update_latest", &[("tag", &tag)]));
                    UpdateState::UpToDate { tag }
                }
            }
            Err(e) => {
                let (kind, msg) = match e.code {
                    Code::Auth => (UpdateFail::Auth, t("ui.about.update_failed_auth", &[("detail", &e.msg)])),
                    Code::Format => (UpdateFail::Parse, t("ui.about.update_failed_parse", &[("detail", &e.msg)])),
                    _ => (UpdateFail::Other, t("ui.about.update_failed", &[("detail", &e.msg)])),
                };
                self.push_log(Level::Warn, msg);
                UpdateState::Failed { kind, detail: e.msg }
            }
        };
        cx.notify();
    }

    fn m_export_log(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        self.export_log();
        cx.notify();
    }

    fn m_clear_log(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        self.request_clear_log(w, cx);
    }

    /// 清空日志的统一入口（菜单与日志主面板共用）：
    /// §7-4 破坏性分级：清空日志不可恢复，先弹带具体条数的确认，不直接执行
    pub(crate) fn request_clear_log(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.log.is_empty() {
            cx.notify();
            return;
        }
        self.open_modal(Modal::Confirm(ConfirmModal { kind: ConfirmKind::ClearLog { count: self.log.len() }, back: None }), w, cx);
        cx.notify();
    }

    pub(crate) fn do_clear_log(&mut self, cx: &mut Context<Self>) {
        let n = self.log.len();
        self.log.clear();
        self.push_log(Level::Info, t("app.log.cleared", &[("v1", &(n).to_string())]));
        cx.notify();
    }

    /// 确认弹窗的执行按钮：按具体对象执行不可逆操作，随后关窗并回焦点给触发控件
    pub(crate) fn confirm_execute(&mut self, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let (kind, back) = match self.modal.take() {
            Some(Modal::Confirm(c)) => (c.kind, c.back),
            other => {
                self.modal = other;
                return;
            }
        };
        self.leaving_modal = None;
        match kind {
            ConfirmKind::RevokeKey { id } => self.do_vault_revoke(id, cx),
            ConfirmKind::ClearLog { .. } => self.do_clear_log(cx),
            ConfirmKind::ResetParams => self.do_reset_params(cx),
            ConfirmKind::ResetAppearance => self.do_reset_appearance(w, cx),
        }
        if let Some(back) = back {
            // 回到来源弹窗（如密钥库），不把整个弹窗层关掉
            self.modal = Some(*back);
            self.need_root_focus = true;
            cx.notify();
        } else {
            self.modal = Some(Modal::Confirm(ConfirmModal { kind: ConfirmKind::ClearLog { count: 0 }, back: None }));
            self.close_modal(e, w, cx);
        }
    }

    pub(crate) fn m_help(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_menu();
        // 名词解释是浮层：记住打开它的控件（菜单触发器 / 顶栏「名词解释」按钮），关闭后焦点回去
        self.focus_return.clear();
        self.take_return(w, cx);
        self.set_help(Some(None));
        cx.notify();
    }

    fn m_guide(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menu(w, cx);
        self.guide = Some(0);
        self.need_root_focus = true;
        cx.notify();
    }

    fn m_about(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::About, w, cx);
    }

    fn m_tab_enc(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.switch_view(View::Encrypt, cx);
    }

    fn m_tab_dec(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.switch_view(View::Decrypt, cx);
    }

    fn m_tool_sign(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Tool(ToolKind::Sign), w, cx);
    }
    fn m_tool_verify(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Tool(ToolKind::Verify), w, cx);
    }
    fn m_tool_hash(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Tool(ToolKind::Hash), w, cx);
    }
    fn m_tool_merkle(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Tool(ToolKind::Merkle), w, cx);
    }
    fn m_tool_check(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Tool(ToolKind::Check), w, cx);
    }
    fn m_tool_inspect(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Tool(ToolKind::Inspect), w, cx);
    }

    pub(crate) fn on_open_picker_action(&mut self, _: &OpenPicker, w: &mut Window, cx: &mut Context<Self>) {
        if self.guide.is_some() {
            return;
        }
        self.dismiss_menu(w, cx);
        self.pick_add_files(cx);
    }

    pub(crate) fn export_log(&mut self) {
        let dir = match lfem_platform::paths::ensure_config_dir() {
            Ok(d) => d,
            Err(e) => {
                self.push_log(Level::Err, t("app.log.export_no_dir", &[("e", &e.to_string())]));
                return;
            }
        };
        let path = dir.join(format!("lfem-log-{}.log", now_unix()));
        let mut text = String::new();
        for e in &self.log {
            let lv = match e.level {
                Level::Info => "INFO",
                Level::Ok => "OK  ",
                Level::Warn => "WARN",
                Level::Err => "ERR ",
            };
            text.push_str(&format!("[{}] [{}] {}\n", e.time, lv, e.text));
        }
        match std::fs::write(&path, text) {
            Ok(_) => self.push_log(Level::Ok, t("app.log.exported", &[("path", &path.display().to_string())])),
            Err(e) => self.push_log(Level::Err, t("app.log.export_fail", &[("e", &e.to_string())])),
        }
    }

    // -----------------------------------------------------------------------
    // 文件队列
    // -----------------------------------------------------------------------

    pub(crate) fn add_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let collected = files::collect_files(paths);
        self.undo_queue = None;
        let mut added = 0usize;
        let mut skipped = 0usize;
        for p in collected {
            let key = p.to_string_lossy().to_lowercase();
            if self.files.iter().any(|f| f.path.to_string_lossy().to_lowercase() == key) {
                skipped += 1;
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            self.files.push(FileItem::new(id, p));
            added += 1;
        }
        if added == 0 && skipped == 0 {
            self.push_log(Level::Warn, ts("app.log.add_none"));
        } else if skipped > 0 {
            self.push_log(Level::Info, t("app.log.added_skipped", &[("added", &added.to_string()), ("skipped", &skipped.to_string())]));
        } else {
            self.push_log(Level::Info, t("app.log.added", &[("added", &added.to_string())]));
        }
        cx.notify();
    }

    /// 外部文件拖拽悬停进入队列区：记录待落文件数（`drag_over` 高亮 + 「松开以添加」提示的数据源）。
    /// gpui 0.3 把系统文件拖放翻译成 `ExternalPaths` 活动拖拽，`DragMoveEvent` 只在类型匹配时派发；
    /// 监听挂在队列区容器 `file-pane` 上：鼠标移动事件的 Capture 阶段遍历全窗监听器，
    /// 指针在哪都收得到，而 `e.bounds` 是挂载元素自身的 bounds——contains 判定即「指针是否在
    /// 队列区上方」，移到侧栏 / 参数区时清空高亮，只有队列区才是有效落点。
    pub(crate) fn on_file_drag_move(&mut self, e: &gpui::DragMoveEvent<ExternalPaths>, _w: &mut Window, cx: &mut Context<Self>) {
        let next = if e.bounds.contains(&e.event.position) {
            let paths: Vec<PathBuf> = e.drag(cx).paths().to_vec();
            let h = inspect_drop_paths(&paths);
            if h.count == 0 { None } else { Some(h) }
        } else {
            None
        };
        if self.drag_hover != next {
            self.drag_hover = next;
            cx.notify();
        }
    }

    /// 拖拽离开窗口（未落下）：撤掉悬停高亮
    pub(crate) fn on_file_drag_exit(&mut self, _: &gpui::FileDropEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.drag_hover.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn on_file_drop(&mut self, paths: &ExternalPaths, _w: &mut Window, cx: &mut Context<Self>) {
        self.drag_hover = None;
        if self.guide.is_some() {
            return;
        }
        let ps: Vec<PathBuf> = paths.paths().to_vec();
        if ps.is_empty() {
            return;
        }
        self.add_paths(&ps, cx);
        // 队列只在工作区可见：从密钥库 / 审计 / 日志视图拖入文件时切回工作区，让新行立即可见
        if !self.nav.is_work() {
            self.goto_page(Nav::Work, cx);
        }
    }

    pub(crate) fn actionable_ids(&self) -> Vec<u64> {
        if self.running.is_some() {
            return Vec::new();
        }
        let any_sel = self.files.iter().any(|f| f.selected);
        if any_sel {
            // 显式勾选的条目一律按当前方式重新处理（包括已完成的：输出同名时自动加序号，不覆盖）
            self.files
                .iter()
                .filter(|f| f.selected && f.status != ItemStatus::Running)
                .map(|f| f.id)
                .collect()
        } else {
            self.files
                .iter()
                .filter(|f| matches!(f.status, ItemStatus::Pending | ItemStatus::Failed | ItemStatus::Canceled))
                .map(|f| f.id)
                .collect()
        }
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        for f in self.files.iter_mut() {
            f.selected = true;
        }
        cx.notify();
    }

    pub(crate) fn invert_select(&mut self, cx: &mut Context<Self>) {
        for f in self.files.iter_mut() {
            f.selected = !f.selected;
        }
        cx.notify();
    }

    pub(crate) fn clear_files(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            self.push_log(Level::Warn, ts("app.err.clear_running"));
            cx.notify();
            return;
        }
        let n = self.files.len();
        // §7-4：可逆操作直接执行并提供撤销（不弹确认）
        self.undo_queue = Some(QueueUndo::Clear(std::mem::take(&mut self.files)));
        self.push_log(Level::Info, t("app.log.cleared_files", &[("n", &n.to_string())]));
        cx.notify();
    }

    pub(crate) fn remove_done(&mut self, cx: &mut Context<Self>) {
        let mut removed_items = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            if f.status == ItemStatus::Done {
                removed_items.push((i, f.clone()));
            }
        }
        if removed_items.is_empty() {
            return;
        }
        self.files.retain(|f| f.status != ItemStatus::Done);
        self.undo_queue = Some(QueueUndo::RemoveDone(removed_items.clone()));
        self.push_log(Level::Info, t("app.log.removed_done", &[("removed", &removed_items.len().to_string())]));
        cx.notify();
    }

    pub(crate) fn remove_item(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.running.as_ref().is_some_and(|r| r.current_id == Some(id)) {
            self.push_log(Level::Warn, ts("app.err.remove_running"));
            cx.notify();
            return;
        }
        if let Some(pos) = self.files.iter().position(|f| f.id == id) {
            let item = self.files.remove(pos);
            self.undo_queue = Some(QueueUndo::Remove { at: pos, item });
        }
        cx.notify();
    }

    /// 纯逻辑：把一次可逆删除的快照还原到队列（保持原顺序与 id），返回用于日志的文案
    pub(crate) fn apply_queue_undo(files: &mut Vec<FileItem>, undo: QueueUndo) -> String {
        let label = undo.label();
        match undo {
            QueueUndo::Clear(items) => *files = items,
            QueueUndo::Remove { at, item } => files.insert(at.min(files.len()), item),
            QueueUndo::RemoveDone(mut pairs) => {
                // 按原下标降序插回，避免先插的小下标把后续位置推偏
                pairs.sort_by(|a, b| b.0.cmp(&a.0));
                for (at, item) in pairs {
                    files.insert(at.min(files.len()), item);
                }
            }
        }
        label
    }

    pub(crate) fn undo_queue_action(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            self.push_log(Level::Warn, ts("app.err.retry_running"));
            cx.notify();
            return;
        }
        if let Some(undo) = self.undo_queue.take() {
            let what = Self::apply_queue_undo(&mut self.files, undo);
            self.push_log(Level::Info, t("app.log.queue_undone", &[("what", &what)]));
        }
        cx.notify();
    }

    pub(crate) fn retry_item(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.running.is_some() {
            self.push_log(Level::Warn, ts("app.err.retry_running"));
            cx.notify();
            return;
        }
        if !self.files.iter().any(|f| f.id == id) {
            return;
        }
        self.start_tasks(vec![id], cx);
    }

    pub(crate) fn reveal_item(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(it) = self.files.iter().find(|f| f.id == id) else { return };
        let target = match &it.output {
            Some(p) if p.exists() => p.clone(),
            _ => it.path.clone(),
        };
        match files::reveal(&target) {
            Ok(m) => self.push_log(Level::Info, m),
            Err(e) => self.push_log(Level::Err, e),
        }
        cx.notify();
    }

    pub(crate) fn copy_result(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(it) = self.files.iter().find(|f| f.id == id) else { return };
        let Some(text) = it.result_text.clone() else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.push_log(Level::Info, t("app.log.result_copied", &[("name", &it.name)]));
        cx.notify();
    }

    pub(crate) fn view_result(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.files.iter().find(|f| f.id == id) else { return };
        let Some(text) = it.result_text.clone() else { return };
        let title = t("app.result.title", &[("name", &it.name)]);
        self.dismiss_menu(w, cx);
        self.leaving_menu = None;
        // 结果抽屉记住触发它的「查看」链接：关闭抽屉后焦点回到该行
        self.focus_return.clear();
        self.take_return(w, cx);
        self.show_result(title, text, cx);
    }

    // -----------------------------------------------------------------------
    // 构建任务并启动后台线程
    // -----------------------------------------------------------------------

    fn item_path(&self, id: u64) -> Option<PathBuf> {
        self.files.iter().find(|f| f.id == id).map(|f| f.path.clone())
    }

    fn build_tasks(&self, ids: &[u64], cx: &Context<Self>) -> Result<Vec<TaskSpec>, TaskBuildError> {
        let mut out: Vec<TaskSpec> = Vec::new();
        match self.view {
            View::Encrypt => {
                let mode = self.enc_mode;
                let sym_idx = self.sym_idx.min(2);
                if self.enc_format == EncFormat::OpenPgp {
                    if mode == EncMode::Hybrid {
                        return Err(TaskBuildError::plain(ts("app.err.pgp_no_hybrid").to_string()));
                    }
                    let armor = self.armor;
                    let compress = self.pgp_compress;
                    let cipher_alg = PGP_CIPHERS[sym_idx];
                    let suffix = if armor { ".asc" } else { ".pgp" };
                    match mode {
                        EncMode::PublicKey => {
                            let to = files::split_paths(&self.text(&self.recips, cx));
                            if to.is_empty() {
                                return Err(TaskBuildError::plain(ts("app.err.pgp_need_pub").to_string()));
                            }
                            for id in ids {
                                let Some(input) = self.item_path(*id) else { continue };
                                let output = files::with_suffix(&input, suffix);
                                let req = PgpEncryptReq {
                                    input,
                                    output: output.clone(),
                                    to: to.clone(),
                                    passphrase: None,
                                    armor,
                                    compress,
                                    cipher_alg,
                                };
                                out.push(TaskSpec {
                                    id: *id,
                                    output: Some(output),
                                    task: Box::new(move |cancel, cb| jobs::pgp_encrypt(req, cancel, cb)),
                                });
                            }
                        }
                        _ => {
                            let pass = self.confirm_pass(cx)?;
                            for id in ids {
                                let Some(input) = self.item_path(*id) else { continue };
                                let output = files::with_suffix(&input, suffix);
                                let req = PgpEncryptReq {
                                    input,
                                    output: output.clone(),
                                    to: Vec::new(),
                                    passphrase: Some(pass.clone()),
                                    armor,
                                    compress,
                                    cipher_alg,
                                };
                                out.push(TaskSpec {
                                    id: *id,
                                    output: Some(output),
                                    task: Box::new(move |cancel, cb| jobs::pgp_encrypt(req, cancel, cb)),
                                });
                            }
                        }
                    }
                } else {
                    // LFEM 容器
                    let alg = SYM_ALGS[sym_idx].to_string();
                    let kdf = KDF_NAMES[self.kdf_idx.min(3)].to_string();
                    let compress = self.compress;
                    let chunk = Some(CHUNK_SIZES[self.chunk_idx.min(3)]);
                    let pass = if mode.uses_pass() { Some(self.confirm_pass(cx)?) } else { None };
                    let recips: Vec<WrapKey> = if mode.uses_keys() {
                        let paths = files::split_paths(&self.text(&self.recips, cx));
                        if paths.is_empty() {
                            return Err(TaskBuildError::plain(ts("app.err.container_need_pub").to_string()));
                        }
                        let mut ks = Vec::new();
                        for p in &paths {
                            let text = std::fs::read_to_string(p)
                                .map_err(|e| TaskBuildError::plain(t("app.err.pub_read", &[("path", &p.display().to_string()), ("e", &e.to_string())])))?;
                            let k = asym::parse_public_key_any(&text)
                                .map_err(|e| TaskBuildError::plain(t("app.err.pub_unusable", &[("path", &p.display().to_string()), ("e", &e.to_string())])))?;
                            ks.push(k);
                        }
                        ks
                    } else {
                        Vec::new()
                    };
                    for id in ids {
                        let Some(input) = self.item_path(*id) else { continue };
                        let output = files::with_suffix(&input, ".lfem");
                        let m = match mode {
                            EncMode::Passphrase => EncReqMode::Passphrase { passphrase: pass.clone().unwrap_or_default(), kdf: kdf.clone() },
                            EncMode::PublicKey => EncReqMode::Recipients(recips.clone()),
                            EncMode::Hybrid => EncReqMode::Hybrid {
                                passphrase: pass.clone().unwrap_or_default(),
                                kdf: kdf.clone(),
                                recipients: recips.clone(),
                            },
                        };
                        let req = EncryptReq { input, output: output.clone(), mode: m, alg: alg.clone(), compress, chunk_size: chunk };
                        out.push(TaskSpec {
                            id: *id,
                            output: Some(output),
                            task: Box::new(move |cancel, cb| jobs::container_encrypt(req, cancel, cb)),
                        });
                    }
                }
            }
            View::Decrypt => {
                let pass = self.opt_text(&self.dec_pass, cx);
                let keys = files::split_paths(&self.text(&self.dec_key, cx));
                if pass.is_none() && keys.is_empty() {
                    // 缺凭据：提示与轻闪落在解密口令框上
                    return Err(TaskBuildError::cue(ts("app.err.dec_need_credential").to_string(), CueField::DecPass));
                }
                let key = keys.into_iter().next();
                for id in ids {
                    let Some(input) = self.item_path(*id) else { continue };
                    let pass = pass.clone();
                    let key = key.clone();
                    out.push(TaskSpec {
                        id: *id,
                        output: None,
                        task: Box::new(move |cancel, cb| jobs::decrypt_auto(&input, pass.as_deref(), key.as_deref(), cancel, cb)),
                    });
                }
            }
        }
        Ok(out)
    }

    pub(crate) fn start_batch(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = &self.running {
            self.push_log(Level::Warn, t("app.err.task_running", &[("title", &r.title)]));
            cx.notify();
            return;
        }
        self.undo_queue = None;
        let ids = self.actionable_ids();
        if ids.is_empty() {
            let msg = if self.files.is_empty() {
                ts("app.err.list_empty")
            } else {
                ts("app.err.nothing_actionable")
            };
            self.push_log(Level::Warn, msg);
            self.show_result(t("app.result.cannot_prefix", &[("action", self.view.action_label())]), msg.to_string(), cx);
            return;
        }
        self.start_tasks(ids, cx);
    }

    fn start_tasks(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if self.running.is_some() {
            self.push_log(Level::Warn, ts("app.err.already_running"));
            cx.notify();
            return;
        }
        let tasks = match self.build_tasks(&ids, cx) {
            Ok(t) => t,
            Err(e) => {
                self.push_log(Level::Err, t("app.err.start_fail", &[("e", &e.msg)]));
                // 口令错误：对应输入框一次性轻闪，错误文案同时落进结果抽屉
                match e.cue {
                    Some(CueField::Pass) => self.pass_cue += 1,
                    Some(CueField::Pass2) => self.pass2_cue += 1,
                    Some(CueField::DecPass) => self.dec_cue += 1,
                    None => {}
                }
                let title = t("app.result.cannot_prefix", &[("action", self.view.action_label())]);
                self.show_result(title, e.msg, cx);
                return;
            }
        };
        if tasks.is_empty() {
            self.push_log(Level::Warn, ts("app.err.nothing_actionable_short"));
            cx.notify();
            return;
        }
        let title = self.view.action_label().to_string();
        let total = tasks.len();
        let target_ids: Vec<u64> = tasks.iter().map(|t| t.id).collect();
        for t in &tasks {
            if let Some(it) = self.files.iter_mut().find(|f| f.id == t.id) {
                it.reset_for_run(t.output.clone());
            }
        }
        let (tx, rx) = mpsc::channel::<JobMsg>();
        let cancel = CancelToken::new();
        let c2 = cancel.clone();
        let locale = crate::i18n::locale();
        let spawned = std::thread::Builder::new().name("lfem-batch".into()).spawn(move || {
            crate::i18n::set_locale(locale); // 作业结果 / 错误文案按启动时的界面语言生成
            for (index, spec) in tasks.into_iter().enumerate() {
                if c2.is_cancelled() {
                    break;
                }
                let id = spec.id;
                let _ = tx.send(JobMsg::Begin { id: Some(id), index, total });
                let t0 = Instant::now();
                let r = {
                    let mut cb = |p: Progress| {
                        let _ = tx.send(JobMsg::Progress { id: Some(id), p });
                    };
                    (spec.task)(&c2, &mut cb)
                };
                let canceled = r.as_ref().err().map(|e| e.code == Code::Cancel).unwrap_or(false);
                let _ = tx.send(JobMsg::Done { id: Some(id), result: r.map_err(JobFailure::from), canceled, ms: t0.elapsed().as_millis() as u64 });
                if c2.is_cancelled() {
                    break;
                }
            }
            let _ = tx.send(JobMsg::Finished);
        });
        if let Err(e) = spawned {
            self.push_log(Level::Err, t("app.err.thread_spawn", &[("e", &e.to_string())]));
            for id in &target_ids {
                if let Some(it) = self.files.iter_mut().find(|f| f.id == *id) {
                    it.status = ItemStatus::Pending;
                    it.output = None;
                }
            }
            cx.notify();
            return;
        }
        self.running = Some(RunningBatch {
            title: title.clone(),
            rx,
            cancel,
            total: Some(total),
            target_ids,
            audit_key: self.view.audit_key(),
            done: 0,
            ok: 0,
            fail: 0,
            canceled: 0,
            current_id: None,
            progress: None,
            started: Instant::now(),
            cancel_requested: false,
        });
        self.push_log(Level::Info, t("app.log.batch_started", &[("title", &title), ("total", &total.to_string())]));
        cx.notify();
    }

    /// 启动单个后台作业；已有任务在运行时返回 false
    pub(crate) fn start_single(&mut self, title: &str, f: TaskFn, cx: &mut Context<Self>) -> bool {
        if let Some(r) = &self.running {
            self.push_log(Level::Warn, t("app.err.task_running", &[("title", &r.title)]));
            cx.notify();
            return false;
        }
        let (tx, rx) = mpsc::channel::<JobMsg>();
        let cancel = CancelToken::new();
        let c2 = cancel.clone();
        let locale = crate::i18n::locale();
        let spawned = std::thread::Builder::new().name("lfem-job".into()).spawn(move || {
            crate::i18n::set_locale(locale);
            let _ = tx.send(JobMsg::Begin { id: None, index: 0, total: 1 });
            let t0 = Instant::now();
            let r = {
                let mut cb = |p: Progress| {
                    let _ = tx.send(JobMsg::Progress { id: None, p });
                };
                f(&c2, &mut cb)
            };
            let _ = tx.send(JobMsg::Done { id: None, result: r.map_err(JobFailure::from), canceled: false, ms: t0.elapsed().as_millis() as u64 });
            let _ = tx.send(JobMsg::Finished);
        });
        if let Err(e) = spawned {
            self.push_log(Level::Err, t("app.err.thread_spawn", &[("e", &e.to_string())]));
            cx.notify();
            return false;
        }
        self.running = Some(RunningBatch {
            title: title.to_string(),
            rx,
            cancel,
            total: None,
            target_ids: Vec::new(),
            audit_key: "other",
            done: 0,
            ok: 0,
            fail: 0,
            canceled: 0,
            current_id: None,
            progress: None,
            started: Instant::now(),
            cancel_requested: false,
        });
        self.push_log(Level::Info, t("app.log.task_started", &[("title", &title)]));
        cx.notify();
        true
    }

    pub(crate) fn cancel_running(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let title = match &mut self.running {
            Some(r) => {
                r.cancel.cancel();
                r.cancel_requested = true;
                Some(r.title.clone())
            }
            None => None,
        };
        match title {
            Some(ti) => self.push_log(Level::Warn, t("app.log.cancel_requested", &[("title", &ti)])),
            None => self.push_log(Level::Info, ts("app.log.no_running")),
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 心跳：收进度 / 收完成 / Vault 自动锁定
    // -----------------------------------------------------------------------

    pub(crate) fn on_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        // 焦点兜底：弹窗/帮助层切换（旧输入框随层卸载）或点击按钮后无控件聚焦时，把焦点收回根节点，
        // 保证 Esc / Ctrl+O 始终有派发目标。
        // P1-8：浮层（引导 / 名词解释 / 弹窗）在场时，焦点落入层容器并前进到层内第一个可停靠控件
        // （初始焦点落位；层内没有可停靠控件时停在容器上，Tab 仍可继续层内循环）。
        if self.need_root_focus || window.focused(cx).is_none() {
            self.need_root_focus = false;
            match self.active_layer_focus().cloned() {
                Some(scope) => {
                    window.focus(&scope, cx);
                    window.focus_next(cx);
                    if !scope.contains_focused(window, cx) {
                        window.focus(&scope, cx);
                    }
                }
                None => window.focus(&self.root_focus, cx),
            }
        }
        // 离场幽灵到点回收（`Leaving` TTL = `dur_exit()` 90ms，心跳 120ms 内必到点）
        if self.leaving_modal.as_ref().is_some_and(|g| g.done()) {
            self.leaving_modal = None;
            changed = true;
        } else if self.leaving_modal.is_some() {
            changed = true; // 还在淡出：继续重绘
        }
        if self.leaving_menu.as_ref().is_some_and(|g| g.done()) {
            self.leaving_menu = None;
            changed = true;
        } else if self.leaving_menu.is_some() {
            changed = true;
        }
        if self.leaving_file_menu.as_ref().is_some_and(|g| g.done()) {
            self.leaving_file_menu = None;
            changed = true;
        } else if self.leaving_file_menu.is_some() {
            changed = true;
        }
        // P1：结果抽屉离场幽灵同机制
        if self.leaving_drawer.as_ref().is_some_and(|g| g.done()) {
            self.leaving_drawer = None;
            changed = true;
        } else if self.leaving_drawer.is_some() {
            changed = true;
        }
        // 原生对话框结果（工作线程 → channel）
        if let Some(rx) = self.dialog_rx.take() {
            match rx.try_recv() {
                Ok(out) => {
                    self.apply_dialog(out, window, cx);
                    changed = true;
                }
                Err(TryRecvError::Empty) => self.dialog_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {
                    self.push_log(Level::Warn, ts("app.log.dialog_closed"));
                    changed = true;
                }
            }
        }
        // WebAuthn 工作线程结果（系统认证器弹窗结束）
        if let Some(rx) = self.ws_rx.take() {
            match rx.try_recv() {
                Ok(out) => {
                    self.apply_ws(out, cx);
                    changed = true;
                }
                Err(TryRecvError::Empty) => self.ws_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {
                    if self.wa_busy.take().is_some() {
                        self.wa_msg = Some((false, ts("app.err.wa_thread_crash").to_string()));
                        self.push_log(Level::Err, ts("app.err.wa_thread_no_result"));
                        changed = true;
                    }
                }
            }
        }
        // 关于页「获取更新」工作线程结果（RUI6）
        if let Some(rx) = self.update_rx.take() {
            match rx.try_recv() {
                Ok(res) => {
                    self.apply_update(res, cx);
                    changed = true;
                }
                Err(TryRecvError::Empty) => self.update_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {
                    let detail = "worker exited without a result".to_string();
                    self.push_log(Level::Warn, t("ui.about.update_failed", &[("detail", &detail)]));
                    self.about_update = UpdateState::Failed { kind: UpdateFail::Other, detail };
                    changed = true;
                }
            }
        }
        let mut events: Vec<JobMsg> = Vec::new();
        let mut disconnected = false;
        if let Some(run) = &self.running {
            loop {
                match run.rx.try_recv() {
                    Ok(m) => events.push(m),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for m in events {
            self.handle_msg(m, &mut changed, window, cx);
        }
        if disconnected && self.running.is_some() {
            let title = self.running.as_ref().map(|r| r.title.clone()).unwrap_or_default();
            self.push_log(Level::Err, t("app.err.job_thread_crash", &[("title", &title)]));
            self.finish_running(window, cx);
            changed = true;
        }
        // Vault 空闲自动锁定
        let mut locked_now = false;
        if let Some(v) = &mut self.vault {
            if v.tick(now_unix()) {
                locked_now = true;
            }
        }
        if locked_now {
            self.push_log(Level::Warn, ts("app.log.vault_autolocked"));
            changed = true;
        }
        if matches!(&self.vault, Some(v) if !v.is_locked()) {
            changed = true; // 倒计时在走
        }
        changed
    }

    fn handle_msg(&mut self, m: JobMsg, changed: &mut bool, window: &mut Window, cx: &mut Context<Self>) {
        match m {
            JobMsg::Begin { id, index, total } => {
                if let Some(run) = &mut self.running {
                    run.current_id = id;
                    run.progress = None;
                    // 单任务（生成密钥 / 查看密钥 / 工具）的 Begin 不带条目 id：不计入批处理汇总，
                    // 结果由下面的 Done(None) 直接弹窗展示
                    if id.is_some() {
                        run.total = Some(total);
                    }
                    let _ = index;
                }
                if let Some(id) = id {
                    if let Some(it) = self.files.iter_mut().find(|f| f.id == id) {
                        it.status = ItemStatus::Running;
                        it.progress = 0.0;
                        it.stage = ts("files.stage.preparing").to_string();
                        it.message.clear();
                    }
                }
                *changed = true;
            }
            JobMsg::Progress { id, p } => {
                if let Some(id) = id {
                    if let Some(it) = self.files.iter_mut().find(|f| f.id == id) {
                        let frac = p
                            .percent()
                            .map(|v| (v / 100.0) as f32)
                            .unwrap_or_else(|| if it.size > 0 { (p.bytes as f32 / it.size as f32).clamp(0.0, 1.0) } else { 0.0 });
                        it.progress = frac.clamp(0.0, 1.0);
                        it.bytes_done = p.bytes;
                        it.rate_bps = p.rate_bps;
                        it.eta_secs = p.eta_ms.map(|ms| ms.div_ceil(1000));
                        it.stage = files::stage_text(p.stage).to_string();
                    }
                }
                if let Some(run) = &mut self.running {
                    run.progress = Some(p);
                }
                *changed = true;
            }
            JobMsg::Done { id, result, canceled, ms } => {
                match id {
                    Some(id) => {
                        let pos = self.files.iter().position(|f| f.id == id);
                        let prefix = self
                            .running
                            .as_ref()
                            .map(|r| format!("[{}/{}] ", (r.done + 1).min(r.total.unwrap_or(1)), r.total.unwrap_or(1)))
                            .unwrap_or_default();
                        let mut is_ok = false;
                        if let Some(i) = pos {
                            let name = self.files[i].name.clone();
                            match result {
                                Ok(msg) => {
                                    is_ok = true;
                                    let parsed = files::parse_output_path(&msg);
                                    {
                                        let it = &mut self.files[i];
                                        it.status = ItemStatus::Done;
                                        it.progress = 1.0;
                                        it.stage.clear();
                                        it.bytes_done = it.size;
                                        it.eta_secs = None;
                                        it.rate_bps = 0.0;
                                        if parsed.is_some() {
                                            it.output = parsed;
                                        }
                                        it.result_text = Some(msg.clone());
                                        it.message = msg.lines().next().unwrap_or(ts("files.done")).to_string();
                                    }
                                    let mut lines = msg.lines();
                                    let first = lines.next().unwrap_or(ts("files.done")).to_string();
                                    self.push_log(Level::Ok, format!("{prefix}{first}"));
                                    for l in lines {
                                        if !l.trim().is_empty() {
                                            self.push_log(Level::Ok, format!("    {l}"));
                                        }
                                    }
                                }
                                Err(e) => {
                                    if canceled {
                                        if let Some(it) = self.files.get_mut(i) {
                                            it.status = ItemStatus::Canceled;
                                            it.stage.clear();
                                            it.rate_bps = 0.0;
                                            it.eta_secs = None;
                                            it.message = ts("files.status.canceled").to_string();
                                        }
                                        self.push_log(Level::Warn, t("app.log.item_canceled", &[("prefix", &prefix), ("name", &name)]));
                                    } else {
                                        if let Some(it) = self.files.get_mut(i) {
                                            it.status = ItemStatus::Failed;
                                            it.stage.clear();
                                            it.rate_bps = 0.0;
                                            it.eta_secs = None;
                                            it.progress = 0.0;
                                            it.message = e.text.clone();
                                        }
                                        // 解密批处理里「口令或私钥不正确」类错误（认证失败 / 口令错 / 私钥口令错）：
                                        // 解密口令框一次性轻闪（失败原因同时写在该文件行 `message` 上）
                                        let is_decrypt = self.running.as_ref().map(|r| r.audit_key) == Some("decrypt");
                                        if is_decrypt && matches!(e.code, Code::Crypto | Code::Auth | Code::Key) {
                                            self.dec_cue += 1;
                                        }
                                        self.push_log(Level::Err, t("app.log.item_failed", &[("prefix", &prefix), ("name", &name), ("e", &e.text)]));
                                    }
                                }
                            }
                            let _ = ms;
                        }
                        if let Some(run) = &mut self.running {
                            run.done += 1;
                            run.current_id = None;
                            if is_ok {
                                run.ok += 1;
                            } else if canceled {
                                run.canceled += 1;
                            } else {
                                run.fail += 1;
                            }
                        }
                    }
                    None => {
                        let title = self.running.as_ref().map(|r| r.title.clone()).unwrap_or_default();
                        match result {
                            Ok(msg) => {
                                self.push_log(Level::Ok, t("app.log.task_done", &[("title", &title)]));
                                for l in msg.lines() {
                                    if !l.is_empty() {
                                        self.push_log(Level::Ok, format!("  {l}"));
                                    }
                                }
                                if let Some((ev, d)) = self.pending_audit.take() {
                                    self.audit(ev, d);
                                }
                                self.show_result(t("app.result.done_prefix", &[("title", &title)]), msg, cx);
                            }
                            Err(e) => {
                                self.push_log(Level::Err, t("app.log.task_failed", &[("title", &title), ("e", &e.text)]));
                                self.pending_audit = None;
                                self.show_result(
                                    t("app.result.fail_prefix", &[("title", &title)]),
                                    t("app.result.fail_text", &[("title", &title), ("e", &e.text)]),
                                    cx,
                                );
                            }
                        }
                        // 结果抽屉无输入框：焦点收回根节点，Esc 可直接关闭
                        window.focus(&self.root_focus, cx);
                        if let Some(run) = &mut self.running {
                            run.done = 1;
                        }
                    }
                }
                *changed = true;
            }
            JobMsg::Finished => {
                self.finish_running(window, cx);
                *changed = true;
            }
        }
    }

    fn finish_running(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.running.take() else { return };
        let elapsed = run.started.elapsed().as_secs_f64();
        if let Some(total) = run.total {
            if run.done == 0 && run.canceled == 0 && run.ok == 0 && run.fail == 0 {
                // 线程没来得及开始（极少见）
                self.push_log(Level::Warn, t("app.log.batch_not_run", &[("title", &run.title), ("secs", &format!("{elapsed:.1}"))]));
                return;
            }
            // P0：结果先行、异常才展开——基础汇总只报完成数与用时；有失败或取消时再补「（失败 N · 取消 M）」并逐项列出
            let issues = run.fail > 0 || run.canceled > 0;
            let base = t("app.batch.summary", &[("total", &total.to_string()), ("ok", &run.ok.to_string()), ("secs", &format!("{elapsed:.1}"))]);
            let summary = if issues {
                t("app.batch.summary_issues", &[("summary", &base), ("fail", &run.fail.to_string()), ("canceled", &run.canceled.to_string())])
            } else {
                base
            };
            let level = if issues { Level::Warn } else { Level::Ok };
            self.push_log(level, summary.clone());
            self.audit(
                &format!("file.{}", run.audit_key),
                serde_json::json!({ "ok": run.ok, "fail": run.fail, "canceled": run.canceled, "total": total }),
            );
            // 结果抽屉（P1 就地呈现）：全部成功只给一行汇总；有失败 / 取消时才逐项展开（完整输出在「日志」与条目「结果」）
            let mut text = summary.clone();
            if issues {
                text.push_str("\n\n");
                let mut shown = 0usize;
                for id in &run.target_ids {
                    let Some(it) = self.files.iter().find(|f| f.id == *id) else { continue };
                    let line = match it.status {
                        ItemStatus::Done => match &it.output {
                            Some(p) => format!("✔ {}  →  {}", it.name, p.display()),
                            None => format!("✔ {}  —  {}", it.name, it.message),
                        },
                        ItemStatus::Failed => format!("✘ {}  —  {}", it.name, it.message),
                        ItemStatus::Canceled => t("app.batch.line_canceled", &[("name", &it.name)]),
                        _ => continue,
                    };
                    text.push_str(&line);
                    text.push('\n');
                    shown += 1;
                    if shown >= 80 {
                        text.push_str(ts("app.batch.truncated"));
                        break;
                    }
                }
            }
            self.show_result(t("app.result.suffix", &[("title", &run.title)]), text, cx);
            window.focus(&self.root_focus, cx);
        }
    }

    // -----------------------------------------------------------------------
    // 生成密钥 / 查看密钥
    // -----------------------------------------------------------------------

    pub(crate) fn do_keygen(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &self.running {
            self.push_log(Level::Warn, t("app.err.task_running", &[("title", &r.title)]));
            cx.notify();
            return;
        }
        let kind = self.kg_kind;
        let pub_p = self.text(&self.kg_pub, cx);
        let sec_p = self.text(&self.kg_sec, cx);
        if pub_p.is_empty() || sec_p.is_empty() {
            self.push_log(Level::Err, ts("app.err.kg_paths_empty"));
            cx.notify();
            return;
        }
        if PathBuf::from(&pub_p) == PathBuf::from(&sec_p) {
            self.push_log(Level::Err, ts("app.err.kg_paths_same"));
            cx.notify();
            return;
        }
        let (pub_path, sec_path) = (PathBuf::from(pub_p), PathBuf::from(sec_p));
        match kind {
            KeygenKind::OpenPgpRsa => {
                let uid = self.text(&self.uid, cx);
                if uid.is_empty() {
                    self.push_log(Level::Err, ts("app.err.uid_empty"));
                    cx.notify();
                    return;
                }
                let bits = KEY_BITS[self.bits_idx.min(2)];
                let pass = self.opt_text(&self.kg_pass, cx);
                let ok = self.start_single(
                    ts("app.task.keygen_rsa"),
                    Box::new(move |_c: &CancelToken, _cb: &mut dyn FnMut(Progress)| {
                        jobs::pgp_keygen(&uid, bits, pass.as_deref(), &pub_path, &sec_path)
                    }),
                    cx,
                );
                if ok {
                    self.pending_audit = Some(("keygen", serde_json::json!({ "alg": "openpgp-rsa", "bits": bits })));
                    self.set_modal(None);
                }
            }
            KeygenKind::EcdhP256 => {
                let ok = self.start_single(
                    ts("app.task.keygen_p256"),
                    Box::new(move |_c: &CancelToken, _cb: &mut dyn FnMut(Progress)| jobs::p256_keygen(&pub_path, &sec_path)),
                    cx,
                );
                if ok {
                    self.pending_audit = Some(("keygen", serde_json::json!({ "alg": "ecdh-p256" })));
                    self.set_modal(None);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn do_key_inspect(&mut self, _: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let key = self.text(&self.ki_file, cx);
        if key.is_empty() {
            self.inspect_result = Some(ts("app.err.ki_file_empty").to_string());
            cx.notify();
            return;
        }
        let pass = self.opt_text(&self.ki_pass, cx);
        match jobs::pgp_inspect(&PathBuf::from(&key), pass.as_deref()) {
            Ok(m) => {
                self.push_log(Level::Ok, t("app.task.key_inspect", &[("path", m.lines().next().unwrap_or(""))]));
                self.inspect_result = Some(m);
            }
            Err(e) => {
                self.push_log(Level::Err, t("app.log.ki_fail", &[("e", &e.to_string())]));
                self.inspect_result = Some(t("app.err.parse_fail", &[("e", &e.to_string())]));
            }
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 工具弹窗（签名 / 验签 / 摘要 / Merkle / 容器检查 / 容器信息）
    // -----------------------------------------------------------------------

    pub(crate) fn run_tool(&mut self, kind: ToolKind, cx: &mut Context<Self>) {
        if let Some(r) = &self.running {
            self.push_log(Level::Warn, t("app.err.task_running", &[("title", &r.title)]));
            cx.notify();
            return;
        }
        let file = self.text(&self.t_file, cx);
        let key = self.text(&self.t_key, cx);
        let sig = self.text(&self.t_sig, cx);
        let pass = self.opt_text(&self.t_pass, cx);
        match kind {
            ToolKind::Hash => {
                if file.is_empty() {
                    self.push_log(Level::Err, ts("app.err.tool_file_empty"));
                    cx.notify();
                    return;
                }
                let input = PathBuf::from(&file);
                self.set_modal(None);
                self.start_single(ts("app.tool.hash"), Box::new(move |cancel, cb| jobs::sha256_file(&input, cancel, cb)), cx);
            }
            ToolKind::Merkle => {
                if file.is_empty() {
                    self.push_log(Level::Err, ts("app.err.tool_file_empty"));
                    cx.notify();
                    return;
                }
                let leaf: usize = match self.text(&self.t_leaf, cx).parse::<usize>() {
                    Ok(v) if (1..=(64 << 20)).contains(&v) => v,
                    _ => {
                        self.push_log(Level::Err, ts("app.err.leaf_range"));
                        cx.notify();
                        return;
                    }
                };
                let wraw = self.text(&self.t_witness, cx);
                let witness: Option<u64> = if wraw.is_empty() {
                    None
                } else {
                    match wraw.parse::<u64>() {
                        Ok(v) => Some(v),
                        Err(_) => {
                            self.push_log(Level::Err, ts("app.err.witness_range"));
                            cx.notify();
                            return;
                        }
                    }
                };
                let input = PathBuf::from(&file);
                self.set_modal(None);
                self.start_single(
                    ts("app.tool.merkle"),
                    Box::new(move |cancel, cb| {
                        let d = jobs::merkle_file(&input, leaf, witness, cancel, cb)?;
                        Ok(jobs::merkle_summary(&input, &d))
                    }),
                    cx,
                );
            }
            ToolKind::Sign => {
                if file.is_empty() || key.is_empty() {
                    self.push_log(Level::Err, ts("app.err.sign_need"));
                    cx.notify();
                    return;
                }
                let input = PathBuf::from(&file);
                let keyp = PathBuf::from(&key);
                let output = files::with_suffix(&input, ".sig.asc");
                self.set_modal(None);
                self.start_single(
                    ts("app.tool.sign"),
                    Box::new(move |cancel, cb| jobs::pgp_sign(&input, &output, &keyp, pass.as_deref(), true, cancel, cb)),
                    cx,
                );
            }
            ToolKind::Verify => {
                if file.is_empty() || key.is_empty() {
                    self.push_log(Level::Err, ts("app.err.verify_need"));
                    cx.notify();
                    return;
                }
                let input = PathBuf::from(&file);
                let pubs = files::split_paths(&key);
                let sig_path = if sig.is_empty() {
                    let a = files::with_suffix(&input, ".sig.asc");
                    if a.is_file() {
                        a
                    } else {
                        let b = files::with_suffix(&input, ".sig");
                        if b.is_file() {
                            b
                        } else {
                            a
                        }
                    }
                } else {
                    PathBuf::from(&sig)
                };
                self.set_modal(None);
                self.start_single(
                    ts("app.tool.verify"),
                    Box::new(move |cancel, _cb| {
                        let mut last: Option<AppError> = None;
                        for k in &pubs {
                            if cancel.is_cancelled() {
                                return Err(AppError::new(Code::Cancel, ts("job.err.canceled")));
                            }
                            match jobs::pgp_verify(&input, &sig_path, k) {
                                Ok(m) => return Ok(t("app.verify.pub_file_suffix", &[("m", &m), ("path", &k.display().to_string())])),
                                Err(e) => last = Some(e),
                            }
                        }
                        Err(last.unwrap_or_else(|| AppError::new(Code::Trust, ts("app.err.verify_no_key"))))
                    }),
                    cx,
                );
            }
            ToolKind::Check => {
                if file.is_empty() {
                    self.push_log(Level::Err, ts("app.err.check_file_empty"));
                    cx.notify();
                    return;
                }
                let input = PathBuf::from(&file);
                self.set_modal(None);
                self.start_single(
                    ts("app.tool.check"),
                    Box::new(move |cancel, cb| jobs::container_check(&input, pass.as_deref(), cancel, cb)),
                    cx,
                );
            }
            ToolKind::Inspect => {
                if file.is_empty() {
                    self.push_log(Level::Err, ts("app.err.check_file_empty"));
                    cx.notify();
                    return;
                }
                let input = PathBuf::from(&file);
                let (title, text) = match jobs::container_inspect(&input) {
                    Ok(m) => {
                        self.push_log(Level::Ok, t("app.task.inspect", &[("path", m.lines().next().unwrap_or(""))]));
                        (ts("app.tool.inspect").to_string(), m)
                    }
                    Err(e) => {
                        let msg = t("app.err.inspect_fail", &[("e", &e.to_string())]);
                        self.push_log(Level::Err, msg.clone());
                        (ts("app.tool.inspect").to_string(), msg)
                    }
                };
                self.set_modal(None);
                self.show_result(title, text, cx);
            }
        }
    }

    // -----------------------------------------------------------------------
    // 密钥库
    // -----------------------------------------------------------------------

    pub(crate) fn lock_remaining(&self) -> Option<u64> {
        let v = self.vault.as_ref()?;
        if v.is_locked() {
            return None;
        }
        let secs = v.auto_lock_secs();
        if secs == 0 {
            return None;
        }
        Some(secs.saturating_sub(now_unix().saturating_sub(v.last_activity())))
    }

    fn need_vault(&mut self) -> Result<&mut Vault, AppError> {
        match self.vault.as_mut() {
            Some(v) if !v.is_locked() => Ok(v),
            Some(_) => Err(AppError::new(Code::Locked, ts("app.err.vault_locked"))),
            None => Err(AppError::new(Code::Usage, ts("app.err.vault_absent"))),
        }
    }

    pub(crate) fn vault_unlock_or_create(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let pass = self.vault_pass.read(cx).value();
        let path = self.vault_path.clone();
        match self.vault_unlock_inner(&pass, &path) {
            Ok(m) => {
                let via = if self.use_os_kek { "os-kek" } else { "passphrase" };
                self.vault_error = None;
                self.vault_fail_seq = 0;
                self.push_log(Level::Ok, m);
                self.audit("vault.unlock", serde_json::json!({ "via": via }));
            }
            Err(e) => {
                // 解锁失败就地提示（解锁行下方）+ 主口令框一次性轻闪（整改项 D / E）
                let inline = if e.code == Code::Auth { ts("app.err.vault_bad_pass").to_string() } else { e.msg.clone() };
                self.vault_error = Some(inline);
                self.vault_fail_seq += 1;
                self.push_log(Level::Err, t("app.err.unlock_fail", &[("e", &e.to_string())]));
            }
        }
        cx.notify();
    }

    fn vault_unlock_inner(&mut self, pass: &str, path: &PathBuf) -> Result<String, AppError> {
        if let Some(v) = self.vault.as_mut() {
            if !v.is_locked() {
                return Ok(ts("app.err.vault_already_unlocked").to_string());
            }
            if self.use_os_kek {
                let raw = lfem_platform::keystore_load(KEK_NAME)?
                    .ok_or_else(|| AppError::new(Code::Auth, ts("app.err.no_os_kek")))?;
                let kek: [u8; 32] = raw
                    .as_slice()
                    .try_into()
                    .map_err(|_| AppError::new(Code::Format, ts("app.err.kek_len")))?;
                v.unlock_with_kek(&kek)?;
                v.touch(now_unix());
                return Ok(t("app.log.os_kek_unlocked", &[("id", v.vault_id()), ("secs", &v.auto_lock_secs().to_string())]));
            }
            if pass.is_empty() {
                return Err(AppError::new(Code::Usage, ts("app.err.vault_pass_empty")));
            }
            v.unlock_with_passphrase(pass.as_bytes())?;
            v.touch(now_unix());
            return Ok(t("app.log.vault_unlocked", &[("id", v.vault_id()), ("secs", &v.auto_lock_secs().to_string())]));
        }
        if path.exists() {
            let mut v = Vault::load(path).map_err(|e| AppError::new(e.code, t("app.err.vault_load", &[("e", &e.msg)])))?;
            v.unlock_with_passphrase(pass.as_bytes())?;
            v.touch(now_unix());
            let msg = t("app.log.vault_unlocked", &[("id", v.vault_id()), ("secs", &v.auto_lock_secs().to_string())]);
            self.vault = Some(v);
            return Ok(msg);
        }
        if pass.is_empty() {
            return Err(AppError::new(Code::Usage, ts("app.err.vault_create_pass")));
        }
        lfem_platform::paths::ensure_config_dir()?;
        let kdf = KdfSpec::profile("default")?;
        let mut v = Vault::create(pass.as_bytes(), kdf)?;
        v.save(path)?;
        let msg = t("app.log.vault_created", &[("path", &path.display().to_string()), ("id", v.vault_id()), ("secs", &v.auto_lock_secs().to_string())]);
        self.vault = Some(v);
        Ok(msg)
    }

    pub(crate) fn vault_lock(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.vault_error = None;
        self.vault_fail_seq = 0;
        let locked = self.vault.as_mut().map(|v| v.lock()).unwrap_or(false);
        if locked {
            self.push_log(Level::Ok, ts("app.log.vault_locked_manual"));
            self.audit("vault.lock", serde_json::json!({ "reason": "manual" }));
        } else {
            self.push_log(Level::Info, ts("app.log.vault_already_locked"));
        }
        cx.notify();
    }

    pub(crate) fn vault_reload(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.vault_error = None;
        self.vault_fail_seq = 0;
        match Vault::load(&self.vault_path) {
            Ok(v) => {
                self.push_log(Level::Info, t("app.log.vault_reloaded", &[("id", &self.vault_path.display().to_string())]));
                self.vault = Some(v);
                self.vault_sel = None;
            }
            Err(e) => self.push_log(Level::Err, t("app.err.vault_reload", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_add_key(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let name = self.text(&self.key_name, cx);
        let name = if name.is_empty() { t("app.vault.default_key_name", &[("n", &(now_unix() % 100_000).to_string())]) } else { name };
        let r: Result<String, AppError> = (|| {
            let v = self.need_vault()?;
            let id = v.add_key(&name, "symmetric", &random_symmetric_material())?;
            v.save_default()?;
            Ok(id)
        })();
        match r {
            Ok(id) => {
                // 新增后清空名称框并选中新条目，避免连续新增时名称被拼接
                let e = self.key_name.clone();
                e.update(cx, |i, cx| i.set_value("", w, cx));
                self.push_log(Level::Ok, t("app.log.key_added", &[("id", &id), ("name", &name)]));
                self.audit("vault.key.add", serde_json::json!({ "key_id": id, "name": name, "kind": "symmetric" }));
                self.vault_sel = Some(id);
            }
            Err(e) => self.push_log(Level::Err, t("app.err.key_add", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_rotate(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.vault_sel.clone() else {
            self.push_log(Level::Warn, ts("app.err.rotate_none"));
            cx.notify();
            return;
        };
        let r: Result<String, AppError> = (|| {
            let v = self.need_vault()?;
            let new_id = v.rotate_key(&old, &random_symmetric_material())?;
            v.save_default()?;
            Ok(new_id)
        })();
        match r {
            Ok(new_id) => {
                self.push_log(Level::Ok, t("app.log.key_rotated", &[("old", &old), ("new", &new_id)]));
                self.audit("vault.key.rotate", serde_json::json!({ "old_id": old, "new_id": new_id }));
                self.vault_sel = Some(new_id);
            }
            Err(e) => self.push_log(Level::Err, t("app.err.rotate_fail", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_revoke(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.vault_sel.clone() else {
            self.push_log(Level::Warn, ts("app.err.revoke_none"));
            cx.notify();
            return;
        };
        // §7-4：吊销密钥不可逆，确认文案带具体 key id 与后果；关闭后回密钥库
        let back = self.modal.take().map(Box::new);
        self.open_modal(Modal::Confirm(ConfirmModal { kind: ConfirmKind::RevokeKey { id }, back }), w, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn do_vault_revoke(&mut self, id: String, cx: &mut Context<Self>) {
        let r: Result<String, AppError> = (|| {
            let v = self.need_vault()?;
            v.revoke_key(&id, Some(ts("app.vault.revoke_reason")))?;
            v.save_default()?;
            Ok(t("app.log.key_revoked", &[("id", &id)]))
        })();
        match r {
            Ok(m) => {
                self.push_log(Level::Ok, m);
                self.audit("vault.key.revoke", serde_json::json!({ "key_id": id }));
            }
            Err(e) => self.push_log(Level::Err, t("app.err.revoke_fail", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_export(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.vault_sel.clone() else {
            self.push_log(Level::Warn, ts("app.err.select_none"));
            cx.notify();
            return;
        };
        let r: Result<String, AppError> = (|| {
            let v = self.need_vault()?;
            let m = v.get_key_material(&id)?;
            Ok(t("app.export.material_text", &[("id", &id), ("material", &serde_json::to_string(&m).unwrap_or_default())]))
        })();
        match r {
            Ok(m) => {
                self.push_log(Level::Warn, t("app.log.material_exported", &[("id", &id)]));
                self.set_modal(None);
                self.show_result(t("app.result.material_title", &[("id", &id)]), m, cx);
            }
            Err(e) => self.push_log(Level::Err, t("app.err.export_fail", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_add_os_kek(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let r: Result<String, AppError> = (|| {
            let v = self.need_vault()?;
            let kek = lfem_platform::keystore_kek(KEK_NAME)?;
            let wid = v.add_kek_wrap("windows-credential-manager", &kek)?;
            v.save_default()?;
            Ok(t("app.log.kek_added", &[("wid", &wid), ("kek_name", KEK_NAME)]))
        })();
        match r {
            Ok(m) => {
                self.push_log(Level::Ok, m);
                self.audit("vault.wrap.add", serde_json::json!({ "label": "windows-credential-manager" }));
            }
            Err(e) => self.push_log(Level::Err, t("app.err.kek_add", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_cycle_autolock(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let r: Result<String, AppError> = (|| {
            let v = self.need_vault()?;
            let cur = v.auto_lock_secs();
            let next = AUTOLOCK_STEPS.iter().position(|s| *s == cur).map(|i| AUTOLOCK_STEPS[(i + 1) % AUTOLOCK_STEPS.len()]).unwrap_or(900);
            v.set_auto_lock_secs(next);
            v.save_default()?;
            Ok(t("app.log.autolock_set", &[("desc", &if next == 0 { ts("ui.vault.auto_off").to_string() } else { t("ui.vault.auto_secs", &[("s", &next.to_string())]) })]))
        })();
        let secs_now = self.vault.as_ref().map(|v| v.auto_lock_secs()).unwrap_or(0);
        match r {
            Ok(m) => {
                self.push_log(Level::Ok, m);
                self.audit("vault.autolock", serde_json::json!({ "secs": secs_now }));
            }
            Err(e) => self.push_log(Level::Err, t("app.err.autolock_set", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    pub(crate) fn vault_anchor(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let r: Result<String, AppError> = (|| {
            let ap = lfem_platform::paths::audit_path();
            let log = AuditLog::open(&ap)?;
            let an = log.anchor();
            let v = self.need_vault()?;
            v.set_audit_anchor(an.clone());
            v.save_default()?;
            Ok(t("app.log.anchor_written", &[("n", &an.entries.to_string()), ("head", &an.head_hash)]))
        })();
        match r {
            Ok(m) => self.push_log(Level::Ok, m),
            Err(e) => self.push_log(Level::Err, t("app.err.anchor_fail", &[("e", &e.to_string())])),
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 硬件密钥（WebAuthn）：注册 / 解锁 / 移除
    // -----------------------------------------------------------------------

    fn ws_record_fail(&mut self, msg: String, audit_event: &str, details: serde_json::Value) {
        self.wa_msg = Some((false, msg.clone()));
        self.push_log(Level::Err, msg);
        self.audit(audit_event, details);
    }

    /// 启动 WebAuthn 工作线程（同一时刻只允许一个）。
    /// `owner`：系统弹窗的父窗口句柄（点击回调发生在主线程时用 `GetActiveWindow()` 取主窗口）。
    fn start_ws(&mut self, job: ws::WsJob, busy: &'static str, cx: &mut Context<Self>) -> bool {
        if self.ws_rx.is_some() {
            self.push_log(Level::Warn, ts("app.err.wa_busy"));
            cx.notify();
            return false;
        }
        if self.wa_status.api_version == 0 {
            self.wa_status = lfem_platform::webauthn::webauthn_status();
        }
        let owner = dialog::active_owner();
        let (tx, rx) = mpsc::channel();
        self.ws_rx = Some(rx);
        self.wa_busy = Some(busy);
        self.wa_msg = None;
        let locale = crate::i18n::locale();
        let spawned = std::thread::Builder::new().name("lfem-webauthn".to_string()).spawn(move || {
            crate::i18n::set_locale(locale);
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ws::run_job(owner, job)));
            match out {
                Ok(o) => {
                    let _ = tx.send(o);
                }
                Err(_) => {
                    // 线程 panic：由 main.rs 的 panic hook 记到 %TEMP%\lfem-desktop-panic.log；
                    // 这里通过断开连接让 on_tick 报「工作线程异常退出」
                    drop(tx);
                }
            }
        });
        if let Err(e) = spawned {
            self.ws_rx = None;
            self.wa_busy = None;
            let m = t("app.err.wa_thread_spawn", &[("e", &e.to_string())]);
            self.wa_msg = Some((false, m.clone()));
            self.push_log(Level::Err, m);
        }
        cx.notify();
        true
    }

    /// 「注册硬件密钥…」：需先解锁 Vault（要往 vault.json 追加封套）。
    /// 已注册过时可重复执行：重新注册会替换旧凭证与旧 `webauthn-prf` 封套（先确保新凭证能派生 PRF）。
    pub(crate) fn vault_webauthn_register(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        // 前置检查：API 版本 / Vault 状态（避免白弹一次系统窗口）
        let st = lfem_platform::webauthn::webauthn_status();
        self.wa_status = st.clone();
        if lfem_platform::webauthn::check_api_for_register(st.api_version).is_err() {
            let (line, _) = ws::status_line(&st);
            self.wa_msg = Some((false, line.clone()));
            self.push_log(Level::Err, line);
            cx.notify();
            return;
        }
        if !matches!(&self.vault, Some(v) if !v.is_locked()) {
            let m = ts("app.err.wa_need_unlock");
            self.wa_msg = Some((false, m.to_string()));
            self.push_log(Level::Warn, m);
            cx.notify();
            return;
        }
        if !st.platform_uv_available {
            // 不直接拒绝：外接 FIDO2 安全密钥也可能可用；但把提示写进日志，实测失败时用户能看懂原因
            self.push_log(
                Level::Warn,
                t("app.wa.no_platform", &[("api", &st.api_version.to_string())]),
            );
        }
        let ch = lfem_core::util::random_bytes(32);
        let uid = lfem_core::util::random_bytes(16);
        if self.start_ws(ws::WsJob::Register { challenge: ch, user_id: uid }, ts("app.wa.busy_register"), cx) {
            self.push_log(
                Level::Info,
                t("app.wa.wait_register", &[("rp", ws::RP_ID), ("salt", ws::PRF_SALT_LABEL)]),
            );
        }
    }

    /// 「用硬件密钥解锁」：已注册过凭证且至少有一个 `webauthn-prf` 封套
    pub(crate) fn vault_webauthn_unlock(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(rec) = self.wa_cred.clone() else {
            let m = ts("app.err.wa_none").to_string();
            self.wa_msg = Some((false, m.clone()));
            self.push_log(Level::Warn, m);
            cx.notify();
            return;
        };
        // Vault 还没加载/已锁定都没关系：断言通过后再 load + unlock_with_kek_wrap
        if self.vault.as_ref().map(|v| v.is_locked()).unwrap_or(true) && self.vault.is_none() {
            self.vault = Vault::load(&self.vault_path).ok();
        }
        let has_wrap = self.vault.as_ref().map(|v| ws::find_prf_wrap(v).is_some()).unwrap_or(false);
        if self.vault.is_some() && !has_wrap {
            let m = t("app.err.wa_no_wrap", &[("label", ws::WRAP_LABEL)]);
            self.wa_msg = Some((false, m.clone()));
            self.push_log(Level::Warn, m);
            cx.notify();
            return;
        }
        let ch = lfem_core::util::random_bytes(32);
        if self.start_ws(ws::WsJob::Assert { challenge: ch, credential_id: rec.credential_id.clone() }, ts("app.wa.busy_unlock"), cx) {
            self.push_log(
                Level::Info,
                t("app.wa.wait_unlock", &[("fp", &rec.fingerprint())]),
            );
        }
    }

    /// 「移除硬件密钥」：删除 `webauthn-prf` 封套与 `webauthn.json`（不动口令 / OS KEK 封套）
    pub(crate) fn vault_webauthn_remove(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let cred_before = self.wa_cred.clone();
        let r: Result<String, AppError> = (|| {
            // 需要已解锁（remove_wrap/save 是解锁态操作）
            let v = self.need_vault()?;
            let labels: Vec<String> = v
                .wraps()
                .into_iter()
                .filter(|w| w.label.as_deref() == Some(ws::WRAP_LABEL))
                .map(|w| w.id)
                .collect();
            if labels.is_empty() && cred_before.is_none() {
                return Err(AppError::new(Code::Usage, ts("app.err.wa_none_registered")));
            }
            let mut removed = Vec::new();
            for id in &labels {
                match v.remove_wrap(id) {
                    Ok(()) => removed.push(id.clone()),
                    Err(e) => {
                        // 最后一个封套不允许移除：直接把原因抛给用户
                        return Err(AppError::new(e.code, t("app.err.wa_wrap_remove", &[("id", id), ("e", &e.msg)])));
                    }
                }
            }
            if !removed.is_empty() {
                v.save_default()?;
            }
            ws::delete_record()?;
            if let Some(rec) = &cred_before {
                // 尽力通知系统删除平台凭证；失败不阻断（凭证记录已删，之后断言不会再选它）
                let _ = lfem_platform::webauthn::webauthn_delete_platform_credential(&rec.credential_id);
            }
            Ok(if removed.is_empty() {
                ts("app.log.wa_removed_no_wrap").to_string()
            } else {
                t("app.log.wa_removed", &[("ids", &removed.join(ts("app.word.list_sep")))])
            })
        })();
        match r {
            Ok(m) => {
                self.wa_cred = None;
                self.wa_msg = Some((true, m.clone()));
                self.push_log(Level::Ok, m);
                self.audit("vault.webauthn.remove", serde_json::json!({ "label": ws::WRAP_LABEL }));
            }
            Err(e) => self.ws_record_fail(t("app.err.wa_remove", &[("e", &e.to_string())]), "vault.webauthn.remove.fail", serde_json::json!({ "error": e.to_string() })),
        }
        cx.notify();
    }

    /// 收 WebAuthn 工作线程结果：校验 + 落地 + 审计
    fn apply_ws(&mut self, out: ws::WsOutcome, cx: &mut Context<Self>) {
        self.wa_busy = None;
        match out {
            ws::WsOutcome::Register { challenge, out } => {
                let out = match out {
                    Ok(o) => o,
                    Err(e) => {
                        let m = t("app.err.wa_register", &[("e", &e.to_string())]);
                        self.ws_record_fail(m, "vault.webauthn.register.fail", serde_json::json!({ "error": e.to_string() }));
                        cx.notify();
                        return;
                    }
                };
                let now = now_unix();
                let r: Result<(ws::CredRecord, String, bool, usize), AppError> = (|| {
                    let v = self.need_vault()?;
                    let (rec, wrap_id, replaced, prf_len) = ws::finish_register(v, &out, &challenge, now)?;
                    // 先保存凭证记录（若 vault 保存失败，记录也在但封套没落盘 → 解锁会提示封套不存在，可重试注册）
                    ws::save_record(&rec)?;
                    v.save_default()?;
                    Ok((rec, wrap_id, replaced, prf_len))
                })();
                match r {
                    Ok((rec, wrap_id, replaced, prf_len)) => {
                        let fp = rec.fingerprint();
                        self.wa_cred = Some(rec.clone());
                        let m = t("app.wa.registered", &[
                            ("fp", &fp),
                            ("api", &out.api_version.to_string()),
                            ("prf_len", &prf_len.to_string()),
                            ("label", ws::WRAP_LABEL),
                            ("wid", &wrap_id),
                            ("replaced", if replaced { ts("app.wa.replaced_wrap_suffix") } else { "" }),
                        ]);
                        self.wa_msg = Some((true, m.clone()));
                        self.push_log(Level::Ok, m);
                        self.audit(
                            "vault.wrap.add",
                            serde_json::json!({ "label": ws::WRAP_LABEL, "via": "webauthn-prf", "replaced": replaced, "credential": fp }),
                        );
                        self.audit(
                            "vault.webauthn.register",
                            serde_json::json!({
                                "credential": fp, "rp_id": ws::RP_ID, "api_version": out.api_version,
                                "prf_enabled": out.prf_enabled, "prf_output_len": prf_len,
                                "aaguid": rec.aaguid.map(|a| a.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                                "used_transport": out.used_transport,
                            }),
                        );
                    }
                    Err(e) => {
                        self.ws_record_fail(
                            t("app.err.wa_result_persist", &[("e", &e.to_string())]),
                            "vault.webauthn.register.fail",
                            serde_json::json!({ "error": e.to_string(), "api_version": out.api_version }),
                        );
                    }
                }
            }
            ws::WsOutcome::Assert { challenge, out } => {
                let Some(rec) = self.wa_cred.clone() else {
                    self.ws_record_fail(ts("app.err.wa_no_record").to_string(), "vault.unlock.fail", serde_json::json!({ "via": "webauthn-prf", "error": "no-record" }));
                    cx.notify();
                    return;
                };
                let out = match out {
                    Ok(o) => o,
                    Err(e) => {
                        let m = t("app.err.wa_verify", &[("e", &e.to_string())]);
                        self.ws_record_fail(m, "vault.unlock.fail", serde_json::json!({ "via": "webauthn-prf", "error": e.to_string() }));
                        cx.notify();
                        return;
                    }
                };
                let vr = match ws::verify_assertion_with_record(&rec, &out, &challenge) {
                    Ok(v) => v,
                    Err(e) => {
                        self.ws_record_fail(
                            t("app.err.wa_assertion", &[("e", &e.to_string())]),
                            "vault.unlock.fail",
                            serde_json::json!({ "via": "webauthn-prf", "error": e.to_string() }),
                        );
                        cx.notify();
                        return;
                    }
                };
                let Some(prf) = vr.prf_first else {
                    let m = ts("app.err.wa_no_prf").to_string();
                    self.ws_record_fail(m, "vault.unlock.fail", serde_json::json!({ "via": "webauthn-prf", "error": "no-prf-output" }));
                    cx.notify();
                    return;
                };
                let r: Result<String, AppError> = (|| {
                    let kek = lfem_core::webauthn::derive_kek_from_prf(&prf)?;
                    // 保证 Vault 已从磁盘加载
                    if self.vault.is_none() {
                        self.vault = Some(Vault::load(&self.vault_path).map_err(|e| AppError::new(e.code, t("app.err.vault_load", &[("e", &e.msg)])))?);
                    }
                    let v = self.vault.as_mut().ok_or_else(|| AppError::new(Code::Internal, ts("app.err.vault_state_bad")))?;
                    let wrap_id = ws::find_prf_wrap(v).ok_or_else(|| AppError::new(Code::Usage, t("app.err.wa_no_wrap_short", &[("label", ws::WRAP_LABEL)])))?;
                    v.unlock_with_kek_wrap(&wrap_id, &kek)?;
                    v.touch(now_unix());
                    // 更新签名计数器并保存凭证记录（先验签通过、解锁成功，再落盘）
                    let mut new_rec = rec.clone();
                    new_rec.sign_count = vr.new_sign_count;
                    new_rec.updated = now_unix();
                    ws::save_record(&new_rec)?;
                    self.wa_cred = Some(new_rec);
                    Ok(t("app.log.wa_unlocked", &[
                        ("id", v.vault_id()),
                        ("wid", &wrap_id),
                        ("len", &prf.len().to_string()),
                        ("count", &vr.new_sign_count.to_string()),
                        ("secs", &v.auto_lock_secs().to_string()),
                    ]))
                })();
                match r {
                    Ok(m) => {
                        self.wa_msg = Some((true, m.clone()));
                        self.push_log(Level::Ok, m);
                        let fp = self.wa_cred.as_ref().map(|r| r.fingerprint()).unwrap_or_default();
                        self.audit(
                            "vault.unlock",
                            serde_json::json!({ "via": "webauthn-prf", "credential": fp, "sign_count": vr.new_sign_count, "transport": vr.used_transport }),
                        );
                    }
                    Err(e) => {
                        self.ws_record_fail(
                            t("app.err.wa_unlock", &[("e", &e.to_string())]),
                            "vault.unlock.fail",
                            serde_json::json!({ "via": "webauthn-prf", "error": e.to_string() }),
                        );
                    }
                }
            }
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 审计
    // -----------------------------------------------------------------------

    pub(crate) fn do_audit_refresh(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.refresh_audit();
        self.push_log(Level::Info, t("app.log.audit_refreshed", &[("n", &self.audit_entries.len().to_string())]));
        cx.notify();
    }

    pub(crate) fn do_audit_verify(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let title = ts("app.task.audit_verify").to_string();
        match jobs::audit_verify(&lfem_platform::paths::audit_path()) {
            Ok(m) => {
                self.push_log(Level::Ok, m.clone());
                // 审计已是主面板常驻视图：校验结果就地落在底部结果抽屉，不关任何层
                self.show_result(title, format!("✔ {m}"), cx);
            }
            Err(e) => {
                let msg = t("app.err.verify_fail", &[("e", &e.to_string())]);
                self.push_log(Level::Err, msg.clone());
                self.show_result(title, format!("✘ {msg}"), cx);
            }
        }
        cx.notify();
    }
}

/// 文件行右键菜单：按状态给出作用于当前文件的命令；与行内链接共用同一批 `LfemApp` 方法。
pub(crate) fn file_menu_rows(it: &FileItem) -> Vec<FileMenuRow> {
    use FileMenuRow::*;
    let mut out = Vec::new();
    match it.status {
        ItemStatus::Running => out.push(Item(ts("ui.common.cancel"), LfemApp::fm_cancel)),
        ItemStatus::Failed | ItemStatus::Canceled => out.push(Item(ts("ui.file.retry"), LfemApp::fm_retry)),
        ItemStatus::Done => {
            if it.result_text.is_some() {
                out.push(Item(ts("ui.file.view"), LfemApp::fm_view));
                out.push(Item(ts("ui.file.copy"), LfemApp::fm_copy));
            }
            out.push(Item(ts("ui.file.reveal"), LfemApp::fm_reveal));
        }
        ItemStatus::Pending => {}
    }
    if !out.is_empty() {
        out.push(Sep);
    }
    out.push(Item(ts("ui.file.reveal_source"), LfemApp::fm_reveal_source));
    if it.status != ItemStatus::Running {
        out.push(Item(ts("ui.file.remove"), LfemApp::fm_remove));
    }
    out
}

impl LfemApp {
    fn fm_cancel(&mut self, _id: u64, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        self.cancel_running(e, w, cx);
    }
    fn fm_retry(&mut self, id: u64, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        self.retry_item(id, cx);
    }
    fn fm_view(&mut self, id: u64, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        self.view_result(id, w, cx);
    }
    fn fm_copy(&mut self, id: u64, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        self.copy_result(id, cx);
    }
    fn fm_reveal(&mut self, id: u64, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        self.reveal_item(id, cx);
    }
    fn fm_reveal_source(&mut self, id: u64, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        if let Some(it) = self.files.iter().find(|f| f.id == id) {
            let target = it.path.clone();
            match files::reveal(&target) {
                Ok(m) => self.push_log(Level::Info, m),
                Err(e) => self.push_log(Level::Err, e),
            }
        }
        cx.notify();
    }
    fn fm_remove(&mut self, id: u64, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_menu(w, cx);
        self.remove_item(id, cx);
    }
}

pub(crate) fn menu_rows(id: MenuId) -> Vec<MenuRow> {
    use MenuRow::*;
    match id {
        MenuId::File => vec![
            Item(ts("app.menu.add_files"), "Ctrl+O", LfemApp::m_add_files),
            Item(ts("app.menu.remove_done"), "", LfemApp::m_remove_done),
            Item(ts("app.menu.clear_files"), "", LfemApp::m_clear_files),
            Sep,
            Item(ts("app.menu.quit"), "", LfemApp::m_quit),
        ],
        MenuId::Key => vec![
            Item(ts("app.menu.keygen"), "", LfemApp::m_keygen),
            Item(ts("app.menu.key_inspect"), "", LfemApp::m_key_inspect),
            Sep,
            Item(ts("app.menu.vault"), "", LfemApp::m_vault),
            Item(ts("app.menu.audit"), "", LfemApp::m_audit),
        ],
        MenuId::Tools => vec![
            Item(ts("app.menu.tab_enc"), "", LfemApp::m_tab_enc),
            Item(ts("app.menu.tab_dec"), "", LfemApp::m_tab_dec),
            Sep,
            Item(ts("app.menu.settings"), "", LfemApp::m_settings),
            Sep,
            Item(ts("app.menu.tool_sign"), "", LfemApp::m_tool_sign),
            Item(ts("app.menu.tool_verify"), "", LfemApp::m_tool_verify),
            Item(ts("app.menu.tool_hash"), "", LfemApp::m_tool_hash),
            Item(ts("app.menu.tool_merkle"), "", LfemApp::m_tool_merkle),
            Item(ts("app.menu.tool_check"), "", LfemApp::m_tool_check),
            Item(ts("app.menu.tool_inspect"), "", LfemApp::m_tool_inspect),
        ],
        MenuId::View => vec![
            Item(ts("app.menu.log"), "", LfemApp::m_log),
            Item(ts("app.menu.export_log"), "", LfemApp::m_export_log),
            Item(ts("app.menu.clear_log"), "", LfemApp::m_clear_log),
        ],
        MenuId::Help => vec![
            Item(ts("app.menu.terms"), "", LfemApp::m_help),
            Item(ts("app.menu.guide"), "", LfemApp::m_guide),
            Sep,
            Item(ts("app.menu.about"), "", LfemApp::m_about),
        ],
    }
}

impl Render for LfemApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 引导浮层显示时给根节点挂 `Guide` key context：← / → 才会命中 keymap 里的引导动作
        // （没有 context 时 `Some("Guide")` 的绑定永远不匹配，只剩全局 Enter）。
        let mut root = div().id("app-root");
        if self.guide.is_some() {
            root = root.key_context("Guide");
        }
        let root = root
            .track_focus(&self.root_focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(bg()))
            .text_color(rgb(text()))
            .font_family(UI_FONT)
            .text_size(px(fs_sm()))
            .on_action(cx.listener(Self::on_open_picker_action))
            .on_action(cx.listener(Self::on_open_file_menu))
            .on_action(cx.listener(Self::on_escape))
            .on_action(cx.listener(Self::on_tab_next))
            .on_action(cx.listener(Self::on_tab_prev))
            .on_action(cx.listener(Self::on_guide_next))
            .on_action(cx.listener(Self::on_guide_prev))
            .on_drop(cx.listener(Self::on_file_drop))
            // 拖放悬停反馈（§3.1）：拖拽移动监听挂在队列区容器（views.rs file-pane），
            // 其 bounds 判定有效落点；根节点只负责离开窗口未落下时撤高亮。
            .on_file_drop_exit(cx.listener(Self::on_file_drag_exit))
            .on_click(cx.listener(Self::on_root_click));
        // 窗口拖拽只认顶栏（品牌块 + 顶栏中部空白热区）= 标题栏语义：
        // 不再铺覆盖整窗的 Drag 命中盒（它位于最底层且属非客户区，会吞掉主界面空白处的点击，
        // 导致「点菜单外部收起」与「点空白处操作」全部失效，且任意位置按住左键都在拖动窗口）。
        // 两栏骨架：顶栏 → [左侧窄侧栏 | 主内容面板] → 状态栏。
        // 主内容面板按侧栏选中态分派：加解密工作区（header / params / file_pane）
        // 或密钥库 / 审计 / 日志常驻视图（page_*，不再用弹窗）；结果抽屉在所有视图就地展现。
        let main = div().flex().flex_col().flex_1().min_w(px(0.)).min_h_0();
        let main = match self.nav {
            Nav::Work => main
                .child(crate::views::render_header(self, cx))
                .child(crate::views::render_params(self, cx))
                .child(crate::views::render_file_pane(self, cx)),
            Nav::Vault => main.child(crate::views::page_vault(self, cx)),
            Nav::Audit => main.child(crate::views::page_audit(self, cx)),
            Nav::Log => main.child(crate::views::page_log(self, cx)),
        };
        let main = if let Some(d) = crate::views::render_drawer(self, cx) {
            main.child(d)
        } else {
            main
        };
        let body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(crate::views::render_sidebar(self, cx))
            .child(main);
        let mut root = root
            .child(crate::views::render_topbar(self, window, cx))
            .child(body)
            .child(crate::views::render_statusbar(self, cx));
        // 菜单打开时铺一层透明遮罩（顶栏以下整窗、不穿透）：点菜单面板以外的任何位置都先收起菜单，
        // 不再依赖根节点 `on_click`（控件 `occlude()` 会挡住根命中，空白处又被拖拽热区吞掉）。
        // 遮罩画在菜单面板之前 → 面板仍在最上层；顶栏本身不被遮，菜单触发器 / 窗口按钮照常可点。
        if self.modal.is_none()
            && self.help.is_none()
            && self.guide.is_none()
            && (self.open_menu.is_some() || self.file_menu.is_some())
        {
            root = root.child(crate::views::render_menu_backdrop(cx));
        }
        if let Some(m) = crate::views::render_open_menu(self, cx) {
            root = root.child(m);
        }
        if let Some(m) = crate::views::render_open_context_menu(self, cx) {
            root = root.child(m);
        }
        if self.modal.is_some() || self.leaving_modal.is_some() {
            root = root.child(crate::views::render_modal(self, cx));
        }
        if let Some(h) = self.help {
            root = root.child(crate::views::render_help(self, h, cx));
        }
        if let Some(step) = self.guide {
            root = root.child(crate::views::render_guide(step, cx, &self.guide_focus));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_marker_seen_only_when_true() {
        assert!(guide_seen_in(r#"{"seen":true}"#));
        assert!(guide_seen_in(r#"{"seen":true,"version":1}"#));
        assert!(!guide_seen_in(r#"{"seen":false}"#));
        assert!(!guide_seen_in(r#"{"seen":"true"}"#));
        assert!(!guide_seen_in("{}"));
        assert!(!guide_seen_in(""));
        assert!(!guide_seen_in("not json"));
    }

    #[test]
    fn guide_marker_lives_next_to_vault_in_config_dir() {
        let marker = guide_marker_path();
        assert_eq!(marker.file_name().and_then(|s| s.to_str()), Some("onboarding.json"));
        assert_eq!(marker.parent(), Some(lfem_platform::paths::config_dir().as_path()));
    }

    #[test]
    fn appearance_parse_falls_back_to_defaults_on_garbage() {
        // 缺字段 / 损坏 / 越界都回退默认，不阻断启动
        let d = appearance_from_json("not json");
        assert_eq!((d.dark_mode, d.density_idx, d.scale_idx, d.reduce_motion), (0, 1, 1, false));
        let d = appearance_from_json("{}");
        assert_eq!((d.dark_mode, d.density_idx, d.scale_idx, d.reduce_motion), (0, 1, 1, false));
        // 越界值被拒绝（dark_mode 只允许 0/1，scale_idx 只允许 0..=3）
        let d = appearance_from_json(r#"{"dark_mode":9,"density_idx":7,"scale_idx":9,"reduce_motion":true}"#);
        assert_eq!((d.dark_mode, d.density_idx, d.scale_idx), (0, 1, 1));
        assert!(d.reduce_motion);
        // 合法值正常读回
        let d = appearance_from_json(r#"{"dark_mode":1,"density_idx":2,"scale_idx":3,"reduce_motion":true}"#);
        assert_eq!((d.dark_mode, d.density_idx, d.scale_idx), (1, 2, 3));
        assert!(d.reduce_motion);
    }

    #[test]
    fn appearance_language_defaults_to_system_and_rejects_unknown_tags() {
        // 缺字段 / 损坏 / 未知标签 → system；合法标签原样保留（detect 时再归一化）
        assert_eq!(appearance_from_json("{}").language, "system");
        assert_eq!(appearance_from_json("not json").language, "system");
        assert_eq!(appearance_from_json(r#"{"language":"fr-FR"}"#).language, "system");
        assert_eq!(appearance_from_json(r#"{"language":42}"#).language, "system");
        assert_eq!(appearance_from_json(r#"{"language":"  SYSTEM "}"#).language, "SYSTEM");
        assert_eq!(appearance_from_json(r#"{"language":"en-US"}"#).language, "en-US");
        assert_eq!(appearance_from_json(r#"{"language":"zh_CN.UTF-8"}"#).language, "zh_CN.UTF-8");
        // 三段下标 ↔ 设置值往返
        assert_eq!((lang_idx_of("system"), lang_idx_of("zh-CN"), lang_idx_of("en-US"), lang_idx_of("xx")), (0, 1, 2, 0));
        assert_eq!((lang_setting(0), lang_setting(1), lang_setting(2)), ("system", "zh-CN", "en-US"));
        assert_eq!(lfem_i18n::detect(Some(lang_setting(2))), lfem_i18n::Locale::EnUs);
    }

    #[test]
    fn appearance_file_lives_next_to_guide_marker() {
        let p = appearance_path();
        assert_eq!(p.file_name().and_then(|s| s.to_str()), Some("appearance.json"));
        assert_eq!(p.parent(), Some(lfem_platform::paths::config_dir().as_path()));
    }

    #[test]
    fn file_menu_anchor_clamps_inside_viewport() {
        assert_eq!(LfemApp::clamp_file_menu(300., 200., 1060., 760.), (300., 200.));
        assert_eq!(LfemApp::clamp_file_menu(-20., -30., 1060., 760.), (8., 8.));
        // 右下角留出菜单宽高与 8px 边距
        assert_eq!(LfemApp::clamp_file_menu(9999., 9999., 1060., 760.), (1060. - 196. - 8., 760. - 220. - 8.));
    }

    #[test]
    fn queue_undo_restores_clear_remove_and_done_in_order() {
        use crate::files::{FileItem, ItemStatus};
        let mut files = vec![
            FileItem::new(1, PathBuf::from("a.txt")),
            FileItem::new(2, PathBuf::from("b.txt")),
            FileItem::new(3, PathBuf::from("c.txt")),
        ];
        // 单个移除：按原下标插回
        let removed = files.remove(1);
        LfemApp::apply_queue_undo(&mut files, QueueUndo::Remove { at: 1, item: removed });
        assert_eq!(files.iter().map(|f| f.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        // 已完成项批量移除：按原下标插回，顺序不变
        files[0].status = ItemStatus::Done;
        files[2].status = ItemStatus::Done;
        let pairs = vec![(0, files.remove(0)), (1, files.remove(1))];
        LfemApp::apply_queue_undo(&mut files, QueueUndo::RemoveDone(pairs));
        assert_eq!(files.iter().map(|f| f.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        // 清空：整体还原
        let all = std::mem::take(&mut files);
        LfemApp::apply_queue_undo(&mut files, QueueUndo::Clear(all));
        assert_eq!(files.iter().map(|f| f.id).collect::<Vec<_>>(), vec![1, 2, 3]);
    }
}
