# Python cells

Run a cell with the play button in its header; its output and plots show
inside the box.

```python
import numpy as np
x = np.linspace(0, 2 * np.pi, 5)
print("sin:", np.round(np.sin(x), 3))
print("mean of 1..10 =", np.arange(1, 11).mean())
```

```python
import numpy as np
import matplotlib.pyplot as plt
t = np.linspace(0, 4 * np.pi, 400)
plt.plot(t, np.sin(t), label="in phase")
plt.plot(t, 0.6 * np.sin(1.73 * t), label="out of phase")
plt.legend()
plt.title("Normal modes")
```

The note's folder is the cell's own: it can import a helper module beside
the note, while the runner's own imports never come from here, and agent
tokens never reach the cell.

```python
import os, json, helper
print("helper says", helper.VALUE + 1)
print("json is the standard one:", json.__file__.endswith("json/__init__.py"))
print("agent token:", os.environ.get("REZE_MCP_TOKEN", "none"), os.environ.get("SUPERMD_MCP_TOKEN", "none"))
```

```python
print(undefined_name)
```
