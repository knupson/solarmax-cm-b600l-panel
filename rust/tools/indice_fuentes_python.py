"""Vuelca el índice de `FontResolver` de Python como referencia para el port en Rust.

Escribe rust/tests/fixtures/font-index-python.json. Las rutas se guardan relativas a
%WINDIR%, %LOCALAPPDATA% o %BUNDLED% para no versionar el nombre del usuario.

Uso: python rust/tools/indice_fuentes_python.py
"""
import json
import os
import sys
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(RAIZ))

from vmaxpanel.render.fonts import BUNDLED, FontResolver  # noqa: E402

DESTINO = RAIZ / "rust" / "tests" / "fixtures" / "font-index-python.json"
# Estilos que con los nombres tipográficos (16/17) no son familias propias.
CONSULTAS = ["Segoe UI", "Segoe UI Semibold", "Segoe UI Light", "Segoe UI Black",
             "Arial", "Arial Black"]


def relativa(path: Path) -> str:
    texto = path.as_posix()
    bases = [("%BUNDLED%", BUNDLED),
             ("%LOCALAPPDATA%", os.environ.get("LOCALAPPDATA")),
             ("%WINDIR%", os.environ.get("WINDIR"))]
    for marca, base in bases:
        if not base:
            continue
        prefijo = Path(base).as_posix()
        if texto.lower().startswith(prefijo.lower() + "/"):
            return marca + texto[len(prefijo):]
    return texto


def main():
    r = FontResolver()
    datos = {
        "index": {fam: {slot: [relativa(c.path), c.index] for slot, c in slots.items()}
                  for fam, slots in r.index().items()},
        "available": {f: r.is_available(f) for f in CONSULTAS},
    }
    DESTINO.write_text(json.dumps(datos, indent=1, sort_keys=True) + "\n",
                       encoding="utf-8", newline="\n")
    print(f"{len(datos['index'])} familias -> {DESTINO}")


if __name__ == "__main__":
    main()
