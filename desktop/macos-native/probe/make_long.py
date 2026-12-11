"""Write a long note for the performance probe (`--perf`): about 250 KB of
prose, inline and display formulas (unique, so none is a cache hit), tables,
lists, callouts, a few diagrams and pictures. Usage: make_long.py OUT.md [BYTES]"""

import sys

size = int(sys.argv[2]) if len(sys.argv) > 2 else 250_000

out = []
section = 0
while sum(len(part) for part in out) < size:
    n = section
    section += 1
    out.append(f"## Section {n}: oscillators and $\\omega_{{{n}}}$\n\n")
    out.append(
        f"A mass $m_{{{n}}}$ on a spring of stiffness $k_{{{n}}}$ moves as "
        f"$x(t) = A\\cos(\\omega_{{{n}}} t + \\varphi)$ with $\\omega_{{{n}}} = \\sqrt{{k_{{{n}}}/m_{{{n}}}}}$. "
        "The energy sloshes between the spring and the mass while the total stays put, "
        f"and the period $T = 2\\pi/\\omega_{{{n}}}$ does not depend on the amplitude $A$ at all. "
        "This paragraph is long enough to wrap over several lines in the reader at any width, "
        "so that layout has real work to do when the window changes size or the mode flips.\n\n"
    )
    out.append(f"$$\n\\frac{{d^2 x}}{{dt^2}} + 2\\gamma_{{{n}}} \\frac{{dx}}{{dt}} + \\omega_{{{n}}}^2 x = \\frac{{F_0}}{{m}} \\cos({n + 1}\\,\\Omega t)\n$$\n\n")
    out.append(f"$$\nE_{{{n}}} = \\tfrac12 m v^2 + \\tfrac12 k x^2 = \\int_0^{{{n + 2}}} \\left( \\sum_{{j=1}}^{{N}} a_j e^{{-j t}} \\right) dt \\tag{{{n + 1}}}\n$$\n\n")
    out.append(f"- Damping ratio $\\zeta = \\gamma/\\omega_{{{n}}}$\n- Quality factor $Q = 1/(2\\zeta)$\n- Item {n} with **bold**, *italic* and `code`\n  - nested with $\\frac{{{n}}}{{{n + 3}}}$\n\n")
    out.append(f"1. First step $a_{{{n}}}$\n2. Second step\n3. Third step with [a link](#section-{n})\n\n")
    out.append(f"- [ ] An open task {n}\n- [x] A finished task with $y_{{{n}}}$\n\n")
    out.append(f"| Quantity | Symbol | Value |\n|---|---|---|\n| Mass | $m_{{{n}}}$ | {n + 1}.0 kg |\n| Stiffness | $k_{{{n}}}$ | {2 * n + 3} N/m |\n| Frequency | $\\omega$ | $\\sqrt{{{2 * n + 3}/{n + 1}}}$ |\n\n")
    out.append(f"> [!note] Resonance near $\\Omega \\approx \\omega_{{{n}}}$\n> Driving near the natural frequency grows the amplitude as $1/\\gamma$.\n>\n> $$\n> A_{{max}} = \\frac{{F_0}}{{2 m \\gamma \\omega_{{{n}}}}}\n> $$\n\n")
    out.append(f"> A quote about section {n}: small oscillations are everywhere.\n\n")
    if n % 10 == 3:
        out.append(f"```mermaid\nflowchart LR\n  A{n}[Force] --> B{n}[Acceleration] --> C{n}[Velocity] --> D{n}[Position]\n```\n\n")
    if n % 10 == 6:
        out.append('```smd-chart\n{"title":"Mode %d","x":{"min":0,"max":12.56,"label":"time"},"y":{"label":"angle"},"series":[{"name":"in phase","expression":"sin(x)"},{"name":"out","expression":"0.6*sin(%d.3*x)"}]}\n```\n\n' % (n, n % 4 + 1))
    if n % 10 == 8:
        out.append("![Earthrise](images/earthrise.jpg)\n\n![Pendulum](images/pendulum.svg)\n\n")
    out.append("```python\nimport numpy as np\nt = np.linspace(0, 10, 200)\nprint(np.cos(t).sum())\n```\n\n")

sys.stdout.reconfigure(encoding="utf-8")
with open(sys.argv[1], "w", encoding="utf-8") as handle:
    handle.write(f"# A long note ({section} sections)\n\nEvery section has its own formulas, so nothing is drawn twice.\n\n")
    handle.write("".join(out))
print(f"{sys.argv[1]}: {sum(len(part) for part in out)} bytes, {section} sections")
