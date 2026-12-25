//! Windows 系统自带文件对话框（comdlg32 的 `GetOpenFileNameW` / `GetSaveFileNameW`，资源管理器同款界面）。
//!
//! **不能在界面线程的点击回调里同步弹出**：对话框自带模态消息循环，会在 GPUI 还持有 `App` 可变借用时
//! 重入消息泵，此时 120ms 心跳的 `update` 会因 `RefCell already borrowed` panic。
//! 因此这里把对话框放到独立工作线程（`lfem-dialog`）上弹：点击时在主线程取 `GetActiveWindow()` 作为
//! owner 交给工作线程，工作线程自己 `CoInitializeEx(STA)` + 模态循环，选完经 channel 把 `DialogOutcome`
//! 交回；`LfemApp::on_tick` 轮询 `dialog_rx` 收结果再回填字段 / 加入队列。
//! 不引入额外 crate，直接声明 Win32 FFI 与 `OPENFILENAMEW` 布局（x64 与 x86 下 `#[repr(C)]` 对齐一致）。

#![allow(dead_code)]

#![allow(non_snake_case)]

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use crate::app::Field;
use crate::i18n::ts;

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type LPARAM = isize;

const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
const OFN_HIDEREADONLY: u32 = 0x0000_0004;
const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
const OFN_ALLOWMULTISELECT: u32 = 0x0000_0200;
const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
const OFN_EXPLORER: u32 = 0x0008_0000;

const COINIT_APARTMENTTHREADED: u32 = 0x2;

/// 与 Win32 `OPENFILENAMEW` 逐字段对应（字段名保持 Win32 命名以便对照文档）。
#[repr(C)]
#[allow(dead_code)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: HINSTANCE,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: LPARAM,
    lpfn_hook: *mut c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
    fn GetSaveFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetActiveWindow() -> HWND;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
}

/// 对话框过滤器（Win32 双 NUL 结尾格式；这里省去末尾 NUL，由 `wide_filter` 补齐并再加一个 NUL）。
/// 描述部分按当前语言取 `dlg.filter_*` 词条，通配模式与语言无关；调用时即时拼接。
pub fn filter_all() -> String {
    format!("{}\0*.*", ts("dlg.filter_all"))
}
pub fn filter_pubkey() -> String {
    format!("{}\0*.asc;*.pem;*.pub;*.gpg\0{}", ts("dlg.filter_pubkey"), filter_all())
}
pub fn filter_privkey() -> String {
    format!("{}\0*.asc;*.pem;*.key;*.gpg\0{}", ts("dlg.filter_privkey"), filter_all())
}
pub fn filter_openpgp_key() -> String {
    format!("{}\0*.asc;*.pgp;*.gpg\0{}", ts("dlg.filter_pgp_key"), filter_all())
}
pub fn filter_lfem() -> String {
    format!("{}\0*.lfem\0{}", ts("dlg.filter_lfem"), filter_all())
}
pub fn filter_pem_pub() -> String {
    format!("{}\0*.pem;*.pub\0{}", ts("dlg.filter_pem_pub"), filter_all())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 过滤器：`描述\0通配\0…` → 末尾补一个 NUL 变成双 NUL 结尾。
fn wide_filter(f: &str) -> Vec<u16> {
    f.encode_utf16().chain(std::iter::once(0)).collect()
}

/// COM 初始化配对：返回是否需要配对调用 `CoUninitialize`（S_OK/S_FALSE 需要；RPC_E_CHANGED_MODE 不需要）。
fn com_enter() -> bool {
    let hr = unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED) };
    hr >= 0
}

fn com_leave(entered: bool) {
    if entered {
        unsafe { CoUninitialize() };
    }
}

/// 当前线程的活动窗口句柄（点击回调发生在主线程时即主窗口；作为 owner 交给对话框工作线程）
pub fn active_owner() -> isize {
    unsafe { GetActiveWindow() as isize }
}

fn base_ofn(owner: HWND, filter_w: &[u16], title_w: &[u16], file_buf: &mut [u16], flags: u32) -> OpenFileNameW {
    OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: owner,
        h_instance: null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: null(),
        lpstr_title: title_w.as_ptr(),
        flags,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: null(),
        l_cust_data: 0,
        lpfn_hook: null_mut(),
        lp_template_name: null(),
        pv_reserved: null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    }
}

/// 打开系统「打开文件」对话框，可多选；取消返回空。（`owner` 为所属顶层窗口，跨线程传入合法的 HWND 即可）
pub fn pick_files_for(owner: HWND, title: &str, filter: &str) -> Vec<PathBuf> {
    let entered = com_enter();
    let mut file_buf = vec![0u16; 32768];
    let fallback = filter_all();
    let f = if filter.is_empty() { fallback.as_str() } else { filter };
    let filter_w = wide_filter(f);
    let title_w = wide(title);
    let flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_ALLOWMULTISELECT | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
    let mut ofn = base_ofn(owner, &filter_w, &title_w, &mut file_buf, flags);
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    com_leave(entered);
    if ok == 0 {
        Vec::new()
    } else {
        parse_multiselect(&file_buf)
    }
}

/// 打开系统「另存为」对话框；取消返回 None。
pub fn save_file_for(owner: HWND, title: &str, filter: &str, default_name: &str, default_ext: &str) -> Option<PathBuf> {
    let entered = com_enter();
    let mut file_buf = vec![0u16; 4096];
    for (i, u) in default_name.encode_utf16().take(file_buf.len().saturating_sub(1)).enumerate() {
        file_buf[i] = u;
    }
    let fallback = filter_all();
    let f = if filter.is_empty() { fallback.as_str() } else { filter };
    let filter_w = wide_filter(f);
    let title_w = wide(title);
    let ext_w = wide(default_ext.trim_start_matches('.'));
    let flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
    let mut ofn = base_ofn(owner, &filter_w, &title_w, &mut file_buf, flags);
    ofn.lpstr_def_ext = ext_w.as_ptr();
    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    com_leave(entered);
    if ok == 0 {
        None
    } else {
        first_string(&file_buf).map(PathBuf::from)
    }
}

// ---------------------------------------------------------------------------
// 工作线程任务：点击回调只投递 `DialogJob`，结果以 `DialogOutcome` 回传
// ---------------------------------------------------------------------------

/// 交给 `lfem-dialog` 工作线程的对话框任务
pub enum DialogJob {
    /// 添加文件（可多选）→ 加入加密 / 解密队列
    AddFiles,
    /// 打开对话框选已有文件回填字段（可多选，调用方按需取首个）
    Pick { field: Field, title: &'static str, filter: String },
    /// 另存为对话框回填字段（公钥 / 私钥输出路径）
    Save { field: Field, title: &'static str, filter: String, name: String, ext: &'static str },
}

/// 对话框结束后的结果（在界面线程的 `on_tick` 里应用）
pub enum DialogOutcome {
    AddFiles(Vec<PathBuf>),
    Picked(Field, Vec<PathBuf>),
    Saved(Field, Option<PathBuf>),
    /// 线程 panic / 未能弹出
    Failed,
}

/// 工作线程入口：在独立线程里弹出原生对话框并阻塞到用户确认或取消。
pub fn run_job(owner: isize, job: DialogJob) -> DialogOutcome {
    let hwnd = owner as HWND;
    match job {
        DialogJob::AddFiles => DialogOutcome::AddFiles(pick_files_for(hwnd, ts("dlg.pick_add_files"), &filter_all())),
        DialogJob::Pick { field, title, filter } => DialogOutcome::Picked(field, pick_files_for(hwnd, title, &filter)),
        DialogJob::Save { field, title, filter, name, ext } => {
            DialogOutcome::Saved(field, save_file_for(hwnd, title, &filter, &name, ext))
        }
    }
}

fn first_string(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    if end == 0 {
        return None;
    }
    Some(OsString::from_wide(&buf[..end]).to_string_lossy().into_owned())
}

/// 解析 `GetOpenFileNameW` 多选结果缓冲：
/// - 单个 NUL 结尾字符串 → 用户只选了一个文件（完整路径）
/// - `目录\0文件1\0文件2\0\0` → 目录 + 各文件名
pub fn parse_multiselect(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts: Vec<&[u16]> = Vec::new();
    let mut start = 0usize;
    for (i, &u) in buf.iter().enumerate() {
        if u == 0 {
            if i == start {
                break; // 空字符串 = 列表结束
            }
            parts.push(&buf[start..i]);
            start = i + 1;
        }
    }
    let to_path = |w: &[u16]| PathBuf::from(OsString::from_wide(w));
    if parts.is_empty() {
        return Vec::new();
    }
    if parts.len() == 1 {
        return vec![to_path(parts[0])];
    }
    let dir = to_path(parts[0]);
    parts[1..]
        .iter()
        .map(|w| {
            let p = to_path(w);
            if p.is_absolute() {
                p
            } else {
                dir.join(p)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[test]
    fn multiselect_buffer_parsing() {
        // 单选：完整路径 + NUL + 尾部 0
        let mut single = u16z("C:\\Users\\a\\note.txt");
        single.extend(std::iter::repeat(0).take(8));
        assert_eq!(parse_multiselect(&single), vec![PathBuf::from("C:\\Users\\a\\note.txt")]);

        // 多选：目录 + 文件名 ×2 + 双 NUL
        let mut multi: Vec<u16> = Vec::new();
        multi.extend("C:\\data".encode_utf16());
        multi.push(0);
        multi.extend("a.txt".encode_utf16());
        multi.push(0);
        multi.extend("b.txt".encode_utf16());
        multi.push(0);
        multi.push(0);
        assert_eq!(
            parse_multiselect(&multi),
            vec![PathBuf::from("C:\\data\\a.txt"), PathBuf::from("C:\\data\\b.txt")]
        );
        // 空缓冲 → 空
        assert!(parse_multiselect(&[0, 0, 0]).is_empty());
    }
}
