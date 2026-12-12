#set heading(numbering: none)
#set text(fill: rgb("#202020"))
// Manrope's standard ligatures rewrite "(c)" as ©, "->" as → and "--" as a dash.
#set text(ligatures: false)
#show heading: set text(weight: "bold")
// Print hierarchy and whitespace stay distinct even in compact export presets.
#show heading.where(level: 1): set text(size: 1.6em)
#show heading.where(level: 2): set text(size: 1.35em)
#show heading.where(level: 3): set text(size: 1.15em)
#show heading: set block(above: 1.6em, below: .85em)
#show table: set block(above: 1em, below: 1em)
#set list(spacing: auto, indent: 1.25em, body-indent: .5em)
#set enum(spacing: auto, indent: 1.25em, body-indent: .5em)
#show raw: set text(font: "DejaVu Sans Mono", size: .86em)
// KaTeX sets math at 1.21em of the text; Computer Modern's small x-height
// otherwise looks a size smaller than the sans body text.
#show math.equation: set text(size: 1.2em)
// Reserve the full height and depth of inline math on consecutive lines.
#let smd-tall-math-gap = 4.5pt
#show math.equation.where(block: false): set text(top-edge: "bounds", bottom-edge: "bounds")
#show link: set text(fill: smd-link)
#show table.cell.where(y: 0): set text(weight: "bold")
#set page(footer: context align(center, text(size: 8pt, fill: rgb("#686868"), counter(page).display())))
// Print cannot scroll, so wide content wraps or breaks before it shrinks, and
// never shrinks below a readable floor. Content that still cannot fit at the
// floor may overflow into the margin; a metadata note lets the exporter log it.
#let smd-min-math-size = 7pt
#let smd-overflow-note(kind) = [#metadata(kind) <smd-pdf-overflow>]
// Typst breaks inline maths after top-level relations and binary operators.
#let smd-break-ops = "+−-×·÷±∓∗⋅=≠<>≤≥≪≫≈≡∼≃≅∝≔→←↔⇒⇐⇔↦⟶⟹∈∉∋⊂⊃⊆⊇∪∩∧∨⊕⊗∘∖"
// The widest unbreakable run between those operators: the narrowest width
// the formula can wrap to.
#let smd-math-min-width(body, display: true) = {
  // Labelled so a table cell's equation show rule leaves these probes alone.
  let style(items) = [#math.equation(block: false, if display { math.display(items.join()) } else { items.join() })<smd-math-probe>]
  let children = if body.has("children") { body.children } else { (body,) }
  let widest = 0pt
  let run = ()
  for child in children {
    run.push(child)
    if repr(child.func()) == "symbol" and child.text in smd-break-ops {
      widest = calc.max(widest, measure(style(run)).width)
      run = ()
    }
  }
  if run.len() > 0 { widest = calc.max(widest, measure(style(run)).width) }
  widest
}
// The math body of an evaluated formula, with any label metadata beside it.
#let smd-math-parts(body) = {
  if body.func() == math.equation { return (none, body.body) }
  if body.has("children") {
    let equations = body.children.filter(child => child.func() == math.equation)
    if equations.len() == 1 {
      return (body.children.filter(child => child.func() != math.equation).join(), equations.first().body)
    }
  }
  (none, body)
}
// Shrink only as far as the floor; report what still overflows.
// At the floor, `overflow` (default: `body`) is laid out instead, so it can
// start at the margin and run into the right margin only. `math-em` is the
// maths size relative to the current text size (1 inside an equation rule).
#let smd-shrink(body, needed, width, kind, overflow: none, math-em: 1.2) = context {
  let floor = calc.min(1.0, smd-min-math-size / (math-em * text.size))
  if width / needed >= floor {
    let factor = width / needed
    scale(x: factor * 100%, y: factor * 100%, reflow: true, body)
  } else {
    scale(x: floor * 100%, y: floor * 100%, reflow: true, if overflow == none { body } else { overflow })
    smd-overflow-note(kind)
  }
}
// A single show rule handles both line clearance and column fitting. Measuring
// inside a second equation rule would run the first rule again on every probe.
#let smd-inline-equation(equation, width) = context {
  let bounds = measure(equation)
  let height = bounds.height
  let content = if width != none and bounds.width > width and equation.at("label", default: none) != <smd-math-probe> {
    let narrowest = smd-math-min-width(equation.body, display: false)
    if narrowest > width {
      smd-shrink(equation, narrowest, width, "table formula", math-em: 1.0)
    } else { equation }
  } else { equation }
  if height > 1.2em.to-absolute() {
    // A zero-width probe below the baseline exposes the equation's ascent.
    // Adjust the edges directly so the equation still wraps as inline math.
    let probe = box(width: 0pt, height: height, baseline: (at: top))
    let ascent = measure(probe + equation).height - height
    // Tight line spacing leaves almost no leading, so stacked fractions on
    // consecutive lines nearly touched. Widen the edges until the leading
    // plus both edges keep a readable gap at every spacing preset.
    let clearance = .2em.to-absolute() + calc.max(0pt, (smd-tall-math-gap - par.leading.to-absolute()) / 2)
    set text(top-edge: ascent + clearance, bottom-edge: -(height - ascent + clearance))
    content
  } else {
    content
  }
}
#let smd-inline(body, width: none) = {
  show math.equation.where(block: false): it => smd-inline-equation(it, width)
  body
}
// Evaluate the cell (including MiTeX eval calls) before Typst probes column widths.
#let smd-cell(body) = layout(cell => smd-inline(body, width: cell.width))
// A display formula wider than `width`: break it at operators into centred
// display-style lines, and scale only a run that cannot break.
#let smd-wide-math(body, width) = {
  let (_, m) = smd-math-parts(body)
  let lines(alignment) = block(width: 100%, align(alignment, smd-inline(math.equation(block: false, math.display(m)))))
  let narrowest = smd-math-min-width(m)
  if narrowest <= width { lines(center) } else { smd-shrink(lines(center), narrowest, width, "equation", overflow: lines(left)) }
}
#let smd-display-math(body) = layout(size => {
  let eq = math.equation(block: true, body)
  if measure(eq).width <= size.width { eq } else { smd-wide-math(body, size.width) }
})
#let smd-tagged-equation(body, tag) = block(width: 100%, breakable: false, layout(size => {
  let tag-box = text(tag)
  let tag-size = measure(tag-box)
  let gap = 12pt
  let eq = math.equation(block: true, body)
  let eq-size = measure(eq)
  let available = calc.max(40pt, size.width - 2 * (tag-size.width + gap))
  if eq-size.width <= available {
    box(width: size.width, {
      align(center, eq)
      place(right + horizon, tag-box)
    })
  } else {
    let max-eq = calc.max(40pt, size.width - tag-size.width - gap)
    let (labels, _) = smd-math-parts(body)
    grid(
      columns: (1fr, auto),
      column-gutter: gap,
      align: (center + horizon, right + horizon),
      { labels; if eq-size.width <= max-eq { eq } else { smd-wide-math(body, max-eq) } },
      tag-box,
    )
  }
}))
// One synthesized code line. A line wider than the block wraps at spaces and
// punctuation (long tokens anywhere) at full monospace size; continuation
// rows hang under a quiet ↪ in the indent, on the same row pitch.
#let smd-code-line(line, pitch) = layout(size => {
  if measure(line).width <= size.width {
    block(height: pitch, above: 0pt, below: 0pt, line)
  } else {
    let marker = text(fill: luma(150), "↪")
    let indent = measure(marker).width + .4em.to-absolute()
    let cap = measure(text(top-edge: "cap-height", bottom-edge: "baseline", "X")).height
    let body = {
      set par(leading: pitch - cap, hanging-indent: indent, justify: false, linebreaks: "simple")
      set text(top-edge: "cap-height", bottom-edge: "baseline")
      show regex("\S{20,}"): it => it.text.clusters().join(box())
      show regex("[,;+*/=&|.)\]}>-]"): it => it + box()
      line
    }
    let rows = calc.max(1, int(calc.round((measure(block(width: size.width, body)).height - cap) / pitch)) + 1)
    // Markers are positioned on the measured rows, so a line long enough to
    // cross a page break keeps its wrapping but drops them.
    let markers = rows <= 40
    block(width: size.width, above: 0pt, below: 0pt, breakable: not markers, {
      if markers { for row in range(1, rows) { place(top + left, dy: row * pitch, marker) } }
      body
      // Complete the last row's pitch so the next line keeps the rhythm.
      v(pitch - cap)
    })
  }
})
// Highlight each code block once, then lay out synthesized lines individually
// with a fixed 1.2em row pitch and breakable pagination across pages.
#let smd-code(code, lang: none) = context {
  let line-height = 1.2em.to-absolute()
  block(width: 100%, breakable: true, fill: smd-code-fill, inset: 8pt, {
    set par(spacing: 0pt, leading: .3em)
    show raw.where(block: true): it => {
      for line in it.lines { smd-code-line(line, line-height) }
    }
    if code != none {
      raw(code, block: true, lang: lang)
    }
  })
}
#let smd-image(src, width: none, zoom: none, format: auto) = layout(size => {
  let pic = image(src, format: format)
  let bounds = measure(pic)
  let base = if width == none {
    if zoom == none {
      if bounds.height > 0pt { 170mm * (bounds.width / bounds.height) } else { size.width }
    } else {
      bounds.width
    }
  } else if type(width) == ratio {
    size.width * width
  } else {
    width
  }
  let target = if zoom == none { base } else { base * zoom }
  image(src, format: format, width: calc.min(size.width, target))
})
// Compact export-only sequence cells: no card chrome or fixed empty stage.
#let smd-step-image(path) = layout(size => {
  let bounds = measure(image(path))
  let width = calc.min(size.width, 90mm * (bounds.width / bounds.height))
  align(center, image(path, width: width))
})
