use std::fmt;

/// 稳定的错误码语义，便于日志/审计对齐。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Format,
    Key,
    Crypto,
    Cancel,
    Expired,
    Trust,
    Size,
    Io,
    Auth,
    Revoked,
    Locked,
    Usage,
    Unsupported,
    Internal,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Format => "E_FORMAT",
            Code::Key => "E_KEY",
            Code::Crypto => "E_CRYPTO",
            Code::Cancel => "E_CANCEL",
            Code::Expired => "E_EXPIRED",
            Code::Trust => "E_TRUST",
            Code::Size => "E_SIZE",
            Code::Io => "E_IO",
            Code::Auth => "E_AUTH",
            Code::Revoked => "E_REVOKED",
            Code::Locked => "E_LOCKED",
            Code::Usage => "E_USAGE",
            Code::Unsupported => "E_UNSUPPORTED",
            Code::Internal => "E_INTERNAL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    pub code: Code,
    pub msg: String,
}

impl AppError {
    pub fn new(code: Code, msg: impl Into<String>) -> Self {
        AppError { code, msg: msg.into() }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.msg)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        let code = match e.kind() {
            UnexpectedEof | InvalidData => Code::Format,
            _ => Code::Io,
        };
        AppError::new(code, e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

/// `err!(Crypto, "chunk {} 认证失败", i)` → `AppError`
#[macro_export]
macro_rules! err {
    ($code:ident, $($arg:tt)*) => {
        $crate::error::AppError::new($crate::error::Code::$code, format!($($arg)*))
    };
}

/// `bail!(Crypto, "...")` 提前返回
#[macro_export]
macro_rules! bail {
    ($code:ident, $($arg:tt)*) => {
        return Err($crate::err!($code, $($arg)*))
    };
}
