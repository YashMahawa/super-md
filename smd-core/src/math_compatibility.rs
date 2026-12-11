use typst::syntax::{SyntaxKind, SyntaxNode};

// MiTeX's embedded symbol names predate the shipping Typst symbol inventory.
// Match syntax nodes rather than text: #textmath[...] contains literal markup
// which must never be renamed, even when it looks like a symbol identifier.
pub(crate) fn compatible_math(value: &str) -> String {
    // Ordinary equations need no extra syntax tree. All legacy identifiers
    // below contain a dot, except `diff`.
    if !value.contains('.') && !value.contains("diff") { return value.to_owned(); }
    fn replacement(name: &str) -> Option<&'static str> {
        Some(match name {
            "angle.l" => "chevron.l", "angle.r" => "chevron.r",
            "angle.l.double" => "chevron.l.double", "angle.r.double" => "chevron.r.double",
            "ast.circle" => "convolve.o",
            "dot.circle" => "dot.o", "dot.circle.big" => "dot.o.big",
            "plus.circle" => "plus.o", "plus.circle.big" => "plus.o.big",
            "times.circle" => "times.o", "times.circle.big" => "times.o.big",
            "minus.circle" => "minus.o", "circle.nested" => "compose.o",
            "dash.circle" => "dash.o",
            "arrow.l.dash" => "arrow.l.dashed", "arrow.r.dash" => "arrow.r.dashed",
            "planck.reduce" => "planck",
            "bracket.l.double" => "bracket.l.stroked", "bracket.r.double" => "bracket.r.stroked",
            "ohm.inv" => "Omega.inv", "diff" => "partial",
            _ => return None,
        })
    }
    fn visit(node: &SyntaxNode, offset: usize, edits: &mut Vec<(std::ops::Range<usize>, &'static str)>) {
        if matches!(node.kind(), SyntaxKind::MathIdent | SyntaxKind::MathFieldAccess) {
            if let Some(new) = replacement(&node.full_text()) {
                edits.push((offset..offset + node.len(), new));
                return;
            }
        }
        let mut child_offset = offset;
        for child in node.children() {
            visit(child, child_offset, edits);
            child_offset += child.len();
        }
    }
    let mut edits = Vec::new();
    visit(&typst::syntax::parse_math(value), 0, &mut edits);
    let mut output = value.to_owned();
    for (range, new) in edits.into_iter().rev() { output.replace_range(range, new); }
    output
}

/// KaTeX separates `cases` columns by 1em; Typst's alignment points add no
/// space, so `1, & t \ge 0` would print as `1,t ≥ 0`. Insert the gap at each
/// top-level `&` of a cases-like environment before MiTeX converts it.
pub(crate) fn spaced_cases(tex: &str) -> std::borrow::Cow<'_, str> {
    if !tex.contains("cases}") {
        return std::borrow::Cow::Borrowed(tex);
    }
    let mut output = String::with_capacity(tex.len() + 16);
    // Stack of open environments: true when it is a cases environment.
    let mut stack: Vec<bool> = Vec::new();
    let mut rest = tex;
    while let Some(ch) = rest.chars().next() {
        if ch == '\\' {
            if let Some(name) = rest.strip_prefix("\\begin{").and_then(|tail| tail.split_once('}')).map(|(name, _)| name) {
                stack.push(name.ends_with("cases") || name.ends_with("cases*"));
                let length = "\\begin{".len() + name.len() + 1;
                output.push_str(&rest[..length]);
                rest = &rest[length..];
                continue;
            }
            if let Some(name) = rest.strip_prefix("\\end{").and_then(|tail| tail.split_once('}')).map(|(name, _)| name) {
                stack.pop();
                let length = "\\end{".len() + name.len() + 1;
                output.push_str(&rest[..length]);
                rest = &rest[length..];
                continue;
            }
            // Keep escaped characters such as `\&` and `\\` intact.
            let length = 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
            output.push_str(&rest[..length]);
            rest = &rest[length..];
            continue;
        }
        if ch == '&' && stack.last() == Some(&true) {
            output.push_str("&\\quad ");
        } else {
            output.push(ch);
        }
        rest = &rest[ch.len_utf8()..];
    }
    std::borrow::Cow::Owned(output)
}

/// KaTeX keeps a thin gap between an operator such as `\cos` and a following
/// `\left(` even after `\!`; Typst does not, so `\cos\!\left(` would touch.
/// Dropping that negative space gives the same result as the reader.
pub(crate) fn operator_spacing(tex: &str) -> std::borrow::Cow<'_, str> {
    const OPERATORS: &[&str] = &[
        "sin", "cos", "tan", "cot", "sec", "csc", "sinh", "cosh", "tanh", "coth", "arcsin", "arccos", "arctan",
        "log", "ln", "lg", "exp", "det", "dim", "ker", "deg", "arg", "max", "min", "sup", "inf", "lim", "Pr",
    ];
    if !tex.contains("\\!") {
        return std::borrow::Cow::Borrowed(tex);
    }
    let mut output = String::with_capacity(tex.len());
    let mut rest = tex;
    while let Some(at) = rest.find("\\!") {
        let before = &rest[..at];
        let after = &rest[at + 2..];
        let follows_operator = OPERATORS.iter().any(|name| {
            before.strip_suffix(name).is_some_and(|head| head.ends_with('\\'))
        });
        let leads_delimiter = after.trim_start().starts_with("\\left") || after.trim_start().starts_with('(');
        output.push_str(before);
        if !(follows_operator && leads_delimiter) {
            output.push_str("\\!");
        }
        rest = after;
    }
    output.push_str(rest);
    std::borrow::Cow::Owned(output)
}

/// Primes beside a subscript, `k_n'` or `k'_n` (both `k'_n` in TeX and in
/// the Qt reader's KaTeX). MiTeX emits `k '_(n)`, which typst draws with the
/// subscript hanging off the prime; `k^{\prime}_n` stacks them under `k`.
pub(crate) fn script_primes(tex: &str) -> std::borrow::Cow<'_, str> {
    if !tex.contains('\'') || !tex.contains('_') {
        return std::borrow::Cow::Borrowed(tex);
    }
    let chars: Vec<char> = tex.chars().collect();
    let primed = |count: usize| format!("^{{{}}}", "\\prime".repeat(count));
    let mut out = String::with_capacity(tex.len() + 16);
    let mut index = 0;
    let mut changed = false;
    while index < chars.len() {
        let escaped = index > 0 && chars[index - 1] == '\\';
        // `k'_n`: primes directly before a subscript.
        if chars[index] == '\'' && !escaped {
            let mut end = index;
            while end < chars.len() && chars[end] == '\'' {
                end += 1;
            }
            if end < chars.len() && chars[end] == '_' {
                out.push_str(&primed(end - index));
                index = end;
                changed = true;
                continue;
            }
        }
        // `k_n'`: primes right after the subscript.
        if chars[index] == '_' && !escaped {
            let start = index + 1;
            let mut end = start;
            if end < chars.len() && chars[end] == '{' {
                let mut depth = 0;
                while end < chars.len() {
                    match chars[end] {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                end += 1;
                                break;
                            }
                        }
                        '\\' => end += 1,
                        _ => {}
                    }
                    end += 1;
                }
                end = end.min(chars.len());
            } else if end < chars.len() && chars[end] == '\\' {
                end += 1;
                while end < chars.len() && chars[end].is_ascii_alphabetic() {
                    end += 1;
                }
            } else if end < chars.len() {
                end += 1;
            }
            let mut primes = end;
            while primes < chars.len() && chars[primes] == '\'' {
                primes += 1;
            }
            if primes > end {
                out.push_str(&primed(primes - end));
                out.push('_');
                out.extend(&chars[start..end]);
                index = primes;
                changed = true;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(tex)
    }
}

/// A bare `|` is an ordinary symbol in TeX and KaTeX, so `|a| > |b|` keeps
/// its two absolute values. Typst pairs bars as fences across the whole
/// formula (`| > |` became one pair), so mark each bare bar ordinary.
/// Sized and escaped bars (`\left|`, `\big|`, `\|`) and array column
/// specifications are left alone.
pub(crate) fn ordinary_bars(tex: &str) -> std::borrow::Cow<'_, str> {
    const SIZED: &[&str] = &[
        "left", "right", "middle", "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr",
        "biggl", "biggr", "Biggl", "Biggr", "bigm", "Bigm",
    ];
    // Table cells reach here with `|` already spelled `\vert` (see
    // `normalize_table_math`), so those must be marked ordinary too.
    if !tex.contains('|') && !tex.contains("\\vert") && !tex.contains("\\Vert") {
        return std::borrow::Cow::Borrowed(tex);
    }
    let chars: Vec<char> = tex.chars().collect();
    let mut out = String::with_capacity(tex.len() + 32);
    let mut command = String::new();
    let mut index = 0;
    let mut changed = false;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' {
            let start = index + 1;
            let mut end = start;
            while end < chars.len() && chars[end].is_ascii_alphabetic() {
                end += 1;
            }
            if end == start {
                // A bare `\|` is an ordinary symbol in KaTeX, as `|` is;
                // as a fence it gained a gap after the opening one (`‖ u‖`).
                if chars.get(start) == Some(&'|') && !SIZED.contains(&command.as_str()) {
                    out.push_str("\\mathord{\\|}");
                    changed = true;
                    index = start + 1;
                    command.clear();
                    continue;
                }
                // `\{`, `\,` …: copy the escaped character as is.
                out.extend(&chars[index..(start + 1).min(chars.len())]);
                index = start + 1;
                command.clear();
                continue;
            }
            let sized = SIZED.contains(&command.as_str());
            command = chars[start..end].iter().collect();
            if matches!(command.as_str(), "Vert" | "vert") && !sized {
                out.push_str(&format!("\\mathord{{\\{command}}}"));
                changed = true;
                index = end;
                command.clear();
                continue;
            }
            out.extend(&chars[index..end]);
            index = end;
            // `\begin{array}{c|c}`: copy the column specification whole.
            if command == "begin" {
                let rest: String = chars[index..].iter().collect();
                for name in ["{array}", "{tabular}", "{darray}"] {
                    if let Some(after) = rest.strip_prefix(name) {
                        let spec = after.trim_start();
                        if spec.starts_with('{') {
                            let skip = name.chars().count() + (after.chars().count() - spec.chars().count());
                            let close = spec.find('}').map_or(spec.len(), |at| at + 1);
                            let spec_len = spec[..close].chars().count();
                            out.extend(&chars[index..index + skip + spec_len]);
                            index += skip + spec_len;
                        }
                        break;
                    }
                }
                command.clear();
            }
            continue;
        }
        if ch == '|' && !SIZED.contains(&command.as_str()) {
            out.push_str("\\mathord{|}");
            changed = true;
        } else {
            out.push(ch);
        }
        if !ch.is_whitespace() {
            command.clear();
        }
        index += 1;
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(tex)
    }
}

/// A bare `*` is the centred `\ast` operator in TeX and KaTeX; MiTeX passes
/// it through as a raised text asterisk (`x_1(t)*x_2(t)` looked like a power).
pub(crate) fn centred_asterisks(tex: &str) -> std::borrow::Cow<'_, str> {
    if !tex.contains('*') {
        return std::borrow::Cow::Borrowed(tex);
    }
    let mut out = String::with_capacity(tex.len() + 16);
    let mut previous = '\0';
    let mut changed = false;
    for ch in tex.chars() {
        if ch == '*' && previous != '\\' && previous != '^' && previous != '_' {
            out.push_str("\\ast ");
            changed = true;
        } else {
            out.push(ch);
        }
        previous = ch;
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(tex)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starred_and_missing_environments_convert() {
        for tex in [r"\begin{equation*} x = 1 \end{equation*}", r"\begin{align*} a &= b \\ c &= d \end{align*}", r"\begin{multline} m = n \end{multline}", r"\begin{flalign} f &= g \end{flalign}", r"\begin{gather*} h = i \end{gather*}"] {
            let ready = math_environments(tex);
            assert!(mitex::convert_math(&ready, None).is_ok(), "{tex} -> {ready}");
        }
        assert!(matches!(math_environments(r"\begin{equation} x \end{equation}"), std::borrow::Cow::Borrowed(_)));
    }

    use super::{centred_asterisks, compatible_math, operator_spacing, ordinary_bars, script_primes, spaced_cases};

    #[test]
    fn primes_after_subscripts_move_before_them() {
        assert_eq!(script_primes(r"k_n'\dfrac{W}{L}"), r"k^{\prime}_n\dfrac{W}{L}");
        assert_eq!(script_primes(r"k'_n"), r"k^{\prime}_n");
        assert_eq!(script_primes(r"V_{GS}'' + x_\alpha'"), r"V^{\prime\prime}_{GS} + x^{\prime}_\alpha");
        assert_eq!(script_primes(r"f'(x) + a_b"), r"f'(x) + a_b");
        assert_eq!(script_primes(r"\_'"), r"\_'");
    }

    #[test]
    fn bare_asterisks_are_centred_operators() {
        assert_eq!(centred_asterisks(r"x_1(t)*x_2(t)"), r"x_1(t)\ast x_2(t)");
        assert_eq!(centred_asterisks(r"z^* + w_*"), r"z^* + w_*");
    }

    #[test]
    fn bare_bars_are_ordinary_but_sized_ones_stay() {
        assert_eq!(ordinary_bars(r"|V_t| > |a|"), r"\mathord{|}V_t\mathord{|} > \mathord{|}a\mathord{|}");
        assert_eq!(ordinary_bars(r"\left| x \right| + \big| y"), r"\left| x \right| + \big| y");
        // Norms: bare `\|` and `\Vert` are ordinary too; sized ones stay fences.
        assert_eq!(ordinary_bars(r"\|\mathbf{u}\|_0"), r"\mathord{\|}\mathbf{u}\mathord{\|}_0");
        assert_eq!(ordinary_bars(r"\Vert v\Vert + \left\| w \right\|"), r"\mathord{\Vert} v\mathord{\Vert} + \left\| w \right\|");
        assert_eq!(ordinary_bars(r"\begin{array}{c|c} a & |b| \end{array}"), r"\begin{array}{c|c} a & \mathord{|}b\mathord{|} \end{array}");
    }

    #[test]
    fn operator_keeps_its_gap_before_delimiters() {
        assert_eq!(operator_spacing(r"\cos\!\left(x\right)"), r"\cos\left(x\right)");
        assert_eq!(operator_spacing(r"a\!b"), r"a\!b");
        assert_eq!(operator_spacing(r"\epsilon\!\left(x\right)"), r"\epsilon\!\left(x\right)");
    }

    #[test]
    fn cases_columns_get_katex_spacing() {
        assert_eq!(spaced_cases(r"x"), "x");
        assert_eq!(
            spaced_cases(r"\begin{cases} 1, & t \ge 0 \\ 0, & a \& b \end{cases}"),
            r"\begin{cases} 1, &\quad  t \ge 0 \\ 0, &\quad  a \& b \end{cases}"
        );
        assert_eq!(
            spaced_cases(r"\begin{cases} \begin{matrix} a & b \end{matrix} & c \end{cases}"),
            r"\begin{cases} \begin{matrix} a & b \end{matrix} &\quad  c \end{cases}"
        );
    }

    #[test]
    fn changes_symbols_but_preserves_markup_strings_and_unicode_offsets() {
        assert_eq!(compatible_math("ast.circle_N"), "convolve.o_N");
        assert_eq!(compatible_math("α + ast.circle_N + ast.circle"), "α + convolve.o_N + convolve.o");
        assert_eq!(compatible_math(r#"ast.circle + "ast.circle" + #textmath[ast.circle angle.l diff];"#),
            r#"convolve.o + "ast.circle" + #textmath[ast.circle angle.l diff];"#);
        assert_eq!(compatible_math("dot.circle.big + plus.circle + diff"), "dot.o.big + plus.o + partial");
    }
}

/// `1{,}000`: a braced comma is an ordinary symbol in TeX and KaTeX, with
/// no punctuation space after it. MiTeX drops the braces, so Typst would
/// print `1, 000`; `\mathord` keeps the digits together.
pub(crate) fn grouped_commas(tex: &str) -> std::borrow::Cow<'_, str> {
    let commas = if tex.contains("{,}") {
        std::borrow::Cow::Owned(tex.replace("{,}", "\\mathord{,}"))
    } else {
        std::borrow::Cow::Borrowed(tex)
    };
    match trailing_operators(&commas) {
        std::borrow::Cow::Borrowed(_) => commas,
        std::borrow::Cow::Owned(changed) => std::borrow::Cow::Owned(changed),
    }
}

/// `10^6+` or `x^{-}`: TeX makes a binary `+`/`-` that ends a formula,
/// group, cell or row an ordinary symbol, with no space after it. Typst
/// keeps binary spacing, so `10^6+ transistors` read `10⁶ +`. Text
/// arguments (`\text{--}`) are copied untouched.
pub(crate) fn trailing_operators(tex: &str) -> std::borrow::Cow<'_, str> {
    if !tex.contains('+') && !tex.contains('-') {
        return std::borrow::Cow::Borrowed(tex);
    }
    let chars: Vec<char> = tex.chars().collect();
    let mut out = String::with_capacity(tex.len() + 16);
    let mut changed = false;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' {
            let start = index + 1;
            let mut end = start;
            while end < chars.len() && chars[end].is_ascii_alphabetic() {
                end += 1;
            }
            let name: String = chars[start..end].iter().collect();
            if end == start {
                out.extend(&chars[index..(start + 1).min(chars.len())]);
                index = start + 1;
                continue;
            }
            out.push_str(&format!("\\{name}"));
            index = end;
            let text_like = name.starts_with("text") || matches!(name.as_str(), "mbox" | "operatorname" | "label" | "tag" | "begin" | "end");
            if text_like {
                // Copy the braced argument verbatim.
                let mut at = index;
                while at < chars.len() && chars[at] == ' ' {
                    at += 1;
                }
                if chars.get(at) == Some(&'{') {
                    let mut depth = 0;
                    let mut close = at;
                    while close < chars.len() {
                        match chars[close] {
                            '\\' => close += 1,
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        close += 1;
                    }
                    let close = close.min(chars.len().saturating_sub(1));
                    out.extend(&chars[index..=close]);
                    index = close + 1;
                }
            }
            continue;
        }
        if ch == '+' || ch == '-' {
            let mut next = index + 1;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            let ends = match chars.get(next) {
                None | Some('}' | '&' | ')' | ']') => true,
                Some('\\') => {
                    let rest: String = chars[next..chars.len().min(next + 7)].iter().collect();
                    rest.starts_with("\\\\") || rest.starts_with("\\right") || rest.starts_with("\\end")
                }
                _ => false,
            };
            // `{+}`/`{-}` already are ordinary; `^-` and `_+` are a lone script.
            let previous = out.trim_end().chars().last();
            let lone = matches!(previous, Some('{' | '^' | '_'));
            if ends && !lone && previous.is_some() {
                out.push_str(&format!("\\mathord{{{ch}}}"));
                changed = true;
                index += 1;
                continue;
            }
        }
        out.push(ch);
        index += 1;
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(tex)
    }
}

#[cfg(test)]
mod trailing_operator_tests {
    use super::trailing_operators;

    #[test]
    fn trailing_binary_operators_become_ordinary() {
        assert_eq!(trailing_operators(r"10^4\text{--}10^6+"), r"10^4\text{--}10^6\mathord{+}");
        assert_eq!(trailing_operators(r"a + b"), r"a + b");
        assert_eq!(trailing_operators(r"x^{n-} + y_{-}"), r"x^{n\mathord{-}} + y_{-}");
        assert_eq!(trailing_operators(r"\begin{array}{c} a- \\ b \end{array}"), r"\begin{array}{c} a\mathord{-} \\ b \end{array}");
        assert_eq!(trailing_operators(r"-1"), r"-1");
    }
}

/// `\text{(or with } \omega`: KaTeX keeps a space at the edge of a text
/// argument, but Typst trims the edge spaces of `#textmath[...]`, so the
/// PDF read "withω". A no-break space survives and has the text font's
/// own word width, as in the reader.
pub(crate) fn text_edge_spaces(tex: &str) -> std::borrow::Cow<'_, str> {
    const TEXT: &[&str] = &["text", "textrm", "textit", "textbf", "textsf", "texttt", "textnormal", "textup", "mbox", "hbox"];
    if !TEXT.iter().any(|name| tex.contains(&format!("\\{name}{{"))) {
        return std::borrow::Cow::Borrowed(tex);
    }
    let chars: Vec<char> = tex.chars().collect();
    let mut out = String::with_capacity(tex.len() + 8);
    let mut changed = false;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch != '\\' {
            out.push(ch);
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < chars.len() && chars[end].is_ascii_alphabetic() {
            end += 1;
        }
        if end == start {
            out.extend(&chars[index..(start + 1).min(chars.len())]);
            index = start + 1;
            continue;
        }
        let name: String = chars[start..end].iter().collect();
        out.push('\\');
        out.push_str(&name);
        index = end;
        if !TEXT.contains(&name.as_str()) || chars.get(index) != Some(&'{') {
            continue;
        }
        // Find the matching brace; escaped braces do not count.
        let mut depth = 0usize;
        let mut close = None;
        let mut at = index;
        while at < chars.len() {
            match chars[at] {
                '\\' => at += 1,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        let Some(close) = close else { continue };
        let body: String = chars[index + 1..close].iter().collect();
        let trimmed = body.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\n');
        if trimmed.is_empty() || trimmed.len() == body.len() {
            out.extend(&chars[index..=close]);
        } else {
            let lead = if body.starts_with([' ', '\t', '\n']) { "\u{a0}" } else { "" };
            let tail = if body.ends_with([' ', '\t', '\n']) { "\u{a0}" } else { "" };
            out.push_str(&format!("{{{lead}{trimmed}{tail}}}"));
            changed = true;
        }
        index = close + 1;
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(tex)
    }
}

#[cfg(test)]
mod spacing_tests {
    use super::{ordinary_bars, text_edge_spaces};

    #[test]
    fn text_arguments_keep_their_edge_spaces() {
        assert_eq!(text_edge_spaces(r"\text{(or with } \omega"), "\\text{(or with\u{a0}} \\omega");
        assert_eq!(text_edge_spaces(r"x\text{ if }y"), "x\\text{\u{a0}if\u{a0}}y");
        assert_eq!(text_edge_spaces(r"\textbf{a {b} } c"), "\\textbf{a {b}\u{a0}} c");
        assert_eq!(text_edge_spaces(r"\text{none} \text{ }"), r"\text{none} \text{ }");
        assert_eq!(text_edge_spaces(r"\textcolor{red}{ x }"), r"\textcolor{red}{ x }");
    }

    #[test]
    fn table_cell_vert_bars_are_ordinary() {
        // Table rows reach the converter with `|` spelled `\vert `.
        assert_eq!(ordinary_bars(r"e^{-a\vert t\vert }"), r"e^{-a\mathord{\vert} t\mathord{\vert} }");
        assert_eq!(ordinary_bars(r"\left\vert z \right\vert"), r"\left\vert z \right\vert");
    }
}

/// MiTeX rejects starred math environments (`equation*`, `align*`…) and
/// lacks `multline` and `flalign`. The star only stops numbering, which the
/// note's numbering has already decided, so a formula typesets as its
/// unstarred form, `multline` as `gather` and `flalign` as `align`.
pub(crate) fn math_environments(tex: &str) -> std::borrow::Cow<'_, str> {
    use std::sync::LazyLock;
    static ENVIRONMENT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\\(begin|end)\s*\{(equation|align|alignat|gather|multline|flalign)(\*?)\}").unwrap()
    });
    if !ENVIRONMENT.captures_iter(tex).any(|found| !found[3].is_empty() || matches!(&found[2], "multline" | "flalign")) {
        return std::borrow::Cow::Borrowed(tex);
    }
    ENVIRONMENT.replace_all(tex, |found: &regex::Captures| {
        let name = match &found[2] {
            "multline" => "gather",
            "flalign" => "align",
            name => name,
        };
        format!("\\{}{{{name}}}", &found[1])
    })
}
