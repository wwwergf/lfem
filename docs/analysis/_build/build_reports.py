# -*- coding: utf-8 -*-
"""MD -> HTML 报告生成器（自包含、零外链、复用 deep-project-analysis 模板骨架）。

用法：
  python build_reports.py                    # 生成 docs/analysis/ 下全部报告
  python build_reports.py <name> [<name>..]  # 只生成指定报告（不含 .md）
每个 <name>.md 渲染为 <name>.html；md 是唯一事实来源。
"""
import html
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.dirname(HERE)  # docs/analysis

CSS = r"""
:root{
  --bg:#f3f5f4; --surface:#ffffff; --surface-subtle:#f7f8f7;
  --ink:#17201c; --muted:#68736d; --line:#dfe4e1; --line-strong:#cbd3ce;
  --green:#156b4a; --green-dark:#0e5238; --green-soft:#e7f2ec;
  --red:#b83b35; --red-soft:#f8e9e7; --amber:#9a6418; --amber-soft:#f8eedc;
  --blue:#356a91; --blue-soft:#e7eff5;
  --code-bg:#0f1a16; --code-ink:#d9e6df;
  --mono:ui-monospace,SFMono-Regular,"Cascadia Code","JetBrains Mono",Menlo,Consolas,monospace;
  font-family:Inter,ui-sans-serif,system-ui,-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;
  color:var(--ink); background:var(--bg);
}
*{box-sizing:border-box}
html{scroll-behavior:smooth}
body{margin:0;line-height:1.7;font-size:15px}
a{color:var(--green);text-decoration:none}
a:hover{text-decoration:underline}
.layout{display:grid;grid-template-columns:250px minmax(0,1fr);min-height:100vh}
.toc{position:sticky;top:0;height:100vh;overflow-y:auto;background:#17231e;color:#edf4f0;padding:22px 16px;border-right:1px solid #25362e}
.toc .brand{display:flex;align-items:center;gap:11px;padding:0 6px 22px}
.toc .brand-mark{display:grid;place-items:center;width:38px;height:38px;background:#e7f2ec;color:var(--green-dark);font-weight:800;border-radius:8px;font-size:12px;letter-spacing:.5px}
.toc .brand strong{display:block;font-size:14px}
.toc .brand span{display:block;margin-top:2px;color:#97a89f;font-size:11px}
.toc nav{display:grid;gap:2px}
.toc a{display:block;padding:7px 10px;border-radius:6px;color:#aebdb5;font-size:13px;border-left:2px solid transparent;transition:.15s}
.toc a:hover{color:#fff;background:rgba(255,255,255,.06);text-decoration:none}
.toc a.active{color:#fff;background:#274337;border-left-color:#4fbf8d}
.toc a.l2{padding-left:24px;font-size:12.5px;color:#8fa29a}
.toc .toc-label{padding:14px 10px 6px;font-size:10.5px;letter-spacing:1.5px;color:#6f8379;text-transform:uppercase}
main{min-width:0}
.hero{background:linear-gradient(135deg,#0e5238 0%,#14573f 45%,#1d3b30 100%);color:#edf4f0;padding:56px 0 44px}
.hero .wrap{max-width:940px;margin:0 auto;padding:0 32px}
.hero .kicker{display:inline-flex;align-items:center;gap:8px;font-size:12px;letter-spacing:2px;color:#9dcdb6;text-transform:uppercase;font-weight:600}
.hero .kicker::before{content:"";width:26px;height:2px;background:#4fbf8d}
.hero h1{margin:14px 0 10px;font-size:32px;line-height:1.25}
.hero p{margin:0;color:#b9c9c1;max-width:74ch;font-size:15px}
.hero .meta{display:flex;flex-wrap:wrap;gap:10px;margin-top:22px}
.hero .chip{display:inline-flex;align-items:center;gap:7px;background:rgba(255,255,255,.08);border:1px solid rgba(255,255,255,.14);padding:6px 12px;border-radius:999px;font-size:12px;color:#d8e5de}
.hero .chip b{color:#fff;font-weight:600}
.hero .conclusion{margin-top:24px;padding:16px 18px;border-radius:10px;background:rgba(255,255,255,.07);border-left:3px solid #4fbf8d;font-size:14px;color:#cfe0d7}
.content{max-width:940px;margin:0 auto;padding:48px 32px 90px}
section{margin-top:52px}
section:first-child{margin-top:0}
h2{font-size:24px;margin:0 0 6px;display:flex;align-items:center;gap:12px}
h2 .sec-no{font-size:13px;font-weight:700;color:#fff;background:var(--green);width:30px;height:30px;border-radius:8px;display:grid;place-items:center;flex:none}
h3{font-size:17.5px;margin:34px 0 10px;color:#14352a}
h4{font-size:15px;margin:22px 0 8px;color:#0e5238}
p{margin:10px 0;color:#2c3731}
ul,ol{margin:10px 0;padding-left:24px;color:#2c3731}
li{margin:5px 0}
.lead{border-left:3px solid var(--green);padding:10px 16px;background:var(--green-soft);border-radius:0 8px 8px 0;font-size:14.5px;color:#173b2d;margin:14px 0}
.codebox{margin:16px 0;border-radius:10px;overflow:hidden;border:1px solid #1c2d25;background:var(--code-bg);box-shadow:0 6px 18px rgba(20,40,32,.12)}
.codebox .bar{display:flex;align-items:center;gap:8px;padding:8px 14px;background:#14221c;border-bottom:1px solid #22352c;color:#7f9a8e;font-size:11.5px}
.codebox .bar .dot{width:9px;height:9px;border-radius:50%}
.codebox .bar .dot:nth-child(1){background:#f0635c}.codebox .bar .dot:nth-child(2){background:#e2b25c}.codebox .bar .dot:nth-child(3){background:#5fc98a}
.codebox .bar .fname{margin-left:6px;font-family:var(--mono);color:#9fb6ab}
.codebox pre{margin:0;padding:16px 18px;overflow-x:auto;font-family:var(--mono);font-size:12.8px;line-height:1.65;color:var(--code-ink)}
.codebox pre code{font-family:inherit;background:none;color:inherit;padding:0}
.tok-c{color:#6d8a7e;font-style:italic}
.tok-s{color:#e6c97a}
.tok-k{color:#7fd6a8;font-weight:600}
.tok-n{color:#86c5e8}
.tok-f{color:#d9a7f0}
.tok-p{color:#c88fd8}
table{width:100%;border-collapse:collapse;margin:16px 0;font-size:13.5px;background:var(--surface);border-radius:10px;overflow:hidden;box-shadow:0 2px 10px rgba(28,41,34,.06)}
th{background:#eef3f0;color:#24402f;text-align:left;padding:10px 14px;font-size:12.5px;letter-spacing:.3px;border-bottom:1px solid var(--line)}
td{padding:10px 14px;border-bottom:1px solid var(--line);vertical-align:top}
tr:last-child td{border-bottom:none}
td code,li code,p code{font-family:var(--mono);font-size:12px;background:#e9efec;border:1px solid #dbe2de;border-radius:5px;padding:1.5px 6px;color:#0e5238}
.card{background:var(--surface);border:1px solid var(--line);border-radius:12px;padding:16px 18px;box-shadow:0 2px 10px rgba(28,41,34,.05)}
.card h4{margin:0 0 8px}
.card p{margin:6px 0;font-size:13.5px}
.callout{border-radius:10px;padding:14px 18px;margin:16px 0;font-size:14px;border:1px solid}
.callout.info{background:var(--blue-soft);border-color:#c9dbe8;color:#234a66}
.callout.warn{background:var(--amber-soft);border-color:#e8d9b8;color:#6d4712}
.callout.ok{background:var(--green-soft);border-color:#c4e0d1;color:#14543a}
.callout.red{background:var(--red-soft);border-color:#ecc9c6;color:#7c2b27}
.callout .t{font-weight:700;display:block;margin-bottom:4px}
.callout p{margin:4px 0;color:inherit}
.callout code{background:rgba(255,255,255,.55);border-color:rgba(0,0,0,.08);color:inherit}
.layers{display:grid;gap:0;margin:20px 0;border:1px solid var(--line-strong);border-radius:14px;overflow:hidden;background:var(--surface)}
.layer{padding:16px 20px;border-top:1px solid var(--line)}
.layer:first-child{border-top:none}
.layer .lname{font-weight:700;font-size:15px;display:flex;align-items:center;gap:10px}
.layer .lname .badge{font-size:10.5px;font-weight:800;letter-spacing:1px;padding:3px 8px;border-radius:6px}
.layer .ldesc{font-size:13px;color:var(--muted);margin-top:4px}
.layer .lfiles{display:flex;flex-wrap:wrap;gap:6px;margin-top:10px}
.layer .lfiles span{font-family:var(--mono);font-size:11.5px;background:#f0f3f1;border:1px solid var(--line);border-radius:6px;padding:3px 8px;color:#33453c}
.l-base{background:#e7f2ec}.l-domain{background:#fff}.l-agent{background:#e7eff5}.l-plain{background:#fafbfa}
.badge-base{background:#c4e0d1;color:#14543a}.badge-domain{background:#e8d9b8;color:#6d4712}.badge-agent{background:#c9dbe8;color:#234a66}.badge-plain{background:#e2e8e4;color:#33453c}
.master-tl{position:relative;margin:24px 0;padding-left:34px}
.master-tl::before{content:"";position:absolute;left:13px;top:8px;bottom:8px;width:3px;background:linear-gradient(#156b4a,#356a91)}
.master-tl .mt{position:relative;margin:0 0 14px}
.master-tl .mt .dot{position:absolute;left:-32px;top:8px;width:15px;height:15px;border-radius:50%;background:#fff;border:3px solid var(--green)}
.master-tl .mt .ph{display:flex;flex-wrap:wrap;align-items:center;gap:10px}
.master-tl .mt .ph .badge{font-size:11px;font-weight:800;letter-spacing:1px;padding:3px 10px;border-radius:6px}
.master-tl .mt .ph .date{font-family:var(--mono);font-size:12px;color:var(--muted)}
.master-tl .mt .ph .title{font-weight:700;font-size:15px}
.master-tl .mt .desc{font-size:13px;color:#3a4a42;margin-top:3px}
.b-a{background:#e7f2ec;color:#14543a}.b-b{background:#dcefe4;color:#14543a}.b-c{background:#f8eedc;color:#6d4712}
.b-d{background:#f3e8c9;color:#6d4712}.b-e{background:#e7eff5;color:#234a66}.b-f{background:#e8d9b8;color:#6d4712}
.clever{display:grid;gap:14px;margin:14px 0}
.cv{background:var(--surface);border:1px solid var(--line);border-radius:13px;overflow:hidden;box-shadow:0 2px 10px rgba(28,41,34,.05)}
.cv .cv-h{display:grid;grid-template-columns:44px 1fr auto 24px;gap:14px;align-items:center;padding:13px 18px;background:#fafbfa;border-bottom:1px solid var(--line);cursor:pointer;user-select:none}
.cv .cv-n{width:44px;height:44px;border-radius:11px;display:grid;place-items:center;font-weight:800;font-size:15px;color:#fff;background:var(--green)}
.cv .cv-t{font-weight:800;font-size:14.5px;line-height:1.4}
.cv .cv-f{font-family:var(--mono);font-size:11px;color:var(--muted);background:#eef2ef;border-radius:6px;padding:2px 8px;white-space:nowrap}
.cv .cv-b{display:none;padding:6px 18px 16px}
.cv.open .cv-b{display:block}
.cv .cv-b p{font-size:13.6px;color:#33423b}
.cv .cv-b .why{margin-top:10px;padding:10px 14px;border-radius:9px;background:var(--green-soft);border-left:3px solid var(--green);font-size:13px;color:#173b2d}
.cv .toggle{color:var(--muted);font-size:18px;transition:.2s}
.cv.open .toggle{transform:rotate(45deg)}
.dual{display:grid;grid-template-columns:1fr 1fr;gap:14px;margin:16px 0}
.check li{margin:6px 0;list-style:none;padding-left:28px;position:relative}
.check li::before{content:"\2713";position:absolute;left:2px;top:0;color:var(--green);font-weight:800}
.badge-p0{background:#f8e9e7;color:#8a2c26;font-size:11px;font-weight:700;padding:2px 8px;border-radius:6px}
.badge-p1{background:#f8eedc;color:#7a4f13;font-size:11px;font-weight:700;padding:2px 8px;border-radius:6px}
.badge-p2{background:#e7eff5;color:#274f6c;font-size:11px;font-weight:700;padding:2px 8px;border-radius:6px}
.svgwrap{margin:18px 0;padding:14px;background:var(--surface);border:1px solid var(--line);border-radius:12px;overflow-x:auto;text-align:center}
.svgwrap svg{max-width:100%;height:auto}
footer{margin-top:70px;padding-top:18px;border-top:1px solid var(--line);color:var(--muted);font-size:12.5px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:8px}
@media(max-width:860px){
  .layout{grid-template-columns:1fr}
  .toc{display:none}
  .hero h1{font-size:25px}
  .dual{grid-template-columns:1fr}
  .cv .cv-h{grid-template-columns:40px 1fr 24px}
  .cv .cv-f{display:none}
}
"""

JS = r"""
(function(){
  var nav = document.getElementById('tocNav');
  var sections = document.querySelectorAll('section[id]');
  var html = '<div class="toc-label">目录</div>';
  sections.forEach(function(s){
    var no = s.querySelector('.sec-no');
    var t = s.querySelector('h2');
    if(!t) return;
    var txt = t.textContent;
    if(no) txt = txt.replace(no.textContent, '');
    var label = (no ? no.textContent + ' \u00b7 ' : '') + txt.trim();
    html += '<a href="#' + s.id + '" data-target="' + s.id + '">' + label + '</a>';
    s.querySelectorAll('h3').forEach(function(h3){
      var id = s.id + '-' + h3.textContent.trim().slice(0, 14).replace(/\s+/g, '');
      h3.id = id;
      html += '<a class="l2" href="#' + id + '" data-target="' + id + '">' + h3.textContent + '</a>';
    });
  });
  nav.innerHTML = html;
  var links = nav.querySelectorAll('a');
  var map = {};
  links.forEach(function(a){ map[a.dataset.target] = a; });
  var targets = [];
  document.querySelectorAll('section[id], h2[id], h3[id]').forEach(function(el){ if(el.id) targets.push(el); });
  window.addEventListener('scroll', function(){
    var pos = window.scrollY + 90, current = null;
    for(var i = 0; i < targets.length; i++){
      if(targets[i].offsetTop <= pos) current = targets[i];
    }
    links.forEach(function(a){ a.classList.remove('active'); });
    if(current && map[current.id]) map[current.id].classList.add('active');
  }, {passive:true});
})();

(function(){
  document.querySelectorAll('.cv .cv-h').forEach(function(header){
    header.addEventListener('click', function(){
      header.parentElement.classList.toggle('open');
    });
  });
})();

(function(){
  var KEYWORDS = new Set(('fn let mut pub const static struct enum impl trait use mod match if else for while loop return break continue ' +
    'where type as in ref move async await unsafe extern crate self super ' +
    'def class import from try except raise with lambda None True False').split(' '));
  function esc(s){ return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); }
  function colorize(code){
    var out = '', i = 0, n = code.length;
    while(i < n){
      var c = code[i];
      if(c === '/' && code[i+1] === '/'){
        var j = code.indexOf('\n', i); if(j === -1) j = n;
        out += '<span class="tok-c">' + esc(code.slice(i, j)) + '</span>'; i = j; continue;
      }
      if(c === '"'){
        var j = i + 1;
        while(j < n && code[j] !== '"'){ if(code[j] === '\\') j++; j++; }
        j = Math.min(j + 1, n);
        out += '<span class="tok-s">' + esc(code.slice(i, j)) + '</span>'; i = j; continue;
      }
      if(/[0-9]/.test(c) && (i === 0 || !/[A-Za-z0-9_]/.test(code[i-1]))){
        var j = i; while(j < n && /[0-9a-fA-Fx._]/.test(code[j])) j++;
        out += '<span class="tok-n">' + esc(code.slice(i, j)) + '</span>'; i = j; continue;
      }
      if(/[A-Za-z_\u4e00-\u9fa5]/.test(c)){
        var j = i; while(j < n && /[A-Za-z0-9_\u4e00-\u9fa5]/.test(code[j])) j++;
        var word = code.slice(i, j);
        if(KEYWORDS.has(word)) out += '<span class="tok-k">' + esc(word) + '</span>';
        else if(/^[A-Z]/.test(word)) out += '<span class="tok-f">' + esc(word) + '</span>';
        else out += esc(word);
        i = j; continue;
      }
      if(c === '(' || c === ')' || c === '[' || c === ']' || c === '{' || c === '}'){
        out += '<span class="tok-p">' + c + '</span>'; i++; continue;
      }
      out += esc(c); i++;
    }
    return out;
  }
  document.querySelectorAll('pre code[data-lang]').forEach(function(el){
    el.innerHTML = colorize(el.textContent);
  });
})();
"""


def esc(s):
    return html.escape(s, quote=False)


INLINE_CODE = re.compile(r"`([^`]+)`")
BOLD = re.compile(r"\*\*([^*]+)\*\*")
LINK = re.compile(r"\[([^\]]+)\]\(([^)]+)\)")


def inline(s):
    out = esc(s)
    out = LINK.sub(lambda m: '<a href="%s">%s</a>' % (m.group(2), m.group(1)), out)
    out = BOLD.sub(lambda m: "<b>%s</b>" % m.group(1), out)
    out = INLINE_CODE.sub(lambda m: "<code>%s</code>" % m.group(1), out)
    return out


def render_table(lines):
    rows = [[c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", ln.strip().strip("|"))] for ln in lines]
    head = rows[0]
    body = rows[2:] if len(rows) > 1 and set(rows[1][0] or "-") <= set("-: ") else rows[1:]
    out = ["<table><thead><tr>"]
    for c in head:
        out.append("<th>%s</th>" % inline(c))
    out.append("</tr></thead><tbody>")
    for r in body:
        out.append("<tr>")
        for c in r:
            out.append("<td>%s</td>" % inline(c))
        out.append("</tr>")
    out.append("</tbody></table>")
    return "".join(out)


def render_cv(title_line, rest):
    parts = [p.strip() for p in title_line.split("|")]
    title = parts[0]
    fname = parts[1] if len(parts) > 1 else ""
    why = ""
    body_lines = []
    for ln in rest.split("\n"):
        if ln.strip().startswith("why:"):
            why = ln.strip()[4:].strip()
        else:
            body_lines.append(ln)
    inner = md_to_html("\n".join(body_lines))
    w = '<div class="why"><b>为什么必然：</b>%s</div>' % inline(why) if why else ""
    return (
        '<div class="cv"><div class="cv-h"><span class="cv-n">%s</span>'
        '<span class="cv-t">%s</span><span class="cv-f">%s</span>'
        '<span class="toggle">+</span></div>'
        '<div class="cv-b">%s%s</div></div>'
    ) % ("#", inline(title), esc(fname), inner, w)


def md_to_html(text, clever_counter=None):
    lines = text.split("\n")
    out = []
    para = []
    i = 0

    def flush():
        if para:
            joined = " ".join(x.strip() for x in para if x.strip())
            if joined:
                out.append("<p>%s</p>" % inline(joined))
            para.clear()

    while i < len(lines):
        ln = lines[i]
        stripped = ln.strip()
        if not stripped:
            flush()
            i += 1
            continue
        if stripped.startswith(":::"):
            flush()
            kind = stripped[3:].strip()
            body = []
            i += 1
            while i < len(lines) and lines[i].strip() != ":::":
                body.append(lines[i])
                i += 1
            i += 1
            if kind == "clever":
                out.append('<div class="clever">')
            elif kind == "clever-end":
                out.append("</div>")
            elif kind == "cv" or kind.startswith("cv "):
                if kind.startswith("cv "):
                    body = [kind[3:].strip()] + body
                if clever_counter is not None:
                    clever_counter[0] += 1
                    num = str(clever_counter[0])
                else:
                    num = "•"
                htmlcv = render_cv(body[0] if body else "", "\n".join(body[1:]))
                out.append(htmlcv.replace(">#<", ">%s<" % num, 1))
            elif kind == "raw":
                out.append("\n".join(body))
            continue
        if stripped.startswith("```"):
            flush()
            m = re.match(r"```(\w*)\s*(.*)", stripped)
            lang = m.group(1) or "text"
            fname = m.group(2).strip()
            code = []
            i += 1
            while i < len(lines) and not lines[i].strip().startswith("```"):
                code.append(lines[i])
                i += 1
            i += 1
            codelines = esc("\n".join(code))
            head = ""
            if fname:
                head = ('<div class="bar"><span class="dot"></span><span class="dot"></span>'
                        '<span class="dot"></span><span class="fname">%s</span></div>' % esc(fname))
            out.append('<div class="codebox">%s<pre><code data-lang="%s">%s</code></pre></div>' % (head, lang, codelines))
            continue
        if stripped.startswith("|") and i + 1 < len(lines) and re.match(r"^\|[\s:|-]+\|?$", lines[i + 1].strip()):
            flush()
            tbl = []
            while i < len(lines) and lines[i].strip().startswith("|"):
                tbl.append(lines[i].strip())
                i += 1
            out.append(render_table(tbl))
            continue
        if stripped.startswith(">"):
            flush()
            quote = []
            while i < len(lines) and lines[i].strip().startswith(">"):
                quote.append(lines[i].strip()[1:].strip())
                i += 1
            first = quote[0]
            style = "info"
            title = ""
            mm = re.match(r"\[!(\w+)\]\s*(.*)", first)
            if mm:
                kindmap = {"info": "info", "warn": "warn", "ok": "ok", "red": "red", "danger": "red", "note": "info"}
                style = kindmap.get(mm.group(1).lower(), "info")
                title = mm.group(2)
                quote = quote[1:]
            body = "<br>".join(inline(q) for q in quote if q)
            t = '<span class="t">%s</span>' % inline(title) if title else ""
            out.append('<div class="callout %s">%s%s</div>' % (style, t, body))
            continue
        mh = re.match(r"^(#{3,4})\s+(.*)$", stripped)
        if mh:
            flush()
            lvl = len(mh.group(1))
            out.append("<h%d>%s</h%d>" % (lvl, inline(mh.group(2)), lvl))
            i += 1
            continue
        if re.match(r"^[-*] ", stripped):
            flush()
            items = []
            while i < len(lines) and re.match(r"^[-*] ", lines[i].strip()):
                items.append("<li>%s</li>" % inline(lines[i].strip()[2:]))
                i += 1
            out.append("<ul>%s</ul>" % "".join(items))
            continue
        if re.match(r"^\d+\. ", stripped):
            flush()
            items = []
            while i < len(lines) and re.match(r"^\d+\. ", lines[i].strip()):
                items.append("<li>%s</li>" % inline(re.sub(r"^\d+\. ", "", lines[i].strip())))
                i += 1
            out.append("<ol>%s</ol>" % "".join(items))
            continue
        para.append(ln)
        i += 1
    flush()
    return "\n".join(out)


def build(md_path, out_path):
    raw = open(md_path, encoding="utf-8").read()
    lines = raw.split("\n")
    h1 = "报告"
    i = 0
    while i < len(lines):
        if lines[i].strip().startswith("# "):
            h1 = lines[i].strip()[2:].strip()
            i += 1
            break
        i += 1
    meta_lines = []
    while i < len(lines) and (lines[i].strip() == "" or lines[i].strip().startswith(">")):
        if lines[i].strip().startswith(">"):
            meta_lines.append(lines[i].strip()[1:].strip())
        i += 1
    rest = "\n".join(lines[i:])
    meta = {}
    for m in meta_lines:
        if "：" in m:
            k, v = m.split("：", 1)
            meta[k.strip().strip("*").strip()] = v.strip()
    conclusion = meta.get("结论", "")
    chips = []
    for k in ("分析对象", "数据来源", "分析日期", "产物形态", "范围", "依据", "对比对象"):
        if k in meta:
            chips.append('<span class="chip">%s <b>%s</b></span>' % (k, inline(meta[k])))
    secs = []
    cur = None
    for ln in rest.split("\n"):
        if ln.startswith("## "):
            if cur:
                secs.append(cur)
            cur = {"title": ln[3:].strip(), "body": []}
        elif cur is not None:
            cur["body"].append(ln)
    if cur:
        secs.append(cur)
    content = []
    for n, s in enumerate(secs, 1):
        body = "\n".join(s["body"]).strip("\n")
        content.append('<section id="s%d"><h2><span class="sec-no">%d</span>%s</h2>%s</section>'
                       % (n, n, inline(s["title"]), md_to_html(body, [0])))
    kicker = os.path.basename(md_path).replace(".md", "")
    hero = (
        '<header class="hero"><div class="wrap">'
        '<div class="kicker">OpenSource-X · %s</div>'
        "<h1>%s</h1><p>%s</p>"
        '<div class="meta">%s</div>'
        '<div class="conclusion"><b>结论先行：</b>%s</div>'
        "</div></header>"
    ) % (esc(meta.get("类型", "分析报告")), esc(h1), inline(meta.get("副题", "")), "".join(chips), inline(conclusion))
    others = [
        ("Arke0.15-UI-架构实现分析", "架构实现"),
        ("Arke0.15-UI-设计演进与设计巧思", "演进与巧思"),
        ("Arke0.15-UI-代码质量评估", "代码质量"),
        ("Arke0.15-UI-技术栈拆解", "技术栈"),
        ("LFEM-移植Arke-UI改造方案", "LFEM 改造方案"),
        ("Arke0.15-UI-项目全景思维导图", "思维导图"),
    ]
    me = os.path.basename(md_path).replace(".md", "")
    links = " · ".join('<a href="%s.html">%s</a>' % (n, t) for n, t in others if n != me)
    footer = ('<footer><span>%s · 由 %s.md 生成（同一目录下有同名 HTML / MD）</span><span>%s</span></footer>'
              % (esc(h1), esc(me), links))
    doc = (
        "<!doctype html>\n<html lang=\"zh-CN\">\n<head>\n<meta charset=\"utf-8\">\n"
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        "<title>%s</title>\n<style>%s</style>\n</head>\n<body>\n"
        '<div class="layout"><aside class="toc"><div class="brand"><div class="brand-mark">UI</div>'
        "<div><strong>%s</strong><span>Arke 0.15 UI 体系</span></div></div>"
        '<nav id="tocNav"></nav></aside>\n<main>%s'
        '<div class="content">%s%s</div></main></div>\n<script>%s</script>\n</body>\n</html>\n'
    ) % (esc(h1), CSS, esc(kicker), hero, "\n".join(content), footer, JS)
    open(out_path, "w", encoding="utf-8").write(doc)


if __name__ == "__main__":
    names = sys.argv[1:]
    if not names:
        names = [
            "Arke0.15-UI-架构实现分析",
            "Arke0.15-UI-设计演进与设计巧思",
            "Arke0.15-UI-代码质量评估",
            "Arke0.15-UI-技术栈拆解",
            "LFEM-移植Arke-UI改造方案",
            "Arke0.15-UI-项目全景思维导图",
        ]
    for n in names:
        md = os.path.join(OUT, n + ".md")
        if not os.path.exists(md):
            print("skip (missing md):", md)
            continue
        out = os.path.join(OUT, n + ".html")
        build(md, out)
        print("built", out)
