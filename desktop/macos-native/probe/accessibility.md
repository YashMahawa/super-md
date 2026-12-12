# Accessibility check

A paragraph with [a link to the diagrams](diagrams.md), an [outside link](https://example.com)
and an inline formula $E = mc^2$ VoiceOver should read as its TeX.

- [ ] Water the plants
- [x] Buy milk
- [ ] Call the plumber

<details>
<summary>More about pendulums</summary>

A pendulum's period is $T = 2\pi\sqrt{L/g}$.

</details>

> [!tip]- A folded tip with a hidden body
> The body only shows once the fold opens.

> [!note]+ An open note
> Open callouts fold too.

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

![A swinging pendulum](images/pendulum.svg)

```mermaid
graph LR
  A[Start] --> B[Swing] --> C[Stop]
```

```python
print("hello")
```

Source keeps arrows as typed: a --> b, x != y, a <= b, a => b.

> [!info] An SVG in a callout
> ```svg
> <svg xmlns="http://www.w3.org/2000/svg" width="200" height="60"><rect width="200" height="60" rx="8" fill="#e6f0ff"/><circle cx="30" cy="30" r="14" fill="#2a6fdb"/></svg>
> ```

<svg xmlns="http://www.w3.org/2000/svg"
     width="120" height="40" viewBox="0 0 120 40">
  <ellipse cx="60" cy="20" rx="50" ry="15" fill="#e1ecff"/>
</svg>

Thiss line has a real mistake to show spelling still works.
