# Arke 0.15.0 UI 体系项目全景思维导图

> 分析对象：Arke 0.15.0 UI 体系（`crates/ui` + `crates/app` 界面层）
> 数据来源：本地源码直读；`theme.rs`(3248) / `motion.rs`(1165) / `components/`(16 模块) / `source_checks.rs` / `CHANGELOG.md`
> 分析日期：2026-12-24
> 产物形态：HTML + Markdown
> 类型：全景思维导图
> 副题：一张图走完「定位 → 技术栈 → 分层 → 链路 → 设计 → 质量 → 演进」
> 结论：Arke 的 UI 体系可以用一句话概括——**用 17,757 行设计系统（0 处硬编码色、5301 处令牌引用、129+2058 个测试）把 63 万行 Rust 界面的视觉、动效、可访问性锁在同一套可自动验证的规则里**。它的可移植部分（令牌函数化 / 五态 / 源码守卫）已整理为 LFEM 的 P0 清单。

## 1. 总览（Mermaid 思维导图）

:::raw
<div class="codebox"><div class="bar"><span class="dot"></span><span class="dot"></span><span class="dot"></span><span class="fname">mindmap.mmd</span></div><pre><code>mindmap
  root((Arke UI 0.15))
    定位
      本地文件管理器
      Rust 2024 + GPUI
      976 个 rs / 63 万行
    技术栈
      gpui-pre 0.3.14 锁版
      7 个 third_party 补丁
      AGPL-3.0 + NOTICE
    分层
      app 装配 87k 行
      ui 组件 16 模块
      令牌 theme 3248
      平台 gpui 补丁
    链路
      指针 press 判定
      回调改实体
      幽灵 120ms 淡出
      Render 重拼子树
    设计
      语义色函数化
      圆角恒等式
      五态与焦点环
      离场幽灵
      守卫测试
    质量
      0 字面色
      529 处联动
      巨石四文件 56%
      守卫漏网 3+7
    演进
      0.1 到 0.9 骨架
      403 柔影
      438 密度
      1308 暗色选中</code></pre></div>
:::

## 2. 同源层级树（与上面 Mermaid 一一对应，纯缩进）

```
Arke UI 0.15
├─ 定位
│  ├─ 本地文件管理器（Windows 优先）
│  ├─ Rust 2024 + GPUI（gpui-pre 0.3.14）
│  └─ 976 个 .rs / 631,492 行
├─ 技术栈
│  ├─ gpui = gpui-pre "=0.3.14"（Zed 周快照，= zed@f126950）
│  ├─ third_party 7 个补丁 crate（gpui-pre / windows / linux / wgpu / accesskit_windows / xim-ctext / nucleo-matcher）
│  └─ AGPL-3.0-only + NOTICE 附加条款（署名/来源/名称/商标）
├─ 分层（依赖单向）
│  ├─ 装配层 crates/app（87,358 行，按功能切分）
│  ├─ 组件层 crates/ui/components（16 模块 / 37 导出，RenderOnce）
│  ├─ 令牌层 crates/ui（theme 3248 / motion 1165 / text_input 3791 / popup 1731 / 支撑 12 模块）
│  └─ 平台底 gpui-pre（third_party 补丁）
├─ 核心链路（点击 → 状态 → 画面）
│  ├─ 1 指针事件：press.rs 偶数次点击判双击
│  ├─ 2 回调：ClickHandler → entity.update 改状态
│  ├─ 3 离场：Leaving::start 存旧视图 120ms，真实状态已关
│  ├─ 4 布局：app::render 重拼子树，theme::*() 重算缩放
│  └─ 5 绘制：GPUI 脏区 diff + a11y::sync 每帧 ACTIVE
├─ 关键设计
│  ├─ 语义色函数化：墨色 × alpha 叠纸面（5301 处引用）
│  ├─ 圆角恒等式：外角 − 内距 = 内角（有测试）
│  ├─ 五态与焦点环：focus_ring = 文字色外扩 2px inset
│  ├─ 离场幽灵：Leaving<T> inert 淡出 120ms，17 处
│  ├─ 可打断动效：Slide/remaining 不跳变，Flip<K>/Glide<K>
│  └─ 守卫测试：source_checks 禁 9 类字面量 + locale 完整性
├─ 质量与风险
│  ├─ 好：0 字面色、529 处联动、129 UI 测试、2058 GPUI 测试、0 生产 unwrap
│  ├─ 弱：4 文件占 56%、text_input 3791 行无切分
│  ├─ 弱：守卫漏网 3+7 处（正则覆盖不全）
│  └─ 风险：gpui-pre 精确锁版 + 补丁 rebase；AGPL 传染性
└─ 演进脉络（CHANGELOG 38 版本）
   ├─ 0.1 → 0.9：令牌/组件/守卫骨架
   ├─ #322 Settings 键盘可达
   ├─ #403 亮色浮层去描边改柔影
   ├─ #438 Compact 密度对齐资源管理器
   ├─ #798 暗色菜单软影 + 跟随 tint
   └─ #1308 暗色选中行 a_selected 提到 0.20
```

## 3. 内联 SVG 全景图

:::raw
<div class="svgwrap">
<svg viewBox="0 0 960 620" width="960" height="620" role="img" aria-label="Arke UI 体系全景图">
  <defs>
    <style>
      .t  { font-family: ui-sans-serif, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif; }
      .box { fill: #ffffff; stroke: #cbd3ce; stroke-width: 1; rx: 10; }
      .box-g { fill: #e7f2ec; stroke: #b7d8c6; stroke-width: 1; rx: 10; }
      .box-b { fill: #e7eff5; stroke: #c9dbe8; stroke-width: 1; rx: 10; }
      .box-y { fill: #f8eedc; stroke: #e8d9b8; stroke-width: 1; rx: 10; }
      .box-r { fill: #f8e9e7; stroke: #ecc9c6; stroke-width: 1; rx: 10; }
      .lbl { font-size: 12px; fill: #17201c; font-weight: 600; }
      .sub { font-size: 10px; fill: #5b6a62; }
      .cap { font-size: 10px; fill: #7a8a82; letter-spacing: 1px; }
      .ln { stroke: #9fb3a8; stroke-width: 1.3; fill: none; }
    </style>
  </defs>

  <text class="t" x="24" y="30" font-size="16" font-weight="700" fill="#0e5238">Arke 0.15 UI 体系 · 全景</text>
  <text class="t" x="24" y="48" class="cap">17,757 行设计系统 / 976 个 rs / 63 万行 / 0 处硬编码色</text>

  <!-- 左列：链路 -->
  <rect class="box" x="24" y="70" width="250" height="90"/>
  <text class="t lbl" x="40" y="94">① 点击 → 状态 → 画面 链路</text>
  <text class="t sub" x="40" y="114">press 偶数点击 → entity.update</text>
  <text class="t sub" x="40" y="130">→ Leaving 幽灵 → Render 重拼</text>
  <text class="t sub" x="40" y="146">→ 脏区 diff → a11y sync</text>

  <!-- 中列：分层 -->
  <rect class="box-b" x="310" y="70" width="330" height="64"/>
  <text class="t lbl" x="326" y="94">装配层 · crates/app</text>
  <text class="t sub" x="326" y="112">87,358 行 / 按功能切分 / 2058 GPUI 测试</text>

  <rect class="box-b" x="310" y="146" width="330" height="64"/>
  <text class="t lbl" x="326" y="170">组件层 · components/</text>
  <text class="t sub" x="326" y="188">16 模块 / 37 导出 / RenderOnce</text>

  <rect class="box-g" x="310" y="222" width="330" height="78"/>
  <text class="t lbl" x="326" y="246">令牌层 · crates/ui</text>
  <text class="t sub" x="326" y="264">theme 3248 / motion 1165</text>
  <text class="t sub" x="326" y="280">text_input 3791 / popup 1731</text>

  <rect class="box-y" x="310" y="312" width="330" height="52"/>
  <text class="t lbl" x="326" y="336">平台底 · gpui-pre 0.3.14</text>
  <text class="t sub" x="326" y="352">7 个 third_party 补丁 crate</text>

  <line class="ln" x1="310" y1="102" x2="440" y2="102"/>
  <line class="ln" x1="475" y1="134" x2="475" y2="146"/>
  <line class="ln" x1="475" y1="210" x2="475" y2="222"/>
  <line class="ln" x1="475" y1="300" x2="475" y2="312"/>

  <!-- 右列：设计要点 -->
  <rect class="box-g" x="672" y="70" width="264" height="294"/>
  <text class="t lbl" x="688" y="94">设计要点</text>
  <text class="t sub" x="688" y="116">语义色函数化 · 5301 处引用</text>
  <text class="t sub" x="688" y="134">圆角恒等式 · 外角−内距=内角</text>
  <text class="t sub" x="688" y="152">五态 + focus_ring（文字色）</text>
  <text class="t sub" x="688" y="170">Leaving&lt;T&gt; 幽灵 120ms</text>
  <text class="t sub" x="688" y="188">Slide / Flip / Glide 可打断</text>
  <text class="t sub" x="688" y="206">spring ζ=.55 ω=11 只位移</text>
  <text class="t sub" x="688" y="224">LAST_TOGGLE 只动刚点的</text>
  <text class="t sub" x="688" y="242">AnchoredPopup 独立窗口</text>
  <text class="t sub" x="688" y="260">overlay 细滚动条 2→6px</text>
  <text class="t sub" x="688" y="278">源码守卫 9 类字面量</text>
  <text class="t sub" x="688" y="296">a11y 每帧 ACTIVE</text>
  <text class="t sub" x="688" y="314">testing 夹具可驱动</text>
  <text class="t sub" x="688" y="332">reduce-motion 全局终态</text>
  <text class="t sub" x="688" y="350">#438 / #798 / #1308</text>

  <!-- 底部：质量 -->
  <rect class="box-r" x="24" y="420" width="300" height="150"/>
  <text class="t lbl" x="40" y="444">风险与弱项</text>
  <text class="t sub" x="40" y="464">4 文件占 56% 代码</text>
  <text class="t sub" x="40" y="480">text_input 3791 行无切分</text>
  <text class="t sub" x="40" y="496">守卫正则漏网 3+7 处</text>
  <text class="t sub" x="40" y="512">gpui-pre 精确锁版</text>
  <text class="t sub" x="40" y="528">AGPL + NOTICE 传染性</text>
  <text class="t sub" x="40" y="544">a11y 单次 node 无断言</text>
  <text class="t sub" x="40" y="560">motion 9 个测试</text>

  <rect class="box-g" x="340" y="420" width="300" height="150"/>
  <text class="t lbl" x="356" y="444">可抄部分（对 LFEM）</text>
  <text class="t sub" x="356" y="464">令牌函数化（P0-1~4）</text>
  <text class="t sub" x="356" y="480">五态 + focus_ring（P0-5/6）</text>
  <text class="t sub" x="356" y="496">elev_* 阴影（P0-7）</text>
  <text class="t sub" x="356" y="512">守卫测试（P0-9）</text>
  <text class="t sub" x="356" y="528">Leaving 幽灵（P1-1）</text>
  <text class="t sub" x="356" y="544">Switch/LAST_TOGGLE（P1-6）</text>
  <text class="t sub" x="356" y="560">仅学思路：AnchoredPopup</text>

  <rect class="box-b" x="656" y="420" width="280" height="150"/>
  <text class="t lbl" x="672" y="444">数字基线</text>
  <text class="t sub" x="672" y="464">theme 3248 行 / 165 函数</text>
  <text class="t sub" x="672" y="480">129 UI 测试 + 2058 GPUI 测试</text>
  <text class="t sub" x="672" y="496">0 生产 unwrap / 0 todo</text>
  <text class="t sub" x="672" y="512">12 unsafe 全在 win_popup</text>
  <text class="t sub" x="672" y="528">5301 处 theme::*()</text>
  <text class="t sub" x="672" y="544">107 处 key_stop()</text>
  <text class="t sub" x="672" y="560">155 处 a11y / label_scope</text>

  <text class="t cap" x="24" y="600">依据：本地源码直读（D:\XIAZAI\Arke-0.15.0\Arke-0.15.0）· 2026-12-24 · 与同目录 5 份报告同源</text>
</svg>
</div>
:::

## 4. 一图读完的三条结论

1. **架构真正的护城河是「令牌函数化 + 源码守卫」**，不是组件多。
2. **动效的难点在「离场、打断、少动」**（Leaving / Slide / LAST_TOGGLE），而不在进场曲线。
3. **对 LFEM 的抄写顺序是**：先令牌函数化与守卫（P0），再动效幽灵与组件重写（P1），最后密度/accent/材质（P2）。

## 5. 六份报告的分工

| 报告 | 回答的问题 |
| --- | --- |
| `Arke0.15-UI-架构实现分析` | 它是怎么搭起来的？模块谁靠谁？ |
| `Arke0.15-UI-设计演进与设计巧思` | 为什么这么设计？14/19 条巧思的第一性原理 |
| `Arke0.15-UI-代码质量评估` | 写得好不好？实测数字与风险清单 |
| `Arke0.15-UI-技术栈拆解` | 用了什么？许可证能不能抄？ |
| `LFEM-移植Arke-UI改造方案` | 我怎么改？P0 12 项 + 代码骨架 + 验收 |
| 本文件（思维导图） | 一张图看完全部 |
