# Coupled pendulums

Two pendulums joined by a spring trade energy back and forth. The `normal modes` below are the motions that keep their shape; see [the derivation](https://en.wikipedia.org/wiki/Normal_mode).

| Mode | Eigenvector | Frequency | Notes |
|---|:---:|---:|---|
| In phase | $(1,1)$ | $\sqrt{k/m}$ | the spring never stretches |
| Out of phase | $(1,-1)$ | $\sqrt{3k/m}$ | **fastest**, spring works hardest |
| Beat | mixed | $\omega_2-\omega_1$ | energy swaps every `T/2` |

```rust
/// Angular frequencies of the two normal modes.
fn modes(k: f64, m: f64) -> (f64, f64) {
    let slow = (k / m).sqrt();
    let fast = (3.0 * k / m).sqrt();
    (slow, fast)
}
```

![The Earth rising over the Moon, Apollo 8 (NASA, public domain)](images/earthrise.jpg)

![Two pendulums and the spring between them](images/pendulum.svg)

A picture that is missing shows its description: ![a missing figure](images/not-here.png)

```
plain block without a language
	indented with a tab
```
