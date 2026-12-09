# Signals, in one page

> [!tip] Why it matters
> Every periodic signal is a sum of sines and cosines. Filters, audio codecs and the FFT all start here.

A signal with period $T$ and fundamental frequency $\omega_0 = 2\pi/T$ can be written as

$$
x(t) = a_0 + \sum_{k=1}^{\infty} \left( a_k \cos k\omega_0 t + b_k \sin k\omega_0 t \right)
$$

with coefficients

$$
a_k = \frac{2}{T}\int_0^T x(t)\cos k\omega_0 t\,dt, \qquad
b_k = \frac{2}{T}\int_0^T x(t)\sin k\omega_0 t\,dt
$$

## Coefficients of common waves

| Wave | $a_k$ | $b_k$ | Decay |
|---|---|---|---|
| Square | $0$ | $\frac{4}{k\pi}$ for odd $k$ | $1/k$ |
| Sawtooth | $0$ | $\frac{2(-1)^{k+1}}{k\pi}$ | $1/k$ |
| Triangle | $\frac{8}{k^2\pi^2}$ for odd $k$ | $0$ | $1/k^2$ |

> [!note] Why every $a_k$ is zero for the square wave
> The square wave is odd and $\cos k\omega_0 t$ is even, so their product is odd and integrates to zero over a period.

> [!note] Exam shortcut
> A jump in the signal means the coefficients fall like $1/k$; a corner means $1/k^2$.

## The square wave, step by step

````reze-steps
# Partial sums of a square wave
Add the odd harmonics one at a time and watch the corners appear.

## One term
$$x_1(t) = \frac{4}{\pi}\sin t$$

## Three terms
$$x_3(t) = \frac{4}{\pi}\left(\sin t + \frac{\sin 3t}{3}\right)$$

## Twenty-five terms
The flat parts settle, but the overshoot at the jump stays near 9 %.
````

## Power in both domains

Parseval's theorem connects power in time and in frequency:

$$
\frac{1}{T}\int_0^T |x(t)|^2\,dt = a_0^2 + \frac{1}{2}\sum_{k=1}^{\infty}\left(a_k^2 + b_k^2\right)
$$

```mermaid
flowchart TD
  A[Fourier series] --> B[Fourier transform]
  B --> C[Laplace transform]
  B --> D[DFT and FFT]
```

```python
import numpy as np
t = np.linspace(-np.pi, np.pi, 1000)
x = sum(4 / (np.pi * k) * np.sin(k * t) for k in range(1, 26, 2))
```
