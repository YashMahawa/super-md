"""Refresh the Windows DirectWrite faces from the same Manrope used by GTK."""
from pathlib import Path

from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

DESTINATION = Path(__file__).resolve().parent
SOURCE = DESTINATION.parents[2] / "smd-core/fonts/Manrope.ttf"

if __name__ == "__main__":
    for weight in (400, 500, 650, 700, 800):
        variable = TTFont(SOURCE, recalcTimestamp=False)
        font = instantiateVariableFont(variable, {"wght": weight}, static=True)
        # Give each face a stable family name for DirectWrite implementations
        # that do not resolve variable axes or named weight instances.
        family = f"Super MD Manrope {weight}"
        names = font["name"]
        face_id = f"SuperMDManrope-{weight}"
        replacements = {1: family, 2: "Regular", 3: face_id, 4: family, 6: face_id}
        for entry in list(names.names):
            if entry.nameID in replacements:
                entry.string = replacements[entry.nameID]
            elif entry.nameID in (16, 17, 21, 22, 25) or entry.nameID >= 256:
                names.names.remove(entry)
        font.save(DESTINATION / f"Manrope-{weight}.ttf", reorderTables=True)
