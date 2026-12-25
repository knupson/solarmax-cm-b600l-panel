"""Paridad de métricas entre Python y Rust sobre la máquina real.

Uso: python paridad_metricas.py [--exe vmaxpanel.exe] [--lib <carpeta con las DLL de LHM>]
                                [--en-serie]

Arma una raíz temporal (exe + sensors.ps1 + lib), corre los dos volcados para que lean en
el mismo segundo (o uno después del otro con --en-serie: dos sidecars a la vez pueden dejar
a uno sin el SuperIO) y lista las claves que faltan de cada lado y las diferencias numéricas
mayores al 5 % (temperaturas: más de 2 °C).

Salida: 0 sin claves faltantes; 1 si falta alguna; 2 si un volcado falla.
Temporal: se va con la versión Python.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

AQUI = Path(__file__).resolve().parent
REPO = AQUI.parent.parent
# Margen para que los dos lados terminen de arrancar (el sidecar tiene 25 s de espera).
ANTICIPO = 40


def es_temperatura(mid):
    partes = mid.split(".")
    return "name" not in partes and any("temp" in p for p in partes)


def difiere(mid, a, b):
    if isinstance(a, str) or isinstance(b, str):
        return a != b
    if es_temperatura(mid):
        return abs(a - b) > 2.0
    return abs(a - b) > 0.05 * max(abs(a), abs(b))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", type=Path, default=REPO / "rust/target/release/vmaxpanel.exe")
    ap.add_argument("--lib", type=Path, default=REPO / "vmaxpanel/lib")
    ap.add_argument("--en-serie", action="store_true")
    args = ap.parse_args()
    for flujo in (sys.stdout, sys.stderr):
        flujo.reconfigure(encoding="utf-8")

    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        raiz = Path(tmp)
        (raiz / "vmaxpanel").mkdir()
        shutil.copy(args.exe, raiz / "vmaxpanel.exe")
        guion = raiz / "vmaxpanel" / "sensors.ps1"
        shutil.copy(REPO / "vmaxpanel/sensors.ps1", guion)
        if args.lib.is_dir():
            shutil.copytree(args.lib, raiz / "vmaxpanel" / "lib")
        else:
            print(f"aviso: no está {args.lib}; LibreHardwareMonitor no va a cargar")

        env = dict(os.environ, PYTHONIOENCODING="utf-8")
        env.pop("VMAXPANEL_VOLCAR_EN", None)
        if not args.en_serie:
            env["VMAXPANEL_VOLCAR_EN"] = str(int(time.time()) + ANTICIPO)
        lados = {
            "python": [sys.executable, str(AQUI / "volcar_python.py"), str(REPO), str(guion),
                       str(raiz / "python.json")],
            "rust": [str(raiz / "vmaxpanel.exe"), "--volcar-metricas", str(raiz / "rust.json")],
        }

        def lanzar(lado):
            registro = open(raiz / f"{lado}.log", "w+b")
            return subprocess.Popen(lados[lado], env=env, stdout=registro,
                                    stderr=registro), registro

        def cerrar(lado, proceso, registro):
            try:
                codigo = proceso.wait(timeout=ANTICIPO + 60)
            except subprocess.TimeoutExpired:
                proceso.kill()
                codigo = "timeout"
            registro.seek(0)
            texto = registro.read().decode("utf-8", errors="replace").strip()
            registro.close()
            print(f"--- {lado} (código {codigo})")
            if texto:
                print(texto)
            if codigo != 0:
                return None
            return json.loads((raiz / f"{lado}.json").read_text(encoding="utf-8"))

        if args.en_serie:
            muestras = {lado: cerrar(lado, *lanzar(lado)) for lado in lados}
        else:
            procesos = {lado: lanzar(lado) for lado in lados}
            muestras = {lado: cerrar(lado, *p) for lado, p in procesos.items()}
        if None in muestras.values():
            return 2

    # Un None de Python equivale a la clave ausente en Rust.
    py, rs = ({k: v for k, v in muestras[lado].items() if v is not None}
              for lado in ("python", "rust"))
    faltan_rust, faltan_python = sorted(py.keys() - rs.keys()), sorted(rs.keys() - py.keys())
    comunes = sorted(py.keys() & rs.keys())
    distintas = [k for k in comunes if difiere(k, py[k], rs[k])]

    print(f"\nclaves: python {len(py)}, rust {len(rs)}, comunes {len(comunes)}")
    print(f"faltan en rust ({len(faltan_rust)}): " + ", ".join(faltan_rust))
    print(f"faltan en python ({len(faltan_python)}): " + ", ".join(faltan_python))
    print(f"difieren ({len(distintas)}):")
    for k in distintas:
        print(f"  {k}: python={py[k]!r} rust={rs[k]!r}")
    return 1 if faltan_rust or faltan_python else 0


if __name__ == "__main__":
    sys.exit(main())
