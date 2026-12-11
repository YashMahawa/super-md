# Damped oscillations

> [!tip] The one-line idea
> The **damping ratio** $\zeta$ decides whether a mass rings, settles, or crawls home.

## Equation of motion

A mass $m$ on a spring $k$ with a damper $c$ obeys

$$
\ddot{x} + 2\zeta\omega_0\,\dot{x} + \omega_0^2\,x = 0
$$

where $\omega_0 = \sqrt{k/m}$ is the natural frequency and $\zeta = c/2\sqrt{mk}$.

## Three regimes

```reze-chart
{
  "title": "Displacement after release",
  "x": { "min": 0, "max": 12, "steps": 240, "label": "time (s)" },
  "y": { "min": -1, "max": 1.1, "label": "x(t)" },
  "series": [
    { "name": "Underdamped", "expression": "exp(-z*x)*cos(sqrt(1-z*z)*x)", "color": "#d2402a" },
    { "name": "Critical", "expression": "(1+x)*exp(-x)", "color": "#e0a100" },
    { "name": "Overdamped", "expression": "exp(-0.27*x)", "color": "#3a6fd8" }
  ],
  "sliders": [
    { "name": "z", "label": "Damping ratio", "min": 0.05, "max": 0.95, "step": 0.05, "value": 0.2 }
  ]
}
```


| Regime | $\zeta$ | Motion |
|---|---|---|
| Underdamped | $< 1$ | rings, decays as $e^{-\zeta\omega_0 t}$ |
| Critical | $= 1$ | fastest return |
| Overdamped | $> 1$ | slow, no overshoot |


> [!note] Exam shortcut
> The envelope halves every $t_{1/2} = \dfrac{\ln 2}{\zeta\omega_0}$. Count peaks between two halvings to estimate $\zeta$ from a plot.

## Quality factor

For light damping the energy lost per cycle sets the quality factor

$$
Q = \frac{1}{2\zeta} \approx 2\pi\,\frac{\text{energy stored}}{\text{energy lost per cycle}}
$$

```mermaid
flowchart LR
  A[Measure m and k] --> B[Find omega0]
  B --> C{zeta below 1?}
  C -- yes --> D[Ringing: find Q]
  C -- no --> E[No overshoot]
```

## Revision checklist

- [x] Derive the characteristic equation
- [x] Sketch all three regimes from memory
- [x] Link $Q$ to the half-power bandwidth
- [ ] Solve the driven case with $F_0\cos\omega t$
- [ ] Past paper 2024, question 3
