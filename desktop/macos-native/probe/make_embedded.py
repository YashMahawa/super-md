"""Write a portable note whose pictures live only inside it (no files
beside it), for the probe's embedded-picture shots. Usage:
make_embedded.py IMAGES_DIR OUT.smd"""

import base64
import json
import sys

images, out = sys.argv[1], sys.argv[2]


def data(name, mime):
    with open(f"{images}/{name}", "rb") as handle:
        return f"data:{mime};base64," + base64.b64encode(handle.read()).decode()


markdown = """# Pictures inside the note

This note is a portable `.smd`: its pictures are stored in it, not beside it.

![Earthrise](assets/earthrise.jpg)

A pendulum, as an SVG kept in the note:

![Pendulum](./assets/pendulum.svg)

Text after the pictures.
"""
document = {
    "format": "supermd-smd",
    "version": 1,
    "markdown": markdown,
    "assets": {
        "assets/earthrise.jpg": data("earthrise.jpg", "image/jpeg"),
        "assets/pendulum.svg": data("pendulum.svg", "image/svg+xml"),
    },
}
with open(out, "w", encoding="utf-8") as handle:
    json.dump(document, handle)
print(f"{out}: {len(document['assets'])} pictures inside")
