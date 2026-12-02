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

#[cfg(test)]
mod tests {
    use super::{compatible_math, operator_spacing, spaced_cases};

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
