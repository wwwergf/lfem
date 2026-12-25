//! 自绘图标集：Lucide 线性图标（ISC License，https://lucide.dev），内联为 SVG 掩码。
//!
//! # 来源与许可
//! - 图标路径取自 **Lucide**（`lucide-static` v1.96.0，ISC License，可商用、需保留署名）。
//!   署名见「关于本程序」与 `docs/DESIGN_SYSTEM.md`。
//! - 统一 24×24 网格、`stroke-width='2'`（窗口按钮用 1.8）、`stroke-linecap='round'`、
//!   `stroke-linejoin='round'` —— 圆头圆角，语义清晰，小尺寸下仍可辨认。
//! - 只用「不透明单色」几何（描边或实心小块）：GPUI 的 `Svg` 按 **alpha 掩码** 着色，
//!   SVG 自身颜色不参与呈现，最终颜色取元素的 `text_color`；因此必须调用
//!   `svg().data(bytes).w/h(px(size)).text_color(rgb(color))`。
//! - 图标是纯装饰：无障碍名称由所在控件（按钮 / 菜单项 / 标签）提供。

#![allow(dead_code)]

use gpui::{prelude::*, px, rgb, Svg};

macro_rules! ic_svg {
    ($d:literal) => {
        concat!(
            r#"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='#000' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'>"#,
            $d,
            "</svg>"
        )
    };
}

macro_rules! ic_svg_thin {
    ($d:literal) => {
        concat!(
            r#"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='#000' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'>"#,
            $d,
            "</svg>"
        )
    };
}

/// 常用图标（值为内联 SVG 文档；键名保持历史命名，调用点不用改）
pub mod ic {
    /// 文件夹（lucide: folder）
    pub const FOLDER: &str = ic_svg!(
        r#"<path d='M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z'/>"#
    );
    /// 普通文件（lucide: file-text）
    pub const DOC: &str = ic_svg!(
        r#"<path d='M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z'/><path d='M14 2v5a1 1 0 0 0 1 1h5'/><path d='M10 9H8'/><path d='M16 13H8'/><path d='M16 17H8'/>"#
    );
    /// 打开文件夹（lucide: folder-open）
    pub const OPEN_FILE: &str = ic_svg!(
        r#"<path d='m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2'/>"#
    );
    /// 文本页（lucide: file-text）
    pub const PAGE: &str = ic_svg!(
        r#"<path d='M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z'/><path d='M14 2v5a1 1 0 0 0 1 1h5'/><path d='M10 9H8'/><path d='M16 13H8'/><path d='M16 17H8'/>"#
    );
    /// 书本（lucide: book-open）—— 「名词解释 / 帮助」语义
    pub const BOOK_OPEN: &str = ic_svg!(
        r#"<path d='M12 5v16'/><path d='M20.001 19A2 2 0 0 0 22 17V5a2 2 0 0 0-1.999-2L16 3.002A5 5 0 0 0 12 5a5 5 0 0 0-4-2H4a2 2 0 0 0-2 2v12a2 2 0 0 0 1.999 2H8a5 5 0 0 1 4 2 5 5 0 0 1 4-2z'/>"#
    );
    /// 卷轴（lucide: scroll-text）—— 操作日志
    pub const SCROLL_TEXT: &str = ic_svg!(
        r#"<path d='M15 12h-5'/><path d='M15 8h-5'/><path d='M19 17V5a2 2 0 0 0-2-2H4'/><path d='M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3'/>"#
    );
    /// 闭锁（lucide: lock-keyhole —— 锁梁合上 + 钥匙孔）
    pub const LOCK: &str = ic_svg!(
        r#"<circle cx='12' cy='16' r='1'/><rect x='3' y='10' width='18' height='12' rx='2'/><path d='M7 10V7a5 5 0 0 1 10 0v3'/>"#
    );
    /// 开锁（lucide: lock-open —— 锁梁明显抬起，与闭锁一眼可分）
    pub const UNLOCK: &str = ic_svg!(
        r#"<rect width='18' height='11' x='3' y='11' rx='2' ry='2'/><path d='M7 11V7a5 5 0 0 1 9.9-1'/>"#
    );
    /// 信息（圆 + i）（lucide: info）
    pub const INFO: &str = ic_svg!(
        r#"<circle cx='12' cy='12' r='10'/><path d='M12 16v-4'/><path d='M12 8h.01'/>"#
    );
    /// 盾牌（lucide: shield）
    pub const SHIELD: &str = ic_svg!(
        r#"<path d='M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z'/>"#
    );
    /// 校验盾（lucide: shield-check）
    pub const CHECK_SHIELD: &str = ic_svg!(
        r#"<path d='M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z'/><path d='m9 12 2 2 4-4'/>"#
    );
    /// 加号（lucide: plus）
    pub const ADD: &str = ic_svg!(r#"<path d='M5 12h14'/><path d='M12 5v14'/>"#);
    /// 刷新（lucide: refresh-cw）
    pub const REFRESH: &str = ic_svg!(
        r#"<path d='M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8'/><path d='M21 3v5h-5'/><path d='M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16'/><path d='M8 16H3v5'/>"#
    );
    /// 设置（lucide: settings）
    pub const SETTINGS: &str = ic_svg!(
        r#"<path d='M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915'/><circle cx='12' cy='12' r='3'/>"#
    );
    /// 删除（lucide: trash-2）
    pub const DELETE: &str = ic_svg!(
        r#"<path d='M10 11v6'/><path d='M14 11v6'/><path d='M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6'/><path d='M3 6h18'/><path d='M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2'/>"#
    );
    /// 执行（lucide: play）
    pub const PLAY: &str = ic_svg!(
        r#"<path d='M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z'/>"#
    );
    /// 警告（lucide: triangle-alert）
    pub const WARN: &str = ic_svg!(
        r#"<path d='m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3'/><path d='M12 9v4'/><path d='M12 17h.01'/>"#
    );
    /// 通过（lucide: check）
    pub const ACCEPT: &str = ic_svg!(r#"<path d='M20 6 9 17l-5-5'/>"#);
    /// 复制（lucide: copy）
    pub const COPY: &str = ic_svg!(
        r#"<rect width='14' height='14' x='8' y='8' rx='2' ry='2'/><path d='M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2'/>"#
    );
    /// 保存（lucide: save）
    pub const SAVE: &str = ic_svg!(
        r#"<path d='M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z'/><path d='M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7'/><path d='M7 3v4a1 1 0 0 0 1 1h7'/>"#
    );
    /// 下箭头（lucide: chevron-down）
    pub const CHEV_DOWN: &str = ic_svg!(r#"<path d='m6 9 6 6 6-6'/>"#);
    /// 上箭头（lucide: chevron-up）
    pub const CHEV_UP: &str = ic_svg!(r#"<path d='m18 15-6-6-6 6'/>"#);
    /// 外部链接（lucide: external-link）
    pub const EXTERNAL: &str = ic_svg!(
        r#"<path d='M15 3h6v6'/><path d='M10 14 21 3'/><path d='M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6'/>"#
    );
    /// 左箭头（lucide: chevron-left）
    pub const CHEV_LEFT: &str = ic_svg!(r#"<path d='m15 18-6-6 6-6'/>"#);
    /// 右箭头（lucide: chevron-right）
    pub const CHEV_RIGHT: &str = ic_svg!(r#"<path d='m9 18 6-6-6-6'/>"#);
    /// 搜索（lucide: search）
    pub const SEARCH: &str = ic_svg!(r#"<path d='m21 21-4.34-4.34'/><circle cx='11' cy='11' r='8'/>"#);
    /// 列表（lucide: list）
    pub const PAGE_LIST: &str = ic_svg!(
        r#"<path d='M3 5h.01'/><path d='M3 12h.01'/><path d='M3 19h.01'/><path d='M8 5h13'/><path d='M8 12h13'/><path d='M8 19h13'/>"#
    );
    /// 钥匙（lucide: key-round）
    pub const KEY: &str = ic_svg!(
        r#"<path d='M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z'/>"#
    );
    /// 更多（lucide: ellipsis）
    pub const MORE: &str = ic_svg!(
        r#"<circle cx='12' cy='12' r='1'/><circle cx='19' cy='12' r='1'/><circle cx='5' cy='12' r='1'/>"#
    );
    /// 取消（lucide: x）
    pub const CANCEL: &str = ic_svg!(r#"<path d='M18 6 6 18'/><path d='m6 6 12 12'/>"#);
}

/// 窗口控制按钮图标（lucide：minus / square / copy / x）—— 线更细（1.8）以贴合系统窗口按钮观感。
pub mod win_ic {
    pub const MIN: &str = ic_svg_thin!(r#"<path d='M5 12h14'/>"#);
    pub const MAX: &str = ic_svg_thin!(r#"<rect width='18' height='18' x='3' y='3' rx='2'/>"#);
    pub const RESTORE: &str = ic_svg_thin!(
        r#"<rect width='14' height='14' x='8' y='8' rx='2' ry='2'/><path d='M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2'/>"#
    );
    pub const CLOSE: &str = ic_svg_thin!(r#"<path d='M18 6 6 18'/><path d='m6 6 12 12'/>"#);
}

/// 单个图标元素：SVG 掩码，按 `color` 着色。
///
/// `Svg` 以 **alpha 掩码** 渲染，颜色必须显式给到元素自身（`text_color`），
/// 不会从父节点继承——所以这里总是显式设置，调用点不需要再管颜色。
pub fn icon(glyph: &'static str, size: f32, color: u32) -> Svg {
    gpui::svg()
        .flex_none()
        .data(glyph.as_bytes())
        .w(px(size))
        .h(px(size))
        .text_color(rgb(color))
}
