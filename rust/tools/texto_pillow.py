"""Genera métricas de renderizado con Pillow para comparar rasterizadores en Rust.
Mide para cada fuente x tamaño:
- Ancho de avance (font.getlength)
- Bounding box de tinta (dibujado real en canvas y font.getbbox)
"""
import json
import os
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

FONTS = [
    ("Franklin Gothic Cond", Path("C:/Windows/Fonts/framdcn.ttf")),
    ("Consolas", Path("C:/Windows/Fonts/consola.ttf")),
    ("Segoe UI", Path("C:/Windows/Fonts/segoeui.ttf")),
]

SIZES = [14, 28, 72]
TEXT = "CPU 58 °C"


def measure(font_path: Path, size: int, text: str):
    font = ImageFont.truetype(str(font_path), size)
    advance = font.getlength(text)

    # Canvas grande con margen para que ningún glifo ni ascendente/descendente quede fuera
    w, h = 1200, 400
    im = Image.new("L", (w, h), 0)
    draw = ImageDraw.Draw(im)
    draw.text((100, 100), text, font=font, fill=255, anchor="la")
    bbox = im.getbbox()
    if bbox:
        ink_w = bbox[2] - bbox[0]
        ink_h = bbox[3] - bbox[1]
    else:
        ink_w, ink_h = 0, 0

    return {
        "advance": advance,
        "ink_w": ink_w,
        "ink_h": ink_h,
    }


def main():
    results = {}
    print(f"{'Fuente':<22} {'Tam':<5} {'Avance (Pillow)':<18} {'Tinta Ancho':<14} {'Tinta Alto':<12}")
    print("-" * 74)
    for name, path in FONTS:
        if not path.exists():
            continue
        for sz in SIZES:
            res = measure(path, sz, TEXT)
            key = f"{name}_{sz}"
            results[key] = res
            print(f"{name:<22} {sz:<5} {res['advance']:<18.2f} {res['ink_w']:<14} {res['ink_h']:<12}")

    if len(sys.argv) > 1 and sys.argv[1] == "--json":
        print("\nJSON:")
        print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
