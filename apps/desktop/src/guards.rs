//! 源码守卫（`source_checks`）：
//! 不测行为，测**代码里有没有写死不该写的东西**。
//!
//! LFEM 的规矩（见 `docs/DESIGN_SYSTEM.md`）：
//! 1. 十六进制色值只能出现在 `theme.rs`（原始色板 + 语义色定义），其它文件一律走语义令牌；
//! 2. 字号 / 圆角只能走令牌函数（`fs_sm()` / `r_md()` …），不得写裸像素；
//! 3. 组件里的 `.shadow(…)` 只能传 `elev_*` / `focus_ring()` / `ring()` 派生的值，
//!    不得手搓 `BoxShadow::new`（投影也属于规范的一部分）；
//! 4. 图标一律自绘 SVG（`icons.rs` 的 `ic_svg!` / `ic_svg_thin!`），不得退回图标字体
//!    （P1-7）；界面不得使用渐变 API（新方向：拒绝均匀渐变）；
//! 5. 键盘：`main.rs` 必须保留 Tab / Shift+Tab / Esc / Ctrl+O 绑定，且**不得**出现
//!    `enter` / `space` 绑定——gpui 0.3 对持有焦点的可点击节点内建 Enter/Space 激活，
//!    任何 keymap 绑定都会抢先吞掉该事件（P1-8）；
//! 6. 无障碍：集合控件（分段 / 页签）必须带 `aria_position_in_set` + `aria_size_of_set`，
//!    进度条必须暴露 `ProgressIndicator` + `aria_numeric_value`，标题 / 菜单 / 列表 /
//! 7. 动效（P2-D）：动画键与交互状态绑定在 `motion.rs`（`Slot / cue / select / breath_dot / looping`），
//!    视图层不得散落 `with_animation`（`AnimationExt`）；循环动画只在确有长任务时挂载
//!    （状态栏忙点 / 运行中进度条），空闲态静态就绪点；
//! 8. 原生手感（P2-E）：浮层关闭后焦点回到触发控件（`focus_return` + `is_rendered` 校验），
//!    口令错误一次性轻闪（`cue-field` / `cue-vault`），选中/打开态不依赖 hover 常显；
//!    P2 后续：文件行右键菜单（`ContextMenu` + `Shift+F10`）、破坏性分级（可逆撤销 / 不可逆确认）、
//!    空队列一句一入口与单屏引导精简。
//!    对话框 / 输入框必须给出对应 `Role`（gpui 0.3 只把「有 id 且 role ≠ GenericContainer」
//!    的节点写进无障碍树，P1-9）。
//!
//! 守卫只在 `cfg(test)` 下编译，不进发布二进制。

#[cfg(test)]
mod source_checks {
    use std::path::{Path, PathBuf};

    /// 不参与守卫的源文件（令牌定义本身 + 本文件）
    const EXEMPT: &[&str] = &["theme.rs", "guards.rs"];

    fn src_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
    }

    fn sources() -> Vec<(String, String)> {
        let mut out = Vec::new();
        let dir = src_dir();
        let rd = std::fs::read_dir(&dir).expect("读取 src 目录");
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if EXEMPT.contains(&name.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&p).expect("读取源文件");
            out.push((name, text));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// 去掉行注释，避免注释里写的示例值（`0xffffff`）误报
    fn strip_line_comments(src: &str) -> String {
        src.lines()
            .map(|l| match l.find("//") {
                Some(i) => &l[..i],
                None => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 找出所有「十六进制整数字面量」，并跳过明显不是颜色的：
    /// - 位数 < 3（`0x40` 这类掩码常量）
    /// - 6 位或 8 位且以 `0x` 开头后紧跟十六进制（颜色 / 颜色带 alpha）
    /// - 位运算魔法常量（`0x9E37_79B9` 之类的 4 位全大写）不算
    fn hex_literals(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        let chars: Vec<char> = src.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '0' && i + 1 < chars.len() && (chars[i + 1] == 'x' || chars[i + 1] == 'X') {
                let mut j = i + 2;
                while j < chars.len() && chars[j].is_ascii_hexdigit() {
                    j += 1;
                }
                let lit: String = chars[i..j].iter().collect();
                let digits = lit.len().saturating_sub(2);
                // 颜色字面量：3/4 位短色（0xabc）、6 位 RGB、8 位 RGBA
                let is_color_len = digits == 6 || digits == 8;
                if is_color_len {
                    out.push(lit);
                }
                i = j;
            } else {
                i += 1;
            }
        }
        out
    }

    #[test]
    fn colors_only_live_in_theme() {
        let mut bad = Vec::new();
        for (name, src) in sources() {
            for lit in hex_literals(&strip_line_comments(&src)) {
                bad.push(format!("{name}: {lit}"));
            }
        }
        assert!(
            bad.is_empty(),
            "以下十六进制色值写在了 theme.rs 之外（应改为语义令牌）：\n{}",
            bad.join("\n")
        );
    }

    #[test]
    fn font_sizes_and_radii_use_tokens() {
        let bad_patterns = ["text_size(px(", "rounded(px("];
        let mut bad = Vec::new();
        for (name, src) in sources() {
            for (ln, line) in strip_line_comments(&src).lines().enumerate() {
                let code = line.trim();
                for pat in bad_patterns {
                    if let Some(pos) = code.find(pat) {
                        let tail = &code[pos + pat.len()..];
                        // 令牌调用（fs_xs() / r_md() …）或 `px(…())` 形式都算合规
                        let first = tail.chars().next().unwrap_or(' ');
                        if first.is_ascii_digit() || first == '.' {
                            bad.push(format!("{name}:{}: {}", ln + 1, code));
                        }
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "以下位置的字号 / 圆角写了裸数字（应改为 fs_*() / r_*() 令牌）：\n{}",
            bad.join("\n")
        );
    }

    #[test]
    fn shadows_are_built_from_elevation_tokens() {
        let mut bad = Vec::new();
        for (name, src) in sources() {
            for (ln, line) in strip_line_comments(&src).lines().enumerate() {
                let code = line.trim();
                if code.contains("BoxShadow::new") {
                    bad.push(format!("{name}:{}: {}", ln + 1, code));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "以下位置手搓了 BoxShadow::new（应改用 elev_*() / ring() / focus_ring()）：\n{}",
            bad.join("\n")
        );
    }

    #[test]
    fn modal_widths_use_dialog_tokens() {
        // P1 语义化：`panel_sized(` 的首参必须是三个语义宽度令牌之一（`dialog_w()` / `dialog_w_wide()` /
        // `dialog_w_xl()`），不再只是「首字符不是数字」；结果抽屉的宽度上限走 `drawer_w()`。
        const ALLOWED: &[&str] = &["dialog_w()", "dialog_w_wide()", "dialog_w_xl()"];
        let mut bad = Vec::new();
        for (name, src) in sources() {
            for (ln, line) in strip_line_comments(&src).lines().enumerate() {
                let code = line.trim();
                if let Some(pos) = code.find("panel_sized(") {
                    // 跳过函数定义 `fn panel_sized(` 本身
                    if code[..pos].trim_end().ends_with("fn") {
                        continue;
                    }
                    let tail = code[pos + "panel_sized(".len()..].trim_start();
                    let arg = tail.split(',').next().unwrap_or("").trim();
                    if !ALLOWED.contains(&arg) {
                        bad.push(format!("{name}:{}: 首参 `{arg}`（应为 dialog_w() / dialog_w_wide() / dialog_w_xl()）", ln + 1));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "以下弹窗宽度没有走语义令牌：\n{}", bad.join("\n"));

        // 结果抽屉（P1 结果就地呈现）的宽度上限必须走 `drawer_w()` 令牌，不得写死像素
        let v = code_of("views.rs");
        let drawer = block_from(&v, "fn drawer_panel");
        assert!(
            drawer.contains("drawer_w()"),
            "views.rs 的 drawer_panel 没有用 drawer_w() 约束宽度上限（不得写死像素宽度）"
        );
    }

    // -----------------------------------------------------------------------
    // P1 骨架 / 视觉令牌守卫（两栏、渐进披露、就地结果、去模板化）
    // -----------------------------------------------------------------------

    #[test]
    fn each_surface_has_a_single_action_button() {
        // 每屏只有一个主色实心主按钮（`BtnKind::Action`）。注意：`BtnKind::Danger`（取消任务 / 删除）
        // 与 `BtnKind::Normal` / `Ghost` 不占名额。
        let v = code_of("views.rs");
        let count = |marker: &str| block_from(&v, marker).matches("BtnKind::Action").count();
        for (marker, label) in [
            ("pub fn render_header", "主任务区页签条（btn-start）"),
            ("fn page_vault", "密钥库主面板视图（vault-unlock）"),
            ("pub fn render_guide", "单屏引导（guide-next）"),
            ("fn modal_keygen", "生成密钥弹窗（kg-run）"),
            ("fn modal_keyinspect", "查看密钥弹窗（ki-run）"),
            ("fn page_audit", "审计主面板视图（audit-verify）"),
            ("fn modal_tool", "工具弹窗（tool-run）"),
        ] {
            let n = count(marker);
            assert_eq!(n, 1, "{label} 的 BtnKind::Action 应恰为 1 处（实际 {n} 处）");
        }
        // 文件队列空态与列表区不得再出现主按钮：空态的「添加文件」是 Normal，
        // 队列非空时页签条的「添加文件」也是 Normal（主按钮只留「开始加密」）。
        let pane = block_from(&v, "pub fn render_file_pane");
        assert_eq!(pane.matches("BtnKind::Action").count(), 0, "render_file_pane 不应出现 BtnKind::Action（空态添加入口应降为 Normal）");
        let header = block_from(&v, "pub fn render_header");
        assert!(
            header.contains("btn-empty-add") == false && header.contains("\"btn-add-files\", ic::OPEN_FILE, ts(\"ui.add_files\"), BtnKind::Normal"),
            "render_header 的「添加文件」按钮应为 BtnKind::Normal"
        );
        // 视图代码不得再引用已弃用的 `BtnKind::Primary`（与 Action 同义，保留双主按钮口子）
        assert!(!v.contains("BtnKind::Primary"), "views.rs 不应再出现 BtnKind::Primary（统一用 Action / Normal / Ghost / Danger）");
    }

    #[test]
    fn dropzone_uses_surface_and_guide_keeps_warm_paper() {
        // 拖拽区底色与主面板一致（surface），不再铺独立暖纸面色块；`paper_warm()` 只留给引导承诺条
        let v = code_of("views.rs");
        let guide = block_from(&v, "pub fn render_guide(");
        assert!(guide.contains("paper_warm()"), "引导承诺条没有使用 paper_warm() 暖纸面令牌");
        // 主工作区外壳（顶栏 / 参数卡）不得铺暖纸面
        for (marker, label) in [("pub fn render_topbar", "顶栏"), ("pub fn render_params", "参数卡")] {
            let body = block_from(&v, marker);
            assert!(!body.contains("paper_warm()"), "{label} 不应使用 paper_warm()（只留给引导承诺）");
        }
    }

    #[test]
    fn dropzone_hover_listener_lives_on_the_queue_pane() {
        // §3.1 拖放悬停反馈的落点语义：DragMoveEvent.bounds 是监听挂载元素自身的 bounds。
        // on_drag_move 必须挂在队列区容器（file-pane），contains 判定才等于「指针在队列上方」；
        // 若挂在根节点，bounds 是整窗、判定恒真，侧栏 / 参数区也会误亮。
        let v = code_of("views.rs");
        let app = code_of("app.rs");
        let pane = block_from(&v, "pub fn render_file_pane(");
        assert!(pane.contains("drag_over::<ExternalPaths>"), "队列区缺少 drag_over 悬停高亮");
        assert!(pane.contains(".on_drag_move::<ExternalPaths>(cx.listener(LfemApp::on_file_drag_move))"), "拖拽移动监听应挂在队列区容器，而非根节点");
        assert!(pane.contains("app.drag_hover"), "队列区未消费 drag_hover 悬停态");
        assert!(!app.contains(".on_drag_move::<ExternalPaths>"), "根节点不应再挂 on_drag_move（bounds 会是整窗，落点判定恒真）");
        let mv = block_from(&app, "fn on_file_drag_move(");
        assert!(mv.contains("e.bounds.contains(&e.event.position)"), "悬停回调未用队列区 bounds 判定指针位置");
        assert!(app.contains(".on_drop(cx.listener(Self::on_file_drop))"), "根节点应保留 on_drop（整窗可落，落下后自动切回工作区）");
        assert!(app.contains(".on_file_drop_exit(cx.listener(Self::on_file_drag_exit))"), "根节点应保留拖拽离窗撤高亮");
    }

    #[test]
    fn popovers_share_surface_tokens() {
        // 下拉菜单与结果抽屉（同类浮层）统一 popover surface 令牌
        let v = code_of("views.rs");
        for (marker, label) in [("fn render_menu_body", "下拉菜单面板"), ("fn drawer_panel", "结果抽屉")] {
            let body = block_from(&v, marker);
            for tok in ["popover_bg()", "popover_border()", "popover_radius()", "elev_surface()"] {
                assert!(body.contains(tok), "views.rs 的 {label} 缺少 {tok}（浮层应统一 popover surface 令牌）");
            }
        }
    }

    #[test]
    fn sidebar_and_drawer_widths_follow_tokens() {
        use crate::theme::{drawer_w, set_density, set_scale, sidebar_w, sidebar_w_max, sidebar_w_min, Density};
        let v = code_of("views.rs");
        let side = block_from(&v, "pub fn render_sidebar");
        assert!(side.contains("sidebar_w()"), "render_sidebar 的宽度没有走 sidebar_w() 令牌");
        assert!(side.contains("bg(rgb(sidebar()))"), "render_sidebar 的底色没有走 sidebar() 令牌");
        assert!(side.contains("line_soft()"), "render_sidebar 的右分隔线应收敛到 line_soft()");
        // RUI2：侧栏底色亮 #F9F9F9 / 暗 #0F0F0F（与主面板纯白 / 页面底近黑拉开一档）
        use crate::theme::{set_mode, Mode, sidebar};
        set_mode(Mode::Light);
        assert_eq!(sidebar(), 0xf9f9f9, "亮色侧栏底色应为 #F9F9F9");
        set_mode(Mode::Dark);
        assert_eq!(sidebar(), 0x0f0f0f, "暗色侧栏底色应为 #0F0F0F");
        set_mode(Mode::Light);
        // 任意缩放 / 密度下，侧栏首选宽度落在 [min, max]，且基准缩放（100%）落在 220–260 逻辑像素
        for dense in [Density::Compact, Density::Standard, Density::Comfortable] {
            set_density(dense);
            for sp in [80u16, 100, 125, 150] {
                set_scale(sp);
                let (w, lo, hi) = (sidebar_w(), sidebar_w_min(), sidebar_w_max());
                assert!(lo <= w && w <= hi, "侧栏宽度 {w} 不在 [{lo}, {hi}]（density={dense:?} scale={sp}）");
                if sp == 100 {
                    assert!((220.0..=260.0).contains(&w), "侧栏基准宽度 {w} 应在 220–260（density={dense:?}）");
                }
                assert!(drawer_w() > w, "抽屉宽度上限 {} 应大于侧栏宽度 {w}（scale={sp}）", drawer_w());
            }
        }
        set_density(Density::Standard);
        set_scale(100);
    }

    #[test]
    fn warm_paper_meets_contrast_in_both_modes() {
        // 暖纸面 #f7f5f1（暗 #1e1c19）上正文 / 标签 / 次要文字 ≥ 4.5:1，且不与 surface 同色
        use crate::theme::{self, muted, neutral, paper_warm, surface, text};
        for mode in [theme::Mode::Light, theme::Mode::Dark] {
            theme::set_mode(mode);
            let label = if mode == theme::Mode::Light { "亮色" } else { "暗色" };
            let (br, bg_, bb, _) = split_rgba(paper_warm());
            let bgc = (br, bg_, bb);
            for (name, fg) in [("text on paper_warm", text()), ("neutral on paper_warm", neutral()), ("muted on paper_warm", muted())] {
                let fg_rgb = if fg <= 0x00ff_ffff {
                    let (r, g, b, _) = split_rgba(fg);
                    (r, g, b)
                } else {
                    composite(fg, paper_warm())
                };
                let c = contrast(fg_rgb, bgc);
                assert!(c >= 4.5, "[{label}] {name} 对比度 {c:.2}:1 < 4.5:1");
            }
            assert_ne!(paper_warm(), surface(), "[{label}] paper_warm 不应与 surface 同色（暖纸面必须可辨识）");
        }
        theme::set_mode(theme::Mode::Light);
    }

    #[test]
    fn advanced_params_are_disclosed_by_default() {
        // 参数渐进披露（P1 + R02）：默认只露「加密方式」与「加密格式」；算法 / KDF / 分块 / 压缩 / Armor / PGP ZIP
        // 必须位于 `if app.adv_open { … }` 分支内，且折叠开关走 `btn-adv` → `toggle_adv`（带箭头的分组按钮，非蓝色链接）。
        let v = code_of("views.rs");
        let enc = block_from(&v, "fn params_encrypt");
        // 分支体是 `if app.adv_open {` 独占一行的块（`btn-adv` 的文案三元 `if app.adv_open { … } else { … }`
        // 也含同样前缀，故取最后一次出现）
        let cut = enc.rfind("if app.adv_open {").expect("params_encrypt 缺少 `if app.adv_open {` 高级折叠分支");
        let (basic, advanced) = enc.split_at(cut);
        assert!(basic.contains("seg-mode-"), "默认区应包含「加密方式」分段");
        assert!(basic.contains("seg-main-fmt-"), "默认区应包含「加密格式」分段");
        assert!(basic.contains("btn-adv"), "默认区应包含「高级加密参数」折叠开关");
        for pat in ["seg-alg-", "seg-kdf-", "seg-chunk-", "adv-compress", "adv-armor", "adv-pgpzip"] {
            assert!(!basic.contains(pat), "params_encrypt 默认区出现 `{pat}`（应收进「高级选项」折叠区）");
            assert!(advanced.contains(pat), "params_encrypt 高级折叠区缺少 `{pat}`");
        }
        // 选 OpenPGP 时隐藏 LFEM 专有项：KDF / 分块 / 压缩在 Container 分支内，Armor / PGP ZIP 在 else 分支内
        // 高级区内先有 `let alg_term = if app.enc_format == EncFormat::Container { … }` 的三元，再是真正的分支块；
        // 取最后一次出现以定位分支块本身
        let c = advanced.rfind("if app.enc_format == EncFormat::Container {").expect("高级区缺少 Container 分支");
        // 从 `if app.adv_open {` 之后整段按花括号配平截出（`block_from` 会先找第一个 `{`，
        // 对 `if … {` 这类条件块不适用；这里手工配平）
        let rest = &advanced[c..];
        let cont_body = braces_balanced_from(rest);
        for pat in ["seg-kdf-", "seg-chunk-", "adv-compress"] {
            assert!(cont_body.contains(pat), "Container 高级分支缺少 `{pat}`");
        }
        let after_cont = &rest[cont_body.len()..];
        // `cont_body` 已含尾 `}`，后面剩 ` else { … }`
        let else_at = after_cont.find(" else {").expect("Container 分支后缺少 ` else {`（OpenPGP 分支）");
        let else_body = braces_balanced_from(&after_cont[else_at + 1..]);
        for pat in ["adv-armor", "adv-pgpzip"] {
            assert!(else_body.contains(pat), "OpenPGP 高级分支缺少 `{pat}`");
            assert!(!cont_body.contains(pat), "Container 高级分支不应出现 `{pat}`（OpenPGP 专有）");
        }
        for pat in ["seg-kdf-", "seg-chunk-", "adv-compress"] {
            assert!(!else_body.contains(pat), "OpenPGP 高级分支不应出现 `{pat}`（LFEM 容器专有）");
        }
        // 顶栏不再重复放「操作日志」图标入口（已迁到左侧栏）
        let topbar = block_from(&v, "pub fn render_topbar");
        assert!(!topbar.contains("top-log"), "render_topbar 仍保留 top-log 图标按钮（日志入口已迁到左侧栏）");
        // 结果不再用弹窗：Modal::Result 与 modal_result 必须不存在
        assert!(!v.contains("modal_result"), "views.rs 不应再有 modal_result（结果已改为底部抽屉 render_drawer）");
    }

    #[test]
    fn geometry_identity_holds() {
        // Arke 的圆角恒等式：外角 − 内距 = 内角。LFEM 的分段控件同理：
        // 外容器圆角 r_md()，内边距 seg_pad()，则分段按钮圆角应为 segment_radius()。
        use crate::theme::{r_md, seg_pad, segment_radius};
        let eps = 0.01;
        let lhs = segment_radius() + seg_pad();
        let rhs = r_md();
        assert!(
            (lhs - rhs).abs() < eps,
            "圆角恒等式被破坏：segment_radius()+seg_pad() = {lhs}，r_md() = {rhs}"
        );
    }

    #[test]
    fn switch_geometry_is_consistent() {
        use crate::theme::{switch_h, switch_thumb, switch_travel, switch_w};
        let eps = 0.01;
        // 拇指两侧各留 3px，行程 = 轨道宽 − 拇指 − 两侧留白
        let expected = switch_w() - switch_thumb() - 6.0;
        assert!(
            (switch_travel() - expected).abs() < eps,
            "开关行程与几何不一致：travel={} expected={}",
            switch_travel(),
            expected
        );
        assert!(switch_thumb() < switch_h(), "拇指应小于轨道高度，避免溢出");
    }

    // -----------------------------------------------------------------------
    // 对比度断言（WCAG 2.1 相对亮度公式，P2-2）
    // -----------------------------------------------------------------------

    /// 把令牌值拆成 (r,g,b) 与 alpha（0–1）。
    /// LFEM 的约定：`<= 0xffffff` 是 6 位 RGB（alpha=1），`> 0xffffff` 是 8 位 RGBA。
    fn split_rgba(v: u32) -> (u8, u8, u8, f32) {
        if v <= 0x00ff_ffff {
            (((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8, 1.0)
        } else {
            (((v >> 24) & 0xff) as u8, ((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8 as f32 / 255.0)
        }
    }

    /// 把「墨色 × alpha」叠到不透明纸面上 → 实际呈现的 RGB
    fn composite(fg: u32, bg: u32) -> (u8, u8, u8) {
        let (fr, fg_, fb, fa) = split_rgba(fg);
        let (br, bg_, bb, _) = split_rgba(bg);
        let mix = |f: u8, b: u8| -> u8 { (f as f32 * fa + b as f32 * (1.0 - fa)).round().clamp(0.0, 255.0) as u8 };
        (mix(fr, br), mix(fg_, bg_), mix(fb, bb))
    }

    fn rel_lum(rgb: (u8, u8, u8)) -> f32 {
        let ch = |c: u8| -> f32 {
            let s = c as f32 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(rgb.0) + 0.7152 * ch(rgb.1) + 0.0722 * ch(rgb.2)
    }

    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
        let (la, lb) = (rel_lum(a), rel_lum(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn text_roles_meet_contrast_targets_in_both_modes() {
        use crate::theme::{self, bg, error, error_soft, muted, neutral, on_primary, placeholder, primary, surface, surface2, text, warn, warn_soft};
        for mode in [theme::Mode::Light, theme::Mode::Dark] {
            theme::set_mode(mode);
            let label = if mode == theme::Mode::Light { "亮色" } else { "暗色" };
            // 正文 / 标签：对页面底与卡片表面都要 ≥ 4.5:1
            for (name, fg, bgc) in [
                ("text on bg", text(), bg()),
                ("text on surface", text(), surface()),
                ("neutral on surface", neutral(), surface()),
                ("muted on bg", muted(), bg()),
                ("muted on surface", muted(), surface()),
                ("placeholder on surface", placeholder(), surface()),
            ] {
                // 6 位色直接取 RGB；8 位色（带 alpha）先叠到纸面上
                let fg_rgb = if fg <= 0x00ff_ffff {
                    let (r, g, b, _) = split_rgba(fg);
                    (r, g, b)
                } else {
                    composite(fg, bgc)
                };
                let (br, bg_, bb, _) = split_rgba(bgc);
                let c = contrast(fg_rgb, (br, bg_, bb));
                assert!(c >= 4.5, "[{label}] {name} 对比度 {c:.2}:1 < 4.5:1");
            }
            // 主按钮：主色底上的字 ≥ 4.5:1
            let c = contrast(composite(on_primary(), primary()), {
                let (r, g, b, _) = split_rgba(primary());
                (r, g, b)
            });
            assert!(c >= 4.5, "[{label}] on_primary on primary 对比度 {c:.2}:1 < 4.5:1");
            // 状态色（深字 + 浅底成对出现）≥ 4.5:1
            for (name, fg, bgc) in [("error on error_soft", error(), error_soft()), ("warn on warn_soft", warn(), warn_soft())] {
                let c = contrast(composite(fg, bgc), {
                    let (r, g, b, _) = split_rgba(bgc);
                    (r, g, b)
                });
                assert!(c >= 4.5, "[{label}] {name} 对比度 {c:.2}:1 < 4.5:1");
            }
            // surface 与 surface2 的层次差：不要求对比度，但必须不是同色
            assert_ne!(surface(), surface2(), "[{label}] surface 与 surface2 不应同色");
        }
        // 复位到默认亮色，避免污染其它测试
        theme::set_mode(theme::Mode::Light);
    }

    #[test]
    fn primary_button_text_is_readable_in_both_modes() {
        use crate::theme::{self, on_primary, primary};
        for mode in [theme::Mode::Light, theme::Mode::Dark] {
            theme::set_mode(mode);
            let (pr, pg, pb, _) = split_rgba(primary());
            let c = contrast(composite(on_primary(), primary()), (pr, pg, pb));
            assert!(c >= 4.5, "on_primary() 在 primary() 上对比度 {c:.2}:1 < 4.5:1（mode={mode:?}）");
        }
        theme::set_mode(theme::Mode::Light);
    }

    /// 去蓝化（2026-12-25）：主执行按钮用 `action()`（亮墨黑 / 暗浅墨）而非靛蓝，
    /// 文字对比度必须过 AA（实测亮 13.72:1 / 暗 15.43:1），悬停底色同样要过。
    #[test]
    fn action_button_text_is_readable_in_both_modes() {
        use crate::theme::{self, action, action_hover, on_action};
        for mode in [theme::Mode::Light, theme::Mode::Dark] {
            theme::set_mode(mode);
            let (ar, ag, ab, _) = split_rgba(action());
            let c = contrast(
                if on_action() <= 0x00ff_ffff {
                    let (r, g, b, _) = split_rgba(on_action());
                    (r, g, b)
                } else {
                    composite(on_action(), action())
                },
                (ar, ag, ab),
            );
            assert!(c >= 4.5, "on_action() 在 action() 上对比度 {c:.2}:1 < 4.5:1（mode={mode:?}）");
            let (hr, hg, hb, _) = split_rgba(action_hover());
            let ch = contrast(
                if on_action() <= 0x00ff_ffff {
                    let (r, g, b, _) = split_rgba(on_action());
                    (r, g, b)
                } else {
                    composite(on_action(), action_hover())
                },
                (hr, hg, hb),
            );
            assert!(ch >= 4.5, "on_action() 在 action_hover() 上对比度 {ch:.2}:1 < 4.5:1（mode={mode:?}）");
            // 「一处强色」：主执行色不得与靛蓝主色相同（否则又回到常驻蓝块）
            assert_ne!(action(), crate::theme::primary(), "action() 不应等于 primary()（去蓝化后主按钮走墨色）");
        }
        theme::set_mode(theme::Mode::Light);
    }

    /// 选中态（分段 / 页签）必须靠 表面 + 描边 + 字重，不得回退成主色实底。
    #[test]
    fn selected_states_do_not_use_primary_fill() {
        let w = code_of("widgets.rs");
        for (marker, name) in [("impl SegItem", "SegItem::build"), ("fn tab_build", "tab_build")] {
            let body = block_from(&w, marker);
            assert!(
                !body.contains("bg(rgb(primary()))") && !body.contains("bg(rgb(primary_dark()))"),
                "widgets.rs 的 {name} 仍用主色实底表达选中态（应改用 surface()/text()/line_strong()）"
            );
            assert!(
                !body.contains("rgb(primary_dark())"),
                "widgets.rs 的 {name} 仍把 primary_dark() 用作文字 / 描边色（hover 也会闪蓝）"
            );
        }
        // 队列胶囊不再切 Tone::Busy（蓝），恒走中性 + 前置墨点
        let v = code_of("views.rs");
        let header = block_from(&v, "pub fn render_header");
        assert!(
            !header.contains("Tone::Busy"),
            "views.rs 的 render_header 仍在用 Tone::Busy（蓝色）表达已选中——应改为恒 Tone::Neutral + 前置墨点"
        );
        // 顶栏品牌 Logo 已改为图片徽标（`views::logo`）：不再铺 primary() 蓝底，也不再是「LF」文字方块
        let topbar = block_from(&v, "pub fn render_topbar");
        assert!(
            topbar.contains(".child(logo(20.))"),
            "views.rs 的 render_topbar 缺少 `.child(logo(20.))`（品牌 Logo 须用图片徽标）"
        );
        let brand = topbar.split(".child(logo(20.))").next().unwrap_or("");
        assert!(
            !brand.contains("bg(gpui::rgb(primary()))") && !brand.contains("bg(rgb(action()))"),
            "views.rs 的 render_topbar 品牌徽标仍铺实色底——应改用图片 Logo"
        );
    }

    /// 应用内 Logo 资源（RUI4 / RUI5）：顶栏与首次引导头部统一使用用户提供的透明底图标图片徽标，
    /// 不再出现「LF」文字方块；亮色主题用原色深蓝 `assets/logo.png`，暗色主题切同形状提亮变体
    /// `assets/logo_dark.png`（否则深蓝在 `#17191d` 顶栏上不可读）。两张均为 256×256 RGBA PNG。
    #[test]
    fn brand_logo_uses_provided_image_asset() {
        let v = code_of("views.rs");
        for path in ["../assets/logo.png", "../assets/logo_dark.png"] {
            assert!(
                v.contains(&format!("include_bytes!(\"{path}\")")),
                "views.rs 未内嵌 `{path}`（Logo 资源路径不对）"
            );
        }
        let logo = block_from(&v, "fn logo(");
        for tok in [
            "Image::from_bytes(ImageFormat::Png",
            "img(src)",
            "object_fit(ObjectFit::Contain)",
            "mode()",
            "LOGO_DARK_PNG",
        ] {
            assert!(logo.contains(tok), "views.rs 的 logo() 缺少 `{tok}`");
        }
        let topbar = block_from(&v, "pub fn render_topbar");
        assert!(topbar.contains(".child(logo(20.))"), "顶栏品牌块未挂 logo(20.)");
        let guide = block_from(&v, "pub fn render_guide(");
        assert!(guide.contains(".child(logo(40.))"), "引导头部未挂 logo(40.)");
        for (marker, label) in [("pub fn render_topbar", "顶栏"), ("pub fn render_guide(", "引导头部")] {
            let blk = block_from(&v, marker);
            assert!(!blk.contains(".child(\"LF\")"), "{label}仍残留「LF」文字徽标（应统一用图片 Logo）");
        }
        for name in ["logo.png", "logo_dark.png"] {
            let png = std::fs::read(src_dir().join("../assets").join(name)).unwrap_or_else(|e| panic!("读取 assets/{name} 失败：{e}"));
            assert!(png.starts_with(&[0x89, b'P', b'N', b'G']), "assets/{name} 不是合法 PNG");
            assert_eq!(
                (u32::from_be_bytes([png[16], png[17], png[18], png[19]]), u32::from_be_bytes([png[20], png[21], png[22], png[23]])),
                (256, 256),
                "assets/{name} 须为 256×256"
            );
            assert_eq!(png[25], 6, "assets/{name} 须为 RGBA（透明底）PNG，实际颜色类型 {}", png[25]);
        }
    }

    /// exe / 任务栏图标（RUI5）：用户提供的 `UI区域名称.png`（白底圆角方块 + 蓝色文件/挂锁）生成多尺寸
    /// `assets/icon.ico`，经 `build.rs`（`embed-resource`）+ `icon.rc` 以资源 ID 1 编进 exe。
    /// GPUI 的 Windows 后端正是 `LoadImageW(module, 1, …)` 取窗口类图标，任务栏 / Alt+Tab 随之生效。
    #[test]
    fn exe_icon_is_embedded_from_provided_asset() {
        let manifest = std::fs::read_to_string(src_dir().join("../Cargo.toml")).expect("读取 Cargo.toml 失败");
        assert!(
            manifest.contains("[build-dependencies]") && manifest.contains("embed-resource"),
            "Cargo.toml 缺少 [build-dependencies] embed-resource（exe 图标资源无法编译）"
        );
        let build = std::fs::read_to_string(src_dir().join("../build.rs")).expect("读取 build.rs 失败");
        for tok in [
            "cargo:rerun-if-changed=icon.rc",
            "cargo:rerun-if-changed=assets/icon.ico",
            "embed_resource::compile(\"icon.rc\", embed_resource::NONE)",
            ".manifest_optional()",
            "CARGO_CFG_TARGET_OS",
        ] {
            assert!(build.contains(tok), "build.rs 缺少 `{tok}`");
        }
        let rc = std::fs::read_to_string(src_dir().join("../icon.rc")).expect("读取 icon.rc 失败");
        assert!(
            rc.contains("1 ICON \"assets/icon.ico\""),
            "icon.rc 须以资源 ID 1（IDI_APP_ICON）引用 assets/icon.ico"
        );
        let ico = std::fs::read(src_dir().join("../assets/icon.ico")).expect("读取 assets/icon.ico 失败");
        assert!(
            ico.len() > 6 && ico[0] == 0 && ico[1] == 0 && ico[2] == 1 && ico[3] == 0,
            "assets/icon.ico 不是合法 ICO（文件头须为 00 00 01 00）"
        );
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        assert!(count >= 5 && ico.len() >= 6 + count * 16, "assets/icon.ico 帧数不足或目录截断（count={count}）");
        let mut widths: Vec<u32> = (0..count)
            .map(|i| {
                let w = ico[6 + i * 16];
                if w == 0 { 256 } else { w as u32 }
            })
            .collect();
        widths.sort_unstable();
        for need in [16, 32, 48, 256] {
            assert!(widths.contains(&need), "assets/icon.ico 缺少 {need}px 帧（现有 {widths:?}）");
        }
    }

    // -----------------------------------------------------------------------
    // 图标 / 渐变 / 键盘 / 无障碍 源码守卫（P1-7 / P1-8 / P1-9）
    // -----------------------------------------------------------------------

    /// 取某个源文件的全部代码（去行注释）
    fn code_of(name: &str) -> String {
        let p = src_dir().join(name);
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读取 {name} 失败：{e}"));
        strip_line_comments(&text)
    }

    /// 从 `marker` 首次出现处起，按花括号配对截出整段（含函数体 / impl 块）。
    fn block_from<'a>(src: &'a str, marker: &str) -> &'a str {
        let Some(start) = src.find(marker) else {
            panic!("源码中找不到 `{marker}`");
        };
        let bytes = src.as_bytes();
        let Some(open) = src[start..].find('{').map(|p| start + p) else {
            panic!("`{marker}` 之后没有代码块");
        };
        let mut depth = 0i32;
        let mut i = open;
        while i < bytes.len() {
            match bytes[i] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &src[start..=i];
                    }
                }
                _ => {}
            }
            i += 1;
        }
        panic!("`{marker}` 的花括号没有闭合");
    }

    /// 从 `src` 首次出现的 `{` 起按花括号配平截出整段（适用于 `if … {` 条件块）。
    fn braces_balanced_from(src: &str) -> &str {
        let Some(open) = src.find('{') else {
            panic!("源码片段里没有 `{{`");
        };
        let bytes = src.as_bytes();
        let mut depth = 0i32;
        let mut i = open;
        while i < bytes.len() {
            match bytes[i] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &src[..=i];
                    }
                }
                _ => {}
            }
            i += 1;
        }
        panic!("花括号没有闭合");
    }

    #[test]
    fn icons_are_hand_drawn_svgs_not_an_icon_font() {
        // 图标集必须：① 每个 `pub const` 都用 ic_svg! / ic_svg_thin! 定义（宏体里是完整 <svg>…</svg>）；
        // ② 宏体带 xmlns / viewBox，收尾闭合 </svg>；③ 其它源文件不引用旧图标字体。
        // 注意：icons.rs 读原始文本（行注释剥离会把 `http://` 截断），且只检查代码行、跳过 `//!` 注释。
        let raw = std::fs::read_to_string(src_dir().join("icons.rs")).expect("读取 icons.rs");
        let mut bad = Vec::new();
        for (ln, line) in raw.lines().enumerate() {
            let code = match line.find("//") {
                Some(_) if line.trim_start().starts_with("//") => continue,
                Some(i) => &line[..i],
                None => line,
            };
            let code = code.trim();
            if code.starts_with("pub const") && !code.contains("ic_svg!") && !code.contains("ic_svg_thin!") {
                bad.push(format!("icons.rs:{}: {}", ln + 1, code));
            }
        }
        assert!(
            bad.is_empty(),
            "icons.rs 里有常量不是用 ic_svg! / ic_svg_thin! 定义的（图标必须是带 xmlns 的自绘 SVG）：\n{}",
            bad.join("\n")
        );
        let macro_body = raw.split("macro_rules! ic_svg").nth(1).expect("找不到 ic_svg 宏");
        assert!(macro_body.contains("xmlns='http://www.w3.org/2000/svg'"), "ic_svg!/ic_svg_thin! 宏体缺少 xmlns 命名空间");
        assert!(macro_body.contains("viewBox='0 0 24 24'"), "ic_svg!/ic_svg_thin! 宏体缺少 viewBox");
        assert!(macro_body.contains("</svg>"), "ic_svg!/ic_svg_thin! 宏体缺少 </svg> 闭合标签");
        // 其它源文件（去行注释后）不得再有图标字体引用；引导用的自绘图标集本身除外
        for (name, src) in sources() {
            if name == "icons.rs" {
                continue;
            }
            let code = strip_line_comments(&src);
            for pat in ["ICON_FONT", "icon_font", "Segoe MDL2"] {
                if code.contains(pat) {
                    bad.push(format!("{name}: 仍引用图标字体 `{pat}`（应改用 icons::icon()）"));
                }
            }
        }
        assert!(bad.is_empty(), "图标字体残留：\n{}", bad.join("\n"));
    }

    #[test]
    fn no_gradient_api_in_ui() {
        // 新方向：拒绝均匀渐变——界面代码里不得出现渐变构造函数
        let mut bad = Vec::new();
        for (name, src) in sources() {
            let code = strip_line_comments(&src);
            for (ln, line) in code.lines().enumerate() {
                for pat in ["linear_gradient(", "linear_color_stop(", "background_image("] {
                    if line.contains(pat) {
                        bad.push(format!("{name}:{}: {}", ln + 1, line.trim()));
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "以下位置使用了渐变 API（应改为纯色 / 层次底色）：\n{}",
            bad.join("\n")
        );
    }

    #[test]
    fn keybindings_keep_tab_escape_and_never_bind_enter() {
        // gpui 0.3：持有焦点且有 on_click 的节点内建 Enter/Space → ClickEvent::Keyboard 激活。
        // 任何 `enter` / `space` 的 keymap 绑定都会在 dispatch_action 阶段抢先匹配、吞掉事件，
        // 导致聚焦按钮按 Enter 无反应。同时 Tab / Shift+Tab / Esc / Ctrl+O 必须存在。
        let main = code_of("main.rs");
        assert!(main.contains("KeyBinding::new(\"tab\""), "main.rs 缺少 tab → TabNext 绑定");
        assert!(main.contains("KeyBinding::new(\"shift-tab\""), "main.rs 缺少 shift-tab → TabPrev 绑定");
        assert!(main.contains("KeyBinding::new(\"escape\""), "main.rs 缺少 escape → Escape 绑定");
        assert!(main.contains("KeyBinding::new(\"ctrl-o\""), "main.rs 缺少 ctrl-o → OpenPicker 绑定");
        for (ln, line) in main.lines().enumerate() {
            let code = line.trim();
            if code.contains("KeyBinding::new(") {
                for pat in ["\"enter\"", "\"space\""] {
                    assert!(
                        !code.contains(pat),
                        "main.rs:{}: 不得绑定 {pat}（会吞掉 gpui 内建的键盘激活）：{code}",
                        ln + 1
                    );
                }
            }
        }
        // 引导里的聚焦按钮本身是 Tab 停靠点（btn_icon → tab_index(0)），Enter 直接触发 on_click
        let views = code_of("views.rs");
        assert!(
            views.contains("on_click(cx.listener(LfemApp::guide_next))"),
            "views.rs 引导「下一步」按钮缺少 on_click，键盘激活失效"
        );
        // 输入框必须进 Tab 序列（显式 FocusHandle 需要 tab_stop(true)）
        let ti = code_of("text_input.rs");
        assert!(ti.contains(".tab_stop(true)"), "text_input.rs 的焦点句柄缺少 tab_stop(true)（Tab 会跳过输入框）");
    }

    #[test]
    fn interactive_controls_are_tab_stops() {
        // ① 组件工厂（build 体内）必须带 tab_index(0)：gpui 0.3 中 tab_index 才让节点进 Tab 序列并派发键盘激活。
        //    覆盖：Btn::build（btn/btn_sm/btn_icon）、IconBtn::build、link、switch_row、check_item_state、
        //    SegItem::build（seg_item/seg_item_at）、tab_build（tab/tab_at/tab_icon/tab_icon_at）、win_button、help_dot、menu_row。
        let w = code_of("widgets.rs");
        let bodies: &[(&str, &str)] = &[
            ("impl Btn", "Btn::build"),
            ("impl IconBtn", "IconBtn::build"),
            ("impl SegItem", "SegItem::build"),
            ("pub fn link", "link"),
            ("pub fn switch_row", "switch_row"),
            ("pub fn check_item_state", "check_item_state"),
            ("fn tab_build", "tab_build"),
            ("pub fn win_button", "win_button"),
            ("pub fn help_dot", "help_dot"),
            ("impl MenuRow", "MenuRow::build（menu_row）"),
        ];
        let mut bad = Vec::new();
        for (marker, name) in bodies {
            let body = block_from(&w, marker);
            if !body.contains(".tab_index(0)") {
                bad.push(format!("widgets.rs 的 {name} 缺少 .tab_index(0)"));
            }
        }
        assert!(bad.is_empty(), "可点控件工厂未进 Tab 序列：\n{}", bad.join("\n"));

        // ② 视图层里手写的可聚焦控件（含 role + aria_label 的 Button / Menu / CheckBox 宿主）必须有 tab_index(0)
        //    或显式 track_focus（行勾选框 / 密钥库行由稳定 FocusHandle 驱动）。
        let v = code_of("views.rs");
        let mut bad_v = Vec::new();
        for (ln, line) in v.lines().enumerate() {
            let code = line.trim();
            if !code.starts_with(".role(") {
                continue;
            }
            if !(code.contains("Role::Button") || code.contains("Role::Menu") || code.contains("Role::CheckBox")) {
                continue;
            }
            // 取该 .role( 所在语句往后的 14 行窗口；容器型节点（如菜单面板）没有 on_click，不算可聚焦控件
            let window: String = v.lines().skip(ln).take(14).collect::<Vec<_>>().join("\n");
            if !window.contains(".on_click(") {
                continue;
            }
            if !window.contains(".tab_index(0)") && !window.contains(".track_focus(") {
                bad_v.push(format!("views.rs:{}: {}", ln + 1, code));
            }
        }
        assert!(bad_v.is_empty(), "视图层手写控件未进 Tab 序列（应加 .tab_index(0) 或 .track_focus）：\n{}", bad_v.join("\n"));
    }

    #[test]
    fn a11y_set_and_progress_semantics_are_wired() {
        // ① 集合控件工厂必须写 aria_position_in_set + aria_size_of_set；
        // ② 视图层不再使用不带位置的分段 / 页签；
        // ③ 进度条必须走 bar_a11y / bar_live_a11y（含 ProgressIndicator + 数值范围）；
        // ④ 主要语义角色都出现在源码里；⑤ 禁止 Role::GenericContainer（gpui 会过滤掉）。
        let w = code_of("widgets.rs");
        let seg_body = block_from(&w, "impl SegItem");
        assert!(
            seg_body.contains("aria_position_in_set") && seg_body.contains("aria_size_of_set"),
            "widgets.rs 的 SegItem::build 没有写 aria_position_in_set / aria_size_of_set"
        );
        let tab_body = block_from(&w, "fn tab_build");
        assert!(
            tab_body.contains("aria_position_in_set") && tab_body.contains("aria_size_of_set"),
            "widgets.rs 的 tab_build 没有写 aria_position_in_set / aria_size_of_set"
        );
        for (marker, name) in [("pub fn bar_a11y", "bar_a11y"), ("pub fn bar_live_a11y", "bar_live_a11y")] {
            let body = block_from(&w, marker);
            assert!(
                body.contains("Role::ProgressIndicator")
                    && body.contains("aria_numeric_value")
                    && body.contains("aria_min_numeric_value")
                    && body.contains("aria_max_numeric_value"),
                "widgets.rs 的 {name} 缺少 ProgressIndicator 角色或数值范围属性"
            );
        }
        // 视图层：禁止「不带位置」的 seg_item( / tab_icon( / tab(（注意带 _at 的不匹配，因为 pat 含左括号）
        let v = code_of("views.rs");
        for (ln, line) in v.lines().enumerate() {
            let code = line.trim();
            for pat in ["seg_item(", "tab_icon(", "tab("] {
                if let Some(pos) = code.find(pat) {
                    let before = &code[..pos];
                    let prev = before.chars().next_back();
                    if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                        continue;
                    }
                    panic!(
                        "views.rs:{}: 使用了不带集合位置的 `{pat}`（应改用 seg_item_at / tab_icon_at / tab_at）：{code}",
                        ln + 1
                    );
                }
            }
        }
        // 语义角色齐全
        let all = format!("{}\n{}\n{}", code_of("widgets.rs"), v, code_of("text_input.rs"));
        for role in ["Role::Button", "Role::CheckBox", "Role::Row", "Role::List", "Role::Tab", "Role::Menu", "Role::Dialog", "Role::Heading", "Role::ProgressIndicator"] {
            assert!(all.contains(role), "源码缺少无障碍角色 {role}");
        }
        let ti = code_of("text_input.rs");
        assert!(ti.contains("Role::TextInput") && ti.contains("Role::PasswordInput"), "text_input.rs 缺少 TextInput / PasswordInput 角色");
        for (name, src) in sources() {
            if strip_line_comments(&src).contains("Role::GenericContainer") {
                panic!("{name} 使用了 Role::GenericContainer（gpui 会过滤掉该角色，节点不进无障碍树）");
            }
        }
    }
    // -----------------------------------------------------------------------
    // i18n 守卫：呈现层文案必须走词条，不得硬编码中文
    // -----------------------------------------------------------------------

    /// 提取一段源码里的字符串字面量（跳过 // 注释、char 字面量与生命周期；处理转义）。
    /// 够用即可：本仓库不用 raw string / 多行字符串写 UI 文案。
    fn string_literals(src: &str) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        for (ln, line) in src.lines().enumerate() {
            let b = line.as_bytes();
            let mut i = 0;
            while i < b.len() {
                match b[i] {
                    b'/' if i + 1 < b.len() && b[i + 1] == b'/' => break,
                    b'"' => {
                        let start = i + 1;
                        let mut j = start;
                        let mut val = String::new();
                        while j < b.len() {
                            if b[j] == b'\\' && j + 1 < b.len() {
                                val.push(b[j] as char);
                                val.push(b[j + 1] as char);
                                j += 2;
                                continue;
                            }
                            if b[j] == b'"' {
                                break;
                            }
                            val.push(b[j] as char);
                            j += 1;
                        }
                        // 逐字节收集会拆散 UTF-8：改用原切片（保留转义原样）
                        out.push((ln + 1, line[start..j.min(line.len())].to_string()));
                        i = j + 1;
                    }
                    b'\'' => {
                        // char 字面量或生命周期：char 最多 '\' + 内容 + '\''；生命周期后面是标识符
                        if i + 1 < b.len() && (b[i + 1] == b'\\' || (i + 2 < b.len() && b[i + 2] == b'\'')) {
                            i += if b[i + 1] == b'\\' { 4 } else { 3 };
                        } else {
                            i += 1;
                        }
                    }
                    _ => i += 1,
                }
            }
        }
        out
    }

    fn has_cjk(s: &str) -> bool {
        s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }

    #[test]
    fn ui_strings_go_through_the_catalog() {
        // 呈现层（视图 / 组件 / 词条门面之外的所有 UI 源文件）运行期代码里不得出现中文字面量：
        // 文案一律 `ts("key")` / `t("key", args)`，双语资源在 crates/lfem-i18n/i18n/。
        // 豁免：theme.rs / guards.rs（EXEMPT）+ i18n.rs（门面）+ help.rs（key 表）；
        // 测试模块（#[cfg(test)] 之后）与 debug expect 属于开发期文案，不在守卫范围。
        let skip_files = ["i18n.rs", "help.rs"];
        let mut bad = Vec::new();
        for (name, src) in sources() {
            if skip_files.contains(&name.as_str()) {
                continue;
            }
            // 只查运行期部分：#[cfg(test)] 起全部豁免（测试断言允许中文）
            let runtime = match src.find("#[cfg(test)]") {
                Some(i) => &src[..i],
                None => src.as_str(),
            };
            for (ln, lit) in string_literals(runtime) {
                if has_cjk(&lit) {
                    bad.push(format!("{name}:{ln}: {lit}"));
                }
            }
        }
        // 豁免：webauthn.rs 的 RP_NAME / USER_DISPLAY_NAME 是 WebAuthn 协议标识
        // （认证器弹窗里显示的 RP 名，与核心库测试 / 审计文档一致），不属于界面文案。
        bad.retain(|b| !(b.starts_with("webauthn.rs:") && (b.contains("LFEM 本地密钥库") || b.contains("LFEM 本地用户"))));
        // debug expect 的开发期提示允许中文（不进 UI）：从 bad 里剔除 expect("…") 行
        bad.retain(|b| {
            let (file, rest) = b.split_once(':').unwrap();
            let (ln, _) = rest.split_once(':').unwrap();
            let ln: usize = ln.parse().unwrap();
            let src = std::fs::read_to_string(src_dir().join(file)).unwrap();
            let line = src.lines().nth(ln - 1).unwrap_or("");
            !line.contains(".expect(")
        });
        assert!(
            bad.is_empty(),
            "呈现层出现硬编码中文（应改用 ts/t 词条，见 docs/I18N.md）：\n{}",
            bad.join("\n")
        );
    }

    #[test]
    fn every_catalog_key_used_in_desktop_exists_in_both_languages() {
        // 桌面源码里 ts("…") / t("…") 引用的 key 必须在两份资源里都存在（防拼写错误 / 漏翻译）。
        let mut bad = Vec::new();
        for (name, src) in sources() {
            let runtime = match src.find("#[cfg(test)]") {
                Some(i) => &src[..i],
                None => src.as_str(),
            };
            for key in catalog_keys(runtime) {
                for l in lfem_i18n::Locale::ALL {
                    if !lfem_i18n::has(l, &key) {
                        bad.push(format!("{name}: {key} 缺少 {} 词条", l.code()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "词条引用校验失败：\n{}", bad.join("\n"));
    }

    /// 提取 `ts("key"` / `t("key"` 里的 key（不引第三方 crate）。
    fn catalog_keys(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        let b = src.as_bytes();
        let mut i = 0;
        while i + 2 < b.len() {
            if b[i] == b'(' && b[i + 1] == b'"' && i >= 1 {
                // 前缀必须是 t 或 ts，且再往前不是标识符字符
                let (ok, name_len) = if b[i - 1] == b't' {
                    if i >= 2 && b[i - 2] == b's' {
                        (i < 3 || !(b[i - 3].is_ascii_alphanumeric() || b[i - 3] == b'_'), 2)
                    } else {
                        (i < 2 || !(b[i - 2].is_ascii_alphanumeric() || b[i - 2] == b'_'), 1)
                    }
                } else {
                    (false, 0)
                };
                if ok {
                    let q = i + 2;
                    if let Some(end) = src[q..].find('"') {
                        let key = &src[q..q + end];
                        // 只认词条 key 形态（小写字母 / 数字 / 下划线 / 点），排除普通字符串调用
                        if !key.is_empty() && key.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'.') && key.contains('.') {
                            out.push(key.to_string());
                        }
                        i = q + end + 1;
                        let _ = name_len;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out
    }

    // -----------------------------------------------------------------------
    // 动效与原生手感源码守卫（P2-D / P2-E）
    // -----------------------------------------------------------------------

    #[test]
    fn motion_is_declarative_and_views_do_not_scatter_animation_keys() {
        // ① 视图层与交互层不得直接写 `with_animation` 键（动画句柄集中在 motion.rs）；
        // ② 旧的 `mark_toggle / is_last_toggle / toggle_cue` 残留零容忍（开关已改即时切换）；
        // ③ `Switch::build` 不再按「最近一次」压暗；
        // ④ 声明式槽位确实接在约定位置：结果抽屉 / 侧栏参数 / 口令框 / 密钥库口令框；
        // ⑤ 分段与页签的选中指示层走 `motion::select`（只有 active 项挂 anim_fast）。
        let mut bad = Vec::new();
        for (name, src) in sources() {
            if name == "motion.rs" {
                continue;
            }
            let code = strip_line_comments(&src);
            for pat in ["with_animation(", "AnimationExt", "mark_toggle", "is_last_toggle", "toggle_cue"] {
                if code.contains(pat) {
                    bad.push(format!("{name}: 仍出现 `{pat}`（动画应集中在 motion.rs 的声明式入口）"));
                }
            }
        }
        assert!(bad.is_empty(), "动画句柄散落 / 旧开关动效残留：\n{}", bad.join("\n"));

        let w = code_of("widgets.rs");
        let sw = block_from(&w, "impl Switch");
        assert!(
            !sw.contains("opacity(0.85)") && !sw.contains(".opacity("),
            "widgets.rs 的 Switch::build 仍在压暗（开关应即时切换，不做透明度动画）"
        );
        let seg = block_from(&w, "impl SegItem");
        let tab = block_from(&w, "fn tab_build");
        assert!(seg.contains("motion::select("), "widgets.rs 的 SegItem::build 选中指示未走 motion::select");
        assert!(tab.contains("motion::select("), "widgets.rs 的 tab_build 选中指示未走 motion::select");

        let v = code_of("views.rs");
        for slot in [
            "motion::Slot::new(\"drawer-panel\", app.drawer_seq)",
            "motion::Slot::new(\"params-enter\"",
            "motion::Slot::new(\"cue-field\", cue_seq).cue(",
            "motion::Slot::new(\"cue-vault\", app.vault_fail_seq).cue(",
            "motion::Slot::new(\"cue-vault\", app.vault_fail_seq)",
        ] {
            assert!(v.contains(slot), "views.rs 缺少声明式动效槽位 `{slot}`");
        }
        // 抽屉替换内容必须重播入场：`show_result` 递增 `drawer_seq`
        let app = code_of("app.rs");
        let show = block_from(&app, "fn show_result(");
        assert!(show.contains("self.drawer_seq += 1"), "app.rs 的 show_result 未递增 drawer_seq（结果替换不会重播入场）");
        // 侧栏参数按视图键换槽重播入场
        let params = block_from(&v, "fn render_params(");
        assert!(params.contains("motion::Slot::new(\"params-enter\", view_key)"), "render_params 未按 view_key 换槽");
        assert!(params.contains("enter_rise(body, motion_rise())"), "render_params 未用 enter_rise(body, motion_rise())");
    }

    #[test]
    fn looping_animations_only_mount_for_long_tasks() {
        // ① 状态栏呼吸点只在 busy 分支挂 `breath_dot`，空闲态是静态就绪点；
        // ② 运行中进度条才用 `bar_live_a11y`（流光带），其它状态用静态 `bar_a11y`；
        // ③ 视图层不直接调用 `motion::pulse` / `motion::looping`（循环包装只给长任务组件用）。
        let v = code_of("views.rs");
        assert_eq!(
            v.matches("motion::breath_dot(").count(),
            1,
            "views.rs 应只有状态栏忙点一处 motion::breath_dot（循环动画只在长任务时挂载）"
        );
        assert!(!v.contains("motion::pulse("), "views.rs 不得直接挂 motion::pulse（无条件循环动画）");
        assert!(!v.contains("motion::looping("), "views.rs 不得直接挂 motion::looping（应走 bar_live_a11y）");
        let sb = block_from(&v, "fn render_statusbar(");
        let busy_at = sb.find("if busy {").expect("render_statusbar 缺少 if busy 分支");
        let dot_at = sb.find("motion::breath_dot(\"sb-dot\"").expect("render_statusbar 缺少忙点 breath_dot");
        assert!(dot_at > busy_at, "breath_dot 必须在 busy 分支内挂载");
        let busy_block = braces_balanced_from(&sb[busy_at..]);
        assert!(busy_block.contains("motion::breath_dot(\"sb-dot\""), "breath_dot 必须位于 if busy 的花括号内");

        assert_eq!(v.matches("bar_live_a11y(").count(), 1, "views.rs 只允许文件行运行态一处 bar_live_a11y");
        let prog_at = v.find("let progress_el: AnyElement = if it.status == ItemStatus::Running").expect("缺少运行态进度条分支");
        let tail = &v[prog_at..prog_at + v[prog_at..].find("};").map(|i| i + 2).unwrap_or(400)];
        let live_at = tail.find("bar_live_a11y(").expect("运行态分支缺少 bar_live_a11y");
        let else_at = tail.find("} else {").expect("运行态分支缺少 else");
        let static_at = tail.find("bar_a11y(").expect("静态分支缺少 bar_a11y");
        assert!(live_at < else_at, "bar_live_a11y 必须在 Running 分支（else 之前）");
        assert!(else_at < static_at, "非运行态必须用静态 bar_a11y");

        let w = code_of("widgets.rs");
        let live = block_from(&w, "pub fn bar_live_a11y(");
        assert!(live.contains("motion::looping("), "widgets.rs 的 bar_live_a11y 未走 motion::looping");
        assert!(live.contains("BAR_LIVE_PERIOD_MS"), "widgets.rs 的 bar_live_a11y 未绑定 BAR_LIVE_PERIOD_MS");
        let stat = block_from(&w, "pub fn bar_a11y(");
        assert!(!stat.contains("looping") && !stat.contains("bar_live"), "widgets.rs 的 bar_a11y 不得含循环动画");
    }

    #[test]
    fn overlays_return_focus_to_their_trigger() {
        // §7-6：浮层关闭后焦点回到触发控件。
        // app.rs 的返回焦点栈（take_return / pop_return / restore_menu_focus）必须接在全部关闭入口上，
        // 且只聚焦仍在当前帧渲染的句柄（`is_rendered`），避免把焦点还给已卸载的控件。
        let v = code_of("views.rs");
        let app = code_of("app.rs");
        for (marker, name) in [
            ("fn take_return(", "take_return"),
            ("fn pop_return(", "pop_return"),
            ("fn restore_menu_focus(", "restore_menu_focus"),
        ] {
            let b = block_from(&app, marker);
            let _ = name;
            assert!(
                b.contains("is_rendered(") || marker == "fn take_return(",
                "app.rs 的 {name} 未用 is_rendered 校验句柄是否仍在渲染"
            );
        }
        let pop = block_from(&app, "fn pop_return(");
        assert!(pop.contains("w.focus(&h, cx)"), "pop_return 未聚焦仍渲染的句柄");
        assert!(pop.contains("w.focus(&self.root_focus, cx)"), "pop_return 缺少根节点回落");
        assert!(pop.contains("self.need_root_focus = false"), "pop_return 未清 need_root_focus（下一拍心跳会把焦点抢回根）");

        let toggle = block_from(&app, "fn toggle_menu(");
        assert!(toggle.contains("w.focused(cx)"), "toggle_menu 打开时未记录当前焦点（菜单触发器）");
        assert!(toggle.contains("self.menu_focus ="), "toggle_menu 未保存 menu_focus");
        assert!(toggle.contains("self.restore_menu_focus(w, cx)"), "toggle_menu 关闭时未把焦点还给触发器");
        assert!(toggle.contains("self.leaving_menu = None"), "toggle_menu 打开新菜单时未丢弃旧离场幽灵（应可打断）");

        // RUI3：点菜单外部收起 —— 菜单打开时铺透明遮罩（顶栏以下整窗），左 / 右键按下即收起；
        // 不再铺整窗拖拽热区（Drag 属非客户区会吞掉空白处点击：菜单点外部收不起、任意位置左键可拖窗）。
        let backdrop = block_from(&v, "pub fn render_menu_backdrop(");
        for tok in [
            ".id(\"menu-backdrop\")",
            ".occlude()",
            "on_mouse_down(MouseButton::Left",
            "on_mouse_down(MouseButton::Right",
            "dismiss_menu_backdrop",
        ] {
            assert!(backdrop.contains(tok), "render_menu_backdrop 缺少 `{tok}`（点菜单外部应收起菜单）");
        }
        assert!(app.contains("render_menu_backdrop(cx)"), "根节点未在菜单打开时铺菜单遮罩");
        assert!(
            !app.contains("window-drag-surface"),
            "app.rs 不得再铺整窗拖拽热区（window-drag-surface 会吞掉空白处点击：菜单点外部收不起、任意位置左键都能拖窗）"
        );
        let dismiss = block_from(&app, "fn dismiss_menu_backdrop(");
        for tok in ["self.dismiss_file_menu(w, cx)", "self.snapshot_menu()", "self.restore_menu_focus(w, cx)"] {
            assert!(dismiss.contains(tok), "dismiss_menu_backdrop 缺少 `{tok}`（收起菜单并归还焦点）");
        }
        let topbar = block_from(&v, "pub fn render_topbar(");
        assert!(
            topbar.matches("window_control_area(WindowControlArea::Drag)").count() >= 2,
            "窗口拖拽应只保留在顶栏（品牌块 + 顶栏空白热区）"
        );

        let cm = block_from(&app, "fn close_modal(");
        assert!(cm.contains("std::mem::take(&mut self.focus_return)"), "close_modal 未先保存返回栈（set_modal(None) 会清栈）");
        assert!(cm.contains("self.pop_return(w, cx)"), "close_modal 未把焦点还给触发控件");
        let clh = block_from(&app, "fn close_help(");
        assert!(clh.contains("self.pop_return(w, cx)"), "close_help 未把焦点还给触发控件");
        let cd = block_from(&app, "fn close_drawer(");
        assert!(cd.contains("self.pop_return(w, cx)"), "close_drawer 未把焦点还给触发控件");
        let esc = block_from(&app, "fn on_escape(");
        assert!(esc.matches("self.pop_return(w, cx)").count() >= 3, "on_escape 的名词解释 / 弹窗 / 抽屉分支都应 pop_return");
        assert!(esc.contains("self.restore_menu_focus(w, cx)"), "on_escape 收菜单时未把焦点还给触发器");
        let dm = block_from(&app, "fn dismiss_menu(");
        assert!(dm.contains("self.restore_menu_focus(w, cx)"), "dismiss_menu 未把焦点还给触发器");
        let sm = block_from(&app, "pub(crate) fn set_modal(");
        assert!(sm.contains("self.focus_return.clear()"), "set_modal(None) 未清返回栈（自动关闭路径不应残留旧句柄）");
        assert!(sm.contains("self.menu_focus = None"), "set_modal(None) 未清 menu_focus");
        let sv = block_from(&app, "fn switch_view(");
        assert!(sv.contains("self.leaving_menu = None"), "switch_view 未丢弃菜单离场幽灵（连续切页签应可打断）");
        assert!(sv.contains("self.pass_cue = 0") && sv.contains("self.pass2_cue = 0") && sv.contains("self.dec_cue = 0"), "switch_view 未归零口令轻闪世代号（切页签不重播旧闪）");
        // 名词解释：词条 → 目录保留最初的返回焦点（不重新压栈）
        let ohi = block_from(&app, "fn open_help_index(");
        assert!(!ohi.contains("take_return") && !ohi.contains("focus_return.clear()"), "open_help_index 不应改写返回焦点栈");

        // 选中/打开态常显：hover 不覆盖打开中的菜单触发器与已选中的密钥库行
        let v = code_of("views.rs");
        assert!(
            v.contains(".hover(move |s| s.bg(rgb(if open { topbar_open() } else { topbar_hover() })))"),
            "views.rs 顶栏菜单触发器 hover 会覆盖打开态（应保持 topbar_open）"
        );
        assert!(
            v.contains("if selected { s } else { s.bg(rgb(hover()))"),
            "views.rs 密钥库列表行 hover 会覆盖选中态"
        );
        // 帮助点与名词解释入口带窗口参数（才能记录返回焦点）
        let w = code_of("widgets.rs");
        let hd = block_from(&w, "pub fn help_dot(");
        assert!(hd.contains("this.open_term(term, w, cx)"), "widgets.rs 的 help_dot 未把窗口传给 open_term（无法记录返回焦点）");
    }

    #[test]
    fn passphrase_errors_flash_the_right_field_once() {
        // P2-D：口令错误 → 对应输入框一次性轻闪（`cue`），失败原因同时写在结果抽屉 / 文件行 / 密钥库弹窗内。
        let app = code_of("app.rs");
        let cp = block_from(&app, "fn confirm_pass(");
        assert!(cp.contains("CueField::Pass)"), "confirm_pass 空口令未标记 CueField::Pass");
        assert!(cp.contains("CueField::Pass2)"), "confirm_pass 两次不一致未标记 CueField::Pass2");
        let bt = block_from(&app, "fn build_tasks(");
        assert!(bt.contains("CueField::DecPass)"), "build_tasks 解密缺凭据未标记 CueField::DecPass");
        let st = block_from(&app, "fn start_tasks(");
        for arm in ["Some(CueField::Pass) => self.pass_cue += 1", "Some(CueField::Pass2) => self.pass2_cue += 1", "Some(CueField::DecPass) => self.dec_cue += 1"] {
            assert!(st.contains(arm), "start_tasks 缺少轻闪分派：{arm}");
        }
        let jf = block_from(&app, "struct JobFailure");
        assert!(jf.contains("code: Code"), "JobFailure 未保留错误码（无法区分口令错与其它失败）");
        let jfi = block_from(&app, "impl From<AppError> for JobFailure");
        assert!(jfi.contains("code: e.code"), "JobFailure::from 未转存 AppError.code");
        assert!(app.contains("Done { id: Option<u64>, result: Result<String, JobFailure>"), "JobMsg::Done 未携带 JobFailure");
        assert!(app.matches("map_err(JobFailure::from)").count() >= 2, "后台任务完成消息未统一转成 JobFailure");
        let hm = block_from(&app, "fn handle_msg(");
        assert!(
            hm.contains("matches!(e.code, Code::Crypto | Code::Auth | Code::Key)"),
            "handle_msg 未按错误码判定解密口令错误"
        );
        assert!(hm.contains("self.dec_cue += 1"), "handle_msg 解密口令错误未触发 dec_cue 轻闪");
        assert!(hm.contains("it.message = e.text.clone()"), "失败原因未写到文件行 message（应就近呈现）");

        let vu = block_from(&app, "fn vault_unlock_or_create(");
        assert!(vu.contains("e.code == Code::Auth"), "vault_unlock_or_create 未区分主口令错误（Code::Auth）");
        assert!(vu.contains("app.err.vault_bad_pass"), "vault_unlock_or_create 未用新词条说明主口令错误与下一步");
        assert!(vu.contains("self.vault_fail_seq += 1"), "vault_unlock_or_create 失败未递增 vault_fail_seq");
        assert!(vu.contains("self.vault_error = None") && vu.contains("self.vault_fail_seq = 0"), "vault_unlock_or_create 成功未清错误行与轻闪世代");
        assert!(
            app.matches("self.vault_fail_seq = 0;").count() >= 4,
            "open_vault / vault_lock / vault_reload / 解锁成功 都应清零 vault_fail_seq（重开弹窗不重播上一次轻闪）"
        );

        let v = code_of("views.rs");
        let pf = block_from(&v, "fn param_field(");
        assert!(pf.contains("motion::Slot::new(\"cue-field\", cue_seq).cue("), "param_field 未用 Slot 槽位挂轻闪");
        assert!(pf.contains("if cue_seq == 0"), "param_field 应在 cue_seq == 0 时不挂动画（从未出错不装动画）");
        let mv = block_from(&v, "fn page_vault(");
        assert!(mv.contains("app.vault_error.clone()"), "page_vault 未渲染 vault_error 行内错误");
        assert!(mv.contains("app.vault_fail_seq == 0"), "page_vault 应在 vault_fail_seq == 0 时不挂轻闪");
        // 三个口令字段都传了各自的世代号
        for call in [
            "app.pass_cue, cx)",
            "app.pass2_cue, cx)",
            "app.dec_cue, cx)",
        ] {
            assert!(v.contains(call), "views.rs 口令字段未传世代号：{call}");
        }
    }

    #[test]
    fn major_commands_have_menu_or_shortcut_paths() {
        // §9 验收：全部主要命令有菜单或快捷键路径。菜单行的处理函数必须真实存在并可调用。
        let app = code_of("app.rs");
        let rows = block_from(&app, "pub(crate) fn menu_rows(");
        let handlers = [
            "m_add_files", "m_remove_done", "m_clear_files", "m_quit",
            "m_keygen", "m_key_inspect", "m_vault", "m_audit",
            "m_tab_enc", "m_tab_dec", "m_settings",
            "m_tool_sign", "m_tool_verify", "m_tool_hash", "m_tool_merkle", "m_tool_check", "m_tool_inspect",
            "m_log", "m_export_log", "m_clear_log",
            "m_help", "m_guide", "m_about",
        ];
        let mut bad = Vec::new();
        for h in handlers {
            if !rows.contains(&format!("LfemApp::{h}")) {
                bad.push(format!("menu_rows 缺少命令入口 LfemApp::{h}"));
            }
            if !app.contains(&format!("fn {h}(")) {
                bad.push(format!("app.rs 缺少处理函数 fn {h}(（菜单项指向不存在的命令）"));
            }
        }
        assert!(bad.is_empty(), "主要命令入口不完整：\n{}", bad.join("\n"));
        assert!(rows.contains("\"Ctrl+O\""), "menu_rows 的「添加文件」未标快捷键 Ctrl+O（与 keymap 一致）");
        let main = code_of("main.rs");
        assert!(main.contains("KeyBinding::new(\"ctrl-o\""), "main.rs 缺少 Ctrl+O 快捷键路径");
        let v = code_of("views.rs");
        // 侧栏导航与主任务页签也能切到工作区两个视图（菜单之外的直达路径）
        assert!(v.contains("this.switch_view("), "views.rs 缺少页签直接切换路径");
        assert!(v.contains("this.nav_to("), "views.rs 缺少侧栏导航直接路径");
    }

    /// P2 后续（§7-2/§7-3）：文件行右键菜单与键盘路径、行内动作克制、命令与行内同源
    #[test]
    fn file_rows_have_context_menu_and_restrained_inline_actions() {
        let app = code_of("app.rs");
        let v = code_of("views.rs");
        let main = code_of("main.rs");
        for marker in [
            "struct FileMenuAnchor",
            "fn clamp_file_menu(",
            "fn open_file_menu(",
            "fn dismiss_file_menu(",
            "fn on_open_file_menu(",
            "fn file_menu_rows(",
            "fn fm_cancel(",
            "fn fm_remove(",
        ] {
            assert!(app.contains(marker), "app.rs 缺少右键菜单基础设施 `{marker}`");
        }
        assert!(
            main.contains("KeyBinding::new(\"shift-f10\", OpenFileMenu, None)"),
            "main.rs 缺少 Shift+F10 右键菜单键盘路径"
        );
        assert!(app.contains(".on_action(cx.listener(Self::on_open_file_menu))"), "Render 未挂 OpenFileMenu");
        assert!(app.contains("crate::views::render_open_context_menu(self, cx)"), "Render 未渲染文件行右键菜单");
        // 右键菜单按状态给出作用于当前文件的命令，动词复用同一套词条
        let rows = block_from(&app, "pub(crate) fn file_menu_rows(");
        for key in [
            "ts(\"ui.common.cancel\")",
            "ts(\"ui.file.retry\")",
            "ts(\"ui.file.view\")",
            "ts(\"ui.file.copy\")",
            "ts(\"ui.file.reveal\")",
            "ts(\"ui.file.reveal_source\")",
            "ts(\"ui.file.remove\")",
        ] {
            assert!(rows.contains(key), "file_menu_rows 缺少 `{key}`");
        }
        let last_impl = &app[app.rfind("impl LfemApp {").expect("impl LfemApp 缺失")..];
        let impl_block = block_from(last_impl, "impl LfemApp {\n    fn fm_cancel");
        for call in [
            "self.cancel_running(e, w, cx)",
            "self.retry_item(id, cx)",
            "self.view_result(id, w, cx)",
            "self.copy_result(id, cx)",
            "self.reveal_item(id, cx)",
            "self.remove_item(id, cx)",
        ] {
            assert!(impl_block.contains(call), "右键菜单未复用行内命令 `{call}`");
        }
        // 右键菜单面板与顶栏下拉共用 popover 四令牌与可打断入场/离场
        let ctx = block_from(&v, "pub fn render_open_context_menu(");
        for tok in ["popover_bg()", "popover_border()", "popover_radius()", "elev_surface()", "motion::menu_in(", "wrap_still(", ".occlude()", "Role::Menu", "crate::app::file_menu_rows(it)"] {
            assert!(ctx.contains(tok), "render_open_context_menu 缺少 `{tok}`");
        }
        // 文件行右键聚焦行并开菜单；行内只留主操作 + 移除，复制/定位移入右键菜单
        let row = block_from(&v, "fn file_row(");
        assert!(row.contains(".on_mouse_down(MouseButton::Right,"), "file_row 未绑定右键菜单");
        assert!(row.contains("this.open_file_menu(id,"), "file_row 未调用 open_file_menu");
        assert!(row.contains("w.focus(&h, cx)"), "右键打开前未聚焦该行（关闭后无法回焦点）");
        assert!(!row.contains("act-copy-"), "复制结果属次要命令，应只在右键菜单");
    }

    /// P2 后续（§7-4）：可逆操作直接执行并给撤销，不可逆操作弹带具体对象与后果的确认
    #[test]
    fn destructive_actions_are_graded_and_reversible_ones_offer_undo() {
        let app = code_of("app.rs");
        let v = code_of("views.rs");
        for marker in [
            "pub(crate) enum QueueUndo",
            "undo_queue: Option<QueueUndo>",
            "pub(crate) fn apply_queue_undo(",
            "pub(crate) fn undo_queue_action(",
            "Some(QueueUndo::Clear(",
            "Some(QueueUndo::Remove {",
            "Some(QueueUndo::RemoveDone(",
            "pub(crate) enum ConfirmKind",
            "Confirm(ConfirmModal)",
            "pub(crate) fn confirm_execute(",
            "fn do_vault_revoke(",
            "fn confirm_back(&self)",
            "pub(crate) fn do_clear_log(",
        ] {
            assert!(app.contains(marker), "app.rs 缺少破坏性分级设施 `{marker}`");
        }
        assert!(app.matches("self.undo_queue = None;").count() >= 2, "新文件入队 / 开始任务未让旧撤销失效");
        let pane = block_from(&v, "pub fn render_file_pane(");
        assert!(pane.contains("app.undo_queue.as_ref()") && pane.contains("lnk-undo"), "文件面板缺少撤销条");
        // 不可逆入口不直接执行：先弹 Modal::Confirm(ConfirmKind::…)
        // 清空日志统一走 request_clear_log（菜单 m_clear_log 与日志主面板页头共用同一确认路径）
        let clear_log = block_from(&app, "fn request_clear_log(");
        assert!(clear_log.contains("Modal::Confirm(ConfirmModal { kind: ConfirmKind::ClearLog"), "request_clear_log 未走确认");
        assert!(!clear_log.contains("self.log.clear()"), "request_clear_log 不应直接清空日志");
        let m_clear = block_from(&app, "fn m_clear_log(");
        assert!(m_clear.contains("self.request_clear_log("), "m_clear_log 未复用统一确认入口");
        let page_log = block_from(&v, "fn page_log(");
        assert!(page_log.contains("this.request_clear_log("), "日志主面板的清空未走统一确认入口");
        let revoke = block_from(&app, "pub(crate) fn vault_revoke(");
        assert!(revoke.contains("Modal::Confirm(ConfirmModal { kind: ConfirmKind::RevokeKey"), "vault_revoke 未走确认");
        assert!(revoke.contains("self.modal.take().map(Box::new)"), "吊销确认未记住来源弹窗");
        assert!(!revoke.contains("v.revoke_key("), "vault_revoke 不应直接吊销密钥");
        assert!(block_from(&app, "fn do_vault_revoke(").contains("v.revoke_key("), "do_vault_revoke 未执行吊销");
        assert!(block_from(&app, "pub(crate) fn do_clear_log(").contains("self.log.clear()"), "do_clear_log 未执行清空");
        let confirm = block_from(&app, "pub(crate) fn confirm_execute(");
        assert!(confirm.contains("self.do_vault_revoke(") && confirm.contains("self.do_clear_log("), "confirm_execute 未分派执行");
        assert!(confirm.contains("if let Some(back) = back"), "确认执行后未回到来源弹窗");
        let modal = block_from(&v, "fn modal_confirm(");
        assert!(modal.contains("kind.body()") && modal.contains("kind.action()") && modal.contains("BtnKind::Danger"), "确认弹窗缺少具体后果或具体动词");
        let zh = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/lfem-i18n/i18n/zh-CN.txt")).unwrap();
        assert!(zh.contains("app.confirm.revoke.body = 吊销密钥 {id}"), "吊销确认文案未指名密钥 id");
        assert!(zh.contains("app.confirm.clear_log.body = 清空本次运行的 {n} 条日志"), "清空日志确认文案未指名条数");
        assert!(!zh.contains("确定吗"), "确认弹窗不应出现泛化「确定吗」");
    }

    /// P2 后续（§7-5）：空队列一句 + 一个明确入口，单屏引导承诺不重复；
    /// RUI2：拖放区域去框（无虚线 / 无独立底色）、在主内容面板中左右居中（文字与控件）。
    #[test]
    fn empty_state_and_guide_stay_minimal() {
        let v = code_of("views.rs");
        let pane = block_from(&v, "pub fn render_file_pane(");
        let at = pane.find("if total == 0 {").expect("空态分支缺失");
        let empty = braces_balanced_from(&pane[at..]);
        for tok in ["ts(\"ui.empty.title\")", "ts(\"ui.empty.desc\")", "btn-empty-add", ".items_center()", ".text_center()"] {
            assert!(empty.contains(tok), "空态缺少 `{tok}`（文字与控件居中）");
        }
        for bad in [
            "paper_warm()", "drop_bg()", "border_dashed()", "border_1()", "border_2()",
            "ui.empty.note", "ui.empty.tip", "ic::FOLDER", "w(px(40.))",
        ] {
            assert!(!empty.contains(bad), "空态仍含冗余元素、框线或独立底色 `{bad}`（拖放区域不画框、底色与主面板一致）");
        }
        let guide = block_from(&v, "pub fn render_guide(");
        assert!(guide.contains("ts(\"ui.guide.s0.heading\")") && guide.contains("ts(\"ui.guide.s0.bottom\")"), "单屏引导缺少标题或承诺");
        assert!(pane.contains("ts(\"ui.queue.hint\")"), "队列快捷条未提示右键菜单");
    }

    /// R03/R04（界面整改方案第一期 P0）：口令强度三档 + 具体原因 + 固定辅助说明 + 就近不一致报错，
    /// 高级区补齐参数取舍说明与弱组合告知（不拦截）。
    #[test]
    fn passphrase_strength_and_param_tradeoffs_are_visible() {
        use crate::app::{passphrase_strength, weak_kdf_pass_combo, PassStrength};
        assert_eq!(passphrase_strength(""), (PassStrength::Weak, None));
        assert_eq!(passphrase_strength("abc"), (PassStrength::Weak, Some("ui.pass.reason.len")));
        assert_eq!(passphrase_strength("abcdefghij"), (PassStrength::Weak, Some("ui.pass.reason.kind")));
        assert_eq!(passphrase_strength("Abcdef12"), (PassStrength::Medium, Some("ui.pass.reason.medium")));
        assert_eq!(passphrase_strength("RightPass#2026"), (PassStrength::Strong, None));
        assert!(weak_kdf_pass_combo(1, "Abcdef12"));
        assert!(!weak_kdf_pass_combo(0, "Abcdef12"));
        assert!(!weak_kdf_pass_combo(1, "RightPass#2026"));
        let v = code_of("views.rs");
        let enc = block_from(&v, "fn params_encrypt");
        for tok in [
            "pass_strength_row(", "ui.pass.no_disk", "app.err.pass_mismatch", "ui.adv.weak_combo",
            "kdf_desc(app.kdf_idx)", "ui.adv.chunk_desc", "ui.adv.compress_desc", "btn-adv-reset",
            "ic::CHEV_DOWN", "ic::CHEV_UP",
        ] {
            assert!(enc.contains(tok), "params_encrypt 缺少 `{tok}`（R03/R04 口令与参数说明）");
        }
    }

    /// R08/R09（界面整改方案第一期 P0）：外观偏好与加密任务参数在容器上分离，
    /// 外观改动草稿预览 + 应用 / 取消 / 恢复默认（二次确认）。
    #[test]
    fn appearance_settings_are_separated_from_task_parameters() {
        let app = code_of("app.rs");
        let v = code_of("views.rs");
        let settings = block_from(&v, "fn modal_settings");
        for tok in ["preview_appearance", "btn-settings-apply", "btn-settings-cancel", "btn-settings-reset", "ui.settings.scale_hint"] {
            assert!(settings.contains(tok), "modal_settings 缺少 `{tok}`（R08/R09）");
        }
        for bad in ["seg-fmt-", "seg-kdf-", "seg-chunk-", "app.enc_format", "app.kdf_idx", "app.compress"] {
            assert!(!settings.contains(bad), "modal_settings 仍混入加密任务参数 `{bad}`（R08 生命周期须分离）");
        }
        for tok in ["settings_orig", "fn settings_apply(", "fn settings_cancel(", "fn request_reset_appearance(", "fn do_reset_appearance(", "fn request_reset_params(", "fn do_reset_params("] {
            assert!(app.contains(tok), "app.rs 缺少 `{tok}`（R09 保存语义）");
        }
        for kind in ["ResetAppearance", "ResetParams"] {
            assert!(app.contains(&format!("ConfirmKind::{kind}")), "ConfirmKind 缺少 {kind} 二次确认");
        }
    }

    /// R05/R06/R07（界面整改方案第二 / 三期）：拖拽四态、队列按状态筛选、状态栏三段分层。
    #[test]
    fn dropzone_filter_and_statusbar_match_remediation_plan() {
        let app = code_of("app.rs");
        let v = code_of("views.rs");
        for tok in ["struct DragHover", "fn inspect_drop_paths(", "ui.drop.reason.missing", "ui.drop.reason.size", "enum FileFilter"] {
            assert!(app.contains(tok), "app.rs 缺少 `{tok}`（R05/R06）");
        }
        let pane = block_from(&v, "pub fn render_file_pane(");
        for tok in ["DragHover", "ui.drop.invalid", "ui.drop.compact", "seg-filter-", "invalid_hover"] {
            assert!(pane.contains(tok), "render_file_pane 缺少 `{tok}`（R05/R06 拖拽四态与筛选）");
        }
        // RUI-4：拖拽区保留原有文案（标题 / 说明含 Ctrl+V），三态反馈以额外提示行表达，不替换原文案
        for tok in [".child(ts(\"ui.empty.title\"))", ".child(ts(\"ui.empty.desc\"))", "ui.drop.hint", "ui.drop.invalid"] {
            assert!(pane.contains(tok), "render_file_pane 缺少 `{tok}`（拖拽区原文案与三态反馈）");
        }
        assert!(!pane.contains("drop_bg()"), "render_file_pane 仍用 drop_bg() 改底色（拖拽区底色应与主面板一致）");
        // RUI2：拖放区域去框——空态卡片与非空窄条都不再画虚线框 / 边框
        assert!(!pane.contains("border_dashed()"), "render_file_pane 仍给拖拽区画虚线框（RUI2 已去除拖拽区域的框）");
        // RUI-4：非空窄条同样保留原默认文案，悬停 / 无效在同行切换提示
        for tok in ["ui.drop.compact", "compact_text"] {
            assert!(pane.contains(tok), "render_file_pane 缺少 `{tok}`（非空态拖拽条）");
        }
        let sb = block_from(&v, "pub fn render_statusbar(");
        assert!(sb.contains("ui.sb.offline") && sb.contains("primary_dark()"), "状态栏右侧信任说明未用区分色常驻（R07）");
        assert!(!sb.contains("ui.sb.unique"), "状态栏仍常驻自动序号说明（R07 应收进进度详情）");
    }

    /// RUI2（局部修改第二轮）：侧栏去掉「加解密」组标题与缩进子项，加密 / 解密作为一级选项；
    /// 主界面外框（表单卡 / 队列区 / 页面壳）描边加宽 1px（`border_2()`）；表单区限高卡内滚动 + 细滚动条；
    /// 队列区设最小高度保底，表单展开后拖拽区仍留在视口内。
    #[test]
    fn form_scrolls_inside_and_sidebar_top_level_options() {
        let v = code_of("views.rs");
        let app = code_of("app.rs");
        let side = block_from(&v, "pub fn render_sidebar(");
        for tok in [
            "nav_view_item(app, View::Encrypt, ic::LOCK, \"ui.tab.encrypt\"",
            "nav_view_item(app, View::Decrypt, ic::UNLOCK, \"ui.tab.decrypt\"",
            "Nav::Vault, ic::KEY",
            "Nav::Audit, ic::CHECK_SHIELD",
            "Nav::Log, ic::SCROLL_TEXT",
        ] {
            assert!(side.contains(tok), "render_sidebar 缺少 `{tok}`（加密 / 解密一级选项与其他常驻入口）");
        }
        for bad in ["nav_group_heading", "nav_sub_item", "ui.nav.work"] {
            assert!(!side.contains(bad), "render_sidebar 仍含 `{bad}`（RUI2：去掉「加解密」字样，加密 / 解密为一级选项）");
        }
        let view_item = block_from(&v, "fn nav_view_item(");
        for tok in [".h(px(h_ctl()))", ".px(px(s_3()))", "icon(glyph, icon_sm()"] {
            assert!(view_item.contains(tok), "nav_view_item 缺少 `{tok}`（应与一级导航 nav_item 同款规格）");
        }
        assert!(!view_item.contains("s_6()"), "nav_view_item 仍带子项缩进（RUI2 已升为一级选项）");
        let params = block_from(&v, "pub fn render_params(");
        for tok in [
            "PARAMS_MAX_H",
            "max_h(px(PARAMS_MAX_H))",
            ".border_2()",
            ".id(\"params-scroll\")",
            ".overflow_y_scroll()",
            ".track_scroll(&app.params_scroll)",
            "thumb_h",
            "thumb_top",
        ] {
            assert!(params.contains(tok), "render_params 缺少 `{tok}`（表单区限高、卡内滚动条与外框加宽）");
        }
        assert!(app.contains("params_scroll: ScrollHandle"), "app.rs 缺少 params_scroll 滚动句柄");
        let pane = block_from(&v, "pub fn render_file_pane(");
        assert!(
            pane.contains(".min_h(px(FILE_PANE_MIN_H))"),
            "render_file_pane 未设最小高度（表单展开后拖拽区会被挤出视口）"
        );
        assert!(pane.contains(".border_2()"), "队列区外框应加宽为 border_2()（主界面框线 +1px）");
        let shell = block_from(&v, "fn page_shell(");
        assert!(shell.contains(".border_2()"), "主面板页面壳外框应加宽为 border_2()（主界面框线 +1px）");
    }

    /// R10/R11（界面整改方案第二 / 三期）：关于页只读折叠 + 三项操作，
    /// 蓝色文字链接仅用于跳转外部页面，本地操作一律按钮形态。
    #[test]
    fn about_page_and_clickable_affordances_are_unified() {
        let v = code_of("views.rs");
        let about = block_from(&v, "fn modal_about(");
        for tok in [
            "ui.about.details", "btn-about-details", "btn-about-home", "btn-about-copy", "btn-about-license",
            "lnk-about-home", "about_open_home", "about_copy_ver", "Modal::License",
        ] {
            assert!(about.contains(tok), "modal_about 缺少 `{tok}`（R10）");
        }
        assert!(v.contains("fn modal_license("), "缺少许可证全文弹窗 modal_license（R10）");
        // RUI6：关于页「获取更新」行——按钮触发查询 GitHub Releases 最新版本，结果由状态机驱动
        let upd = block_from(&v, "fn about_update_row(");
        for tok in [
            "ui.about.update_label", "ui.about.update_btn", "btn-about-update", "about_check_update",
            "ui.about.update_view", "btn-about-release", "about_open_release",
        ] {
            assert!(upd.contains(tok), "关于页更新行缺少 `{tok}`（RUI6）");
        }
        assert!(about.contains("about_update_row("), "modal_about 未挂关于页更新行（RUI6）");
        let a = code_of("app.rs");
        for tok in [
            "fn about_check_update",
            "fn apply_update",
            "lfem_platform::update::latest_release",
            "update_rx",
            "LFEM_UPDATE_REPO",
            "LFEM_GITHUB_TOKEN",
            "cx.open_url(&url)",
        ] {
            assert!(a.contains(tok), "app.rs 缺少获取更新逻辑 `{tok}`（RUI6）");
        }
        let platform = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/lfem-platform/src/update.rs"),
        )
        .expect("读取 lfem-platform/src/update.rs 失败");
        for tok in ["api.github.com", "/releases/latest", "DEFAULT_REPO", "MAX_BODY", "WINHTTP_FLAG_SECURE", "version_is_newer", "https://github.com/"] {
            assert!(platform.contains(tok), "platform update.rs 缺少 `{tok}`（RUI6）");
        }
        let links: Vec<&str> = v.lines().filter(|l| l.contains("link(")).collect();
        assert_eq!(links.len(), 1, "views.rs 的文字链接应只用于外部跳转（R11），实际 {} 处：\n{}", links.len(), links.join("\n"));
        assert!(links[0].contains("lnk-about-home"), "唯一的文字链接应是项目主页外链，实际：{}", links[0]);
    }

}
