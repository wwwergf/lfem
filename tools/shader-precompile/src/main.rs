//! 在没有 Windows SDK（`fxc.exe`）的机器上预编译 GPUI D3D11 渲染器的 HLSL 着色器。
//!
//! 原理：`fxc.exe` 本身只是 `d3dcompiler_47.dll` 的命令行外壳；Windows 自带该 DLL（System32），
//! 它导出 `D3DCompile`。本工具直接调用 `D3DCompile` 把 `shaders.hlsl` 的每个入口点编译成
//! `.cso` 字节码，输出到指定目录，然后给 GPUI 构建设置：
//!
//! ```text
//! set GPUI_SHADERS_DIR=E:\lfem-build\gpui-shaders
//! ```
//!
//! 用法：`lfem-shader-precompile <shaders.hlsl 路径> <输出目录>`
//! （shaders.hlsl 在 cargo registry 的 `gpui_renderer_d3d11-0.3.0/src/shaders.hlsl`）

use std::ffi::{c_void, CString};
use std::path::PathBuf;

const MODULES: [&str; 8] = [
    "quad",
    "opaque_quad",
    "shadow",
    "path_tile",
    "underline",
    "monochrome_sprite",
    "subpixel_sprite",
    "polychrome_sprite",
];
const STAGES: [(&str, &str); 2] = [("vertex", "vs"), ("fragment", "ps")];

const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;

#[repr(C)]
struct Id3dBlob {
    vtbl: *const *const c_void,
}

type ReleaseFn = unsafe extern "system" fn(*mut Id3dBlob) -> u32;
type GetBufferPointerFn = unsafe extern "system" fn(*mut Id3dBlob) -> *mut c_void;
type GetBufferSizeFn = unsafe extern "system" fn(*mut Id3dBlob) -> usize;

#[allow(non_snake_case)]
type D3dCompileFn = unsafe extern "system" fn(
    src_data: *const c_void,
    src_data_size: usize,
    source_name: *const u8,
    defines: *const c_void,
    include: *const c_void,
    entrypoint: *const u8,
    target: *const u8,
    flags1: u32,
    flags2: u32,
    code: *mut *mut Id3dBlob,
    error_msgs: *mut *mut Id3dBlob,
) -> i32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dll_path() -> PathBuf {
    let sys = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    sys.join("System32").join("d3dcompiler_47.dll")
}

unsafe fn vtable_entry(blob: *mut Id3dBlob, index: usize) -> usize {
    let vtbl = (*blob).vtbl as *const usize;
    std::ptr::read_volatile(vtbl.add(index))
}

unsafe fn blob_bytes(blob: *mut Id3dBlob) -> Vec<u8> {
    if blob.is_null() {
        return Vec::new();
    }
    let get_ptr: GetBufferPointerFn = std::mem::transmute(vtable_entry(blob, 3));
    let get_size: GetBufferSizeFn = std::mem::transmute(vtable_entry(blob, 4));
    let p = get_ptr(blob);
    let n = get_size(blob);
    if p.is_null() || n == 0 {
        return Vec::new();
    }
    std::slice::from_raw_parts(p as *const u8, n).to_vec()
}

unsafe fn blob_release(blob: *mut Id3dBlob) {
    if blob.is_null() {
        return;
    }
    let release: ReleaseFn = std::mem::transmute(vtable_entry(blob, 2));
    release(blob);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("用法: {} <shaders.hlsl> <out_dir>", args.first().map(|s| s.as_str()).unwrap_or("lfem-shader-precompile"));
        std::process::exit(2);
    }
    let shader_path = PathBuf::from(&args[1]);
    let out_dir = PathBuf::from(&args[2]);
    let src = match std::fs::read(&shader_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("读取 {} 失败: {e}", shader_path.display());
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("创建输出目录 {} 失败: {e}", out_dir.display());
        std::process::exit(1);
    }

    let dll = dll_path();
    if !dll.is_file() {
        eprintln!("找不到 {}（需要 Windows 自带的 d3dcompiler_47.dll）", dll.display());
        std::process::exit(1);
    }
    let dll_w = wide(&dll.to_string_lossy());
    unsafe {
        let module = LoadLibraryW(dll_w.as_ptr());
        if module.is_null() {
            eprintln!("LoadLibraryW({}) 失败", dll.display());
            std::process::exit(1);
        }
        let sym = CString::new("D3DCompile").unwrap();
        let proc = GetProcAddress(module, sym.as_ptr() as *const u8);
        if proc.is_null() {
            eprintln!("{} 未导出 D3DCompile", dll.display());
            std::process::exit(1);
        }
        let compile: D3dCompileFn = std::mem::transmute(proc);
        let file_c = CString::new(shader_path.to_string_lossy().as_bytes()).unwrap_or_else(|_| CString::new("shaders.hlsl").unwrap());

        let mut ok_count = 0usize;
        for module_name in MODULES {
            for (entry_suffix, file_suffix) in STAGES {
                let entry = format!("{module_name}_{entry_suffix}");
                let profile = format!("{file_suffix}_4_1");
                let entry_c = CString::new(entry.clone()).unwrap();
                let profile_c = CString::new(profile.clone()).unwrap();
                let mut code: *mut Id3dBlob = std::ptr::null_mut();
                let mut errs: *mut Id3dBlob = std::ptr::null_mut();
                let hr = compile(
                    src.as_ptr() as *const c_void,
                    src.len(),
                    file_c.as_ptr() as *const u8,
                    std::ptr::null(),
                    std::ptr::null(),
                    entry_c.as_ptr() as *const u8,
                    profile_c.as_ptr() as *const u8,
                    D3DCOMPILE_OPTIMIZATION_LEVEL3,
                    0,
                    &mut code,
                    &mut errs,
                );
                if hr < 0 {
                    let msg = String::from_utf8_lossy(&blob_bytes(errs)).to_string();
                    blob_release(errs);
                    eprintln!("编译 {entry} ({profile}) 失败: HRESULT=0x{:08x}\n{msg}", hr as u32);
                    std::process::exit(1);
                }
                let bytes = blob_bytes(code);
                blob_release(errs);
                blob_release(code);
                if bytes.is_empty() {
                    eprintln!("编译 {entry} ({profile}) 产出为空");
                    std::process::exit(1);
                }
                let out = out_dir.join(format!("{module_name}_{file_suffix}.cso"));
                if let Err(e) = std::fs::write(&out, &bytes) {
                    eprintln!("写入 {} 失败: {e}", out.display());
                    std::process::exit(1);
                }
                ok_count += 1;
                println!("{}  {} bytes  {}", out.file_name().unwrap().to_string_lossy(), bytes.len(), entry);
            }
        }
        println!("完成：{ok_count} 个着色器对象 → {}", out_dir.display());
    }
}
