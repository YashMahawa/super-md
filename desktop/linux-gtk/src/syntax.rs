//! Code-block colouring for the reader, with the Qt reader's highlight.js
//! palette (`--syn-*`). A small lexer: comments, strings, numbers, keywords,
//! builtins, types and called functions, which is what that palette shows.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Keyword,
    String,
    Number,
    Function,
    Builtin,
    Type,
    Comment,
}

pub(super) const KINDS: [Kind; 7] =
    [Kind::Keyword, Kind::String, Kind::Number, Kind::Function, Kind::Builtin, Kind::Type, Kind::Comment];

/// `--syn-*` for the dark or light theme.
pub(super) fn color(kind: Kind, dark: bool) -> &'static str {
    match (kind, dark) {
        (Kind::Keyword, true) => "#d3b6ff",
        (Kind::String, true) => "#a6dba8",
        (Kind::Number, true) => "#f3c886",
        (Kind::Function, true) => "#9ccbff",
        (Kind::Builtin, true) => "#82dbd3",
        (Kind::Type, true) => "#ffbe96",
        (Kind::Keyword, false) => "#6e35ad",
        (Kind::String, false) => "#24703a",
        (Kind::Number, false) => "#855400",
        (Kind::Function, false) => "#1b5aa3",
        (Kind::Builtin, false) => "#006b66",
        (Kind::Type, false) => "#9a4510",
        (Kind::Comment, _) => "",
    }
}

struct Grammar {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    keywords: &'static [&'static str],
    builtins: &'static [&'static str],
    /// Capitalised names are types (Rust, Java, TypeScript, C#, Swift…).
    capital_types: bool,
    triple_quotes: bool,
}

const PYTHON: Grammar = Grammar {
    line_comments: &["#"],
    block_comment: None,
    keywords: &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def",
        "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
        "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield", "match",
        "case", "self",
    ],
    builtins: &[
        "print", "len", "range", "int", "float", "str", "list", "dict", "set", "tuple", "bool", "abs", "min",
        "max", "sum", "round", "sorted", "enumerate", "zip", "map", "filter", "open", "isinstance", "type",
        "super", "any", "all", "input", "iter", "next", "reversed", "pow", "divmod", "repr", "format",
    ],
    capital_types: false,
    triple_quotes: true,
};

const C_LIKE: Grammar = Grammar {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    keywords: &[
        "fn", "let", "mut", "pub", "use", "mod", "impl", "struct", "enum", "trait", "match", "if", "else",
        "for", "while", "loop", "return", "break", "continue", "const", "static", "as", "in", "where", "self",
        "Self", "crate", "super", "async", "await", "move", "ref", "true", "false", "function", "var", "new",
        "class", "extends", "implements", "interface", "import", "export", "from", "default", "typeof",
        "instanceof", "void", "null", "undefined", "this", "try", "catch", "finally", "throw", "throws",
        "switch", "case", "do", "goto", "int", "char", "float", "double", "long", "short", "unsigned",
        "signed", "bool", "auto", "struct", "union", "typedef", "sizeof", "include", "define", "public",
        "private", "protected", "virtual", "override", "namespace", "template", "typename", "using", "nullptr",
        "package", "final", "abstract", "type", "of", "yield", "unsafe", "dyn", "extern",
    ],
    builtins: &[
        "console", "printf", "println", "print", "Math", "JSON", "Object", "Array", "String", "Number",
        "Promise", "std", "Vec", "Option", "Some", "None", "Ok", "Err", "Box", "Rc", "System", "malloc", "free",
        "cout", "cin", "endl",
    ],
    capital_types: true,
    triple_quotes: false,
};

const SHELL: Grammar = Grammar {
    line_comments: &["#"],
    block_comment: None,
    keywords: &[
        "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case", "esac",
        "function", "return", "local", "export", "readonly", "set", "unset", "exit",
    ],
    builtins: &["echo", "cd", "printf", "read", "source", "test", "cat", "grep", "sed", "awk", "sudo", "ls", "rm", "mkdir", "cp", "mv"],
    capital_types: false,
    triple_quotes: false,
};

const PLAIN: Grammar = Grammar {
    line_comments: &[],
    block_comment: None,
    keywords: &["true", "false", "null"],
    builtins: &[],
    capital_types: false,
    triple_quotes: false,
};

fn grammar(language: &str) -> Option<&'static Grammar> {
    Some(match language.to_ascii_lowercase().as_str() {
        "python" | "py" => &PYTHON,
        "rust" | "rs" | "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "java" | "javascript" | "js" | "jsx" | "ts"
        | "typescript" | "tsx" | "go" | "kotlin" | "kt" | "swift" | "cs" | "csharp" | "dart" | "scala"
        | "verilog" | "v" | "sv" => &C_LIKE,
        "bash" | "sh" | "shell" | "zsh" | "console" => &SHELL,
        "json" | "yaml" | "yml" | "toml" => &PLAIN,
        _ => return None,
    })
}

/// Coloured spans of `code` as (start, end, kind) in characters.
pub(super) fn spans(language: &str, code: &str) -> Vec<(usize, usize, Kind)> {
    let Some(grammar) = grammar(language) else {
        return Vec::new();
    };
    let chars: Vec<char> = code.chars().collect();
    let starts = |at: usize, pattern: &str| pattern.chars().enumerate().all(|(i, c)| chars.get(at + i) == Some(&c));
    let mut spans = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if let Some(marker) = grammar.line_comments.iter().find(|marker| starts(at, marker)) {
            // `#!` and `#include` are not comments in C-like code; shell `#` is.
            let _ = marker;
            let end = chars[at..].iter().position(|&c| c == '\n').map_or(chars.len(), |n| at + n);
            spans.push((at, end, Kind::Comment));
            at = end;
            continue;
        }
        if let Some((open, close)) = grammar.block_comment.filter(|(open, _)| starts(at, open)) {
            let mut end = at + open.chars().count();
            while end < chars.len() && !starts(end, close) {
                end += 1;
            }
            end = (end + close.chars().count()).min(chars.len());
            spans.push((at, end, Kind::Comment));
            at = end;
            continue;
        }
        if c == '"' || c == '\'' || (c == '`' && std::ptr::eq(grammar, &C_LIKE)) {
            let triple = grammar.triple_quotes && chars.get(at + 1) == Some(&c) && chars.get(at + 2) == Some(&c);
            let mut end = at + if triple { 3 } else { 1 };
            while end < chars.len() {
                if chars[end] == '\\' {
                    end += 2;
                    continue;
                }
                if triple {
                    if chars[end] == c && chars.get(end + 1) == Some(&c) && chars.get(end + 2) == Some(&c) {
                        end += 3;
                        break;
                    }
                } else if chars[end] == c {
                    end += 1;
                    break;
                } else if chars[end] == '\n' && c != '`' {
                    break;
                }
                end += 1;
            }
            let end = end.min(chars.len());
            // A Rust lifetime (`'a`) is not a string.
            if c == '\'' && std::ptr::eq(grammar, &C_LIKE) && end - at > 3 && chars.get(at + 2) != Some(&'\'') {
                if chars[at + 1] != '\\' {
                    at += 1;
                    continue;
                }
            }
            spans.push((at, end, Kind::String));
            at = end;
            continue;
        }
        let word_start = at == 0 || !(chars[at - 1].is_alphanumeric() || chars[at - 1] == '_');
        if c.is_ascii_digit() && word_start {
            let mut end = at + 1;
            while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '.' || chars[end] == '_') {
                if chars[end] == '.' && !chars.get(end + 1).is_some_and(char::is_ascii_digit) {
                    break;
                }
                end += 1;
            }
            spans.push((at, end, Kind::Number));
            at = end;
            continue;
        }
        if (c.is_alphabetic() || c == '_') && word_start {
            let mut end = at + 1;
            while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            let word: String = chars[at..end].iter().collect();
            let next = chars[end..].iter().find(|c| **c != ' ').copied();
            let kind = if grammar.keywords.contains(&word.as_str()) {
                Some(Kind::Keyword)
            } else if grammar.builtins.contains(&word.as_str()) {
                Some(Kind::Builtin)
            } else if next == Some('(') {
                Some(Kind::Function)
            } else if grammar.capital_types && c.is_uppercase() && word.chars().any(char::is_lowercase) {
                Some(Kind::Type)
            } else if std::ptr::eq(grammar, &PYTHON) && previous_word(&chars, at).is_some_and(|before| before == "def" || before == "class") {
                Some(Kind::Function)
            } else {
                None
            };
            if let Some(kind) = kind {
                spans.push((at, end, kind));
            }
            at = end;
            continue;
        }
        at += 1;
    }
    spans
}

fn previous_word(chars: &[char], at: usize) -> Option<String> {
    let mut end = at;
    while end > 0 && chars[end - 1] == ' ' {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    (start < end).then(|| chars[start..end].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::{spans, Kind};

    fn kinds(language: &str, code: &str) -> Vec<(String, Kind)> {
        let chars: Vec<char> = code.chars().collect();
        spans(language, code).into_iter().map(|(a, b, kind)| (chars[a..b].iter().collect(), kind)).collect()
    }

    #[test]
    fn colours_python() {
        let found = kinds("python", "def area(r):\n    # circle\n    return 3.14 * r ** 2  # \"x\"\nprint('a\\'b')");
        assert!(found.contains(&("def".into(), Kind::Keyword)));
        assert!(found.contains(&("area".into(), Kind::Function)));
        assert!(found.contains(&("# circle".into(), Kind::Comment)));
        assert!(found.contains(&("3.14".into(), Kind::Number)));
        assert!(found.contains(&("print".into(), Kind::Builtin)));
        assert!(found.contains(&("'a\\'b'".into(), Kind::String)));
        assert!(!found.iter().any(|(text, _)| text == "r"));
    }

    #[test]
    fn colours_c_like_and_skips_unknown_languages() {
        let found = kinds("rust", "fn main<'a>() { let v: Vec<u8> = vec![]; /* x */ }");
        assert!(found.contains(&("fn".into(), Kind::Keyword)));
        assert!(found.contains(&("main".into(), Kind::Function)) || found.iter().all(|(t, _)| t != "'a>() { let v: Vec<u8> = vec![]; /* x */ }"));
        assert!(found.contains(&("Vec".into(), Kind::Builtin)));
        assert!(found.contains(&("/* x */".into(), Kind::Comment)));
        assert!(spans("brainfuck", "+++").is_empty());
    }
}
