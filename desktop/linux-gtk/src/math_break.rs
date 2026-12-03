//! Line-break opportunities inside inline TeX, as KaTeX gives them in the
//! Qt reader: after a top-level relation (`=`, `<`, `\le`, …) or binary
//! operator (`+`, `-`, `\cdot`, …). Each piece renders as its own vector
//! formula, so a narrow table cell wraps between them instead of clipping.

const RELATIONS: &[&str] = &[
    "le", "leq", "ge", "geq", "ne", "neq", "approx", "equiv", "sim", "simeq", "cong", "propto",
    "to", "rightarrow", "Rightarrow", "leftarrow", "Leftarrow", "leftrightarrow",
    "Leftrightarrow", "iff", "implies", "mapsto", "lt", "gt", "ll", "gg", "in", "notin",
    "subset", "subseteq", "supset", "supseteq",
];
const BINARIES: &[&str] = &["cdot", "times", "pm", "mp", "div", "ast", "circ", "oplus", "otimes", "cup", "cap"];
const STYLES: &[&str] = &["\\displaystyle", "\\textstyle"];

/// The pieces of `tex`, each valid on its own; one piece when there is no
/// top-level break or the formula is too short to be worth breaking.
pub(super) fn pieces(tex: &str) -> Vec<String> {
    let trimmed = tex.trim();
    let (style, body) = STYLES
        .iter()
        .find_map(|style| trimmed.strip_prefix(style).map(|rest| (*style, rest)))
        .unwrap_or(("", trimmed));
    // A space keeps `\displaystyle` apart from a following letter.
    let style = if style.is_empty() { String::new() } else { format!("{style} ") };
    if body.chars().count() < 24 {
        return vec![tex.to_owned()];
    }
    let bytes = body.as_bytes();
    let mut breaks = Vec::new();
    let mut depth = 0i32;
    // Whether the previous top-level token can be a left operand.
    let mut operand = false;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\\' => {
                let start = index + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end == start {
                    // `\{`, `\,`, `\|` …: one escaped character.
                    index = (start + 1).min(bytes.len());
                    operand = true;
                    continue;
                }
                let name = &body[start..end];
                match name {
                    "left" | "begin" => depth += 1,
                    "right" | "end" => depth -= 1,
                    _ => {}
                }
                index = end;
                if depth == 0 && RELATIONS.contains(&name) {
                    breaks.push(index);
                    operand = false;
                } else if depth == 0 && BINARIES.contains(&name) && operand {
                    breaks.push(index);
                    operand = false;
                } else if name == "right" || name == "end" {
                    // Skip the delimiter or environment name that follows.
                    operand = true;
                } else {
                    operand = !matches!(name, "left" | "begin" | "quad" | "qquad");
                }
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                operand = true;
            }
            b'^' | b'_' => {
                // A one-token script is never a break point.
                index += 1;
                while index < bytes.len() && bytes[index] == b' ' {
                    index += 1;
                }
                if index < bytes.len() && bytes[index] != b'{' && bytes[index] != b'\\' {
                    index += 1;
                }
                operand = true;
                continue;
            }
            b'=' | b'<' | b'>' if depth == 0 => {
                breaks.push(index + 1);
                operand = false;
            }
            b'+' | b'-' if depth == 0 && operand => {
                breaks.push(index + 1);
                operand = false;
            }
            b' ' | b'\t' | b'\n' => {}
            // Brackets group like braces: KaTeX may break inside them, but
            // the Qt reader's tables keep `(V_GS - V_t)` together.
            b'(' | b'[' => {
                depth += 1;
                operand = false;
            }
            b')' | b']' => {
                depth -= 1;
                operand = true;
            }
            b',' => operand = false,
            _ => operand = true,
        }
        index += 1;
    }
    if depth != 0 || breaks.is_empty() {
        return vec![tex.to_owned()];
    }
    let mut pieces = Vec::new();
    let mut from = 0;
    for at in breaks {
        if at >= body.len() || body[at..].trim().is_empty() {
            break;
        }
        let piece = body[from..at].trim();
        if !piece.is_empty() {
            // `{}` keeps the operator's spacing once its right operand moves
            // to the next piece.
            pieces.push(format!("{style}{piece}{{}}"));
        }
        from = at;
    }
    let rest = body[from..].trim();
    if !rest.is_empty() {
        pieces.push(format!("{style}{rest}"));
    }
    if pieces.len() < 2 {
        return vec![tex.to_owned()];
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::pieces;

    #[test]
    fn breaks_after_relations_and_binary_operators() {
        assert_eq!(
            pieces(r"I_D = \dfrac{1}{2}k_n'\dfrac{W}{L}(V_{GS} - V_t)^2 = \dfrac{1}{2}k_n'\dfrac{W}{L}V_{OV}^2"),
            vec![
                r"I_D ={}".to_owned(),
                r"\dfrac{1}{2}k_n'\dfrac{W}{L}(V_{GS} - V_t)^2 ={}".to_owned(),
                r"\dfrac{1}{2}k_n'\dfrac{W}{L}V_{OV}^2".to_owned(),
            ]
        );
    }

    #[test]
    fn keeps_groups_scripts_and_unary_signs_whole() {
        let tex = r"I_D = k_n'\dfrac{W}{L}\left(V_{OV} V_{DS} - \dfrac{1}{2}V_{DS}^2\right)";
        assert_eq!(pieces(tex), vec![r"I_D ={}".to_owned(), r"k_n'\dfrac{W}{L}\left(V_{OV} V_{DS} - \dfrac{1}{2}V_{DS}^2\right)".to_owned()]);
        assert_eq!(pieces(r"x = -5 + e^{-t} + y_-"), vec![r"x = -5 + e^{-t} + y_-".to_owned()]);
        assert_eq!(pieces(r"\displaystyle\frac{1}{2\pi}\int_{-\infty}^{\infty} |X(j\omega)|^2\,d\omega = E_x + E_y")[1], r"\displaystyle E_x +{}");
    }

    #[test]
    fn short_or_unbalanced_formulas_stay_whole() {
        assert_eq!(pieces("a = b"), vec!["a = b".to_owned()]);
        assert_eq!(pieces(r"\left( a = b + c + d + e + f + g"), vec![r"\left( a = b + c + d + e + f + g".to_owned()]);
    }
}
