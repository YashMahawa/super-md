---
title: Fourier series
tags: [signals, revision, maths]
---

# Fourier series

> [!NOTE] Why it matters
> Any reasonable periodic signal is a sum of sines and cosines. Filters, audio codecs and the FFT all start here.

A signal with period $T$ and fundamental frequency $\omega_0 = 2\pi / T$ can be written as

$$
x(t) = a_0 + \sum_{k=1}^{\infty} \bigl( a_k \cos k\omega_0 t + b_k \sin k\omega_0 t \bigr)
$$

with coefficients

$$
a_k = \frac{2}{T}\int_{0}^{T} x(t)\cos k\omega_0 t \, dt, \qquad
b_k = \frac{2}{T}\int_{0}^{T} x(t)\sin k\omega_0 t \, dt
$$

## The square wave, step by step

````reze-steps
# Partial sums of a square wave

Add the odd harmonics one at a time and watch the corners appear.

## One term

![The first harmonic, a single sine](assets/partial-1.svg)

Start with the fundamental:

$$
x_1(t) = \frac{4}{\pi}\sin t
$$

## Three terms

![Sum of the first and third harmonics](assets/partial-3.svg)

Add the third harmonic. Only **odd** $k$ appear, because the wave is odd and half-wave symmetric:

$$
x_3(t) = \frac{4}{\pi}\left(\sin t + \frac{\sin 3t}{3}\right)
$$

## Watch it converge

![Partial sums animating from one to twenty-five terms](assets/partial-sums.gif)

Each new term has amplitude $\frac{4}{k\pi}$, so the corrections shrink like $1/k$.

## Twenty-five terms

![Sum of odd harmonics up to the twenty-fifth, with overshoot at the jumps](assets/partial-25.svg)

The overshoot near each jump never disappears: it settles at about **9 %** of the jump. This is the *Gibbs phenomenon*.

## Where it leads

```mermaid
flowchart TD
  FS[Fourier series] --> FT[Fourier transform]
  FT --> DFT[Discrete transform]
  FT --> LT[Laplace transform]
  DFT --> FFT[FFT]
```

1. Let the period grow without bound and the sum becomes an integral.
2. Sample it and you get the DFT, computed fast by the FFT.
````

## Coefficients of common waves

| Wave | $a_k$ | $b_k$ | Decay |
| --- | --- | --- | --- |
| Square | $0$ | $\frac{4}{k\pi}$ for odd $k$ | $1/k$ |
| Sawtooth | $0$ | $\frac{2(-1)^{k+1}}{k\pi}$ | $1/k$ |
| Triangle | $\frac{8}{k^2\pi^2}$ for odd $k$ | $0$ | $1/k^2$ |

> [!TIP] Exam shortcut
> A jump in the signal means coefficients fall like $1/k$; a kink (continuous, but with a corner) means $1/k^2$.

## Power in both domains


Parseval's theorem connects power in time and in frequency:

$$
\frac{1}{T}\int_0^T |x(t)|^2\,dt = a_0^2 + \frac{1}{2}\sum_{k=1}^{\infty}\left(a_k^2 + b_k^2\right)
$$

```python
import numpy as np

t = np.linspace(-np.pi, np.pi, 1000)
x = sum(4 / (np.pi * k) * np.sin(k * t) for k in range(1, 26, 2))
print(f"peak = {x.max():.3f}")  # about 1.18: the Gibbs overshoot
```
