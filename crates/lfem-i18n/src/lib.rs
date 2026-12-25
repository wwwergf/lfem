//! LFEM 轻量国际化（i18n）：零第三方依赖，仅 `std`。
//!
//! 设计（见 `docs/I18N.md` 与 `crates/lfem-i18n/i18n/README.md`）：
//! - [`Locale`]：首期支持 `zh-CN`（默认/回退）与 `en-US`；
//! - [`detect`]：`appearance.json` 的显式 `language` 优先，其次 `LFEM_LANG` → `LC_ALL` → `LANG`
//!   → Windows 系统 UI 语言 → 回退 `zh-CN`；
//! - 资源文件 `i18n/zh-CN.txt`、`i18n/en-US.txt` 以 `include_str!` 在编译期内嵌，
//!   每行 `key = value`（`#` 开头为注释；值里 `\n` `\t` `\\` 转义）；命名空间：
//!   `ui.*`（界面）、`dlg.*`（弹窗）、`guide.*`（首次引导）、`help.*`（名词解释）、
//!   `files.*`（文件类型/状态）、`app.*`（日志与提示）、`cli.*`（命令行）。
//! - 查找顺序：目标语言 → 回退 `zh-CN` → 返回 key 本身并在 debug 构建打印告警；
//! - 占位符 `{name}` 由 [`t`] 按参数表替换；两份资源的 key 集合与占位符集合必须完全一致
//!   （`cargo test -p lfem-i18n` 校验）。
//!
//! 约束：本 crate 不做任何系统/密码学逻辑，只翻「呈现层」；`E_*` 错误码、CLI 选项名、
//! JSON 键名、算法名、容器/报文标记都不在翻译范围内。

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

/// 界面语言。首期只有简体中文与英文（均为 LTR）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locale {
    ZhCn,
    EnUs,
}

/// 缺词条时的回退语言（也是默认语言，保证既有中文界面零差异）。
pub const FALLBACK: Locale = Locale::ZhCn;

/// 支持的语言列表（设置页顺序）。
pub const SUPPORTED: &[Locale] = &[Locale::ZhCn, Locale::EnUs];

/// `appearance.json` 的 `language` 字段取值：跟随系统。
pub const SETTING_SYSTEM: &str = "system";

impl Locale {
    /// 全部支持的语言（固定数组，便于 `for` 循环）。
    pub const ALL: [Locale; 2] = [Locale::ZhCn, Locale::EnUs];

    /// BCP 47 语言标签（写入 `appearance.json`、`<html lang>`、环境变量归一化用）。
    pub fn code(self) -> &'static str {
        match self {
            Locale::ZhCn => "zh-CN",
            Locale::EnUs => "en-US",
        }
    }

    /// 语言自称（语言下拉里固定用「简体中文 / English」显示，不随当前语言变化）。
    pub fn native_name(self) -> &'static str {
        match self {
            Locale::ZhCn => "简体中文",
            Locale::EnUs => "English",
        }
    }

    /// 解析语言标签：大小写不敏感，接受 `zh-CN` / `zh_CN` / `zh_CN.UTF-8` / `zh` / `en-US` / `en` 等；
    /// 只认 `zh*` 与 `en*` 前缀，其它返回 `None`。
    pub fn from_tag(tag: &str) -> Option<Locale> {
        let t = tag.trim().to_ascii_lowercase();
        // 去掉 POSIX 编码后缀（`zh_CN.UTF-8` → `zh_cn`）与 `@modifier`
        let t = t.split(['.', '@']).next().unwrap_or("");
        if t.starts_with("zh") {
            Some(Locale::ZhCn)
        } else if t.starts_with("en") {
            Some(Locale::EnUs)
        } else {
            None
        }
    }

    /// 用于 `appearance.json` 的持久化编码：`zh-CN` / `en-US`。
    pub fn setting_value(self) -> &'static str {
        self.code()
    }

    fn catalog(self) -> &'static Catalog {
        static ZH: OnceLock<Catalog> = OnceLock::new();
        static EN: OnceLock<Catalog> = OnceLock::new();
        match self {
            Locale::ZhCn => ZH.get_or_init(|| parse_catalog(ZH_CN_SRC)),
            Locale::EnUs => EN.get_or_init(|| parse_catalog(EN_US_SRC)),
        }
    }
}

impl std::fmt::Display for Locale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}

// ---------------------------------------------------------------------------
// 语言检测
// ---------------------------------------------------------------------------

/// 自动检测界面语言。
///
/// 优先级：
/// 1. `configured` 为显式的语言标签（如 `Some("en-US")`）→ 直接采用；
/// 2. `configured` 为 `None` / `Some("system")` / 空串 / 无法识别的标签 → 跟随系统：
///    `LFEM_LANG` → `LC_ALL` → `LANG`（第一个非空者，`zh*` → 中文，`en*` → 英文，其它 → 回退）；
/// 3. 以上环境变量都没设置 → Windows 系统 UI 语言（`GetUserDefaultUILanguage()`，仅 Windows）；
/// 4. 仍无法判断 → [`FALLBACK`]（`zh-CN`）。
pub fn detect(configured: Option<&str>) -> Locale {
    if let Some(c) = configured {
        let c = c.trim();
        if !c.is_empty() && !c.eq_ignore_ascii_case(SETTING_SYSTEM) {
            if let Some(l) = Locale::from_tag(c) {
                return l;
            }
        }
    }
    if let Some(tag) = first_env_lang_tag() {
        return Locale::from_tag(&tag).unwrap_or(FALLBACK);
    }
    system_ui_language().unwrap_or(FALLBACK)
}

/// 环境变量里的语言标签：按 `LFEM_LANG` → `LC_ALL` → `LANG` 取第一个非空值。
fn first_env_lang_tag() -> Option<String> {
    for var in ["LFEM_LANG", "LC_ALL", "LANG"] {
        if let Some(v) = std::env::var_os(var) {
            let s = v.to_string_lossy();
            let s = s.trim();
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

/// 操作系统界面语言（归一为 [`Locale`]）。非 Windows 平台或无法识别时返回 `None`。
pub fn system_ui_language() -> Option<Locale> {
    #[cfg(windows)]
    {
        // 零依赖：直接声明 kernel32 的 `GetUserDefaultUILanguage`，避免为一个函数拉入 windows-sys。
        // 返回值是 LANGID：低 10 位为主语言 ID（0x04 中文、0x09 英文）。
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let langid = unsafe { GetUserDefaultUILanguage() };
        match langid & 0x03ff {
            0x04 => Some(Locale::ZhCn),
            0x09 => Some(Locale::EnUs),
            _ => None,
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

// ---------------------------------------------------------------------------
// 词条目录
// ---------------------------------------------------------------------------

const ZH_CN_SRC: &str = include_str!("../i18n/zh-CN.txt");
const EN_US_SRC: &str = include_str!("../i18n/en-US.txt");

struct Catalog {
    map: HashMap<&'static str, &'static str>,
}

/// 解析 `key = value` 资源；空行与 `#` 注释跳过；重复 key 直接 panic（构建期错误）。
fn parse_catalog(src: &'static str) -> Catalog {
    let mut map: HashMap<&'static str, &'static str> = HashMap::new();
    for (ln, raw) in src.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            panic!("lfem-i18n: 资源第 {} 行缺少 `=`：{line}", ln + 1);
        };
        let key = k.trim();
        assert!(!key.is_empty(), "lfem-i18n: 资源第 {} 行 key 为空", ln + 1);
        let val = unescape(v.trim());
        let leaked: &'static str = Box::leak(val.into_boxed_str());
        if map.insert(key, leaked).is_some() {
            panic!("lfem-i18n: 资源第 {} 行重复的 key `{key}`", ln + 1);
        }
    }
    Catalog { map }
}

/// 处理值里的 `\n` / `\t` / `\s` / `\\` 转义（其它 `\x` 原样保留，兼容 Windows 路径里的反斜杠）。
/// `\s` 是显式空格：资源行首尾空白会被 trim，需要保留的首尾空格（如列表分隔符 ", "）用它表达。
fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut it = raw.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn lookup(locale: Locale, key: &'static str) -> Option<&'static str> {
    locale.catalog().map.get(key).copied()
}

/// 该语言资源里是否有这个 key（守卫与测试用）。
pub fn has(locale: Locale, key: &str) -> bool {
    locale.catalog().map.contains_key(key)
}

/// 全部 key（稳定排序，仅测试/校验用）。
pub fn keys(locale: Locale) -> Vec<&'static str> {
    let mut ks: Vec<&'static str> = locale.catalog().map.keys().copied().collect();
    ks.sort_unstable();
    ks
}

/// 取词条的原始译文（不插值、不回退）。找不到返回 `None`。
pub fn raw(locale: Locale, key: &'static str) -> Option<&'static str> {
    lookup(locale, key)
}

/// 取静态词条：返回 `&'static str`（编译期内嵌 + 首次访问缓存），零分配。
///
/// 查找顺序：目标语言 → 回退语言 [`FALLBACK`] → 返回 key 本身并在 debug 构建打印告警。
/// 带占位符的词条用 [`t`]。
pub fn ts(locale: Locale, key: &'static str) -> &'static str {
    if let Some(v) = lookup(locale, key) {
        return v;
    }
    if let Some(v) = lookup(FALLBACK, key) {
        #[cfg(debug_assertions)]
        eprintln!("[lfem-i18n] `{}` 缺少词条 `{key}`，已回退到 {}", locale.code(), FALLBACK.code());
        return v;
    }
    #[cfg(debug_assertions)]
    eprintln!("[lfem-i18n] 未知词条 `{key}`（{}）", locale.code());
    // 只在词条缺失（开发期错误）时走这里；Leak 一次避免返回悬垂引用。
    Box::leak(format!("⟦{key}⟧").into_boxed_str())
}

/// 取词条并做 `{name}` 占位符替换。
///
/// `args` 为空时等价于 `ts(locale, key).to_string()`；`args` 里的 `{key}` 按顺序替换，
/// 未提供的占位符原样保留（测试保证两份资源的占位符集合一致）。
pub fn t(locale: Locale, key: &'static str, args: &[(&str, &str)]) -> String {
    let template = ts(locale, key);
    if args.is_empty() {
        return template.to_string();
    }
    let mut out: Cow<'static, str> = Cow::Borrowed(template);
    for (name, value) in args {
        let needle = format!("{{{name}}}");
        if out.contains(needle.as_str()) {
            out = Cow::Owned(out.replace(needle.as_str(), value));
        }
    }
    out.into_owned()
}

/// 提取一段模板里出现的占位符名（升序去重；测试与守卫用）。
pub fn placeholders(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(end) = template[i + 1..].find('}') {
                let name = &template[i + 1..i + 1 + end];
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    if !out.iter().any(|x| x == name) {
                        out.push(name.to_string());
                    }
                    i = i + 1 + end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.sort();
    out
}

// ---------------------------------------------------------------------------
// 测试：检测优先级、回退、占位符、键集合一致性、助记符唯一
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn locale_tags_and_names() {
        assert_eq!(Locale::ZhCn.code(), "zh-CN");
        assert_eq!(Locale::EnUs.code(), "en-US");
        assert_eq!(Locale::ZhCn.native_name(), "简体中文");
        assert_eq!(Locale::EnUs.native_name(), "English");
        assert_eq!(Locale::from_tag("zh-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_tag("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_tag("zh-Hans-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_tag("ZH"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_tag("en-US"), Some(Locale::EnUs));
        assert_eq!(Locale::from_tag("en_GB.UTF-8"), Some(Locale::EnUs));
        assert_eq!(Locale::from_tag("EN"), Some(Locale::EnUs));
        assert_eq!(Locale::from_tag("fr-FR"), None);
        assert_eq!(Locale::from_tag("C"), None);
        assert_eq!(Locale::from_tag(""), None);
    }

    #[test]
    fn explicit_configured_locale_wins_over_environment() {
        // 显式配置（appearance.json 的 language）优先级最高，不依赖环境变量
        assert_eq!(detect(Some("en-US")), Locale::EnUs);
        assert_eq!(detect(Some("zh-CN")), Locale::ZhCn);
        assert_eq!(detect(Some(" en-us ")), Locale::EnUs);
        // 无法识别的显式值回落到自动检测路径（不应 panic）
        let l = detect(Some("xx-YY"));
        assert!(Locale::ALL.contains(&l));
    }

    #[test]
    fn interpolation_and_fallback() {
        // 占位符替换：已提供的替换，未提供的保留
        let filled = t(Locale::EnUs, "lfem.selftest.greet", &[("name", "World")]);
        assert!(!filled.contains("{name}"), "占位符应被替换：{filled}");
        assert!(filled.contains("World"), "替换后的值应包含实参：{filled}");
        // 缺词条：回退到 key 本身并带括号标记，绝不 panic
        assert_eq!(ts(Locale::EnUs, "no.such.key.exists"), "⟦no.such.key.exists⟧");
        // placeholders 提取
        assert_eq!(placeholders("a {x} b {y} {x}"), vec!["x".to_string(), "y".to_string()]);
        assert!(placeholders("plain text").is_empty());
    }

    #[test]
    fn catalogs_have_identical_key_sets_and_placeholders() {
        let zh: BTreeSet<&str> = keys(Locale::ZhCn).into_iter().collect();
        let en: BTreeSet<&str> = keys(Locale::EnUs).into_iter().collect();
        let only_zh: Vec<&&str> = zh.difference(&en).collect();
        let only_en: Vec<&&str> = en.difference(&zh).collect();
        assert!(only_zh.is_empty(), "zh-CN 有而 en-US 缺的 key：{only_zh:?}");
        assert!(only_en.is_empty(), "en-US 有而 zh-CN 缺的 key：{only_en:?}");
        let mut bad = Vec::new();
        for k in &zh {
            let z = raw(Locale::ZhCn, k).unwrap();
            let e = raw(Locale::EnUs, k).unwrap();
            if z.trim().is_empty() {
                bad.push(format!("{k}: zh-CN 为空"));
            }
            if e.trim().is_empty() {
                bad.push(format!("{k}: en-US 为空"));
            }
            if placeholders(z) != placeholders(e) {
                bad.push(format!("{k}: 占位符不一致 zh={:?} en={:?}", placeholders(z), placeholders(e)));
            }
        }
        assert!(bad.is_empty(), "词条校验失败：\n{}", bad.join("\n"));
    }

    #[test]
    fn english_catalog_has_no_untranslated_chinese() {
        // 英文资源里不应残留汉字（产品名、语言自称「简体中文」在 UI 里由 native_name 提供，不写进资源）
        let mut bad = Vec::new();
        for k in keys(Locale::EnUs) {
            let v = raw(Locale::EnUs, k).unwrap();
            if v.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3000}'..='\u{303f}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c)) {
                bad.push(format!("{k}: {v}"));
            }
        }
        assert!(bad.is_empty(), "en-US 资源里残留中文：\n{}", bad.join("\n"));
    }

    #[test]
    fn ui_copy_stays_in_product_language() {
        // 文案整改 P0（2026-12-25，`docs/DESIGN_SYSTEM.md` §5 产品词表）：
        // 界面词条不写实现信息（渲染后端 / 线程 / 磁盘路径 / 内存上限 / 控制台），
        // 不用包装词（「操作日志」「批处理」「欢迎使用」）与礼貌填充（「请」）。
        // 豁免：`help.*` 名词解释与技术详述（按需展开，允许出现路径与实现术语）、
        // `cli.*` 命令行（另一阶段接入）、关于弹窗的许可披露行（法律要求保留依赖与许可清单）。
        const EXEMPT_KEYS: &[&str] = &["ui.about.oss_value", "ui.about.icon_value"];
        const BAD_ZH: &[&str] = &[
            "渲染", "后台线程", "线程", "核心库", "DirectX", "控制台", "内存中", "进程内存", "最多 500",
            "%APPDATA%", "操作日志", "批处理", "欢迎使用", "请",
        ];
        const BAD_EN: &[&str] = &[
            "background thread", "core library", "DirectX", "console window", "renderer", "in memory",
            "up to 500", "Activity log", "Welcome to", "please", "%APPDATA%",
        ];
        let mut bad = Vec::new();
        for k in keys(Locale::ZhCn) {
            if k.starts_with("help.") || k.starts_with("cli.") || EXEMPT_KEYS.contains(&k) {
                continue;
            }
            let z = raw(Locale::ZhCn, k).unwrap();
            let e = raw(Locale::EnUs, k).unwrap();
            for pat in BAD_ZH {
                if z.contains(pat) {
                    bad.push(format!("zh-CN `{k}` 含「{pat}」：{z}"));
                }
            }
            for pat in BAD_EN {
                if e.to_ascii_lowercase().contains(&pat.to_ascii_lowercase()) {
                    bad.push(format!("en-US `{k}` 含 `{pat}`：{e}"));
                }
            }
        }
        assert!(bad.is_empty(), "界面文案出现实现信息 / 包装词（见 docs/DESIGN_SYSTEM.md §5 产品词表）：\n{}", bad.join("\n"));
    }

    #[test]
    fn menu_mnemonics_are_unique_per_language() {
        // 顶栏五个菜单的助记符（`文件(F)` 里的 `(F)`）：同一语言内不得重复
        for loc in Locale::ALL {
            let mut seen: Vec<(char, &str)> = Vec::new();
            for k in ["ui.menu.file", "ui.menu.key", "ui.menu.tools", "ui.menu.view", "ui.menu.help"] {
                let label = ts(loc, k);
                let m = mnemonic_of(label).unwrap_or_else(|| panic!("{} 菜单 `{k}` 缺少助记符括号：{label}", loc.code()));
                assert!(
                    !seen.iter().any(|(c, _)| *c == m),
                    "{} 菜单助记符 `({m})` 重复：{} 与 {k}",
                    loc.code(),
                    seen.iter().find(|(c, _)| *c == m).map(|(_, k)| *k).unwrap_or("?")
                );
                seen.push((m, k));
            }
            assert_eq!(seen.len(), 5);
        }
    }

    /// 取 `文件(F)` 末尾 `(X)` 里的字母
    fn mnemonic_of(label: &str) -> Option<char> {
        let s = label.trim_end();
        let inner = s.strip_suffix(')')?;
        let open = inner.rfind('(')?;
        let mut ch = inner[open + 1..].chars();
        let c = ch.next()?;
        if ch.next().is_some() {
            return None;
        }
        Some(c.to_ascii_uppercase())
    }
}
