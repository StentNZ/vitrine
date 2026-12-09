#!/usr/bin/env python3
"""Regenerates data/icons/vitrine.ico (Windows) from the app's SVG icon.

Every size is rendered from the SVG separately (not downscaled from one bitmap),
so small sizes stay crisp. Needs `rsvg-convert` (librsvg2-bin) and Pillow
(python3-pil). The .ico is committed; run `make icons` only after changing the SVG.
"""

import io
import subprocess
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SVG = ROOT / "data/icons/io.github.stentnz.Vitrine.svg"
ICO = ROOT / "data/icons/vitrine.ico"
# Sizes Windows uses for app icons (Explorer, taskbar, Start, high-DPI).
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]


def render(size: int) -> Image.Image:
    png = subprocess.run(
        ["rsvg-convert", "-w", str(size), "-h", str(size), str(SVG)],
        check=True,
        capture_output=True,
    ).stdout
    return Image.open(io.BytesIO(png)).convert("RGBA")


def main() -> int:
    images = [render(s) for s in SIZES]
    largest = images[-1]
    largest.save(ICO, format="ICO", sizes=[(s, s) for s in SIZES], append_images=images[:-1])
    print(f"{ICO.relative_to(ROOT)}: {', '.join(map(str, SIZES))} px")
    return 0


if __name__ == "__main__":
    sys.exit(main())
