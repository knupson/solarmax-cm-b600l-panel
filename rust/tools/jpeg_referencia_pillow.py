"""Genera el JPEG de referencia de Pillow contra el que se compara `to_jpeg`.

Sólo importa la cabecera (hasta el SOS): no depende del contenido de la imagen,
sólo de tamaño, calidad y submuestreo. Usa la misma llamada que
vmaxpanel/render/renderer.py.

    python rust/tools/jpeg_referencia_pillow.py
"""
from pathlib import Path

from PIL import Image

destino = Path(__file__).resolve().parent.parent / "tests" / "fixtures" / "jpeg-pillow-referencia.jpg"
Image.new("RGB", (320, 1480), (15, 18, 24)).save(
    destino, format="JPEG", quality=82, subsampling=2, progressive=False)
print(destino, destino.stat().st_size)
