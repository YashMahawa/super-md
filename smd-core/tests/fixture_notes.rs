//! Whole-note PDF checks on constructs copied from real notes: they must
//! export, and no formula may reach Typst as raw LaTeX.
use std::collections::HashMap;
use smd_core::{export, source, PdfOptions};

/// A 1×1 GIF (GIF89a), as notes embed animated pictures.
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

const NOTE: &str = r#"# Signals and systems

| Signal | Transform | Note |
| --- | --- | --- |
| $e^{-a|t|}$ | $\frac{2a}{a^2+\omega^2}$ | absolute value in a cell |
| $x \| y$ | $\int |x(t)|^2\,dt$ | escaped bar |

Bare switches: $\displaystyle$, {\bf} and $\sqrt[]{2}$, then
$$\displaystyle\sum_{n=0}^{\infty} \frac{a_n}{n!}$$

Text with spaces: $X \text{(or with } \omega$.

```smd-step-grid
{"title":"Quadratic","steps":[{"label":"Discriminant","markdown":"$\\Delta = b^2 - 4ac$"},{"label":"Roots","markdown":"$x = \\frac{-b \\pm \\sqrt{\\Delta}}{2a}$"}]}
```

```smd-chart
{"title":"Damped line","series":[{"expression":"exp(-x/4)*sin(x)"}],"x":{"min":0,"max":10}}
```

```mermaid
graph TD; A[Input] --> B[Transform]
```

![spin](spin.gif)

```python
print("\\(not math\\) costs $5")
```
"#;

fn assets() -> HashMap<String, Vec<u8>> {
    HashMap::from([("spin.gif".to_owned(), GIF.to_vec())])
}

#[test]
fn the_tricky_note_exports_to_pdf() {
    let pdf = export(NOTE, &PdfOptions::default(), &assets()).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 4_000, "suspiciously small PDF: {} bytes", pdf.len());
}

#[test]
fn no_formula_reaches_typst_as_raw_latex() {
    let typst = source(NOTE, &PdfOptions::default(), &assets()).unwrap_or_else(|error| panic!("{error:#}"));
    // The Python block keeps its own backslashes; every formula is converted.
    let outside_code = typst.replace(r#"\\(not math\\)"#, "");
    for command in [r"\frac", r"\displaystyle", r"\sqrt", r"\sum", r"\omega", r"\Delta", r"\text{", r"\int"] {
        assert!(!outside_code.contains(command), "{command} reached Typst unconverted:\n{typst}");
    }
    assert!(typst.contains("Damped line"), "the smd-chart was not drawn:\n{typst}");
}
