"""Volcado de una muestra del registro de Python, gemelo de `vmaxpanel.exe --volcar-metricas`.

Uso: python volcar_python.py <repo> <sensors.ps1> <salida.json>

Temporal: se va con la versión Python.
"""
import json
import os
import sys
import time

repo, guion, salida = sys.argv[1:4]
sys.path.insert(0, repo)

from vmaxpanel.providers.setup import build_registry  # noqa: E402


def esperar_hasta(epoch):
    time.sleep(max(0.0, min(epoch - time.time(), 60.0)))


registry, client = build_registry(guion)
en = os.environ.get("VMAXPANEL_VOLCAR_EN")
# La primera lectura ceba las tasas (CPU, red); vale la segunda, un segundo después.
if en:
    esperar_hasta(float(en) - 1.0)
registry.read()
if en:
    esperar_hasta(float(en))
else:
    time.sleep(1.0)
muestra = registry.read()
for mid, motivo in sorted(registry.unavailable().items()):
    print(f"no disponible: {mid}: {motivo}", file=sys.stderr)
registry.close()
client.close()
with open(salida, "w", encoding="utf-8") as f:
    # El centinela de "sin dato" del motor no es serializable: se escribe como null.
    json.dump(muestra, f, indent=2, ensure_ascii=False, sort_keys=True,
              default=lambda _: None)
