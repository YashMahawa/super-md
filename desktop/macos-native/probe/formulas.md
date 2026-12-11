# Formulas in every place $E = mc^2$

A paragraph with $\alpha + \beta = \gamma$ inline, **bold with $x^2$ inside** and a [link to $\pi$](#numbered).

$$
\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}
$$

## Numbered $\nabla \cdot \mathbf{E}$

$$
F = m a \tag{1}
$$

- A list item with $\sqrt{2}$
  - nested, with $\frac{a}{b}$
- An item with a display formula:

  $$
  \sum_{n=1}^{\infty} \frac{1}{n^2} = \frac{\pi^2}{6}
  $$

> A quote with $\lambda = h/p$ in it.

> [!note] Callout title with $\omega_0$
> Body text with $k/m$ and a display formula:
>
> $$
> \omega = \sqrt{\frac{k}{m}}
> $$

> [!tip]- Folded callout with $\theta$
> Hidden $\phi^2$ and $\psi^3$ stay folded.

After the folded callout: $a^2 + b^2 = c^2$ must read as Pythagoras.

<details>
<summary>Closed details with $\mu$</summary>

Inside: $\sigma^2$ and $\tau$.

</details>

After the details: $e^{i\pi} + 1 = 0$ must read as Euler.

| Quantity | Formula |
|---|---|
| Energy $E$ | $\frac{1}{2} m v^2$ |
| Momentum | $p = m v$ |

> [!example] A figure in a callout
> ```mermaid
> flowchart LR
>   A[Force] --> B[Acceleration]
> ```

A Mermaid flowchart and an SVG drawing in the page:

```mermaid
flowchart LR
  M[Mass] --> F{F = ma}
  F --> A[Acceleration]
```

```svg
<svg xmlns="http://www.w3.org/2000/svg" width="360" height="110" viewBox="0 0 360 110">
  <rect width="360" height="110" rx="10" fill="#fff4e6"/>
  <path d="M20 85 C 90 10, 160 10, 230 85 S 330 150, 340 35" fill="none" stroke="#1f2d3d" stroke-width="3"/>
  <circle cx="230" cy="85" r="7" fill="#c42424"/>
  <text x="20" y="26" font-size="16" fill="#1f2d3d">An SVG drawing</text>
</svg>
```

> [!info] An SVG in a callout with $\Delta t$
> ```svg
> <svg xmlns="http://www.w3.org/2000/svg" width="200" height="60" viewBox="0 0 200 60"><rect width="200" height="60" rx="8" fill="#e6f0ff"/><circle cx="30" cy="30" r="14" fill="#2a6fdb"/><text x="56" y="36" font-size="15" fill="#1f2d3d">inside the callout</text></svg>
> ```

- A list item with a chart:

  ```smd-chart
  {"title":"Decay","x":{"min":0,"max":5},"series":[{"name":"e^-x","expression":"exp(-x)"}]}
  ```

Footnote with a formula.[^1]

### Subscripts $x_1, x_2$ and text after

[^1]: The footnote holds $\hbar \omega$.
