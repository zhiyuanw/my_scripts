#!/usr/bin/env python3
"""把中文语境里的半角标点转成全角。

转换范围(圆括号 () 故意不转,中英混排里半角更顺眼):
  .  →  。      ,  →  ，      ;  →  ；
  :  →  ：      ?  →  ？      "…" → “…”

只在中文语境里转换,并跳过容易误伤的区域:
  - ``` / ~~~ 围起的代码块(含 mermaid:节点标签里的 " 是图语法,不能动)
  - 行内代码 `like_this`
  - Markdown 链接/图片的 URL 段 ](...) 与裸 http(s):// 链接

判断规则(prev 取“已转换后的前一字符”,故 “门”? 这类引号后的标点也能跟着转):
  .        仅当前一字符是 CJK,且不与其它 . 相连(避免小数、dashboard.md、省略号)
  ; : ?    仅当紧邻中文上下文(前或后),避免 127.0.0.1:8080、a ? b
  ,        紧邻中文上下文,或“整行含中文且两侧无空格”(转 拦住),L1,保留 Features, WUDF / 1,000)
  "        成对转换:奇数个→开引号 “,偶数个→闭引号 ”(每行重新计数)

已知限制:整行含中文时,未加反引号的裸英文 a,b 会被当中文逗号转;代码片段请放行内代码。

用法:
  python3 scripts/zh-punct.py docs/system/metrics.md            # 预览改动
  python3 scripts/zh-punct.py docs/system/metrics.md --apply    # 写回
  python3 scripts/zh-punct.py a.md b.md --apply --backup        # 写回并留 .bak
  python3 scripts/zh-punct.py --selftest                        # 跑回归用例
"""
import argparse
import re

# 句号用的较严格集合:CJK 表意文字 + 日文假名
CJK = "一-鿿㐀-䶿぀-ヿ"
# 逗号/分号/冒号/问号用的“中文上下文”:再加 CJK 标点块、全角块、破折号、省略号、弯引号
CTX = CJK + "　-〿＀-￯—…‘-‟"
_cjk = re.compile(f"[{CJK}]")
_ctx = re.compile(f"[{CTX}]")

# 需要原样保护、不参与转换的片段:行内代码、链接 URL、裸链接、内联 HTML 标签
_STASH = re.compile(r"`[^`]*`|\]\([^)]*\)|https?://[^\s)]+|<[^>]+>")


def is_cjk(ch: str) -> bool:
    return bool(ch) and bool(_cjk.match(ch))


def is_ctx(ch: str) -> bool:
    return bool(ch) and bool(_ctx.match(ch))


def _stash(line: str):
    segs = []

    def repl(m):
        segs.append(m.group(0))
        return f"\x00{len(segs) - 1}\x00"

    return _STASH.sub(repl, line), segs


def _unstash(line: str, segs) -> str:
    for i, s in enumerate(segs):
        line = line.replace(f"\x00{i}\x00", s)
    return line


def convert_line(line: str) -> str:
    body, segs = _stash(line)
    has_cjk = bool(_cjk.search(body))
    chars = list(body)
    n = len(chars)
    out = []
    quote_open = True  # 下一个 " 当作开引号
    for i, ch in enumerate(chars):
        prev = out[-1] if out else ""  # 已转换的前一字符(支持链式判断)
        nxt = chars[i + 1] if i < n - 1 else ""
        if ch == '"':
            out.append("“" if quote_open else "”")
            quote_open = not quote_open
        elif ch == "." and is_cjk(prev) and prev != "." and nxt != ".":
            out.append("。")
        elif ch == "," and (
            is_ctx(prev)
            or is_ctx(nxt)
            or (
                has_cjk
                and not prev.isspace()
                and not nxt.isspace()
                and not (prev.isdigit() and nxt.isdigit())
            )
        ):
            out.append("，")
        elif ch == ";" and (is_ctx(prev) or is_ctx(nxt)):
            out.append("；")
        elif ch == ":" and (is_ctx(prev) or is_ctx(nxt)):
            out.append("：")
        elif ch == "?" and (is_ctx(prev) or is_ctx(nxt)):
            out.append("？")
        else:
            out.append(ch)
    return _unstash("".join(out), segs)


def process(text: str):
    out_lines = []
    changes = []
    fence = None  # 开栏定界符 (字符, 长度);None 表示不在代码块内
    for lineno, line in enumerate(text.split("\n"), 1):
        m = re.match(r"\s*(`{3,}|~{3,})", line)
        if m:
            marker = m.group(1)
            char, length = marker[0], len(marker)
            if fence is None:
                fence = (char, length)  # 开栏(允许带 info string,如 ```python)
                out_lines.append(line)
                continue
            if char == fence[0] and length >= fence[1] and line.strip() == marker:
                fence = None  # 闭栏:同种、不短于开栏、且无 info string
                out_lines.append(line)
                continue
            # 否则是栏内的非配对围栏行,当作内容落到下面
        if fence is not None:
            out_lines.append(line)
            continue
        new = convert_line(line)
        if new != line:
            changes.append((lineno, line, new))
        out_lines.append(new)
    return "\n".join(out_lines), changes


def selftest() -> bool:
    cases = [
        ("正文一,测试", "正文一，测试"),
        ("中文:说明", "中文：说明"),
        ("说\"话\"对吗?", "说“话”对吗？"),
        ("拦住),L1 既是", "拦住)，L1 既是"),
        # 反例:英文逗号(后带空格)、小数、扩展名、省略号保留
        ("英文 Features, WUDF 保留", "英文 Features, WUDF 保留"),
        ("小数 3.5 与 dashboard.md 保留", "小数 3.5 与 dashboard.md 保留"),
        ("等等...继续", "等等...继续"),
        # 内联 HTML:属性引号不动,标签外逗号转
        ('看图 <img src="a.png" alt="示意">,清楚', '看图 <img src="a.png" alt="示意">，清楚'),
        # 代码块:栏内 ~~~ 不该误关 ```python 块
        (
            '```python\nx = "a,b"\n~~~\ny = "c,d"\n```',
            '```python\nx = "a,b"\n~~~\ny = "c,d"\n```',
        ),
    ]
    fails = 0
    for src, want in cases:
        got, _ = process(src)
        ok = got == want
        fails += not ok
        print(("PASS" if ok else "FAIL"), repr(src))
        if not ok:
            print("   want:", repr(want))
            print("   got :", repr(got))
    print(f"\n{len(cases) - fails}/{len(cases)} passed")
    return fails == 0


def main():
    ap = argparse.ArgumentParser(description="半角标点转中文全角(. , ; : ? \")")
    ap.add_argument("files", nargs="*", help="待处理的 Markdown 文件")
    ap.add_argument("--apply", action="store_true", help="写回文件(默认仅预览)")
    ap.add_argument("--backup", action="store_true", help="写回前生成 .bak 备份")
    ap.add_argument("--selftest", action="store_true", help="跑内置回归用例")
    args = ap.parse_args()

    if args.selftest:
        raise SystemExit(0 if selftest() else 1)
    if not args.files:
        ap.error("需要至少一个文件,或用 --selftest")

    total = 0
    for path in args.files:
        with open(path, encoding="utf-8") as f:
            text = f.read()
        new_text, changes = process(text)
        total += len(changes)
        for lineno, old, new in changes:
            print(f"{path}:{lineno}")
            print(f"  - {old}")
            print(f"  + {new}")
        if args.apply and changes:
            if args.backup:
                with open(path + ".bak", "w", encoding="utf-8") as f:
                    f.write(text)
            with open(path, "w", encoding="utf-8") as f:
                f.write(new_text)

    verb = "已写回" if args.apply else "预览(加 --apply 写回)"
    print(f"\n{verb}:共 {total} 处改动,涉及 {len(args.files)} 个文件")


if __name__ == "__main__":
    main()
