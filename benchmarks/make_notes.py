#!/usr/bin/env python3
"""Write the public benchmark notes: small, medium and large study notes.

The content is synthetic and deterministic (fixed seed, no network), so anyone
can regenerate byte-identical notes:

    python3 benchmarks/make_notes.py OUTPUT_DIR

OUTPUT_DIR/
  small.md             ~1 KB, a heading, a list and inline maths
  medium.md            ~40 KB, a few chapters
  large.md             ~250 KB: 100+ display equations, tables with inline
                       maths, code blocks, 20 SVG diagrams, a Mermaid block
  assets/*.svg         diagrams referenced by medium.md and large.md

The same folder is opened by every app (Obsidian uses it as its vault), so
relative image links resolve identically.
"""
from __future__ import annotations

import hashlib
import math
import random
import re
import sys
from pathlib import Path

SEED = 20261206

TOPICS = [
    ("Signals and their energy", "signal"),
    ("Linear time-invariant systems", "lti"),
    ("Convolution", "conv"),
    ("Fourier series", "fs"),
    ("The continuous-time Fourier transform", "ctft"),
    ("Sampling and aliasing", "sampling"),
    ("The Laplace transform", "laplace"),
    ("Poles, zeros and stability", "poles"),
    ("Frequency response and Bode plots", "bode"),
    ("The z-transform", "z"),
    ("Discrete Fourier transform", "dft"),
    ("Filter design", "filters"),
    ("Linear algebra refresher", "linalg"),
    ("Eigenvalues and diagonalisation", "eig"),
    ("Probability for signals", "prob"),
    ("Random processes", "random"),
    ("Least squares", "lsq"),
    ("Gradient descent", "gd"),
    ("State-space models", "ss"),
    ("Control loops", "control"),
]

EQUATIONS = [
    r"E_x = \int_{-\infty}^{\infty} |x(t)|^2 \, dt = ⟨a⟩",
    r"y(t) = (x * h)(t) = \int_{-\infty}^{\infty} x(\tau)\, h(t-\tau)\, d\tau",
    r"x(t) = \sum_{k=-\infty}^{\infty} c_k e^{j k \omega_0 t}, \qquad c_k = \frac{1}{T}\int_{0}^{T} x(t) e^{-j k \omega_0 t} dt",
    r"X(j\omega) = \int_{-\infty}^{\infty} x(t)\, e^{-j\omega t}\, dt",
    r"H(s) = \frac{⟨a⟩ s + ⟨b⟩}{s^2 + ⟨c⟩ s + ⟨d⟩}",
    r"\omega_s = \frac{2\pi}{T_s} > 2\,\omega_{\max} = ⟨a⟩\pi \ \text{rad/s}",
    r"X(z) = \sum_{n=-\infty}^{\infty} x[n] z^{-n}, \qquad |z| > ⟨r⟩",
    r"X[k] = \sum_{n=0}^{N-1} x[n]\, e^{-j 2\pi k n / N}, \quad N = ⟨n⟩",
    r"|H(j\omega)|_{\mathrm{dB}} = 20 \log_{10} \left| \frac{⟨a⟩}{1 + j\omega / ⟨b⟩} \right|",
    r"A = \begin{bmatrix} ⟨a⟩ & ⟨b⟩ \\ ⟨c⟩ & ⟨d⟩ \end{bmatrix}, \qquad \det A = ⟨det⟩",
    r"A v = \lambda v \;\Rightarrow\; \det(A - \lambda I) = \lambda^2 - ⟨tr⟩\lambda + ⟨det⟩ = 0",
    r"\mathbb{E}[X] = \sum_i x_i\, p(x_i) = ⟨a⟩.⟨b⟩, \qquad \operatorname{Var}(X) = \mathbb{E}[X^2] - \mathbb{E}[X]^2",
    r"R_{xx}(\tau) = \mathbb{E}\left[x(t)\, x(t+\tau)\right], \qquad S_{xx}(\omega) = \mathcal{F}\{R_{xx}(\tau)\}",
    r"\hat{\beta} = (X^\top X)^{-1} X^\top y",
    r"\theta_{t+1} = \theta_t - \eta \nabla_\theta L(\theta_t), \qquad \eta = 0.⟨a⟩",
    r"\dot{x}(t) = A x(t) + B u(t), \qquad y(t) = C x(t) + D u(t)",
    r"T(s) = \frac{G(s) K(s)}{1 + G(s) K(s)}",
    r"\lim_{n \to \infty} \left(1 + \frac{⟨a⟩}{n}\right)^n = e^{⟨a⟩}",
    r"\sum_{n=0}^{\infty} \alpha^n = \frac{1}{1-\alpha}, \qquad |\alpha| < 1",
    r"\mathcal{L}\{e^{-⟨a⟩ t} u(t)\} = \frac{1}{s + ⟨a⟩}, \qquad \operatorname{Re}\{s\} > -⟨a⟩",
    r"f(x) = \frac{1}{\sigma\sqrt{2\pi}} \exp\!\left(-\frac{(x-\mu)^2}{2\sigma^2}\right), \quad \mu = ⟨a⟩,\ \sigma = ⟨b⟩",
    r"\nabla \cdot \mathbf{E} = \frac{\rho}{\varepsilon_0}, \qquad \nabla \times \mathbf{B} = \mu_0 \mathbf{J} + \mu_0 \varepsilon_0 \frac{\partial \mathbf{E}}{\partial t}",
]

INLINE = [r"$x(t)$", r"$h[n]$", r"$\omega_0 = ⟨a⟩$", r"$e^{-⟨a⟩t}$", r"$|z| < ⟨r⟩$",
          r"$\lambda_⟨b⟩ = ⟨a⟩$", r"$T_s = 1/⟨a⟩$", r"$\sigma^2 = ⟨b⟩$", r"$k = ⟨a⟩$",
          r"$H(s)$", r"$\mathbb{E}[X]$", r"$\nabla L$"]

SENTENCES = [
    "The key idea is that ⟨topic⟩ turns a hard question into a sequence of easy ones.",
    "Keep track of the units: a mismatch here is the most common exam mistake.",
    "When the input is ⟨inline⟩, the output follows directly from the definition.",
    "Notice that the result depends only on ⟨inline⟩, not on the absolute time.",
    "This is why engineers prefer to reason about ⟨topic⟩ in the frequency domain.",
    "Check the region of convergence before you invert the transform.",
    "A quick sanity check: set ⟨inline⟩ and confirm that the expression reduces to the known case.",
    "The table below collects the cases that appear most often in problems.",
    "Linearity lets us split the input into simple pieces and add the responses.",
    "If the system is causal, the impulse response is zero for negative time.",
    "Draw the picture first; most of ⟨topic⟩ is geometry in disguise.",
    "With ⟨inline⟩, the poles move into the left half-plane and the system is stable.",
    "Remember that sampling multiplies in time and therefore convolves in frequency.",
    "The derivation is short, but every step uses a property you should know by heart.",
    "In practice the numbers are rarely this clean, so a calculator check is worth the time.",
    "Students often confuse this with the previous result; the difference is the sign of the exponent.",
]

CODE = [
    ("python", """import numpy as np

def convolve(x, h):
    n = len(x) + len(h) - 1
    y = np.zeros(n)
    for i, xi in enumerate(x):
        y[i:i + len(h)] += xi * h
    return y

print(convolve(np.array([1, ⟨a⟩, 3]), np.array([1, -1])))"""),
    ("python", """def gradient_descent(grad, theta, lr=0.⟨a⟩, steps=⟨n⟩):
    for _ in range(steps):
        theta = theta - lr * grad(theta)
    return theta"""),
    ("c", """double energy(const double *x, int n) {
    double e = 0.0;
    for (int i = 0; i < n; i++) e += x[i] * x[i];
    return e; /* ⟨a⟩ samples in the test */
}"""),
    ("matlab", """t = 0:1e-3:⟨a⟩;
x = sin(2*pi*⟨b⟩*t) + 0.5*sin(2*pi*⟨c⟩*t);
X = fft(x);
plot(abs(X(1:end/2)));"""),
]


def svg_plot(rng: random.Random, kind: int, title: str) -> str:
    w, h = 640, 320
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
             'font-family="sans-serif" font-size="14">',
             f'<rect width="{w}" height="{h}" fill="#ffffff"/>',
             f'<text x="20" y="28" fill="#222">{title}</text>',
             f'<line x1="40" y1="{h - 40}" x2="{w - 20}" y2="{h - 40}" stroke="#444"/>',
             f'<line x1="40" y1="50" x2="40" y2="{h - 40}" stroke="#444"/>']
    for g in range(1, 10):  # grid
        x = 40 + g * (w - 60) / 10
        parts.append(f'<line x1="{x:.1f}" y1="50" x2="{x:.1f}" y2="{h - 40}" stroke="#eee"/>')
    colours = ["#1565c0", "#c62828", "#2e7d32", "#6a1b9a"]
    for series in range(1 + kind % 3):
        f = rng.uniform(0.5, 3.0)
        decay = rng.uniform(0, 0.6) if kind % 2 else 0
        phase = rng.uniform(0, math.pi)
        pts = []
        for i in range(241):
            t = i / 240
            y = math.exp(-decay * 5 * t) * math.sin(2 * math.pi * f * t * 3 + phase)
            px = 40 + t * (w - 60)
            py = (h - 40 + 50) / 2 - y * (h - 110) / 2.2
            pts.append(f"{px:.1f},{py:.1f}")
        parts.append(f'<polyline fill="none" stroke="{colours[series]}" stroke-width="2" '
                     f'points="{" ".join(pts)}"/>')
        parts.append(f'<text x="{w - 140}" y="{60 + 18 * series}" fill="{colours[series]}">'
                     f'f = {f:.2f} Hz</text>')
    parts.append(f'<text x="{w - 40}" y="{h - 18}" fill="#444">t</text>')
    parts.append("</svg>")
    return "\n".join(parts) + "\n"


class Writer:
    def __init__(self, seed: int):
        self.rng = random.Random(seed)
        self.out: list[str] = []
        self.equations = 0

    def fill(self, template: str, topic: str = "") -> str:
        r = self.rng
        a, b, c, d = (r.randint(1, 9) for _ in range(4))
        values = {"a": a, "b": b, "c": c, "d": d, "det": a * d - b * c, "tr": a + d,
                  "r": round(r.uniform(0.2, 2.0), 2), "n": r.choice([8, 16, 64, 256, 1024]),
                  "topic": topic.lower()}
        values["inline"] = self.subst(r.choice(INLINE), values)
        return self.subst(template, values)

    @staticmethod
    def subst(template: str, values: dict) -> str:
        """Replace ⟨a⟩, ⟨b⟩, ... only; LaTeX braces stay as they are."""
        return re.sub(r"⟨(a|b|c|d|det|tr|r|n|topic|inline)⟩",
                      lambda m: str(values[m.group(1)]), template)

    def paragraph(self, topic: str, sentences: int) -> None:
        self.out.append(" ".join(self.fill(self.rng.choice(SENTENCES), topic)
                                 for _ in range(sentences)) + "\n")

    def display(self) -> None:
        self.out.append("$$\n" + self.fill(self.rng.choice(EQUATIONS)) + "\n$$\n")
        self.equations += 1

    def table(self) -> None:
        rows = ["| Signal | Transform | Region |", "| --- | --- | --- |"]
        for _ in range(6):
            a = self.rng.randint(1, 9)
            rows.append(f"| $e^{{-{a}t}}u(t)$ | $\\frac{{1}}{{s+{a}}}$ | $\\operatorname{{Re}}\\{{s\\}} > -{a}$ |")
        self.out.append("\n".join(rows) + "\n")

    def code(self) -> None:
        lang, body = self.rng.choice(CODE)
        self.out.append(f"```{lang}\n{self.fill(body)}\n```\n")


def chapter(wr: Writer, index: int, title: str, slug: str, size: int,
            image: str | None) -> None:
    wr.out.append(f"## {index}. {title}\n")
    for section in range(size):
        wr.out.append(f"### {index}.{section + 1} {wr.rng.choice(['Definition', 'Worked example', 'Properties', 'Intuition', 'Common mistakes', 'Exam pattern'])}\n")
        wr.paragraph(title, 5)
        if section % 2 == 0:
            wr.display()
        wr.paragraph(title, 4)
        if section % 3 == 1:
            wr.table()
        if section % 3 == 2:
            wr.code()
        wr.out.append(f"> **Remember.** {wr.fill(wr.rng.choice(SENTENCES), title)}\n")
    if image:
        wr.out.append(f"![{title}: response plot](assets/{image})\n")


def build(chapters: int, size: int, images: bool, mermaid: bool, seed: int,
          assets: Path) -> tuple[str, int]:
    wr = Writer(seed)
    wr.out.append("---\ntitle: Signals, Systems and Maths: revision notes\n"
                  "tags: [benchmark, signals, maths]\n---\n")
    wr.out.append("# Signals, Systems and Maths: revision notes\n")
    wr.out.append("Synthetic study notes generated by `benchmarks/make_notes.py` "
                  "for reproducible editor benchmarks.\n")
    if mermaid:
        wr.out.append("```mermaid\nflowchart LR\n  x[\"x(t)\"] --> H[\"H(s)\"] --> y[\"y(t)\"]\n"
                      "  y --> C[Controller] --> H\n```\n")
    for i in range(chapters):
        title, slug = TOPICS[i % len(TOPICS)]
        name = None
        if images:
            name = f"{slug}.svg"
            (assets / name).write_text(svg_plot(random.Random(seed + i), i, title))
        chapter(wr, i + 1, title if i < len(TOPICS) else f"{title} (part 2)", slug, size, name)
    return "\n".join(wr.out), wr.equations


def main() -> None:
    if len(sys.argv) != 2 or sys.argv[1].startswith('-'):
        sys.exit(__doc__)
    out = Path(sys.argv[1])
    assets = out / "assets"
    assets.mkdir(parents=True, exist_ok=True)
    (out / "small.md").write_text(
        "# Small note\n\nA short note with inline maths $e^{i\\pi} + 1 = 0$.\n\n"
        "- one item\n- another item\n\n$$\n\\int_0^1 x^2\\,dx = \\tfrac{1}{3}\n$$\n")
    medium, m_eq = build(4, 8, True, False, SEED + 1, assets)
    (out / "medium.md").write_text(medium)
    large, l_eq = build(20, 11, True, True, SEED, assets)
    (out / "large.md").write_text(large)
    for name in ("small.md", "medium.md", "large.md"):
        data = (out / name).read_bytes()
        print(f"{name}: {len(data) / 1024:.0f} KB sha256 {hashlib.sha256(data).hexdigest()[:16]}")
    print(f"display equations: medium {m_eq}, large {l_eq}; "
          f"diagrams: {len(list(assets.glob('*.svg')))}")


if __name__ == "__main__":
    main()
