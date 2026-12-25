//! Windows 原生 WebAuthn（`webauthn.dll`，系统 Windows Hello / 平台认证器或外接安全密钥）。
//!
//! 这里只负责「调用认证器并取回原始结果」：生成 clientDataJSON、调
//! `WebAuthNAuthenticatorMakeCredential` / `WebAuthNAuthenticatorGetAssertion`、在 API 版本允许时
//! 附带 PRF（`bEnablePrf` + `pPRFGlobalEval` / `pHmacSecretSaltValues`）并读回 PRF 输出。
//! 所有密码学校验（rpIdHash、challenge、origin、验签、signCount、PRF→KEK）都在 `lfem_core::webauthn`
//! 里完成——本模块不信任认证器返回的任何元数据。
//!
//! 结构体布局：`windows-sys 0.59` 只生成到 API v7 的结构（MAKE_CREDENTIAL_OPTIONS v7、ASSERTION v5、
//! CREDENTIAL_ATTESTATION v6）。本机/新版 Windows 的 `webauthn.dll` 是 API v9，带 PRF 求值需要的
//! `pPRFGlobalEval`（MAKE v8）、`pHmacSecretSaltValues`（GET v6）、`pHmacSecret`（ATTESTATION v7 / ASSERTION v3）。
//! 因此这里按 `microsoft/webauthn` 头文件逐字段镜像结构体，并**按 `WebAuthNGetApiVersionNumber()` 选版本**：
//! - 注册：API ≥ 8 用 MAKE v8 + `pPRFGlobalEval`（注册即得 PRF 输出）；否则 API ≥ 6 用 MAKE v6 + `bEnablePrf`（仅声明启用 PRF，注册无输出）；更旧用 v4；
//! - 断言：API ≥ 9 用 GET v8 + ASSERTION v6（`pHmacSecret` 直接读 PRF）；API ≥ 6 用 GET v6 + ASSERTION v5；更旧用 GET v4 + ASSERTION v1。
//! 机器读端（`WEBAUTHN_CREDENTIAL_ATTESTATION` / `WEBAUTHN_ASSERTION`）按版本截断初始化，只读到该版本存在的字段，
//! 并先校验返回的 `dwVersion` ≤ 本地布局版本，避免高版本 DLL 写越界或我们读越界。
//!
//! 非 Windows 平台全部返回 `Code::Unsupported`；`client_data_json` 等纯函数与平台无关，可直接单测。

use lfem_core::util::b64url_encode;
use lfem_core::{AppError, Code, Result};

/// 给 `WebAuthNAuthenticator*` 发起一次操作的输入
#[derive(Debug, Clone)]
pub struct WebauthnOpRequest {
    /// 所属顶层窗口（对话框 owner；可为 0 表示无 owner）
    pub hwnd: isize,
    pub rp_id: String,
    /// 注册时的 RP 显示名（断言不用）
    pub rp_name: String,
    /// 注册时的用户标识字节（断言不用）
    pub user_id: Vec<u8>,
    /// 注册时的用户名 / 显示名（断言不用）
    pub user_name: String,
    pub user_display_name: String,
    /// 16/32 字节随机挑战（原始字节；clientDataJSON 里会 base64url 编码）
    pub challenge: Vec<u8>,
    /// 允许的凭证（断言用；空 = 不限定）
    pub allow_credential_id: Option<Vec<u8>>,
    /// 可选 PRF 盐（32 字节）：注册时作为 PRF eval 的 first，断言时作为 hmac-secret salt
    pub prf_salt: Option<Vec<u8>>,
    pub timeout_ms: u32,
    pub require_user_verification: bool,
}

/// 注册的原始结果（已从 DLL 结构体拷出，结构体已释放）
#[derive(Debug, Clone, Default)]
pub struct WebauthnRegisterOutput {
    /// authenticatorData（含 attestedCredentialData）
    pub authenticator_data: Vec<u8>,
    /// 我们构造并传给 DLL 的 clientDataJSON
    pub client_data_json: Vec<u8>,
    /// 认证器返回的 attestationObject（CBOR）
    pub attestation_object: Vec<u8>,
    /// 凭证 ID
    pub credential_id: Vec<u8>,
    /// 认证器声明的 PRF 启用标记（不单独作为依据，最终以 PRF 输出/核心校验为准）
    pub prf_enabled: bool,
    /// 认证器返回的 PRF 输出（first），若本版本/认证器提供
    pub prf_first: Option<Vec<u8>>,
    /// DLL 返回的原始 PRF 输出 JSON（clientExtensionResults 或裸对象），便于上层用 `parse_prf_json` 兼容解析
    pub prf_json: Option<String>,
    pub fmt: String,
    pub used_transport: u32,
    pub api_version: u32,
}

/// 断言的原始结果（已从 DLL 结构体拷出，结构体已释放）
#[derive(Debug, Clone, Default)]
pub struct WebauthnAssertionOutput {
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub credential_id: Vec<u8>,
    pub user_id: Vec<u8>,
    /// PRF 输出（first）
    pub prf_first: Option<Vec<u8>>,
    /// DLL 返回的原始 PRF 输出 JSON
    pub prf_json: Option<String>,
    pub used_transport: u32,
    pub api_version: u32,
}

/// 本机 WebAuthn 能力探测
#[derive(Debug, Clone, Default)]
pub struct WebauthnStatus {
    /// `WebAuthNGetApiVersionNumber()`；0 表示 DLL 不可用
    pub api_version: u32,
    /// `WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable()`（Windows Hello PIN / 生物识别是否可用）
    pub platform_uv_available: bool,
    /// 平台 UV 探测的 HRESULT（0 成功）
    pub platform_probe_hr: i32,
}

/// 本机是否具备平台认证器与 WebAuthn API。永远不返回 Err（探测失败以字段体现），方便界面直接显示。
pub fn webauthn_status() -> WebauthnStatus {
    #[cfg(windows)]
    {
        imp::status()
    }
    #[cfg(not(windows))]
    {
        WebauthnStatus::default()
    }
}

/// 发起一次注册（`WebAuthNAuthenticatorMakeCredential`）。阻塞到用户完成或取消/失败。
/// `prf_salt` 非空且 API ≥ 8 时请求 PRF eval 并在结果里返回 `prf_first`；API < 6 时返回不支持。
pub fn webauthn_register(req: &WebauthnOpRequest) -> Result<WebauthnRegisterOutput> {
    #[cfg(windows)]
    {
        imp::register(req)
    }
    #[cfg(not(windows))]
    {
        let _ = req;
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows WebAuthn 认证器"))
    }
}

/// 发起一次断言（`WebAuthNAuthenticatorGetAssertion`）。阻塞到用户完成或取消/失败。
/// `req.allow_credential_id` 给出已注册凭证时走 allowCredentials 模式；`prf_salt` 非空时附带 hmac-secret/PRF 盐并读回输出。
pub fn webauthn_get_assertion(req: &WebauthnOpRequest) -> Result<WebauthnAssertionOutput> {
    #[cfg(windows)]
    {
        imp::get_assertion(req)
    }
    #[cfg(not(windows))]
    {
        let _ = req;
        Err(AppError::new(Code::Unsupported, "当前平台不支持 Windows WebAuthn 认证器"))
    }
}

/// 尝试从平台认证器里删除一条已注册凭证（尽力而为；用于「移除硬件密钥」时清理系统侧记录）。
/// 仅 API ≥ 4 支持；失败不致命，调用方可忽略错误。返回是否执行了删除调用。
pub fn webauthn_delete_platform_credential(credential_id: &[u8]) -> Result<bool> {
    #[cfg(windows)]
    {
        imp::delete_platform_credential(credential_id)
    }
    #[cfg(not(windows))]
    {
        let _ = credential_id;
        Ok(false)
    }
}

// ---------------------------------------------------------------------------
// 与平台无关的纯函数（可单测）
// ---------------------------------------------------------------------------

/// 构造 clientDataJSON（UTF-8 字节）：`{"type":"webauthn.create"|"webauthn.get","challenge":"<b64url>","origin":"…","crossOrigin":false}`
/// `op_kind` 只接受 `"webauthn.create"` / `"webauthn.get"`（其它按断言类型处理会由核心校验拒绝）。
pub fn build_client_data_json(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
    let ch = b64url_encode(challenge);
    // 手写 JSON 转义：origin 理论上来自常量，但这里仍做最小转义避免注入非法 JSON
    let esc = origin.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "{{\"type\":\"{}\",\"challenge\":\"{}\",\"origin\":\"{}\",\"crossOrigin\":false}}",
        kind.replace('"', ""),
        ch,
        esc
    )
    .into_bytes()
}

/// 把 Win32 HRESULT 转成 `u32`（保留符号位 32 位模式）
pub fn hr_u32(hr: i32) -> u32 {
    hr as u32
}

/// 从 `WebAuthNGetErrorName` 的返回名（W3C DOM 异常名）与原始 HRESULT 生成中文可读错误。
/// 该函数是纯函数，便于跨平台单测；`error_name` 传 DLL 返回的字符串（如 `NotAllowedError`）。
pub fn describe_error(error_name: &str, hr: i32) -> AppError {
    let code = match error_name {
        "NotAllowedError" => Code::Cancel,
        "InvalidStateError" => Code::Trust,
        "ConstraintError" => Code::Size,
        "NotSupportedError" => Code::Unsupported,
        "SecurityError" => Code::Trust,
        "TimeoutError" => Code::Expired,
        "AbortError" => Code::Cancel,
        "UnknownError" | "" => Code::Auth,
        _ => Code::Auth,
    };
    let hint = match error_name {
        "NotAllowedError" => "操作被拒绝、已取消或超时。常见原因：在系统弹窗里点了取消 / 关掉了窗口；或系统尚未配置 Windows Hello（PIN / 指纹 / 人脸）或未插入可用的安全密钥。请先在「设置 → 帐户 → 登录选项」配置 Windows Hello 后重试。",
        "InvalidStateError" => "该认证器里已经存在这条凭证（设备已注册过），或认证器状态不允许重复注册。",
        "ConstraintError" => "认证器存储空间已满，无法再创建新凭证。",
        "NotSupportedError" => "认证器或系统版本不支持本次请求的参数。最常见原因是调用时没有传入有效的父窗口句柄（模态系统弹窗需要 owner HWND）；其次才是 PRF 扩展 / 算法不被认证器支持。",
        "SecurityError" => "RP ID 或来源不被系统信任（rpIdHash / origin 校验失败）。",
        "TimeoutError" => "等待认证器超时，请重试并尽快完成验证。",
        "AbortError" => "操作被中止。",
        _ => "认证器返回了未预期的错误。",
    };
    AppError::new(
        code,
        format!("WebAuthn 操作失败：{hint}（{error_name}，HRESULT 0x{:08X}）", hr_u32(hr)),
    )
}

/// 注册前校验：API 版本、平台 UV 可用性。返回 `Ok(())` 或带中文说明的错误。
pub fn check_api_for_register(api_version: u32) -> Result<()> {
    if api_version < 4 {
        return Err(AppError::new(
            Code::Unsupported,
            format!("系统 WebAuthn API 版本过低（v{api_version}）：需要 Windows 10 1903+ 才能注册认证器"),
        ));
    }
    Ok(())
}

/// PRF eval 需要 API ≥ 8；低于此版本只能注册普通凭证，无 PRF 输出。
pub fn check_api_for_prf_eval(api_version: u32) -> bool {
    api_version >= 8
}

// ===========================================================================
// Windows 实现
// ===========================================================================

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{BOOL, HWND};
    use windows_sys::Win32::Networking::WindowsWebServices as wa;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
    }

    /// WebAuthn 的模态接口要求调用线程处于 STA 且能处理回调：工作线程未必初始化过 COM，
    /// 这里在每次调用前确保 STA（已初始化过则不再配对反初始化）。
    struct StaGuard {
        entered: bool,
    }

    impl StaGuard {
        fn enter() -> Self {
            // COINIT_APARTMENTTHREADED = 0x2；S_OK / S_FALSE 都需要配对 CoUninitialize，RPC_E_CHANGED_MODE(0x80010106) 不需要
            let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2) };
            StaGuard { entered: hr >= 0 }
        }
    }

    impl Drop for StaGuard {
        fn drop(&mut self) {
            if self.entered {
                unsafe { CoUninitialize() };
            }
        }
    }
    use windows_sys::Win32::Networking::WindowsWebServices::{
        WebAuthNFreeAssertion, WebAuthNFreeCredentialAttestation, WebAuthNGetApiVersionNumber, WebAuthNGetErrorName,
        WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable,
    };

    // -- 版本常量（microsoft/webauthn webauthn.h；windows-sys 0.59 只到 API 7，故自行补齐）--

    const API_VERSION_4: u32 = 4;
    const API_VERSION_6: u32 = 6;
    const API_VERSION_8: u32 = 8;
    const API_VERSION_9: u32 = 9;

    /// `WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG`：表示 `pHmacSecretSaltValues` 里是原始 32 字节 hmac-secret 盐
    const WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG: u32 = 0x0010_0000;

    // -- 结构体（与 microsoft/webauthn webauthn.h 逐字段一致；指针字段用 *mut c_void 简化）--

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HmacSecretSalt {
        cb_first: u32,
        pb_first: *mut u8,
        cb_second: u32,
        pb_second: *mut u8,
    }
    // 字段名保持 Win32 原名（允许非蛇形）以便逐字段对照头文件
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HmacSecretSaltVals {
        pGlobalHmacSalt: *mut HmacSecretSalt,
        cCredWithHmacSecretSaltList: u32,
        pCredWithHmacSecretSaltList: *mut c_void,
    }

    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RpEntityInformation {
        dwVersion: u32,
        pwszId: *const u16,
        pwszName: *const u16,
        pwszIcon: *const u16,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct UserEntityInformation {
        dwVersion: u32,
        cbId: u32,
        pbId: *mut u8,
        pwszName: *const u16,
        pwszIcon: *const u16,
        pwszDisplayName: *const u16,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CoseCredentialParameter {
        dwVersion: u32,
        pwszCredentialType: *const u16,
        lAlg: i32,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CoseCredentialParameters {
        cCredentialParameters: u32,
        pCredentialParameters: *mut CoseCredentialParameter,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ClientData {
        dwVersion: u32,
        cbClientDataJSON: u32,
        pbClientDataJSON: *mut u8,
        pwszHashAlgId: *const u16,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Credential {
        dwVersion: u32,
        cbId: u32,
        pbId: *mut u8,
        pwszCredentialType: *const u16,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Credentials {
        cCredentials: u32,
        pCredentials: *mut Credential,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Extension {
        pwszExtensionIdentifier: *const u16,
        cbExtension: u32,
        pvExtension: *mut c_void,
    }
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Extensions {
        cExtensions: u32,
        pExtensions: *mut Extension,
    }
    impl Default for Extensions {
        fn default() -> Self {
            Extensions { cExtensions: 0, pExtensions: std::ptr::null_mut() }
        }
    }

    /// `WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS` V9（27 字段，按 microsoft/webauthn webauthn.h 逐字段）
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MakeCredentialOptions {
        dwVersion: u32,
        dwTimeoutMilliseconds: u32,
        CredentialList: Credentials,
        Extensions: Extensions,
        dwAuthenticatorAttachment: u32,
        bRequireResidentKey: BOOL,
        dwUserVerificationRequirement: u32,
        dwAttestationConveyancePreference: u32,
        dwFlags: u32,
        pCancellationId: *mut c_void,
        pExcludeCredentialList: *mut c_void,
        dwEnterpriseAttestation: u32,
        dwLargeBlobSupport: u32,
        bPreferResidentKey: BOOL,
        bBrowserInPrivateMode: BOOL,
        bEnablePrf: BOOL,
        pLinkedDevice: *mut c_void,
        cbJsonExt: u32,
        pbJsonExt: *mut u8,
        // V8
        pPRFGlobalEval: *mut HmacSecretSalt,
        cCredentialHints: u32,
        ppwszCredentialHints: *mut *const u16,
        bThirdPartyPayment: BOOL,
        // V9
        pwszRemoteWebOrigin: *const u16,
        cbPublicKeyCredentialCreationOptionsJSON: u32,
        pbPublicKeyCredentialCreationOptionsJSON: *mut u8,
        cbAuthenticatorId: u32,
        pbAuthenticatorId: *mut u8,
    }

    /// `WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS` V9（按 webauthn.h 逐字段）
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct GetAssertionOptions {
        dwVersion: u32,
        dwTimeoutMilliseconds: u32,
        CredentialList: Credentials,
        Extensions: Extensions,
        dwAuthenticatorAttachment: u32,
        dwUserVerificationRequirement: u32,
        dwFlags: u32,
        pwszU2fAppId: *const u16,
        pbU2fAppId: *mut BOOL,
        pCancellationId: *mut c_void,
        pAllowCredentialList: *mut c_void,
        dwCredLargeBlobOperation: u32,
        cbCredLargeBlob: u32,
        pbCredLargeBlob: *mut u8,
        pHmacSecretSaltValues: *mut HmacSecretSaltVals,
        bBrowserInPrivateMode: BOOL,
        pLinkedDevice: *mut c_void,
        bAutoFill: BOOL,
        cbJsonExt: u32,
        pbJsonExt: *mut u8,
        // V8
        cCredentialHints: u32,
        ppwszCredentialHints: *mut *const u16,
        // V9
        pwszRemoteWebOrigin: *const u16,
        cbPublicKeyCredentialRequestOptionsJSON: u32,
        pbPublicKeyCredentialRequestOptionsJSON: *mut u8,
        cbAuthenticatorId: u32,
        pbAuthenticatorId: *mut u8,
    }

    /// `WEBAUTHN_CREDENTIAL_ATTESTATION` V8（输出结构体；只在前 `field_count` 个字段内读取）
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CredentialAttestation {
        dwVersion: u32,
        pwszFormatType: *const u16,
        cbAuthenticatorData: u32,
        pbAuthenticatorData: *mut u8,
        cbAttestation: u32,
        pbAttestation: *mut u8,
        dwAttestationDecodeType: u32,
        pvAttestationDecode: *mut c_void,
        cbAttestationObject: u32,
        pbAttestationObject: *mut u8,
        cbCredentialId: u32,
        pbCredentialId: *mut u8,
        Extensions: Extensions,
        dwUsedTransport: u32,
        bEpAtt: BOOL,
        bLargeBlobSupported: BOOL,
        bResidentKey: BOOL,
        bPrfEnabled: BOOL,
        cbUnsignedExtensionOutputs: u32,
        pbUnsignedExtensionOutputs: *mut u8,
        pHmacSecret: *mut HmacSecretSalt,
        bThirdPartyPayment: BOOL,
        dwTransports: u32,
        cbClientDataJSON: u32,
        pbClientDataJSON: *mut u8,
        cbRegistrationResponseJSON: u32,
        pbRegistrationResponseJSON: *mut u8,
    }

    /// `WEBAUTHN_ASSERTION` V6
    #[allow(non_snake_case)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Assertion {
        dwVersion: u32,
        cbAuthenticatorData: u32,
        pbAuthenticatorData: *mut u8,
        cbSignature: u32,
        pbSignature: *mut u8,
        Credential: Credential,
        cbUserId: u32,
        pbUserId: *mut u8,
        Extensions: Extensions,
        cbCredLargeBlob: u32,
        pbCredLargeBlob: *mut u8,
        dwCredLargeBlobStatus: u32,
        pHmacSecret: *mut HmacSecretSalt,
        dwUsedTransport: u32,
        cbUnsignedExtensionOutputs: u32,
        pbUnsignedExtensionOutputs: *mut u8,
        // V6
        cbClientDataJSON: u32,
        pbClientDataJSON: *mut u8,
        cbAuthenticationResponseJSON: u32,
        pbAuthenticationResponseJSON: *mut u8,
    }

    // -- 小工具 -------------------------------------------------------------

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 取 PCWSTR 指向的宽字符串（null → 空串；不做长度假设，直接读到 NUL）
    unsafe fn pcwstr_to_string(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *p.add(len) != 0 {
            len += 1;
            if len > 4096 {
                break;
            }
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }

    unsafe fn copy_bytes(p: *const u8, len: u32) -> Vec<u8> {
        if p.is_null() || len == 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(p, len as usize).to_vec()
    }

    fn last_error(what: &str, hr: i32) -> AppError {
        let name = unsafe { pcwstr_to_string(WebAuthNGetErrorName(hr)) };
        let mut e = describe_error(&name, hr);
        e.msg = format!("{what}：{}", e.msg);
        e
    }

    /// 解析调用 WebAuthn 模态 API 用的父窗口句柄：`req.hwnd` 有效就直接用；
    /// 否则兜底取 GetForegroundWindow / GetShellWindow / GetDesktopWindow（总非 0）。
    /// 这些模态 API 以 owner=0 调用会立刻返回 NTE_INVALID_PARAMETER(NotSupportedError)。
    pub(super) fn resolve_owner(hwnd: isize) -> HWND {
        if hwnd != 0 {
            return hwnd as HWND;
        }
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, GetForegroundWindow, GetShellWindow};
        unsafe {
            let mut h = GetForegroundWindow();
            if h.is_null() {
                h = GetShellWindow();
            }
            if h.is_null() {
                h = GetDesktopWindow();
            }
            h
        }
    }

    // -- 探测 ---------------------------------------------------------------

    pub fn status() -> WebauthnStatus {
        let api_version = unsafe { WebAuthNGetApiVersionNumber() };
        if api_version == 0 {
            return WebauthnStatus { api_version: 0, platform_uv_available: false, platform_probe_hr: 0 };
        }
        let mut avail: BOOL = 0;
        let hr = unsafe { WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable(&mut avail) };
        let ok = hr >= 0 && avail != 0;
        WebauthnStatus {
            api_version,
            platform_uv_available: ok,
            platform_probe_hr: hr,
        }
    }

    // -- 注册 ---------------------------------------------------------------

    pub fn register(req: &WebauthnOpRequest) -> Result<WebauthnRegisterOutput> {
        if req.rp_id.is_empty() {
            return Err(AppError::new(Code::Usage, "WebAuthn RP ID 不能为空"));
        }
        if req.challenge.is_empty() {
            return Err(AppError::new(Code::Usage, "WebAuthn 挑战不能为空"));
        }
        if req.user_id.is_empty() || req.user_id.len() > 64 {
            return Err(AppError::new(Code::Usage, "WebAuthn 用户标识长度须为 1..=64 字节"));
        }
        let _sta = StaGuard::enter();
        let api_version = unsafe { WebAuthNGetApiVersionNumber() };
        check_api_for_register(api_version)?;
        let owner = resolve_owner(req.hwnd);

        // 1) 构造 clientDataJSON（注册）
        let client_json = build_client_data_json("webauthn.create", &req.challenge, &format!("https://{}", req.rp_id));
        let mut client_json_buf = client_json.clone();

        // 2) 宽字符串
        let w_rp_id = wide(&req.rp_id);
        let w_rp_name = wide(&req.rp_name);
        let w_user_name = wide(&req.user_name);
        let w_user_display = wide(&req.user_display_name);
        let hash_alg = wide("SHA-256");
        let cred_type = wide("public-key");

        // 3) RP / User / 参数
        let rp = RpEntityInformation { dwVersion: 1, pwszId: w_rp_id.as_ptr(), pwszName: w_rp_name.as_ptr(), pwszIcon: std::ptr::null() };
        let mut user_id = req.user_id.clone();
        let user = UserEntityInformation {
            dwVersion: 1,
            cbId: user_id.len() as u32,
            pbId: user_id.as_mut_ptr(),
            pwszName: w_user_name.as_ptr(),
            pwszIcon: std::ptr::null(),
            pwszDisplayName: w_user_display.as_ptr(),
        };
        let mut params = [CoseCredentialParameter { dwVersion: 1, pwszCredentialType: cred_type.as_ptr(), lAlg: -7 }]; // ES256 = -7
        let cose_params = CoseCredentialParameters {
            cCredentialParameters: params.len() as u32,
            pCredentialParameters: params.as_mut_ptr(),
        };
        let client_data = ClientData {
            dwVersion: 1,
            cbClientDataJSON: client_json_buf.len() as u32,
            pbClientDataJSON: client_json_buf.as_mut_ptr(),
            pwszHashAlgId: hash_alg.as_ptr(),
        };

        // 4) PRF 盐（Box 固定地址）
        let mut prf_salt_bytes: Option<Vec<u8>> = None;
        if let Some(salt) = &req.prf_salt {
            if salt.len() != 32 {
                return Err(AppError::new(Code::Usage, "WebAuthn PRF 盐必须为 32 字节"));
            }
            prf_salt_bytes = Some(salt.clone());
        }
        let mut prf_salt_struct: Option<Box<HmacSecretSalt>> = prf_salt_bytes.as_mut().map(|v| {
            Box::new(HmacSecretSalt { cb_first: v.len() as u32, pb_first: v.as_mut_ptr(), cb_second: 0, pb_second: std::ptr::null_mut() })
        });
        let _ = &prf_salt_bytes; // 保持缓冲区存活

        // 5) 选项结构体：按 API 选版本。我们的结构体是完整 V9 布局；DLL 只按 dwVersion 读字段。
        //    PRF eval（pPRFGlobalEval）需要 API ≥ 8 且传了盐。
        let use_eval = prf_salt_struct.is_some() && check_api_for_prf_eval(api_version);
        let make_version: u32 = if api_version >= API_VERSION_9 {
            9
        } else if api_version >= API_VERSION_8 && use_eval {
            8
        } else if api_version >= API_VERSION_6 {
            6
        } else if api_version >= API_VERSION_4 {
            5
        } else {
            3
        };
        let prf_ptr = prf_salt_struct.as_mut().map(|s| &mut **s as *mut HmacSecretSalt).unwrap_or(std::ptr::null_mut());
        let mut options = MakeCredentialOptions {
            dwVersion: make_version,
            dwTimeoutMilliseconds: req.timeout_ms.max(1000),
            CredentialList: Credentials { cCredentials: 0, pCredentials: std::ptr::null_mut() },
            Extensions: Extensions::default(),
            dwAuthenticatorAttachment: wa::WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY,
            bRequireResidentKey: 0,
            dwUserVerificationRequirement: if req.require_user_verification {
                wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED
            } else {
                wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_PREFERRED
            },
            dwAttestationConveyancePreference: wa::WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
            // 传入的是原始 32 字节 PRF/hmac-secret 盐，须置 HMAC_SECRET_VALUES_FLAG（仅 V8+ 的 pPRFGlobalEval 生效时）
            dwFlags: if use_eval { WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG } else { 0 },
            pCancellationId: std::ptr::null_mut(),
            pExcludeCredentialList: std::ptr::null_mut(),
            dwEnterpriseAttestation: wa::WEBAUTHN_ENTERPRISE_ATTESTATION_NONE,
            dwLargeBlobSupport: wa::WEBAUTHN_LARGE_BLOB_SUPPORT_NONE,
            bPreferResidentKey: 0,
            bBrowserInPrivateMode: 0,
            bEnablePrf: if prf_salt_struct.is_some() { 1 } else { 0 },
            pLinkedDevice: std::ptr::null_mut(),
            cbJsonExt: 0,
            pbJsonExt: std::ptr::null_mut(),
            pPRFGlobalEval: if use_eval { prf_ptr } else { std::ptr::null_mut() },
            cCredentialHints: 0,
            ppwszCredentialHints: std::ptr::null_mut(),
            bThirdPartyPayment: 0,
            pwszRemoteWebOrigin: std::ptr::null(),
            cbPublicKeyCredentialCreationOptionsJSON: 0,
            pbPublicKeyCredentialCreationOptionsJSON: std::ptr::null_mut(),
            cbAuthenticatorId: 0,
            pbAuthenticatorId: std::ptr::null_mut(),
        };
        if make_version < 8 {
            options.pPRFGlobalEval = std::ptr::null_mut();
        }
        if make_version < 9 {
            options.pwszRemoteWebOrigin = std::ptr::null();
            options.cbPublicKeyCredentialCreationOptionsJSON = 0;
            options.pbPublicKeyCredentialCreationOptionsJSON = std::ptr::null_mut();
            options.cbAuthenticatorId = 0;
            options.pbAuthenticatorId = std::ptr::null_mut();
        }

        // 6) 调 DLL（以 windows-sys 声明的指针类型传我们自己的结构体布局）
        let mut p_att: *mut CredentialAttestation = std::ptr::null_mut();
        let hr = unsafe {
            wa::WebAuthNAuthenticatorMakeCredential(
                owner,
                &rp as *const RpEntityInformation as *const wa::WEBAUTHN_RP_ENTITY_INFORMATION,
                &user as *const UserEntityInformation as *const wa::WEBAUTHN_USER_ENTITY_INFORMATION,
                &cose_params as *const CoseCredentialParameters as *const wa::WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
                &client_data as *const ClientData as *const wa::WEBAUTHN_CLIENT_DATA,
                &options as *const MakeCredentialOptions as *const wa::WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
                &mut p_att as *mut *mut CredentialAttestation as *mut *mut wa::WEBAUTHN_CREDENTIAL_ATTESTATION,
            )
        };
        if p_att.is_null() {
            return Err(last_error("注册认证器", hr));
        }
        let res = if hr < 0 {
            Err(last_error("注册认证器", hr))
        } else {
            read_attestation(p_att, api_version, client_json, req.prf_salt.is_some())
        };
        unsafe { WebAuthNFreeCredentialAttestation(p_att as *const _) };
        res
    }

    /// 读取 `WEBAUTHN_CREDENTIAL_ATTESTATION`：先校验 `dwVersion`，只访问该版本存在的字段
    fn read_attestation(p: *const CredentialAttestation, api_version: u32, client_json: Vec<u8>, prf_requested: bool) -> Result<WebauthnRegisterOutput> {
        // 安全：p 由 DLL 返回且非空；字段布局与头文件一致
        let a = unsafe { &*p };
        // 最大可读版本：布局到 V8，但本实现只读取到 V7 字段（pHmacSecret/bThirdPartyPayment）；V8 的 dwTransports/JSON 我们不用
        if a.dwVersion == 0 || a.dwVersion > 8 {
            return Err(AppError::new(
                Code::Unsupported,
                format!("认证器返回的凭证证明结构版本 v{} 超出支持范围（期望 ≤ 8）", a.dwVersion),
            ));
        }
        let fmt = unsafe { pcwstr_to_string(a.pwszFormatType) };
        let authenticator_data = unsafe { copy_bytes(a.pbAuthenticatorData, a.cbAuthenticatorData) };
        let attestation_object = unsafe { copy_bytes(a.pbAttestationObject, a.cbAttestationObject) };
        let credential_id = unsafe { copy_bytes(a.pbCredentialId, a.cbCredentialId) };
        let mut prf_enabled = false;
        let mut prf_first: Option<Vec<u8>> = None;
        let mut prf_json: Option<String> = None;
        let mut used_transport = 0u32;

        if a.dwVersion >= 2 {
            // Extensions 仅存在但不解析（PRF 输出优先读 pHmacSecret / unsigned outputs）
        }
        if a.dwVersion >= 3 {
            used_transport = a.dwUsedTransport;
        }
        if a.dwVersion >= 5 {
            prf_enabled = a.bPrfEnabled != 0;
        }
        if a.dwVersion >= 6 {
            // unsigned extension outputs 可能是 JSON（clientExtensionResults 形态）
            let u = unsafe { copy_bytes(a.pbUnsignedExtensionOutputs, a.cbUnsignedExtensionOutputs) };
            if !u.is_empty() {
                if let Ok(s) = String::from_utf8(u) {
                    prf_json = Some(s);
                }
            }
        }
        if a.dwVersion >= 7 && !a.pHmacSecret.is_null() {
            let s = unsafe { &*a.pHmacSecret };
            if s.cb_first > 0 && !s.pb_first.is_null() {
                prf_first = Some(unsafe { std::slice::from_raw_parts(s.pb_first, s.cb_first as usize).to_vec() });
            }
        }
        // 某些实现（如未来版本/第三方）只在 JSON 里给 PRF：若未直接拿到，尝试解析 prf_json
        if prf_first.is_none() {
            if let Some(j) = &prf_json {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(j) {
                    if let Some(p) = lfem_core::webauthn::parse_prf_json(&v) {
                        prf_first = p.first;
                    }
                }
            }
        }
        // 若请求了 PRF 但结果里没有（且结构体版本不足以携带 pHmacSecret），给个明确信号由上层决定
        if prf_requested && prf_first.is_none() && a.dwVersion < 7 {
            // 不在这里报错：上层可决定继续（无 PRF 输出）或提示；注册结果仍有效
        }
        let _ = api_version;
        Ok(WebauthnRegisterOutput {
            authenticator_data,
            client_data_json: client_json,
            attestation_object,
            credential_id,
            prf_enabled,
            prf_first,
            prf_json,
            fmt,
            used_transport,
            api_version,
        })
    }

    // -- 断言 ---------------------------------------------------------------

    pub fn get_assertion(req: &WebauthnOpRequest) -> Result<WebauthnAssertionOutput> {
        if req.rp_id.is_empty() {
            return Err(AppError::new(Code::Usage, "WebAuthn RP ID 不能为空"));
        }
        if req.challenge.is_empty() {
            return Err(AppError::new(Code::Usage, "WebAuthn 挑战不能为空"));
        }
        let _sta = StaGuard::enter();
        let api_version = unsafe { WebAuthNGetApiVersionNumber() };
        let owner = resolve_owner(req.hwnd);
        if api_version < API_VERSION_4 {
            return Err(AppError::new(
                Code::Unsupported,
                format!("系统 WebAuthn API 版本过低（v{api_version}）：需要 Windows 10 1903+ 才能使用认证器"),
            ));
        }
        let client_json = build_client_data_json("webauthn.get", &req.challenge, &format!("https://{}", req.rp_id));
        let mut client_json_buf = client_json.clone();
        let w_rp_id = wide(&req.rp_id);
        let hash_alg = wide("SHA-256");
        let cred_type = wide("public-key");

        let client_data = ClientData {
            dwVersion: 1,
            cbClientDataJSON: client_json_buf.len() as u32,
            pbClientDataJSON: client_json_buf.as_mut_ptr(),
            pwszHashAlgId: hash_alg.as_ptr(),
        };

        // 允许凭证列表（allowCredentials）
        let mut allow_id = req.allow_credential_id.clone().unwrap_or_default();
        let mut allow_creds: Vec<Credential> = Vec::new();
        if !allow_id.is_empty() {
            allow_creds.push(Credential {
                dwVersion: 1,
                cbId: allow_id.len() as u32,
                pbId: allow_id.as_mut_ptr(),
                pwszCredentialType: cred_type.as_ptr(),
            });
        }
        let allow_list = Credentials {
            cCredentials: allow_creds.len() as u32,
            pCredentials: if allow_creds.is_empty() { std::ptr::null_mut() } else { allow_creds.as_mut_ptr() },
        };

        // PRF / hmac-secret 盐：缓冲区与结构体都放 Box，保证取指针后地址不再变化
        let mut prf_salt_buf: Option<Vec<u8>> = None;
        if let Some(salt) = &req.prf_salt {
            if salt.len() != 32 {
                return Err(AppError::new(Code::Usage, "WebAuthn PRF 盐必须为 32 字节"));
            }
            prf_salt_buf = Some(salt.clone());
        }
        let mut prf_salt_struct: Option<Box<HmacSecretSalt>> = prf_salt_buf.as_mut().map(|v| {
            Box::new(HmacSecretSalt { cb_first: v.len() as u32, pb_first: v.as_mut_ptr(), cb_second: 0, pb_second: std::ptr::null_mut() })
        });
        let mut salt_values: Option<HmacSecretSaltVals> = if api_version >= API_VERSION_6 {
            prf_salt_struct
                .as_mut()
                .map(|s| HmacSecretSaltVals { pGlobalHmacSalt: &mut **s, cCredWithHmacSecretSaltList: 0, pCredWithHmacSecretSaltList: std::ptr::null_mut() })
        } else {
            None
        };
        let _ = &prf_salt_buf;

        // 选项版本：API ≥ 8 用 V8（含 pHmacSecretSaltValues 与 hints 字段）；≥ 6 用 V6；否则 V4
        let get_version: u32 = if api_version >= API_VERSION_9 {
            9
        } else if api_version >= API_VERSION_8 {
            8
        } else if api_version >= API_VERSION_6 {
            6
        } else {
            4
        };
        let mut options = GetAssertionOptions {
            dwVersion: get_version,
            dwTimeoutMilliseconds: req.timeout_ms.max(1000),
            CredentialList: allow_list,
            Extensions: Extensions::default(),
            dwAuthenticatorAttachment: wa::WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY,
            dwUserVerificationRequirement: if req.require_user_verification {
                wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED
            } else {
                wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_PREFERRED
            },
            // 传的是原始 32 字节 hmac-secret/PRF 盐（而非经 WebAuthn PRF eval 转换的输入）
            dwFlags: if salt_values.is_some() { WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG } else { 0 },
            pwszU2fAppId: std::ptr::null(),
            pbU2fAppId: std::ptr::null_mut(),
            pCancellationId: std::ptr::null_mut(),
            pAllowCredentialList: std::ptr::null_mut(),
            dwCredLargeBlobOperation: 0,
            cbCredLargeBlob: 0,
            pbCredLargeBlob: std::ptr::null_mut(),
            pHmacSecretSaltValues: salt_values.as_mut().map(|s| s as *mut HmacSecretSaltVals).unwrap_or(std::ptr::null_mut()),
            bBrowserInPrivateMode: 0,
            pLinkedDevice: std::ptr::null_mut(),
            bAutoFill: 0,
            cbJsonExt: 0,
            pbJsonExt: std::ptr::null_mut(),
            cCredentialHints: 0,
            ppwszCredentialHints: std::ptr::null_mut(),
            pwszRemoteWebOrigin: std::ptr::null(),
            cbPublicKeyCredentialRequestOptionsJSON: 0,
            pbPublicKeyCredentialRequestOptionsJSON: std::ptr::null_mut(),
            cbAuthenticatorId: 0,
            pbAuthenticatorId: std::ptr::null_mut(),
        };
        if get_version < 9 {
            options.pwszRemoteWebOrigin = std::ptr::null();
            options.cbPublicKeyCredentialRequestOptionsJSON = 0;
            options.pbPublicKeyCredentialRequestOptionsJSON = std::ptr::null_mut();
            options.cbAuthenticatorId = 0;
            options.pbAuthenticatorId = std::ptr::null_mut();
        }
        if get_version < 8 {
            options.cCredentialHints = 0;
            options.ppwszCredentialHints = std::ptr::null_mut();
        }
        if get_version < 6 {
            options.pHmacSecretSaltValues = std::ptr::null_mut();
            options.bBrowserInPrivateMode = 0;
        }

        let mut p_assert: *mut Assertion = std::ptr::null_mut();
        let hr = unsafe {
            wa::WebAuthNAuthenticatorGetAssertion(
                owner,
                w_rp_id.as_ptr(),
                &client_data as *const ClientData as *const wa::WEBAUTHN_CLIENT_DATA,
                &options as *const GetAssertionOptions as *const wa::WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
                &mut p_assert as *mut *mut Assertion as *mut *mut wa::WEBAUTHN_ASSERTION,
            )
        };
        if p_assert.is_null() {
            return Err(last_error("用认证器进行断言", hr));
        }
        let res = if hr < 0 {
            Err(last_error("用认证器进行断言", hr))
        } else {
            read_assertion(p_assert, api_version, client_json)
        };
        unsafe { WebAuthNFreeAssertion(p_assert as *const _) };
        res
    }

    fn read_assertion(p: *const Assertion, api_version: u32, client_json: Vec<u8>) -> Result<WebauthnAssertionOutput> {
        let a = unsafe { &*p };
        // 布局到 V6；V7/V8 没有更多输出字段（V6 已是当前输出结构），但防御性校验
        if a.dwVersion == 0 || a.dwVersion > 6 {
            return Err(AppError::new(
                Code::Unsupported,
                format!("认证器返回的断言结构版本 v{} 超出支持范围（期望 ≤ 6）", a.dwVersion),
            ));
        }
        let authenticator_data = unsafe { copy_bytes(a.pbAuthenticatorData, a.cbAuthenticatorData) };
        let signature = unsafe { copy_bytes(a.pbSignature, a.cbSignature) };
        let credential_id = unsafe { copy_bytes(a.Credential.pbId, a.Credential.cbId) };
        let user_id = unsafe { copy_bytes(a.pbUserId, a.cbUserId) };
        let mut prf_first: Option<Vec<u8>> = None;
        let mut prf_json: Option<String> = None;
        let mut used_transport = 0u32;

        if a.dwVersion >= 2 {
            // Extensions 仅存在；PRF 输出优先读 pHmacSecret / unsigned outputs
        }
        if a.dwVersion >= 3 && !a.pHmacSecret.is_null() {
            let s = unsafe { &*a.pHmacSecret };
            if s.cb_first > 0 && !s.pb_first.is_null() {
                prf_first = Some(unsafe { std::slice::from_raw_parts(s.pb_first, s.cb_first as usize).to_vec() });
            }
        }
        if a.dwVersion >= 4 {
            used_transport = a.dwUsedTransport;
        }
        if a.dwVersion >= 5 {
            let u = unsafe { copy_bytes(a.pbUnsignedExtensionOutputs, a.cbUnsignedExtensionOutputs) };
            if !u.is_empty() {
                if let Ok(s) = String::from_utf8(u) {
                    prf_json = Some(s);
                }
            }
        }
        // V6 的 clientDataJSON 是 DLL 生成的；我们以自己构造的为准（校验时用我们传入的那份）
        // 不读取 V6 的 pbClientDataJSON / pbAuthenticationResponseJSON（layout 已包含但语义以核心校验为准）
        if prf_first.is_none() {
            if let Some(j) = &prf_json {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(j) {
                    if let Some(p) = lfem_core::webauthn::parse_prf_json(&v) {
                        prf_first = p.first;
                    }
                }
            }
        }
        let _ = api_version;
        Ok(WebauthnAssertionOutput {
            authenticator_data,
            signature,
            client_data_json: client_json,
            credential_id,
            user_id,
            prf_first,
            prf_json,
            used_transport,
            api_version,
        })
    }

    // -- 删除平台凭证（尽力而为） ---------------------------------------------

    pub fn delete_platform_credential(credential_id: &[u8]) -> Result<bool> {
        if credential_id.is_empty() {
            return Ok(false);
        }
        let api_version = unsafe { WebAuthNGetApiVersionNumber() };
        if api_version < API_VERSION_4 {
            return Ok(false);
        }
        let hr = unsafe { wa::WebAuthNDeletePlatformCredential(credential_id.len() as u32, credential_id.as_ptr()) };
        if hr >= 0 {
            return Ok(true);
        }
        // 认证器里本就没有这条凭证（或系统不支持删除）不视为错误
        let name = unsafe { pcwstr_to_string(WebAuthNGetErrorName(hr)) };
        if name == "NotAllowedError" {
            return Ok(false);
        }
        Err(describe_error(&name, hr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_data_json_is_valid_and_uses_base64url_challenge() {
        let ch = [0x01u8, 0x02, 0x03];
        let v: serde_json::Value = serde_json::from_slice(&build_client_data_json("webauthn.create", &ch, "https://lfem.local")).unwrap();
        assert_eq!(v["type"], "webauthn.create");
        assert_eq!(v["challenge"], "AQID");
        assert_eq!(v["origin"], "https://lfem.local");
        assert_eq!(v["crossOrigin"], false);
        let v2: serde_json::Value = serde_json::from_slice(&build_client_data_json("webauthn.get", &ch, "https://lfem.local")).unwrap();
        assert_eq!(v2["type"], "webauthn.get");
        // 引号被转义
        let v3: serde_json::Value = serde_json::from_slice(&build_client_data_json("webauthn.get", &ch, "https://a\"b")).unwrap();
        assert_eq!(v3["origin"], "https://a\"b");
    }

    #[test]
    fn error_mapping_is_readable() {
        let e = describe_error("NotAllowedError", 0x80090036u32 as i32);
        assert_eq!(e.code, Code::Cancel);
        assert!(e.msg.contains("Windows Hello"));
        assert!(e.msg.contains("0x80090036"));
        assert_eq!(describe_error("NotSupportedError", 0).code, Code::Unsupported);
        assert_eq!(describe_error("InvalidStateError", 0).code, Code::Trust);
        assert_eq!(describe_error("ConstraintError", 0).code, Code::Size);
        assert_eq!(describe_error("UnknownError", 0).code, Code::Auth);
    }

    #[test]
    fn api_version_guards() {
        assert!(check_api_for_register(3).is_err());
        assert!(check_api_for_register(4).is_ok());
        assert!(!check_api_for_prf_eval(7));
        assert!(check_api_for_prf_eval(8));
        assert!(check_api_for_prf_eval(9));
    }

    #[cfg(windows)]
    #[test]
    fn resolve_owner_falls_back_to_nonzero_window() {
        // 模态 WebAuthn API 以 owner=0 调用会立刻返回 NTE_INVALID_PARAMETER；兜底必须给出非 0 句柄
        let fb = imp::resolve_owner(0);
        assert!(!fb.is_null(), "resolve_owner(0) 应回退到前台/外壳/桌面窗口之一");
        // 传入有效值则原样使用
        let given = 0x1234isize;
        assert_eq!(imp::resolve_owner(given), given as *mut core::ffi::c_void);
    }

    #[test]
    fn status_never_panics() {
        // 只要求探测本身不 panic；本机 Windows 上 webauthn.dll 自 Win10 1903 起存在，API 版本应 ≥ 1
        let s = webauthn_status();
        if cfg!(windows) {
            assert!(s.api_version >= 1, "webauthn.dll 应可用，实际 API 版本 {}", s.api_version);
        } else {
            assert_eq!(s.api_version, 0);
        }
    }
}
