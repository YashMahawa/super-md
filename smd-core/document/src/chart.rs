//! Static `smd-chart` snapshots for PDF export: the reader's line charts
//! (expressions sampled at the sliders' current values, or point series)
//! drawn as a self-contained SVG. Mirrors `src/chartModel.ts` and
//! `src/mathExpression.ts`; no code is executed.
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;

use crate::VisualPalette;

#[derive(Debug)]
enum Expr {
    Number(f64),
    Variable(String),
    Negate(Box<Expr>),
    Binary(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

impl Expr {
    fn eval(&self, scope: &HashMap<String, f64>) -> f64 {
        match self {
            Expr::Number(value) => *value,
            Expr::Variable(name) => scope.get(name).copied().unwrap_or(f64::NAN),
            Expr::Negate(inner) => -inner.eval(scope),
            Expr::Binary(op, left, right) => {
                let (a, b) = (left.eval(scope), right.eval(scope));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    '/' => a / b,
                    '%' => a % b,
                    _ => a.powf(b),
                }
            }
            Expr::Call(name, args) => {
                let values: Vec<f64> = args.iter().map(|arg| arg.eval(scope)).collect();
                let one = values.first().copied().unwrap_or(f64::NAN);
                match name.as_str() {
                    "sin" => one.sin(),
                    "cos" => one.cos(),
                    "tan" => one.tan(),
                    "asin" => one.asin(),
                    "acos" => one.acos(),
                    "atan" => one.atan(),
                    "sqrt" => one.sqrt(),
                    "abs" => one.abs(),
                    "exp" => one.exp(),
                    "ln" | "log" => one.ln(),
                    "log10" => one.log10(),
                    "floor" => one.floor(),
                    "ceil" => one.ceil(),
                    // JavaScript's Math.round rounds halves up.
                    "round" => (one + 0.5).floor(),
                    "min" => values.iter().copied().fold(f64::INFINITY, |a, b| if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }),
                    "max" => values.iter().copied().fold(f64::NEG_INFINITY, |a, b| if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }),
                    "pow" => one.powf(values.get(1).copied().unwrap_or(f64::NAN)),
                    _ => f64::NAN,
                }
            }
        }
    }
}

const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "sqrt", "abs", "exp", "ln", "log", "log10", "floor", "ceil", "round", "min", "max", "pow",
];

fn tokenize(source: &str) -> Result<Vec<String>> {
    if source.len() > 4096 {
        bail!("Chart expression is too long (maximum 4096 characters)");
    }
    let normalized = source.replace("Math.PI", "pi").replace("Math.E", "e").replace("Math.", "");
    let chars: Vec<char> = normalized.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        let start = index;
        if ch.is_ascii_digit() || ch == '.' {
            while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                index += 1;
            }
            if index < chars.len() && matches!(chars[index], 'e' | 'E') {
                let mut probe = index + 1;
                if probe < chars.len() && matches!(chars[probe], '+' | '-') {
                    probe += 1;
                }
                if probe < chars.len() && chars[probe].is_ascii_digit() {
                    index = probe;
                    while index < chars.len() && chars[index].is_ascii_digit() {
                        index += 1;
                    }
                }
            }
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            while index < chars.len() && (chars[index].is_ascii_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
        } else if ch == '*' && chars.get(index + 1) == Some(&'*') {
            index += 2;
        } else if "()+*/^%,-".contains(ch) {
            index += 1;
        } else {
            bail!("Unsupported chart expression near {}", chars[start..].iter().take(14).collect::<String>());
        }
        tokens.push(chars[start..index].iter().collect());
        if tokens.len() > 512 {
            bail!("Chart expression is too complex (maximum 512 tokens)");
        }
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: Vec<String>,
    index: usize,
    allowed: &'a [String],
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.index).map(String::as_str)
    }
    fn take(&mut self) -> Option<String> {
        let token = self.tokens.get(self.index).cloned();
        self.index += 1;
        token
    }
    fn expect(&mut self, expected: &str) -> Result<()> {
        if self.take().as_deref() != Some(expected) {
            bail!("Expected {expected} in chart expression");
        }
        Ok(())
    }
    fn additive(&mut self) -> Result<Expr> {
        self.depth += 1;
        if self.depth > 64 {
            bail!("Chart expression nests too deeply");
        }
        let mut left = self.multiplicative()?;
        while let Some(op) = self.peek().filter(|t| matches!(*t, "+" | "-")).map(|t| t.chars().next().unwrap()) {
            self.take();
            left = Expr::Binary(op, Box::new(left), Box::new(self.multiplicative()?));
        }
        self.depth -= 1;
        Ok(left)
    }
    fn multiplicative(&mut self) -> Result<Expr> {
        let mut left = self.unary()?;
        while let Some(op) = self.peek().filter(|t| matches!(*t, "*" | "/" | "%")).map(|t| t.chars().next().unwrap()) {
            self.take();
            left = Expr::Binary(op, Box::new(left), Box::new(self.unary()?));
        }
        Ok(left)
    }
    fn unary(&mut self) -> Result<Expr> {
        match self.peek() {
            Some("+") => {
                self.take();
                self.unary()
            }
            Some("-") => {
                self.take();
                Ok(Expr::Negate(Box::new(self.unary()?)))
            }
            _ => self.power(),
        }
    }
    fn power(&mut self) -> Result<Expr> {
        let left = self.primary()?;
        if matches!(self.peek(), Some("^" | "**")) {
            self.take();
            return Ok(Expr::Binary('^', Box::new(left), Box::new(self.unary()?)));
        }
        Ok(left)
    }
    fn primary(&mut self) -> Result<Expr> {
        let token = self.take().context("Incomplete chart expression")?;
        if token == "(" {
            let inner = self.additive()?;
            self.expect(")")?;
            return Ok(inner);
        }
        if token.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return token.parse().map(Expr::Number).ok().context("Invalid number in chart expression");
        }
        if !token.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            bail!("Unexpected {token} in chart expression");
        }
        if self.peek() == Some("(") {
            if !FUNCTIONS.contains(&token.as_str()) {
                bail!("Unsupported chart function: {token}");
            }
            self.take();
            let mut args = Vec::new();
            if self.peek() != Some(")") {
                loop {
                    args.push(self.additive()?);
                    if self.peek() != Some(",") {
                        break;
                    }
                    self.take();
                }
            }
            self.expect(")")?;
            return Ok(Expr::Call(token, args));
        }
        match token.as_str() {
            "pi" => Ok(Expr::Number(std::f64::consts::PI)),
            "e" => Ok(Expr::Number(std::f64::consts::E)),
            name if self.allowed.iter().any(|allowed| allowed == name) => Ok(Expr::Variable(token)),
            _ => bail!("Unknown chart variable: {token}"),
        }
    }
}

fn compile(source: &str, allowed: &[String]) -> Result<Expr> {
    let mut parser = Parser { tokens: tokenize(source)?, index: 0, allowed, depth: 0 };
    let expression = parser.additive()?;
    if let Some(extra) = parser.peek() {
        bail!("Unexpected {extra} in chart expression");
    }
    Ok(expression)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

/// Round tick positions the way the reader's axes do (1, 2, 5 × 10^n).
fn ticks(min: f64, max: f64, count: f64) -> Vec<f64> {
    let span = max - min;
    if !(span > 0.0) || !span.is_finite() {
        return vec![min];
    }
    let raw = span / count;
    let magnitude = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * magnitude).find(|s| *s >= raw).unwrap_or(10.0 * magnitude);
    let mut out = Vec::new();
    let mut value = (min / step).ceil() * step;
    while value <= max + step * 1e-9 && out.len() < 20 {
        out.push(if value.abs() < step * 1e-9 { 0.0 } else { value });
        value += step;
    }
    out
}

fn number(value: f64) -> String {
    let magnitude = value.abs();
    if magnitude >= 1e6 || (magnitude > 0.0 && magnitude < 1e-3) {
        return format!("{value:.1e}");
    }
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if magnitude >= 1000.0 {
        // Thousands separators keep axis numbers readable.
        let (int, frac) = text.split_once('.').map_or((text, None), |(a, b)| (a, Some(b)));
        let (sign, digits) = int.strip_prefix('-').map_or(("", int), |d| ("-", d));
        let mut grouped = String::new();
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(ch);
        }
        return format!("{sign}{grouped}{}", frac.map(|f| format!(".{f}")).unwrap_or_default());
    }
    if text == "-0" { "0".into() } else { text.into() }
}

fn label(series: &Value, index: usize) -> String {
    if let Some(name) = series.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
        return name.to_owned();
    }
    if let Some(expression) = series.get("expression").and_then(Value::as_str) {
        return format!("y = {}", expression.replace("Math.", "").replace("**", "^").replace('*', "·"));
    }
    format!("Series {}", index + 1)
}

/// Render one `smd-chart` block as an SVG snapshot (sliders at their values).
pub fn render_svg(source: &str) -> Result<String> {
    render_svg_with(source, &VisualPalette::default())
}

/// `render_svg` in the given colours.
pub fn render_svg_with(source: &str, palette: &VisualPalette) -> Result<String> {
    if source.len() > 500_000 {
        bail!("Chart JSON exceeds 500 KB");
    }
    let spec: Value = serde_json::from_str(source).context("Chart must be valid JSON")?;
    let spec = spec.as_object().context("Chart must be a JSON object")?;
    if spec.get("mode").and_then(Value::as_str) == Some("surface3d") {
        bail!("Interactive 3D graphs are no longer supported; use a Python/Matplotlib cell");
    }
    let series = spec.get("series").and_then(Value::as_array).filter(|s| !s.is_empty() && s.len() <= 16).context("Use 1–16 line series")?;
    let mut scope = HashMap::new();
    let mut allowed = vec!["x".to_owned()];
    for slider in spec.get("sliders").and_then(Value::as_array).into_iter().flatten().take(16) {
        let (Some(name), Some(value)) = (slider.get("name").and_then(Value::as_str), finite(slider.get("value"))) else { continue };
        scope.insert(name.to_owned(), value);
        allowed.push(name.to_owned());
    }
    let axis = |name: &str| spec.get(name).and_then(Value::as_object);
    let (x_axis, y_axis) = (axis("x"), axis("y"));
    let x_min_spec = x_axis.and_then(|a| finite(a.get("min")));
    let x_max_spec = x_axis.and_then(|a| finite(a.get("max")));
    let x_min = x_min_spec.unwrap_or_else(|| x_max_spec.map_or(-10.0, |max| max - 20.0));
    let x_max = x_max_spec.unwrap_or(x_min + 20.0);
    if !(x_max > x_min) || !(x_max - x_min).is_finite() {
        bail!("Chart x limits must be a finite increasing range");
    }
    let steps = x_axis.and_then(|a| finite(a.get("steps"))).unwrap_or(160.0).clamp(240.0, 1000.0) as usize;
    let mut samples: Vec<Vec<(f64, f64)>> = Vec::new();
    for item in series {
        if let Some(points) = item.get("points").and_then(Value::as_array) {
            samples.push(points.iter().take(10_000).filter_map(|p| Some((finite(p.get(0))?, finite(p.get(1))?))).collect());
        } else {
            let source = item.get("expression").and_then(Value::as_str).context("Each series needs an expression or points")?;
            let expression = compile(source, &allowed)?;
            let mut local = scope.clone();
            samples.push((0..=steps).map(|i| {
                let x = x_min + i as f64 * (x_max - x_min) / steps as f64;
                local.insert("x".into(), x);
                let y = expression.eval(&local);
                (x, if y.is_finite() { y } else { f64::NAN })
            }).collect());
        }
    }
    let all_y: Vec<f64> = samples.iter().flatten().map(|p| p.1).filter(|y| y.is_finite()).collect();
    let low = all_y.iter().copied().fold(f64::INFINITY, f64::min);
    let high = all_y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let y_min = y_axis.and_then(|a| finite(a.get("min"))).unwrap_or(if all_y.is_empty() { -1.0 } else { low.min(-1.0) });
    let upper = y_axis.and_then(|a| finite(a.get("max"))).unwrap_or(if all_y.is_empty() { 1.0 } else { high.max(1.0) });
    let y_max = if upper > y_min { upper } else { y_min + 2.0 };

    let title = spec.get("title").and_then(Value::as_str).filter(|t| !t.is_empty());
    let x_label = x_axis.and_then(|a| a.get("label")).and_then(Value::as_str).unwrap_or("x");
    let y_label = y_axis.and_then(|a| a.get("label")).and_then(Value::as_str).unwrap_or("y");
    let labels: Vec<String> = series.iter().enumerate().map(|(i, s)| label(s, i)).collect();
    let colors: Vec<String> = series.iter().enumerate().map(|(i, s)| {
        s.get("color").and_then(Value::as_str).filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit()))
            .map_or_else(|| palette.series[i % palette.series.len().max(1)].clone(), str::to_owned)
    }).collect();

    let width = 720.0;
    let (left, right) = (78.0, 22.0);
    let top = if title.is_some() { 48.0 } else { 18.0 };
    let plot_height = 300.0;
    let axis_bottom = top + plot_height;
    // Legend rows: two entries per row.
    let legend_rows = labels.len().div_ceil(2) as f64;
    let height = axis_bottom + 52.0 + legend_rows * 22.0;
    let plot_width = width - left - right;
    let px = |x: f64| left + (x - x_min) / (x_max - x_min) * plot_width;
    let py = |y: f64| (top + (1.0 - (y - y_min) / (y_max - y_min)) * plot_height).clamp(-1e6, 1e6);

    let (bg, ink, grid, axis, muted) = (&palette.background, &palette.text, &palette.grid, &palette.line, &palette.muted);
    let mut svg = String::new();
    let _ = write!(svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="Manrope, Noto Sans, sans-serif">"##);
    let _ = write!(svg, r##"<rect width="{width}" height="{height}" fill="{bg}"/>"##);
    if let Some(title) = title {
        let _ = write!(svg, r##"<text x="{}" y="28" text-anchor="middle" font-size="17" font-weight="700" fill="{ink}">{}</text>"##, width / 2.0, escape(title));
    }
    let _ = write!(svg, r##"<g stroke="{grid}" stroke-width="1">"##);
    let x_ticks = ticks(x_min, x_max, 6.0);
    let y_ticks = ticks(y_min, y_max, 5.0);
    for x in &x_ticks {
        let _ = write!(svg, r#"<line x1="{0:.2}" x2="{0:.2}" y1="{top}" y2="{axis_bottom}"/>"#, px(*x));
    }
    for y in &y_ticks {
        let _ = write!(svg, r#"<line x1="{left}" x2="{:.2}" y1="{1:.2}" y2="{1:.2}"/>"#, width - right, py(*y));
    }
    let _ = write!(svg, "</g>");
    // Axes through zero when it is visible, otherwise along the edges.
    let axis_y = if y_min <= 0.0 && y_max >= 0.0 { py(0.0) } else { axis_bottom };
    let axis_x = if x_min <= 0.0 && x_max >= 0.0 { px(0.0) } else { left };
    let _ = write!(svg, r##"<g stroke="{axis}" stroke-width="1.2"><line x1="{left}" x2="{:.2}" y1="{axis_y:.2}" y2="{axis_y:.2}"/><line x1="{axis_x:.2}" x2="{axis_x:.2}" y1="{top}" y2="{axis_bottom}"/></g>"##, width - right);
    let _ = write!(svg, r##"<g font-size="12" fill="{muted}">"##);
    for x in &x_ticks {
        let _ = write!(svg, r#"<text x="{:.2}" y="{}" text-anchor="middle">{}</text>"#, px(*x), axis_bottom + 18.0, number(*x));
    }
    for y in &y_ticks {
        let _ = write!(svg, r#"<text x="{}" y="{:.2}" text-anchor="end">{}</text>"#, left - 8.0, py(*y) + 4.0, number(*y));
    }
    let _ = write!(svg, "</g>");
    let _ = write!(svg, r##"<text x="{:.1}" y="{}" text-anchor="middle" font-size="13" fill="{ink}">{}</text>"##, left + plot_width / 2.0, axis_bottom + 38.0, escape(x_label));
    let _ = write!(svg, r##"<text transform="translate(18 {:.1}) rotate(-90)" text-anchor="middle" font-size="13" fill="{ink}">{}</text>"##, top + plot_height / 2.0, escape(y_label));
    let _ = write!(svg, r#"<clipPath id="smd-chart-plot"><rect x="{left}" y="{top}" width="{plot_width}" height="{plot_height}"/></clipPath><g clip-path="url(#smd-chart-plot)" fill="none" stroke-width="2.75" stroke-linejoin="round" stroke-linecap="round">"#);
    let span = y_max - y_min;
    for (index, points) in samples.iter().enumerate() {
        // Gaps (NaN) and asymptote jumps split a curve, as in the reader.
        let mut segment: Vec<(f64, f64)> = Vec::new();
        let flush = |segment: &mut Vec<(f64, f64)>, svg: &mut String| {
            if segment.len() > 1 {
                let coords = segment.iter().map(|(x, y)| format!("{:.2},{:.2}", px(*x), py(*y))).collect::<Vec<_>>().join(" ");
                let _ = write!(svg, r#"<polyline stroke="{}" points="{coords}"/>"#, colors[index]);
            }
            segment.clear();
        };
        for &(x, y) in points {
            if !y.is_finite() {
                flush(&mut segment, &mut svg);
                continue;
            }
            if segment.last().is_some_and(|last| (y - last.1).abs() > span * 4.0) {
                flush(&mut segment, &mut svg);
            }
            segment.push((x, y));
        }
        flush(&mut segment, &mut svg);
        if series[index].get("points").is_some() {
            for &(x, y) in points.iter().take(200) {
                let _ = write!(svg, r#"<circle cx="{:.2}" cy="{:.2}" r="3.5" fill="{}" stroke="none"/>"#, px(x), py(y), colors[index]);
            }
        }
    }
    let _ = write!(svg, "</g>");
    let _ = write!(svg, r##"<g font-size="12.5" fill="{ink}">"##);
    for (index, text) in labels.iter().enumerate() {
        let column = (index % 2) as f64;
        let row = (index / 2) as f64;
        let x = left + column * (plot_width / 2.0);
        let y = axis_bottom + 62.0 + row * 22.0;
        let shown: String = text.chars().take(60).collect();
        let _ = write!(svg, r#"<line x1="{x}" x2="{}" y1="{1}" y2="{1}" stroke="{2}" stroke-width="3" stroke-linecap="round"/><text x="{3}" y="{4}">{5}</text>"#,
            x + 20.0, y - 4.0, colors[index], x + 28.0, y, escape(&shown));
    }
    let sliders: Vec<String> = spec.get("sliders").and_then(Value::as_array).into_iter().flatten().filter_map(|s| {
        let name = s.get("label").and_then(Value::as_str).or_else(|| s.get("name").and_then(Value::as_str))?;
        Some(format!("{name} = {}", number(finite(s.get("value"))?)))
    }).collect();
    let _ = write!(svg, "</g>");
    let mut svg = svg;
    if !sliders.is_empty() {
        let note = escape(&sliders.join(" · "));
        let extra = 22.0;
        let new_height = height + extra;
        svg = svg.replacen(&format!(r#"height="{height}" viewBox="0 0 {width} {height}""#), &format!(r#"height="{new_height}" viewBox="0 0 {width} {new_height}""#), 1)
            .replacen(&format!(r##"<rect width="{width}" height="{height}" fill="{bg}"/>"##), &format!(r##"<rect width="{width}" height="{new_height}" fill="{bg}"/>"##), 1);
        let _ = write!(svg, r##"<text x="{left}" y="{}" font-size="12" font-style="italic" fill="{muted}">{note}</text>"##, height + 8.0);
    }
    svg.push_str("</svg>");
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::{compile, render_svg};
    use std::collections::HashMap;

    #[test]
    fn expressions_follow_the_reader_grammar() {
        let allowed = vec!["x".to_owned(), "b".to_owned()];
        let scope = HashMap::from([("x".to_owned(), 2.0), ("b".to_owned(), 10.0)]);
        assert_eq!(compile("min(4+x,b)", &allowed).unwrap().eval(&scope), 6.0);
        assert_eq!(compile("-x^2", &allowed).unwrap().eval(&scope), -4.0);
        assert_eq!(compile("2**3 % 5", &allowed).unwrap().eval(&scope), 3.0);
        assert!((compile("Math.sin(Math.PI/2)", &allowed).unwrap().eval(&scope) - 1.0).abs() < 1e-12);
        assert!(compile("y + 1", &allowed).is_err());
        assert!(compile("alert(1)", &allowed).is_err());
    }

    #[test]
    fn charts_become_static_svg_snapshots() {
        let svg = render_svg(r##"{"title":"Route <cost>","x":{"min":0,"max":10},"series":[{"name":"Alt","expression":"b","color":"#d56843"},{"points":[[0,0],[1,1]]}],"sliders":[{"name":"b","label":"Shortcut","min":5,"max":14,"value":10}]}"##).unwrap();
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        assert!(svg.contains("Route &lt;cost&gt;"));
        assert!(svg.contains(r##"stroke="#d56843""##));
        assert!(svg.contains("Shortcut = 10"));
        assert!(render_svg(r#"{"series":[]}"#).is_err());
        assert!(render_svg(r#"{"mode":"surface3d","series":[{"expression":"x"}]}"#).is_err());
    }
}
