# Diagrams and step decks

A chart drawn by the engine:

```smd-chart
{"title":"Normal modes","x":{"min":0,"max":12.56,"label":"time"},"y":{"label":"angle"},"series":[{"name":"in phase","expression":"sin(x)"},{"name":"out of phase","expression":"0.6*sin(1.73*x)"}]}
```

A heap as a tree, with two nodes highlighted:

```reze-tree
{"title":"Max heap","values":["9","7","8","3","5","6","1"],"highlight":[0,2]}
```

A state diagram:

```smd-diagram
{"title":"Search","width":520,"height":200,"nodes":[{"id":"a","label":"Start","x":80,"y":100,"state":"visited"},{"id":"b","label":"Open","x":260,"y":100,"state":"active","shape":"box"},{"id":"c","label":"Goal","x":440,"y":100}],"edges":[{"from":"a","to":"b"},{"from":"b","to":"c","dashed":true}]}
```

```mermaid
flowchart LR
  A[Measure] --> B{Stable?}
  B -- yes --> C[Record]
  B -- no --> D[Adjust] --> A
```

```svg
<svg xmlns="http://www.w3.org/2000/svg" width="360" height="120" viewBox="0 0 360 120">
  <rect width="360" height="120" fill="#ffffff"/>
  <path d="M20 90 C 90 10, 160 10, 230 90 S 330 170, 340 40" fill="none" stroke="#1f2d3d" stroke-width="3"/>
  <circle cx="230" cy="90" r="7" fill="#c42424"/>
  <text x="20" y="24" font-size="16" fill="#1f2d3d">A drawn SVG</text>
</svg>
```

````reze-steps
# Swapping two pendulums' energy

Watch where the energy sits over one beat.

## Start

Only the left pendulum swings: $E_1 = E$, $E_2 = 0$.

## Halfway

| Pendulum | Energy |
|---|---|
| Left | $E/2$ |
| Right | $E/2$ |

## End

The right pendulum swings alone.

```smd-tree
{"values":["E","0","E"]}
```
````

```smd-step-grid
{"title":"Insert into a heap","steps":[{"label":"Append","description":"Add **4** at the end."},{"label":"Sift up","chart":{"title":"Comparisons","series":[{"points":[[0,0],[1,1],[2,2]]}]}}]}
```

A chart that does not parse stays as code:

```smd-chart
{"series": not json}
```
