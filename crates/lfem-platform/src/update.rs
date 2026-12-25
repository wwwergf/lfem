//! GitHub Releases 查询：桌面端「关于 → 获取更新」的唯一网络出口。
//!
//! 设计约束（对应 `docs/THREAT_MODEL.md` 与 `docs/DESIGN_SYSTEM.md` 的「唯一联网点」）：
//! - **只在用户主动点击时调用**，应用启动、加解密、Vault、审计等任何其他路径都不碰网络；
//! - 请求固定为 `GET https://api.github.com/repos/{repo}/releases/latest`，由系统 WinHTTP 负责 TLS，
//!   不关闭证书校验、不跟随到明文 HTTP；
//! - 响应视为不可信输入：大小上限 [`MAX_BODY`]、UTF-8 校验、JSON 结构校验、字段长度上限、
//!   `html_url` 只接受 `https://github.com/` 前缀（[`ReleaseInfo::page_url`]），任何异常都只返回错误；
//! - 公开仓库匿名即可（默认 `wwwergf/lfem` 自 v0.3.0 起公开）；也可以带可选 `Authorization: Bearer <token>`
//!   （Token 只允许可见 ASCII，拒绝 CR/LF 防头注入）用于私有仓库或限流场景，
//!   401/403/404 映射为 `Code::Auth`，由界面提示配置只读 Token；
//! - 代理：优先读 `HTTPS_PROXY` / `https_proxy`（`host:port` 命名代理），否则用系统自动代理（`AUTOMATIC_PROXY`）。
//!
//! 非 Windows 平台返回 `Code::Unsupported`；JSON 解析、仓库名校验与版本比较是纯函数，可跨平台单测。

use lfem_core::{AppError, Code, Result};
use serde_json::Value;

/// 默认查询的仓库（`owner/name`）。桌面端可用环境变量 `LFEM_UPDATE_REPO` 覆盖（便于测试 / 分支构建）。
pub const DEFAULT_REPO: &str = "wwwergf/lfem";

/// 响应体上限：GitHub 单个 release 的 JSON 通常几 KB，512 KiB 足够且防止恶意大响应占内存。
pub const MAX_BODY: usize = 512 * 1024;

/// GitHub Release 最新版本的必要信息（已校验/裁剪，不含未信任的大字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// `tag_name`，如 `v0.4.0`
    pub tag: String,
    /// Release 标题（缺省时回退为 tag）
    pub name: String,
    /// 已校验的 Release 页面地址（空串 = 响应未给出合法地址）
    pub html_url: String,
    /// 发布时间（ISO 8601，可能为空）
    pub published_at: String,
    /// 是否为预发布版本（`/releases/latest` 正常不会返回预发布，仍如实保留）
    pub prerelease: bool,
}

impl ReleaseInfo {
    /// 供界面打开的 Release 页面：仅接受 `https://github.com/` 前缀且无空白/控制字符的链接，
    /// 否则退回仓库的 Releases 页面（防伪造响应把用户带去任意地址）。
    pub fn page_url(&self, repo: &str) -> String {
        let ok = self.html_url.starts_with("https://github.com/")
            && self.html_url.len() <= 512
            && !self.html_url.chars().any(|c| c.is_control() || c.is_whitespace());
        if ok {
            self.html_url.clone()
        } else {
            format!("https://github.com/{repo}/releases")
        }
    }
}

/// 校验 `owner/name`：只允许 ASCII 字母数字与 `-_.`，拒绝空段、多余斜杠、空白与控制字符（防 URL 注入）。
pub fn validate_repo(repo: &str) -> Result<()> {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(AppError::new(Code::Usage, "repository must be owner/name"));
    };
    fn seg(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 100
            && s != "."
            && s != ".."
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    }
    if !seg(owner) || !seg(name) {
        return Err(AppError::new(Code::Usage, "invalid repository name"));
    }
    Ok(())
}

/// Token 只允许可见 ASCII（GitHub PAT 为字母数字与 `_`），长度上限 512，拒绝空白/CR/LF（防请求头注入）。
fn validate_token(token: &str) -> Result<()> {
    let ok = !token.is_empty()
        && token.len() <= 512
        && token.bytes().all(|b| b.is_ascii_graphic() && b != b';');
    if !ok {
        return Err(AppError::new(Code::Usage, "invalid GitHub token"));
    }
    Ok(())
}

/// 解析 `/releases/latest` 的响应体：必须是 JSON 对象且 `tag_name` 非空。
/// 未知字段忽略；`name` / `html_url` / `published_at` / `prerelease` 缺失时给出安全缺省值。
pub fn parse_release_json(body: &str) -> Result<ReleaseInfo> {
    let v: Value = serde_json::from_str(body)
        .map_err(|e| AppError::new(Code::Format, format!("invalid release JSON: {e}")))?;
    let obj = v
        .as_object()
        .ok_or_else(|| AppError::new(Code::Format, "release payload is not an object"))?;
    let tag = obj
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::new(Code::Format, "release payload has no tag_name"))?
        .to_string();
    if tag.len() > 128 || tag.chars().any(|c| c.is_control()) {
        return Err(AppError::new(Code::Format, "release tag is too long or contains control characters"));
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(256).collect::<String>())
        .unwrap_or_else(|| tag.clone());
    let html_url = obj.get("html_url").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let published_at = obj.get("published_at").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let prerelease = obj.get("prerelease").and_then(Value::as_bool).unwrap_or(false);
    Ok(ReleaseInfo { tag, name, html_url, published_at, prerelease })
}

/// 非 2xx 状态映射：401/403/404 → `Code::Auth`（不存在、无权限、私有仓库、限流），其余 → `Code::Io`。
/// 详情带上 GitHub 的 `message` 字段（截断 200 字符）便于定位。
pub fn status_error(status: u16, body: &str) -> AppError {
    let api_msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(|s| s.chars().take(200).collect::<String>()))
        .unwrap_or_default();
    let detail = if api_msg.trim().is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {}", api_msg.trim())
    };
    let code = if matches!(status, 401 | 403 | 404) { Code::Auth } else { Code::Io };
    AppError::new(code, detail)
}

/// 语义化版本比较（够用即可的「主.次.修订」三元组）：
/// - `v`/`V` 前缀忽略；每段必须是纯数字（`+build` 元数据忽略）；缺省段按 0；
/// - 预发布后缀（`-rc1` 等）按 semver 视为低于同核心版本；
/// - 任一侧无法解析（如 `jq-1.7.1`）一律返回 `false`——宁可说「已是最新」也不误报可更新。
pub fn version_is_newer(latest: &str, current: &str) -> bool {
    fn parse(s: &str) -> Option<((u64, u64, u64), bool)> {
        let s = s.trim().trim_start_matches(|c| c == 'v' || c == 'V');
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, !p.is_empty()),
            None => (s, false),
        };
        let mut nums = [0u64; 3];
        let mut n = 0usize;
        for part in core.split('.') {
            if n >= 3 {
                break;
            }
            let p = part.split('+').next().unwrap_or(part);
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            nums[n] = p.parse().ok()?;
            n += 1;
        }
        if n == 0 {
            return None;
        }
        Some(((nums[0], nums[1], nums[2]), pre))
    }
    let (Some((lv, lpre)), Some((cv, cpre))) = (parse(latest), parse(current)) else {
        return false;
    };
    match lv.cmp(&cv) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => !lpre && cpre,
    }
}

/// 组装请求头（不含 User-Agent，它由 `WinHttpOpen` 的 agent 提供）。
fn request_headers(token: Option<&str>) -> String {
    let mut h = String::from("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n");
    if let Some(t) = token {
        h.push_str("Authorization: Bearer ");
        h.push_str(t);
        h.push_str("\r\n");
    }
    h
}

/// 查询 `repo` 的最新 Release（`GET https://api.github.com/repos/{repo}/releases/latest`）。
///
/// `token`：可选只读 Token（公开仓库可传 `None`，私有仓库或限流时使用）；`user_agent`：GitHub API 要求的 User-Agent（如 `LFEM-Desktop/0.3.0`）。
pub fn latest_release(repo: &str, token: Option<&str>, user_agent: &str) -> Result<ReleaseInfo> {
    validate_repo(repo)?;
    if let Some(t) = token {
        validate_token(t)?;
    }
    if user_agent.is_empty() || user_agent.len() > 200 || user_agent.chars().any(|c| c.is_control()) {
        return Err(AppError::new(Code::Usage, "invalid user agent"));
    }
    let path = format!("/repos/{repo}/releases/latest");
    let headers = request_headers(token);
    let (status, body) = https_get(API_HOST, &path, &headers, user_agent)?;
    if status == 200 {
        parse_release_json(&body)
    } else {
        Err(status_error(status, &body))
    }
}

const API_HOST: &str = "api.github.com";

#[cfg(windows)]
fn https_get(host: &str, path: &str, headers: &str, user_agent: &str) -> Result<(u16, String)> {
    win::https_get(host, path, headers, user_agent)
}

#[cfg(not(windows))]
fn https_get(_host: &str, _path: &str, _headers: &str, _user_agent: &str) -> Result<(u16, String)> {
    Err(AppError::new(Code::Unsupported, "release check requires Windows (WinHTTP)"))
}

#[cfg(windows)]
mod win {
    //! WinHTTP 的最小子集：一个 HTTPS GET，带超时、代理与响应大小上限。

    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NAMED_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    /// windows-sys 0.59 的 WinHTTP 绑定直接用 `*mut c_void` 作句柄，这里起个别名便于阅读。
    type HINTERNET = *mut c_void;

    /// RAII：离开作用域即关闭 WinHTTP 句柄（按依赖顺序先建后关）。
    struct Handle(HINTERNET);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_err(what: &str) -> AppError {
        let code = unsafe { GetLastError() };
        AppError::new(Code::Io, format!("WinHTTP {what} failed (error {code})"))
    }

    fn env_nonempty(name: &str) -> Option<String> {
        std::env::var(name).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// `http://127.0.0.1:7890/` → `127.0.0.1:7890`（WinHTTP 命名代理只认 `host:port`，去掉协议、路径与凭据）。
    fn proxy_hostport(raw: &str) -> String {
        let s = raw.trim();
        let s = s.split_once("://").map(|(_, r)| r).unwrap_or(s);
        let s = s.split('/').next().unwrap_or(s);
        s.rsplit_once('@').map(|(_, r)| r).unwrap_or(s).to_string()
    }

    pub fn https_get(host: &str, path: &str, headers: &str, user_agent: &str) -> Result<(u16, String)> {
        let agent = wide(user_agent);
        let proxy = env_nonempty("HTTPS_PROXY").or_else(|| env_nonempty("https_proxy"));
        let session = match proxy.as_deref().map(proxy_hostport).filter(|p| !p.is_empty()) {
            Some(hp) => {
                let pw = wide(&hp);
                unsafe {
                    WinHttpOpen(
                        agent.as_ptr(),
                        WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                        pw.as_ptr(),
                        null(),
                        0,
                    )
                }
            }
            None => unsafe {
                WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
            },
        };
        if session.is_null() {
            return Err(last_err("open session"));
        }
        let session = Handle(session);
        // 解析 5s / 连接 8s / 发送 8s / 接收 15s：避免网络不通时工作线程长期挂起
        unsafe {
            WinHttpSetTimeouts(session.0, 5_000, 8_000, 8_000, 15_000);
        }
        let hostw = wide(host);
        let connect = unsafe { WinHttpConnect(session.0, hostw.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) };
        if connect.is_null() {
            return Err(last_err("connect"));
        }
        let connect = Handle(connect);
        let verb = wide("GET");
        let pathw = wide(path);
        let request = unsafe {
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                pathw.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if request.is_null() {
            return Err(last_err("open request"));
        }
        let request = Handle(request);
        let hw = wide(headers);
        let ok = unsafe {
            WinHttpSendRequest(request.0, hw.as_ptr(), (hw.len() - 1) as u32, null(), 0, 0, 0)
        };
        if ok == 0 {
            return Err(last_err("send request"));
        }
        let ok = unsafe { WinHttpReceiveResponse(request.0, null_mut()) };
        if ok == 0 {
            return Err(last_err("receive response"));
        }
        let mut status: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                &mut status as *mut u32 as *mut c_void,
                &mut len,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(last_err("query status"));
        }
        let mut body: Vec<u8> = Vec::new();
        loop {
            let mut avail: u32 = 0;
            let ok = unsafe { WinHttpQueryDataAvailable(request.0, &mut avail) };
            if ok == 0 {
                return Err(last_err("query body size"));
            }
            if avail == 0 {
                break;
            }
            if body.len() + avail as usize > MAX_BODY {
                return Err(AppError::new(Code::Size, format!("release response exceeds {MAX_BODY} bytes")));
            }
            let mut buf = vec![0u8; avail as usize];
            let mut got: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(request.0, buf.as_mut_ptr() as *mut c_void, avail, &mut got)
            };
            if ok == 0 {
                return Err(last_err("read body"));
            }
            if got == 0 {
                break;
            }
            body.extend_from_slice(&buf[..got as usize]);
        }
        let text = String::from_utf8(body)
            .map_err(|_| AppError::new(Code::Format, "release response is not valid UTF-8"))?;
        Ok((status as u16, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "url": "https://api.github.com/repos/wwwergf/lfem/releases/1",
        "html_url": "https://github.com/wwwergf/lfem/releases/tag/v0.4.0",
        "tag_name": "v0.4.0",
        "name": "LFEM 0.4.0",
        "draft": false,
        "prerelease": false,
        "published_at": "2027-01-01T00:00:00Z",
        "body": "notes"
    }"#;

    #[test]
    fn release_json_parses_expected_fields() {
        let r = parse_release_json(SAMPLE).unwrap();
        assert_eq!(r.tag, "v0.4.0");
        assert_eq!(r.name, "LFEM 0.4.0");
        assert_eq!(r.published_at, "2027-01-01T00:00:00Z");
        assert!(!r.prerelease);
        assert_eq!(r.page_url(DEFAULT_REPO), "https://github.com/wwwergf/lfem/releases/tag/v0.4.0");
        // 缺 name 时回退 tag；缺 html_url 时 page_url 退回仓库 Releases 页
        let min = parse_release_json(r#"{"tag_name":"v1.0.0"}"#).unwrap();
        assert_eq!(min.name, "v1.0.0");
        assert_eq!(min.page_url("o/r"), "https://github.com/o/r/releases");
        // 非 github.com 的 html_url 一律不采用
        let evil = parse_release_json(r#"{"tag_name":"v9","html_url":"https://evil.example/x"}"#).unwrap();
        assert_eq!(evil.page_url("o/r"), "https://github.com/o/r/releases");
    }

    #[test]
    fn release_json_rejects_malformed_payloads() {
        for bad in ["", "not json", "[]", "{}", r#"{"tag_name":"  "}"#, r#"{"tag_name":"v1\u0000"}"#] {
            let e = parse_release_json(bad).unwrap_err();
            assert_eq!(e.code, Code::Format, "应判为格式错误：{bad:?} -> {e:?}");
        }
    }

    #[test]
    fn repo_and_token_inputs_are_validated() {
        assert!(validate_repo("wwwergf/lfem").is_ok());
        assert!(validate_repo("a/b.c-d_e").is_ok());
        for bad in ["", "lfem", "a/b/c", "/b", "a/", "a/../b", "a b/c", "a/b?x=1", "https://github.com/a/b"] {
            assert_eq!(validate_repo(bad).unwrap_err().code, Code::Usage, "应拒绝仓库名 {bad:?}");
        }
        // 校验发生在任何网络调用之前：非法 token / UA 直接 Usage 返回
        assert_eq!(latest_release("a/b", Some("bad\r\nX-Evil: 1"), "LFEM-Desktop/test").unwrap_err().code, Code::Usage);
        assert_eq!(latest_release("a/b", Some("has space"), "LFEM-Desktop/test").unwrap_err().code, Code::Usage);
        assert_eq!(latest_release("a/b", None, "").unwrap_err().code, Code::Usage);
        assert_eq!(latest_release("bad repo", None, "LFEM-Desktop/test").unwrap_err().code, Code::Usage);
    }

    #[test]
    fn status_errors_map_auth_and_carry_github_message() {
        let e = status_error(404, r#"{"message":"Not Found","status":"404"}"#);
        assert_eq!(e.code, Code::Auth);
        assert!(e.msg.contains("HTTP 404") && e.msg.contains("Not Found"), "{}", e.msg);
        assert_eq!(status_error(403, r#"{"message":"API rate limit exceeded"}"#).code, Code::Auth);
        assert_eq!(status_error(401, "").code, Code::Auth);
        assert_eq!(status_error(500, "").code, Code::Io);
        assert_eq!(status_error(502, "gateway").msg, "HTTP 502");
    }

    #[test]
    fn newer_version_comparison_handles_prefix_and_prerelease() {
        let cases = [
            ("v0.4.0", "0.3.0", true),
            ("0.3.1", "0.3.0", true),
            ("0.10.0", "0.9.9", true),
            ("1.0", "0.99.99", true),
            ("v0.3.0", "0.3.0", false),
            ("v0.2.9", "0.3.0", false),
            ("v0.3.0-rc1", "0.3.0", false),
            ("v0.3.1-rc1", "0.3.0", true),
            ("v0.3.0", "0.3.0-rc1", true),
            ("release-2026", "0.3.0", false),
            ("jq-1.7.1", "0.3.0", false),
            ("", "0.3.0", false),
            ("0.3.0+build.5", "0.3.0", false),
        ];
        for (latest, current, want) in cases {
            assert_eq!(version_is_newer(latest, current), want, "latest={latest} current={current}");
        }
    }
}
