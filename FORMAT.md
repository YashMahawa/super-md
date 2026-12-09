# Super Markdown features and compatibility

In version 0.4.0, `.md` is plain Markdown and `.smd` is a portable container
holding Markdown and images. Old text `.smd` and portable `.fmd` files remain
readable. New portable files use `"format":"supermd-smd"`; their source editor
shows Markdown only. The complete current guide is
[docs/AUTHORING.md](docs/AUTHORING.md). The Markdown features below work in
plain `.md` and inside portable `.smd` alike.

## Callouts

Obsidian-compatible form:

```markdown
> [!WARNING] Check the assumption
> This approximation fails near the boundary.
```

Reze form:

```markdown
:::callout warning "Check the assumption"
This approximation fails near the boundary.
:::
```

Common types include `note`, `tip`, `info`, `warning`, `danger`, `example`, and `success`.

## Interactive chart

````markdown
```reze-chart
{
  "title": "Damped oscillation",
  "x": { "min": 0, "max": 12, "label": "time" },
  "series": [
    { "name": "signal", "expression": "a * Math.exp(-d*x) * Math.cos(w*x)" }
  ],
  "sliders": [
    { "name": "a", "label": "Amplitude", "min": 0.2, "max": 3, "step": 0.1, "value": 1 },
    { "name": "d", "label": "Damping", "min": 0, "max": 1, "step": 0.05, "value": 0.2 },
    { "name": "w", "label": "Frequency", "min": 0.5, "max": 6, "step": 0.1, "value": 2 }
  ]
}
```
````

Expressions receive `x`, each slider name, and JavaScript's `Math` object. A series may instead provide literal `points` as `[[x, y], ...]`.

## Step-by-step cards

> Reze 0.7.0-beta.5 renamed the fenced blocks to `reze-steps`, `reze-step-grid`,
> `reze-tree`, `reze-chart` and `reze-diagram`. The older `smd-` names keep working
> everywhere, so existing notes need no change.

Use a `reze-steps` fenced block for a walkthrough that is best read one stage at
a time: an algorithm trace, a derivation, a lab procedure. Reze shows each
step as a slide-like card with a title, a progress counter, Previous/Next
buttons and dots. Left/Right (or Page Up/Down, Space, Home and End) move between
steps while the card is focused; Left/Right also work while the pointer rests on
it, without taking the editor's cursor keys. A sideways swipe on a touchpad
moves one step. The expand button (or F5 while the card is focused) presents
the deck full screen; Esc closes it. Screen readers hear "Step 3 of 8" and the
step's title.

The block holds ordinary Markdown. An optional `# Title` comes first, then each
`## Heading` starts a step and names it. Anything between the title and the
first step is an introduction shown above the steps. A step body is a full
Markdown body: paragraphs, lists, tables, code, inline and display maths,
callouts, images, animated GIFs, Mermaid and the Reze diagram blocks.
Headings inside fenced code never split steps, and `###` or deeper headings
stay inside their step. Use a longer outer fence (four backticks) when a step
contains a fenced block of its own.

`````markdown
````reze-steps
# Heap insertion

Watch 60 rise to the root.

## Before

![Valid heap](assets/heap-before.svg)

Every parent is at least its children: $a_{\lfloor (i-1)/2 \rfloor} \ge a_i$.

## Append at the next free leaf

![Appended](assets/heap-append.gif)

## Sift up

```python
while i > 0 and a[parent(i)] < a[i]:
    a[parent(i)], a[i] = a[i], a[parent(i)]
    i = parent(i)
```

Each swap costs $O(1)$, so insertion is $O(\log n)$.
````
`````

A deck holds up to 60 steps. A `##` heading with no text gives "Step N".
Animated GIFs play only while visible, and pause when the window loses focus or
reduced motion is on. In Live mode the deck shows as cards while the caret is
outside it; "Edit step Markdown" reveals the source. PDF export stacks every
step, labelled "Step i of n", with its full Markdown body.

### JSON step decks (older notes)

Decks written as JSON keep working unchanged, and render through the same
cards. Each step has a `label`, plus an `image`, a `diagram` (`reze-diagram` or
`reze-tree` object), a `chart`, a plain `description` and/or a `markdown`
string. A JSON deck needs a `title` and 2–40 steps. Prefer the Markdown form for
new notes.

````markdown
```reze-steps
{
  "title": "Heap insertion",
  "steps": [
    {"label": "Before", "image": "assets/heap-before.svg", "description": "Start with a valid heap."},
    {"label": "Append", "image": "assets/heap-append.svg", "description": "Insert at the next free leaf."},
    {"label": "Sift up", "image": "assets/heap-after.svg", "description": "Swap until the parent dominates."}
  ]
}
```
````

## Inline SVG diagrams and binary trees

For diagrams that change over time, Reze supports **safe declarative SVG** in
`reze-diagram` blocks. Specify an explicit canvas and nodes with stable `id`,
`label`, `x`, `y`, optional `state` (`normal`, `active`, `visited`, `muted`), plus
edges by node ID. The renderer draws native SVG with no executable HTML/JS.

````markdown
```reze-diagram
{"title":"Graph traversal","width":360,"height":180,
 "nodes":[{"id":"A","label":"A","x":180,"y":45,"state":"active"},
          {"id":"B","label":"B","x":90,"y":140},
          {"id":"C","label":"C","x":270,"y":140}],
 "edges":[{"from":"A","to":"B"},{"from":"A","to":"C"}]}
```
````

### Mixed step cards with interactive 2D graphs

Step decks can display the **same `reze-chart` model** as an inline interactive
2D graph, complete with panning, zoom, numeric probes, grid controls and its
own parameter sliders. Add the graph model as a `chart` object on any step.
The outer Next/Previous/step slider is independent from each graph's controls.
A graph you have visited stays mounted while exploring other steps, retaining
its interactive state. Both original `reze-chart` blocks and mixed decks work
on desktop and Android.

````markdown
```reze-steps
{
  "title":"Understanding waves",
  "steps":[
    {"label":"Start with the basic wave", "description":"Notice the peaks and roots.",
      "chart":{"title":"Sine wave","series":[{"name":"Signal","expression":"sin(a*x)"}],
        "x":{"min":-6,"max":6},"sliders":[{"name":"a","min":0.5,"max":3,"value":1,"step":0.1}]}},
    {"label":"See the graph as a diagram", "description":"A few labeled points.",
      "diagram":{"title":"Signal landmarks","width":420,"height":180,
        "nodes":[{"id":"A","label":"0","x":70,"y":90},
                 {"id":"B","label":"peak","x":210,"y":45},
                 {"id":"C","label":"zero","x":350,"y":90}],
        "edges":[{"from":"A","to":"B"},{"from":"B","to":"C"}]}}
  ]
}
```
````

These are built-in safe components, not an arbitrary executable webpage or a
copy of ChatGPT's private UI renderer. Rendering and interaction stay local.

For **binary trees**, use `reze-tree` to preserve left/right slots without
vertical single-child ambiguity. Use `null` for an empty slot. The array uses
0-based heap indices (left child `2*i+1`, right child `2*i+2`), up to 15 slots.

````markdown
```reze-tree
{"title":"Max heap","values":["50","30","40","10","20","35"],"highlight":[5]}
```
````

Both objects can also be supplied as a `diagram` property on any `reze-steps`
slide, alongside its `label` and `description`. All steps then update a single
SVG rather than repeatedly constructing an image; use consistent node IDs for
animated highlighting and position changes.

## Python and Matplotlib

````markdown
```python
import matplotlib.pyplot as plt
plt.plot([1, 2, 3], [1, 4, 9])
```
````

Choose any system Python or virtual-environment interpreter in Settings. Code never runs automatically. Figures are captured as SVG for crisp zooming.

## Images

Use ordinary Markdown paths. Paths are relative to the document:

```markdown
![Free body diagram](images/free-body-diagram.png)
```

There are no vault-relative links or required metadata sidecars. Dropping,
pasting or inserting an image uses a short `assets/import-….svg` (or raster
extension) reference. On Markdown save, the app copies those images into an
ordinary `assets` directory beside the note. On Android, grant access to the
destination folder before saving Markdown with imported images; a single-file
picker cannot grant access to siblings.

SVG files work as Markdown images. A fenced `svg` block also renders as a
diagram and exports as a vector image. Use self-contained SVG: scripts,
embedded HTML and external SVG resources are rejected in fenced diagrams.
Mermaid and `reze-chart` source stays interactive in the app; PDF export captures
static diagrams. Animated images export their decoded first frame.

Notes link to each other with ordinary relative Markdown links or
Obsidian-style wikilinks: `[[Note]]`, `[[Note|shown text]]`,
`[[Note#Heading]]` and `[[Note#^block-id]]`, where a block id is `^block-id`
at the end of its line. A wikilink name resolves to the note with that file
name in the workspace (case, spaces, dashes and underscores are folded); a
folder prefix only disambiguates. A YouTube card is an ordinary linked image,
`[![Title](https://img.youtube.com/vi/ID/hqdefault.jpg)](https://youtu.be/ID)`,
so other Markdown readers show a thumbnail link.

## Portable Reze (`.fmd`, version 1)

Choose **Export portable .fmd** to share a note and its images as one file.
Opening `.fmd` shows only its clean Markdown in Source mode. Its embedded images
resolve without a separate folder grant. You can edit and save it normally;
the image bytes never appear in the source editor or recovery snapshot.
Python and diagram source blocks are preserved, and code never runs implicitly.

The file is a UTF-8 JSON envelope, not a renamed Markdown file:

```json
{
  "format": "supermd-fmd",
  "version": 1,
  "markdown": "![Diagram](assets/image-example.svg)",
  "assets": {
    "assets/image-example.svg": "data:image/svg+xml;base64,…"
  }
}
```

New asset names must match `assets/[A-Za-z0-9._-]{1,150}`, where the filename
segment after `assets/` is 1 to 150 ASCII characters (`A-Z`, `a-z`, `0-9`,
`.`, `_`, `-`) and is neither `.` nor `..`; existing safe
`assets/[A-Za-z0-9._-]{1,159}` entries remain valid on read, export, and
re-save for compatibility. Supported image types are PNG,
JPEG, SVG, GIF, WebP and AVIF. Limits: 20 MB of Markdown, 25 MB per image,
75 MB total decoded assets, 512 images, and 120 MB total file size.

Assets are stored byte for byte: an animated GIF keeps every frame, its
timing and loop count, and is never re-encoded or flattened. A raster asset's
bytes must be the type its extension names (PNG, JPEG, GIF, WebP and AVIF are
checked by their signatures). Readers may animate GIFs; the native desktop
editions animate only the GIFs on screen and pause the rest.
Remote images are fetched only during an explicit insertion or export; link
previews do not run when opening someone else's document. Export needs network
access only for images which have not already been downloaded or embedded.

The app preserves the Markdown source when preparing `.fmd`, rewriting only
image references (including reference-style images). External hyperlinks remain
links, not archived web pages. Unrun Python source is included; transient cell
outputs are not part of FMD v1. Run trusted cells again after reopening to
include their figures in PDF export.

### Rich explanations in JSON step cards

A JSON step's `markdown` string (up to 12,000 characters) is rendered as the
step's Markdown body after its visual and description. New decks can use the
Markdown form above instead.

### Markdown ZIP (Obsidian)

Markdown ZIP (Export → ZIP, or `super-md agent export NOTE obsidian OUT.zip`)
is a copy for Obsidian and other Markdown apps: one plain `.md` plus an
`assets/` folder, with relative links. Images and GIFs stored inside an `.smd`
are written out as files. Maths stays as `$…$`/`$$…$$`; Mermaid, callouts
(`:::callout` becomes `> [!kind]`), wikilinks and YAML frontmatter stay as
Obsidian reads them, and links to other `.smd` notes point at `.md`. Step
cards become a run of collapsible callouts (`> [!example]- Step 1 of 3: …`)
holding each step's Markdown. `reze-tree`, `reze-diagram`, `reze-chart` and SVG
blocks become SVG images (a chart at its sliders' starting values), each
followed by its source in an HTML comment so nothing is lost. Python code
stays as code and is never run. The original note is unchanged.
