//! LFEM 系统集成层：配置路径、Windows 凭据管理器 / DPAPI 信任根、资源管理器右键菜单。
//!
//! 所有 Windows API 调用都集中在 `win` 子模块里；非 Windows 平台保留可编译的降级实现
//! （凭据/DPAPI 返回 `E_UNSUPPORTED`，路径与菜单状态退化为空操作），便于跨平台跑单测。
//!
//! 信任根分工（docs/THREAT_MODEL.md 有完整说明）：
//! - **Windows 凭据管理器**：保存随机 32 字节 KEK（`keystore::keystore_kek`），
//!   由 Windows 按当前用户登录凭据保护，明文不落盘；Vault 用它做 `kind="raw"` 封套之一。
//! - **DPAPI**：`dpapi_protect/unprotect` 用于保护需要落盘的小块秘密（如 keystore 导出备份），
//!   绑定当前 Windows 用户与机器，可附加 entropy 作为第二因素。
//! - **右键菜单**：仅写 `HKCU\Software\Classes`（当前用户，无需管理员权限），可完整卸载。

use lfem_core::{AppError, Code, Result};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub mod paths {
    use super::*;

    /// 配置根目录：优先 `LFEM_HOME` 环境变量，其次 `%APPDATA%\LFEM`，最后当前目录下 `.lfem`
    pub fn config_dir() -> PathBuf {
        if let Some(v) = std::env::var_os("LFEM_HOME") {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            if !appdata.is_empty() {
                return PathBuf::from(appdata).join("LFEM");
            }
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(".lfem")
    }

    pub fn vault_path() -> PathBuf {
        config_dir().join("vault.json")
    }

    pub fn audit_path() -> PathBuf {
        config_dir().join("audit.jsonl")
    }

    pub fn config_file() -> PathBuf {
        config_dir().join("config.json")
    }

    /// 硬件密钥（WebAuthn）凭证记录：与 vault.json 同目录，只存凭证 ID / COSE 公钥 / 计数器等公开信息
    pub fn webauthn_record_path() -> PathBuf {
        config_dir().join("webauthn.json")
    }

    /// L-09：`LFEM_HOME` 属于用户信任域，可把 Vault/审计/WebAuthn 记录重定向到任意目录。
    /// 检测到该覆盖时返回被覆盖的目录路径，**不含任何呈现文案**——提示语由调用方按界面语言
    /// 组装（桌面走 `app.warn.lfem_home` 词条，CLI 暂用中文 stderr）。不打印以免污染纯函数。
    pub fn config_dir_override() -> Option<PathBuf> {
        std::env::var_os("LFEM_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }

    /// L-09 提示的中文文本（CLI stderr 用；桌面端请用 `config_dir_override()` + 词条）。
    pub fn config_dir_notice() -> Option<String> {
        config_dir_override()
            .map(|v| {
                format!(
                    "[安全提示] LFEM_HOME={} 已覆盖默认配置目录（Vault / 审计日志 / 硬件密钥记录均从该目录读取，请确认目录 ACL 可信）",
                    v.display()
                )
            })
    }

    pub fn ensure_config_dir() -> Result<PathBuf> {
        let d = config_dir();
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }
}

/// 错误辅助：把 Windows 错误码转成 `AppError`
pub fn win_err(what: &str, code: u32) -> AppError {
    AppError::new(Code::Io, format!("{what} 失败（Windows 错误码 {}）", code))
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    // -- 凭据管理器 ---------------------------------------------------------

    const TARGET_PREFIX: &str = "LFEM/";

    fn cred_target(name: &str) -> Result<Vec<u16>> {
        if name.is_empty() || name.len() > 200 || name.chars().any(|c| c.is_control()) {
            return Err(AppError::new(Code::Usage, "凭据名称非法"));
        }
        Ok(wide(&format!("{TARGET_PREFIX}{name}")))
    }

    pub fn cred_store(name: &str, secret: &[u8]) -> Result<()> {
        let target = cred_target(name)?;
        // L-10：凭据中间副本用 Zeroizing 承接，函数返回即清零
        let mut blob = Zeroizing::new(secret.to_vec());
        let mut cred: CREDENTIALW = unsafe { std::mem::zeroed() };
        cred.Type = CRED_TYPE_GENERIC;
        cred.TargetName = target.as_ptr() as *mut u16;
        cred.CredentialBlobSize = blob.len() as u32;
        cred.CredentialBlob = blob.as_mut_ptr();
        cred.Persist = CRED_PERSIST_LOCAL_MACHINE;
        let ok = unsafe { CredWriteW(&cred, 0) };
        let err = unsafe { GetLastError() };
        if ok == 0 {
            return Err(win_err("CredWriteW", err));
        }
        Ok(())
    }

    pub fn cred_load(name: &str) -> Result<Option<Vec<u8>>> {
        let target = cred_target(name)?;
        let mut pcred: *mut CREDENTIALW = std::ptr::null_mut();
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut pcred) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_NOT_FOUND || err == 1168 {
                // 1168 = ERROR_NOT_FOUND（凭据不存在时 CredReadW/CredDeleteW 实际返回它）
                return Ok(None);
            }
            return Err(win_err("CredReadW", err));
        }
        let out = unsafe {
            let c = &*pcred;
            let slice = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            let v = slice.to_vec();
            CredFree(pcred as *const c_void);
            v
        };
        Ok(Some(out))
    }

    pub fn cred_delete(name: &str) -> Result<bool> {
        let target = cred_target(name)?;
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_NOT_FOUND || err == 1168 {
                return Ok(false);
            }
            return Err(win_err("CredDeleteW", err));
        }
        Ok(true)
    }

    // -- DPAPI --------------------------------------------------------------

    fn make_blob(data: &mut [u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() }
    }

    fn take_blob(mut b: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if b.pbData.is_null() {
            return Vec::new();
        }
        let v = unsafe { std::slice::from_raw_parts(b.pbData, b.cbData as usize).to_vec() };
        unsafe {
            LocalFree(b.pbData as *mut c_void);
        }
        let _ = &mut b;
        v
    }

    pub fn dpapi_protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
        let mut input = Zeroizing::new(plain.to_vec());
        let mut ent = entropy.to_vec();
        let in_blob = make_blob(&mut input);
        let ent_blob = make_blob(&mut ent);
        let mut out_blob = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                std::ptr::null(),
                if ent.is_empty() { std::ptr::null() } else { &ent_blob },
                std::ptr::null_mut(),
                std::ptr::null(),
                // L-13：禁止弹出交互式恢复 UI，避免自动化流程被系统对话框挂起
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err(win_err("CryptProtectData", unsafe { GetLastError() }));
        }
        Ok(take_blob(out_blob))
    }

    pub fn dpapi_unprotect(cipher: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
        let mut input = cipher.to_vec();
        let mut ent = entropy.to_vec();
        let in_blob = make_blob(&mut input);
        let ent_blob = make_blob(&mut ent);
        let mut out_blob = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                std::ptr::null_mut(),
                if ent.is_empty() { std::ptr::null() } else { &ent_blob },
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err(win_err("CryptUnprotectData", unsafe { GetLastError() }));
        }
        Ok(take_blob(out_blob))
    }

    // -- 注册表（右键菜单） ---------------------------------------------------

    pub fn reg_create_key(root: HKEY, subkey: &str) -> Result<HKEY> {
        let w = wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        let mut disp: u32 = 0;
        let rc = unsafe { RegCreateKeyExW(root, w.as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE | KEY_READ, std::ptr::null(), &mut hkey, &mut disp) };
        if rc != ERROR_SUCCESS {
            return Err(win_err(&format!("RegCreateKeyExW({subkey})"), rc));
        }
        Ok(hkey)
    }

    pub fn reg_set_sz(root: HKEY, subkey: &str, value_name: &str, value: &str) -> Result<()> {
        let hkey = reg_create_key(root, subkey)?;
        let vn = wide(value_name);
        let vd = wide(value);
        let bytes = unsafe { std::slice::from_raw_parts(vd.as_ptr() as *const u8, vd.len() * 2) };
        let rc = unsafe { RegSetValueExW(hkey, vn.as_ptr(), 0, REG_SZ, bytes.as_ptr(), bytes.len() as u32) };
        unsafe { RegCloseKey(hkey) };
        if rc != ERROR_SUCCESS {
            return Err(win_err(&format!("RegSetValueExW({subkey}\\{value_name})"), rc));
        }
        Ok(())
    }

    pub fn reg_get_sz(root: HKEY, subkey: &str, value_name: &str) -> Result<Option<String>> {
        let w = wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(root, w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc != ERROR_SUCCESS {
            return Ok(None);
        }
        let vn = wide(value_name);
        let mut ty: u32 = 0;
        let mut cb: u32 = 0;
        let rc = unsafe { RegQueryValueExW(hkey, vn.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut cb) };
        if rc != ERROR_SUCCESS || cb == 0 {
            unsafe { RegCloseKey(hkey) };
            return Ok(None);
        }
        let mut buf = vec![0u16; (cb as usize).div_ceil(2)];
        let mut cb2 = cb;
        let rc = unsafe { RegQueryValueExW(hkey, vn.as_ptr(), std::ptr::null(), &mut ty, buf.as_mut_ptr() as *mut u8, &mut cb2) };
        unsafe { RegCloseKey(hkey) };
        if rc != ERROR_SUCCESS || ty != REG_SZ {
            return Ok(None);
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Ok(Some(String::from_utf16_lossy(&buf[..(cb2 as usize / 2).min(buf.len())])))
    }

    pub fn reg_delete_tree(root: HKEY, subkey: &str) -> Result<()> {
        let w = wide(subkey);
        let rc = unsafe { RegDeleteTreeW(root, w.as_ptr()) };
        if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        Err(win_err(&format!("RegDeleteTreeW({subkey})"), rc))
    }

    pub fn hkcu() -> HKEY {
        HKEY_CURRENT_USER
    }
}

// ---------------------------------------------------------------------------
// 公开 API：凭据管理器 / DPAPI
// ---------------------------------------------------------------------------

/// 在 Windows 凭据管理器里保存一条通用凭据（目标名 `LFEM/<name>`），仅当前用户可读。
/// 非 Windows 平台返回 `E_UNSUPPORTED`。
pub fn keystore_store(name: &str, secret: &[u8]) -> Result<()> {
    #[cfg(windows)]
    {
        win::cred_store(name, secret)
    }
    #[cfg(not(windows))]
    {
        let _ = (name, secret);
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows 凭据管理器"))
    }
}

/// 读取凭据；不存在返回 `Ok(None)`
pub fn keystore_load(name: &str) -> Result<Option<Vec<u8>>> {
    #[cfg(windows)]
    {
        win::cred_load(name)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows 凭据管理器"))
    }
}

/// 删除凭据；不存在返回 `Ok(false)`
pub fn keystore_delete(name: &str) -> Result<bool> {
    #[cfg(windows)]
    {
        win::cred_delete(name)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows 凭据管理器"))
    }
}

/// 取出或创建 32 字节 KEK（保存在 Windows 凭据管理器，按当前用户登录凭据加密）。
/// 这是 Vault `raw` 封套的信任根之一：拿到当前 Windows 登录会话才能取回 KEK。
pub fn keystore_kek(name: &str) -> Result<Zeroizing<[u8; 32]>> {
    if let Some(v) = keystore_load(name)? {
        let v = Zeroizing::new(v);
        if v.len() != 32 {
            return Err(AppError::new(Code::Crypto, format!("凭据 {name} 长度异常：期望 32 字节，实际 {}", v.len())));
        }
        let mut k = Zeroizing::new([0u8; 32]);
        k.copy_from_slice(&v);
        return Ok(k);
    }
    let mut k = Zeroizing::new([0u8; 32]);
    rand_fill(&mut k[..]);
    keystore_store(name, &k[..])?;
    Ok(k)
}

/// 填充系统随机字节（用 lfem-core 的 CSPRNG 包装，避免平台层再引 rand 依赖）
fn rand_fill(dst: &mut [u8]) {
    let v = Zeroizing::new(lfem_core::util::random_bytes(dst.len()));
    dst.copy_from_slice(&v);
}

/// DPAPI 保护（绑定当前 Windows 用户；`entropy` 为空表示不加第二因素）
pub fn dpapi_protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
    #[cfg(windows)]
    {
        win::dpapi_protect(plain, entropy)
    }
    #[cfg(not(windows))]
    {
        let _ = (plain, entropy);
        Err(AppError::new(Code::Unsupported, "当前平台不支持 DPAPI"))
    }
}

pub fn dpapi_unprotect(cipher: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
    #[cfg(windows)]
    {
        win::dpapi_unprotect(cipher, entropy)
    }
    #[cfg(not(windows))]
    {
        let _ = (cipher, entropy);
        Err(AppError::new(Code::Unsupported, "当前平台不支持 DPAPI"))
    }
}

// ---------------------------------------------------------------------------
// 公开 API：资源管理器右键菜单（HKCU\Software\Classes，无需管理员）
// ---------------------------------------------------------------------------

/// 右键菜单注册表根（测试可替换为临时根）
pub const DEFAULT_MENU_ROOT: &str = r"Software\Classes";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuVerb {
    /// 相对菜单根的键路径，如 `*\shell\LFEM.Encrypt`
    pub key: String,
    /// 菜单显示文字
    pub title: &'static str,
    /// 传给 exe 的参数模板（`%1` / `%V` 为资源管理器占位符）
    pub args: &'static str,
    pub verb: &'static str,
}

/// 三个菜单项：文件右键"加密"、`.lfem` 文件右键"解密"、文件夹右键"在 LFEM 中打开"
pub fn menu_verbs() -> Vec<MenuVerb> {
    vec![
        MenuVerb { key: r"*\shell\LFEM.Encrypt".into(), title: "用 LFEM 加密…", args: "encrypt \"%1\"", verb: "encrypt" },
        MenuVerb {
            key: r"SystemFileAssociations\.lfem\shell\LFEM.Decrypt".into(),
            title: "用 LFEM 解密…",
            args: "decrypt \"%1\"",
            verb: "decrypt",
        },
        MenuVerb { key: r"Directory\shell\LFEM.Open".into(), title: "在 LFEM 中打开", args: "open \"%1\"", verb: "open" },
        MenuVerb { key: r"Directory\Background\shell\LFEM.Open".into(), title: "在 LFEM 中打开", args: "open \"%V\"", verb: "open" },
    ]
}

fn quote_exe(exe: &Path) -> Result<String> {
    let s = exe.to_string_lossy().to_string();
    if s.is_empty() || s.contains('"') {
        return Err(AppError::new(Code::Usage, "可执行文件路径非法"));
    }
    Ok(format!("\"{s}\""))
}

/// 安装右键菜单，所有键都写在 `HKCU\<root>\...`；返回写入的键路径列表
pub fn install_context_menu_in(root: &str, exe: &Path) -> Result<Vec<String>> {
    let exe_q = quote_exe(exe)?;
    let exe_s = exe.to_string_lossy().to_string();
    let mut written = Vec::new();
    #[cfg(windows)]
    {
        let hkcu = win::hkcu();
        for v in menu_verbs() {
            let key = format!("{root}\\{}", v.key);
            win::reg_set_sz(hkcu, &key, "", v.title)?;
            win::reg_set_sz(hkcu, &key, "Icon", &exe_s)?;
            win::reg_set_sz(hkcu, &key, "MultiSelectModel", "Single")?;
            win::reg_set_sz(hkcu, &format!("{key}\\command"), "", &format!("{exe_q} {}", v.args))?;
            written.push(key);
        }
        Ok(written)
    }
    #[cfg(not(windows))]
    {
        let _ = (hkcu_unused(), exe_q, exe_s, root);
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows 资源管理器右键菜单"))
    }
}

#[cfg(not(windows))]
fn hkcu_unused() {}

/// 安装到当前用户的资源管理器右键菜单
pub fn install_context_menu(exe: &Path) -> Result<Vec<String>> {
    install_context_menu_in(DEFAULT_MENU_ROOT, exe)
}

/// 卸载右键菜单（删除注册表树；不存在视为成功）
pub fn uninstall_context_menu_in(root: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let hkcu = win::hkcu();
        for v in menu_verbs() {
            let key = format!("{root}\\{}", v.key);
            win::reg_delete_tree(hkcu, &key)?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows 资源管理器右键菜单"))
    }
}

pub fn uninstall_context_menu() -> Result<()> {
    uninstall_context_menu_in(DEFAULT_MENU_ROOT)
}

/// 当前右键菜单安装状态：`(键路径, 是否已注册)`
pub fn context_menu_status_in(root: &str) -> Result<Vec<(String, bool)>> {
    #[cfg(windows)]
    {
        let hkcu = win::hkcu();
        let mut out = Vec::new();
        for v in menu_verbs() {
            let key = format!("{root}\\{}", v.key);
            let title = win::reg_get_sz(hkcu, &key, "")?;
            let cmd = win::reg_get_sz(hkcu, &format!("{key}\\command"), "")?;
            out.push((key, title.is_some() && cmd.is_some()));
        }
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        Ok(menu_verbs().into_iter().map(|v| (v.key, false)).collect())
    }
}

pub fn context_menu_status() -> Result<Vec<(String, bool)>> {
    context_menu_status_in(DEFAULT_MENU_ROOT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_dir_respects_env_override() {
        let dir = tempfile::tempdir().unwrap();
        let old = std::env::var_os("LFEM_HOME");
        std::env::set_var("LFEM_HOME", dir.path());
        assert_eq!(paths::config_dir(), dir.path());
        assert_eq!(paths::vault_path(), dir.path().join("vault.json"));
        assert_eq!(paths::audit_path(), dir.path().join("audit.jsonl"));
        match old {
            Some(v) => std::env::set_var("LFEM_HOME", v),
            None => std::env::remove_var("LFEM_HOME"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip_and_entropy_binding() {
        let secret = b"lfem-dpapi-secret";
        let blob = dpapi_protect(secret, b"entropy-1").unwrap();
        assert_ne!(&blob[..], &secret[..]);
        assert_eq!(dpapi_unprotect(&blob, b"entropy-1").unwrap(), secret);
        // 错误 entropy → 失败
        assert!(dpapi_unprotect(&blob, b"entropy-2").is_err());
        // 篡改密文 → 失败
        let mut bad = blob.clone();
        bad[3] ^= 0x40;
        assert!(dpapi_unprotect(&bad, b"entropy-1").is_err());
        // 空 entropy 也可用
        let blob0 = dpapi_protect(b"x", b"").unwrap();
        assert_eq!(dpapi_unprotect(&blob0, b"").unwrap(), b"x");
    }

    #[cfg(windows)]
    #[test]
    fn credential_manager_roundtrip() {
        let name = format!("selftest-{}", std::process::id());
        // 先清理可能残留的同名凭据
        let _ = keystore_delete(&name);
        assert!(keystore_load(&name).unwrap().is_none());
        let secret: Vec<u8> = (0..32u8).collect();
        keystore_store(&name, &secret).unwrap();
        assert_eq!(keystore_load(&name).unwrap().as_deref(), Some(&secret[..]));
        assert!(keystore_delete(&name).unwrap());
        assert!(!keystore_delete(&name).unwrap());
        assert!(keystore_load(&name).unwrap().is_none());

        // keystore_kek：首次生成并落库，再次取回同一个 KEK
        let k1 = keystore_kek(&name).unwrap();
        let k2 = keystore_kek(&name).unwrap();
        assert_eq!(k1, k2);
        assert_ne!(&k1[..], &[0u8; 32][..]);
        // 可直接解 Vault 的 raw 封套
        let mut v = lfem_core::vault::Vault::create(b"pw", lfem_core::crypto::kdf::KdfSpec::profile("fast").unwrap()).unwrap();
        v.add_kek_wrap("windows-credential-manager", &k1).unwrap();
        let bytes = v.to_json().unwrap().into_bytes();
        let mut v2 = lfem_core::vault::Vault::from_bytes(&bytes).unwrap();
        v2.unlock_with_kek(&k1).unwrap();
        assert!(!v2.is_locked());
        assert!(keystore_delete(&name).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn context_menu_install_status_uninstall_under_hkcu() {
        let root = format!(r"Software\LFEM-SelfTest-{}", std::process::id());
        let exe = Path::new(r"C:\Program Files\LFEM\lfem-desktop.exe");
        let written = install_context_menu_in(&root, exe).unwrap();
        assert_eq!(written.len(), menu_verbs().len());
        let status = context_menu_status_in(&root).unwrap();
        assert!(status.iter().all(|(_, ok)| *ok), "{status:?}");
        // 默认值/命令写对了
        assert_eq!(
            windows_get_sz(&format!("{root}\\*\\shell\\LFEM.Encrypt\\command")),
            Some("\"C:\\Program Files\\LFEM\\lfem-desktop.exe\" encrypt \"%1\"".to_string())
        );
        uninstall_context_menu_in(&root).unwrap();
        let status = context_menu_status_in(&root).unwrap();
        assert!(status.iter().all(|(_, ok)| !*ok));
        // 重复卸载不报错
        uninstall_context_menu_in(&root).unwrap();
        let _ = windows_get_sz(&format!("{root}\\*\\shell\\LFEM.Encrypt"));
    }

    #[cfg(windows)]
    fn windows_get_sz(subkey: &str) -> Option<String> {
        // 通过公开的 reg 读取（测试里直接复用私有 win 模块）
        let status = crate::win_get_default(subkey);
        status
    }

    #[test]
    fn quote_exe_rejects_quotes() {
        assert!(quote_exe(Path::new("C:\\a b\\lfem.exe")).is_ok());
        assert!(quote_exe(Path::new("bad\"name.exe")).is_err());
    }
}

#[cfg(all(test, windows))]
fn win_get_default(subkey: &str) -> Option<String> {
    win::reg_get_sz(win::hkcu(), subkey, "").ok().flatten()
}

/// Windows 原生 WebAuthn 认证器封装（webauthn.dll）：注册 / 断言 / PRF。
/// 非 Windows 平台返回 `Code::Unsupported`，纯函数（clientDataJSON / 错误映射）仍可用。
pub mod webauthn;

/// GitHub Releases 查询（WinHTTP）：桌面端「关于 → 获取更新」的唯一网络出口（仅用户点击时调用）。
/// 非 Windows 平台返回 `Code::Unsupported`；解析、仓库名校验与版本比较为纯函数。
pub mod update;
