//! 桌面端语言状态（呈现层专用，见 `docs/I18N.md`）。
//!
//! 与 `theme.rs` 的令牌同一模式：进程内 `thread_local` 当前 [`Locale`]，
//! 界面线程在启动 / 设置切换时 [`set_locale`]，渲染与文案构造只调 [`ts`] / [`t`]。
//!
//! **工作线程注意**：`thread_local` 不跨线程继承。`lfem-batch` / `lfem-job` /
//! `lfem-dialog` / `lfem-webauthn` 线程入口必须先 [`set_locale`]（取界面线程快照），
//! 否则该线程产出的结果文案会落回默认语言。
//!
//! 本模块只做「当前语言 + 取词」，不做检测（检测在 `app.rs` 启动时经
//! `lfem_i18n::detect` 完成）；`E_*` 错误码、审计事件名、JSON 键等机器标识不经过这里。

use std::cell::Cell;

pub use lfem_i18n::Locale;
use lfem_i18n::FALLBACK;

thread_local! {
    static LOCALE: Cell<Locale> = const { Cell::new(FALLBACK) };
}

/// 当前线程的界面语言（未显式设置时为回退语言 `zh-CN`）。
pub fn locale() -> Locale {
    LOCALE.with(|c| c.get())
}

/// 设置当前线程的界面语言（界面线程切换设置、工作线程入口继承快照时调用）。
pub fn set_locale(l: Locale) {
    LOCALE.with(|c| c.set(l));
}

/// 取静态词条（当前语言 → 回退 `zh-CN` → key 标记），零分配。
pub fn ts(key: &'static str) -> &'static str {
    lfem_i18n::ts(locale(), key)
}

/// 取词条并做 `{name}` 占位符替换。
pub fn t(key: &'static str, args: &[(&str, &str)]) -> String {
    lfem_i18n::t(locale(), key, args)
}
