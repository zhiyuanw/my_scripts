//! 把中文语境里的半角标点转成全角。
//!
//! 转换范围:
//!
//! ```text
//! .  →  。      ,  →  ，      ;  →  ；
//! :  →  ：      ?  →  ？      (  →  （      )  →  ）
//! 半角引号 → 弯引号( “ / “ )
//! ```
//!
//! 只在中文语境里转换,并跳过容易误伤的区域:
//!
//! - 由三个反引号或波浪线围起的代码块(含 mermaid 节点标签里的引号,那是图语法,不能动)
//! - 行内代码,例如 `like_this`
//! - Markdown 链接/图片的 URL 段 `](...)` 与裸 `http(s)://` 链接
//!
//! 判断规则(prev 取"已转换后的前一字符",故 "门"? 这类引号后的标点也能跟着转):
//!
//! ```text
//! .        仅当前一字符是中文上下文,且不与其它 . 相连(避免小数、dashboard.md、省略号)
//! ; : ? ( )  仅当紧邻中文上下文(前或后),避免 127.0.0.1:8080、a ? b、function(arg)
//! ,        紧邻中文上下文,或”整行含中文且两侧无空格”(转 拦住),L1,保留 Features, WUDF / 1,000)
//! “        成对转换:奇数个→开引号 “ ,偶数个→闭引号 “ (每行重新计数)
//! ```
//!
//! 已知限制:整行含中文时,未加反引号的裸英文 a,b 会被当中文逗号转;代码片段请放行内代码。

#![warn(missing_docs)]

// 用正则快速识别“需要保护不改”的片段和代码围栏。
use regex::Regex;
// `LazyLock` 让全局静态正则按需初始化一次,后续复用。
use std::sync::LazyLock;

/// 句号用的较严格集合:CJK 表意文字 + 日文假名
fn is_cjk(ch: char) -> bool {
    // 把 char 转成 Unicode 码点,再判断是否落在目标区间。
    matches!(ch as u32, 0x4E00..=0x9FFF | 0x3040..=0x30FF)
}

/// 逗号/分号/冒号/问号用的"中文上下文":再加 CJK 标点块、全角块、破折号、省略号、弯引号
fn is_ctx(ch: char) -> bool {
    // 先复用更严格的 CJK 判断。
    is_cjk(ch)
        // 再放宽到常见“中文语境字符”:全角标点、全角字母数字、破折号、省略号、弯引号等。
        || matches!(
            ch as u32,
            0x3000..=0x303F | 0xFF00..=0xFFEF | 0x2014 | 0x2026 | 0x2018..=0x201F
        )
}

/// 需要原样保护、不参与转换的片段:行内代码、链接 URL、裸链接、内联 HTML 标签
static STASH_RE: LazyLock<Regex> =
    // 这里不是完整 Markdown 解析器,而是抓最容易误伤的高风险模式做保护。
    LazyLock::new(|| Regex::new(r#"`[^`]*`|\]\([^)]*\)|https?://[^\s)]+|<[^>]+>"#).unwrap());

/// 代码围栏起止行:开头的 ``` 或 ~~~ (允许缩进与 info string)
static FENCE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(`{3,}|~{3,})").unwrap());

/// 一行被拆成的片段:`Plain` 参与标点转换,`Protected` 原样保留、不做任何改动。
enum Segment<'a> {
    // 普通正文片段,允许转换标点。
    Plain(&'a str),
    // 高风险片段,例如代码/链接/HTML,必须原样透传。
    Protected(&'a str),
}

/// 按 [`STASH_RE`] 把一行拆成 `Plain`/`Protected` 交替的片段序列。
fn segments(line: &str) -> Vec<Segment<'_>> {
    let mut segs = Vec::new();
    // `cursor` 记录还没切分的起点。
    let mut cursor = 0;

    // 依次找到这一行里所有需要保护的片段。
    for m in STASH_RE.find_iter(line) {
        if m.start() > cursor {
            // 保护片段前面的普通文本作为 `Plain` 收下。
            segs.push(Segment::Plain(&line[cursor..m.start()]));
        }
        // 命中的敏感片段作为 `Protected` 收下。
        segs.push(Segment::Protected(m.as_str()));
        // 游标跳到这个命中的结尾,继续找下一个。
        cursor = m.end();
    }
    if cursor < line.len() {
        // 行尾如果还有剩余普通文本,也要补成最后一个 `Plain` 片段。
        segs.push(Segment::Plain(&line[cursor..]));
    }

    segs
}

// 逗号分支的条件刻意保留 `!(a && b)` 形态,直接对应"排除两侧都是数字"这一条规则,
// 拆成德摩根式的多重 || 反而更难跟需求对照。
#[allow(clippy::nonminimal_bool)]
fn convert_line(line: &str) -> String {
    // 先把这一行拆成“可改”和“不可改”片段。
    let segs = segments(line);

    // 只有 Plain 片段计入"整行是否含中文",Protected 片段(如代码/链接)里的中文不算。
    // 这条布尔值只服务于“逗号兜底规则”:
    // 某行只要正文里出现过中文,就允许把某些紧贴词的半角逗号也当成中文逗号。
    let has_cjk = segs.iter().any(|seg| match seg {
        Segment::Plain(text) => text.chars().any(is_cjk),
        Segment::Protected(_) => false,
    });

    // 摊平成 (字符, 是否受保护) 序列:受保护字符原样直通,但仍留在序列里,
    // 让相邻 Plain 字符的 prev/nxt 判断能看到保护片段收尾处的真实字符。
    let chars: Vec<(char, bool)> = segs
        .iter()
        .flat_map(|seg| {
            // 把两种片段统一展开成“文本 + 是否受保护”的形式。
            let (text, protected) = match *seg {
                Segment::Plain(text) => (text, false),
                Segment::Protected(text) => (text, true),
            };
            // 逐字符展开,每个字符都带上它是否来自受保护片段。
            text.chars().map(move |ch| (ch, protected))
        })
        .collect();

    // 输出缓冲区,容量预估为原字符数,减少扩容。
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    // 每行重新从“下一个双引号视为开引号”开始。
    let mut quote_open = true; // 下一个 " 当作开引号

    for (i, &(ch, protected)) in chars.iter().enumerate() {
        if protected {
            // 受保护字符完全不参与转换,直接透传。
            out.push(ch);
            continue;
        }

        // `prev` 看已经输出的前一个字符,因此能感知前面字符被转换后的结果。
        // 例子: `说"话"?`
        // 处理到 `?` 时,前一个字符已经是转换后的 `”`,所以问号仍能识别到中文语境。
        let prev = out.last().copied(); // 已转换的前一字符(支持链式判断)
        // `nxt` 看原始序列里的后一个字符,用于“前后文”判断。
        // 这里故意不从 `out` 里取“后一个字符”,因为后一个字符还没处理。
        let nxt = chars.get(i + 1).map(|&(c, _)| c);

        match ch {
            '"' => {
                // 每遇到一个半角双引号就开闭状态翻转一次。
                // 这是非常轻量的状态机: true 表示当前这个 `"` 应落成开引号 `“`,
                // false 表示应落成闭引号 `”`。
                out.push(if quote_open { '“' } else { '”' });
                quote_open = !quote_open;
            }
            '.' if prev.is_some_and(is_ctx) && prev != Some('.') && nxt != Some('.') => {
                out.push('。');
            }
            ',' if prev.is_some_and(is_ctx)
                || nxt.is_some_and(is_ctx)
                || (has_cjk
                    && !prev.is_some_and(char::is_whitespace)
                    && !nxt.is_some_and(char::is_whitespace)
                    && !(prev.is_some_and(|c| c.is_ascii_digit())
                        && nxt.is_some_and(|c| c.is_ascii_digit()))) =>
            {
                // 逗号稍微激进一点:
                // 1) 前后挨着中文语境字符时转;
                // 2) 或整行有中文、逗号两侧没空格、且不是纯数字分隔时转。
                //
                // 第 2 条是为了覆盖类似 `拦住),L1` 这种混排正文:
                // 左右未必都是中文,但整句明显是中文叙述里的停顿。
                //
                // 同时保留 `!(数字 && 数字)` 这层排除,避免把 `1,000` 转坏。
                out.push('，');
            }
            // 分号/冒号/问号/圆括号共用”前后紧邻中文语境”这条规则。
            ';' if prev.is_some_and(is_ctx) || nxt.is_some_and(is_ctx) => out.push('；'),
            ':' if prev.is_some_and(is_ctx) || nxt.is_some_and(is_ctx) => out.push('：'),
            '?' if prev.is_some_and(is_ctx) || nxt.is_some_and(is_ctx) => out.push('？'),
            '(' if prev.is_some_and(is_ctx) || nxt.is_some_and(is_ctx) => out.push('（'),
            ')' if prev.is_some_and(is_ctx) || nxt.is_some_and(is_ctx) => out.push('）'),
            // 其他字符原样保留。
            other => out.push(other),
        }
    }

    // 把输出字符数组重新拼成一整行字符串。
    out.into_iter().collect()
}

/// 单行发生的一处改动。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// 1-based 行号。
    // 用人类习惯的 1-based 行号,方便直接对应编辑器里的行号。
    pub lineno: usize,
    /// 转换前的原文。
    pub old: String,
    /// 转换后的新文。
    pub new: String,
}

/// [`process`] 的返回值:转换后的全文,以及逐行改动明细。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// 转换后的完整文本。
    pub text: String,
    /// 按行号顺序排列的改动列表;为空表示整份文本无需改动。
    // CLI 层据此决定打印 diff 和是否需要写回。
    pub changes: Vec<Change>,
}

/// 对整份文本做半角转全角标点转换,跳过代码块、行内代码与链接。
pub fn process(text: &str) -> Conversion {
    // 累积转换后的每一行,最后再 join 回完整文本。
    let mut out_lines = Vec::new();
    // 累积所有发生变化的行,供调用方展示 diff。
    let mut changes = Vec::new();
    // `None` 表示当前不在代码块内;
    // `Some((字符, 长度))` 记录是用什么围栏打开的,便于正确匹配关闭围栏。
    let mut fence: Option<(char, usize)> = None; // 开栏定界符 (字符, 长度);None 表示不在代码块内

    // 按行处理,保留原有行顺序;`enumerate` 同时给出 0-based 下标。
    for (idx, line) in text.split('\n').enumerate() {
        // 对外暴露时转成更符合直觉的 1-based 行号。
        let lineno = idx + 1;

        if let Some(caps) = FENCE_RE.captures(line) {
            // 第 1 个捕获组就是实际的围栏串,例如 ``` 或 ~~~~。
            let marker = caps.get(1).unwrap().as_str();
            // 围栏只关心“用什么字符打开”和“连了多少个”。
            let marker_char = marker.chars().next().unwrap();
            let marker_len = marker.chars().count();

            match fence {
                None => {
                    // 当前不在代码块里,看到围栏就视为开栏。
                    // 即使这一行是 ```python 这种带 info string 的形式也没关系,
                    // 正则只抓开头的 ``` 作为 marker,整行照样原样保留。
                    fence = Some((marker_char, marker_len)); // 开栏(允许带 info string,如 ```python)
                    out_lines.push(line.to_string());
                    continue;
                }
                Some((fence_char, fence_len))
                    if marker_char == fence_char
                        && marker_len >= fence_len
                        && line.trim() == marker =>
                {
                    // 只有“同种围栏 + 长度不少于开栏 + 整行纯围栏”才算真正闭栏。
                    // 这里的 `line.trim() == marker` 很关键:
                    // 如果行里还有别的内容,哪怕开头长得像围栏,也只算代码块内容。
                    fence = None; // 闭栏:同种、不短于开栏、且无 info string
                    out_lines.push(line.to_string());
                    continue;
                }
                // 其他情况虽然长得像围栏,但不能改变当前 fence 状态。
                Some(_) => {} // 栏内的非配对围栏行,当作内容落到下面
            }
        }

        if fence.is_some() {
            // 代码块里的行一律不改,直接保留原文。
            // 这里不再做任何行内分析,因为代码/mermaid/配置片段里的标点都可能有语法意义。
            out_lines.push(line.to_string());
            continue;
        }

        // 非代码块行才进入正文标点转换。
        let converted = convert_line(line);
        if converted != line {
            // 只有发生变化时才记录 diff,减少无效输出。
            // 这里记录的是“整行前后对比”,不是更细粒度的字符级 patch。
            changes.push(Change {
                lineno,
                old: line.to_string(),
                new: converted.clone(),
            });
        }
        // 无论这一行是否变化,输出文本里都要放入最终版本。
        out_lines.push(converted);
    }

    Conversion {
        // 用 `\n` 重新拼回完整文本,保持输入文件的行结构。
        // 这里沿用 split/join 的策略,不额外引入更复杂的换行抽象。
        text: out_lines.join("\n"),
        changes,
    }
}

#[cfg(test)]
mod tests {
    use super::process;

    // 测试辅助函数:只关心转换后的文本本身,不关心 diff 明细。
    fn convert(input: &str) -> String {
        process(input).text
    }

    #[test]
    fn comma_after_cjk_context() {
        // 中文字符后面的半角逗号,应转成中文逗号。
        assert_eq!(convert("正文一,测试"), "正文一，测试");
    }

    #[test]
    fn colon_after_cjk_context() {
        // 中文字符后面的半角冒号,应转成中文冒号。
        assert_eq!(convert("中文:说明"), "中文：说明");
    }

    #[test]
    fn paired_quotes_with_question_mark() {
        // 双引号按出现顺序成对切换为开/闭弯引号,问号在中文语境下也应转换。
        assert_eq!(convert(r#"说"话"对吗?"#), "说“话”对吗？");
    }

    #[test]
    fn comma_no_space_line_has_cjk() {
        // 整行含中文、逗号两侧无空格时,即使右侧是英文 token,也按中文逗号处理。
        assert_eq!(convert("拦住),L1 既是"), "拦住），L1 既是");
    }

    #[test]
    fn keep_ascii_comma_with_space() {
        // 英文逗号常见形态是“逗号后带空格”,这种情况应保持半角。
        assert_eq!(
            convert("英文 Features, WUDF 保留"),
            "英文 Features, WUDF 保留"
        );
    }

    #[test]
    fn keep_decimal_point_and_extension() {
        // 小数点和文件扩展名里的点都不该误转成中文句号。
        assert_eq!(
            convert("小数 3.5 与 dashboard.md 保留"),
            "小数 3.5 与 dashboard.md 保留"
        );
    }

    #[test]
    fn keep_ellipsis() {
        // 连续三个点表示省略号近似写法,不应拆开转换。
        assert_eq!(convert("等等...继续"), "等等...继续");
    }

    #[test]
    fn inline_html_attr_quotes_untouched() {
        // HTML 标签整体受保护,标签外的普通正文逗号仍可转换。
        assert_eq!(
            convert(r#"看图 <img src="a.png" alt="示意">,清楚"#),
            r#"看图 <img src="a.png" alt="示意">，清楚"#
        );
    }

    #[test]
    fn fence_inner_tilde_does_not_close_backtick_fence() {
        // 反引号围栏打开后,内部出现波浪线围栏样式文本也不能提前闭合。
        let src = "```python\nx = \"a,b\"\n~~~\ny = \"c,d\"\n```";
        assert_eq!(convert(src), src);
    }

    #[test]
    fn semicolon_after_cjk_context() {
        // 分号与逗号/冒号类似,只要贴近中文语境就应转换。
        assert_eq!(convert("分号中文;继续测试"), "分号中文；继续测试");
    }

    #[test]
    fn colon_before_cjk_context() {
        // 冒号右侧是中文时也成立,不是只能看左侧。
        assert_eq!(convert("配置key:值"), "配置key：值");
    }

    #[test]
    fn keep_ip_colon_port() {
        // IP:端口 属于典型技术语法,不应因为有冒号就误转。
        assert_eq!(
            convert("IP地址 127.0.0.1:8080 保留"),
            "IP地址 127.0.0.1:8080 保留"
        );
    }

    #[test]
    fn keep_ascii_question_mark() {
        // 英文/代码风格的 `a ? b` 不属于中文问号语境,保持半角。
        assert_eq!(convert("反问 a ? b 保留"), "反问 a ? b 保留");
    }

    #[test]
    fn quote_toggle_with_trailing_unmatched() {
        // 如果某行引号个数是奇数,最后一个会被当作新的开引号。
        assert_eq!(convert(r#"三个引号"测试"再来""#), "三个引号“测试”再来“");
    }

    #[test]
    fn quote_toggle_two_pairs() {
        // 多组引号连续出现时,状态机会持续在开/闭之间切换。
        assert_eq!(convert(r#"四个引号"一""二"测试"#), "四个引号“一”“二”测试");
    }

    #[test]
    fn quote_state_resets_per_line() {
        // 引号开闭状态是“按行重置”的,上一行未闭合不会污染下一行。
        let src = "第一行\"未闭合引号\n第二行\"应重置为开引号,而非闭引号";
        let want = "第一行“未闭合引号\n第二行“应重置为开引号，而非闭引号";
        assert_eq!(convert(src), want);
    }

    #[test]
    fn stash_protects_inline_code() {
        // 行内代码整体受保护,代码外的正文逗号仍按中文规则转换。
        assert_eq!(
            convert("行内代码 `a,b:c` 测试,验证"),
            "行内代码 `a,b:c` 测试，验证"
        );
    }

    #[test]
    fn stash_protects_markdown_link_url() {
        // Markdown 链接的 URL 段 `](...)` 不应被修改,链接后的正文仍可转换。
        assert_eq!(
            convert("链接 [点这里](http://a.com/b,c) 测试,后续"),
            "链接 [点这里](http://a.com/b,c) 测试，后续"
        );
    }

    #[test]
    fn stash_protects_bare_url() {
        // 裸 URL 也受保护,避免把 URL 里的逗号、问号等改坏。
        assert_eq!(
            convert("裸链接 https://a.com/x,y 后面,转换"),
            "裸链接 https://a.com/x,y 后面，转换"
        );
    }

    #[test]
    fn fence_too_short_does_not_close() {
        // 开栏用了四个反引号时,三个反引号不够资格闭栏。
        let src = "````\n外层四个反引号打开\n```\n内层三个反引号偏短,不该关闭外层,这里的逗号,应保持半角\n````\n结束后,这里的逗号应转换";
        let want = "````\n外层四个反引号打开\n```\n内层三个反引号偏短,不该关闭外层,这里的逗号,应保持半角\n````\n结束后，这里的逗号应转换";
        assert_eq!(convert(src), want);
    }

    #[test]
    fn context_triggered_by_fullwidth_dash() {
        // 中文语境不只看汉字,全角破折号也能触发上下文判断。
        assert_eq!(
            convert("全角破折号后—,这个逗号也该转"),
            "全角破折号后—，这个逗号也该转"
        );
    }

    #[test]
    fn parens_in_cjk_context() {
        assert_eq!(convert("中文(说明)继续"), "中文（说明）继续");
    }

    #[test]
    fn parens_in_ascii_context() {
        assert_eq!(convert("function(arg) works"), "function(arg) works");
    }

    #[test]
    fn paren_open_before_cjk() {
        assert_eq!(convert("see (中文说明)"), "see （中文说明）");
    }

    #[test]
    fn period_after_closing_paren() {
        assert_eq!(convert("中文(说明).继续"), "中文（说明）。继续");
    }

    #[test]
    fn context_triggered_by_fullwidth_letter() {
        // 全角字母属于全角块字符,也应该被视为中文语境的一部分。
        assert_eq!(
            convert("全角字母Ａ,后面这个逗号呢"),
            "全角字母Ａ，后面这个逗号呢"
        );
    }
}
