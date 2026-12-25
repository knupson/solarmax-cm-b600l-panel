"""Genera las referencias pasando por la CLI real con una muestra reproducible.

--no-sensors usa psutil/WMI en Python: el hook fija la muestra para que la
comparación mida el dibujo. El video de embers se reemplaza por su color sólido.
"""
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tests.test_vitals_profile import SAMPLE


def main():
    fixtures = ROOT / "rust/tests/fixtures"
    destination = fixtures / "frames-python"
    destination.mkdir(parents=True, exist_ok=True)
    sample = {k: v for k, v in SAMPLE.items() if isinstance(v, (int, float, str))}
    sample_path = fixtures / "frame-sample.json"
    sample_path.write_text(json.dumps(sample, ensure_ascii=False, indent=2) + "\n",
                           encoding="utf-8")
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1",
               VMAXPANEL_FRAME_SAMPLE=str(sample_path),
               PYTHONPATH=os.pathsep.join([str(ROOT / "rust/tools/frames_fijos"), str(ROOT)]))
    for profile in ("vitals", "apex", "apex-es", "embers"):
        command = [sys.executable, "-m", "vmaxpanel", "--save",
                   str(destination / f"{profile}.png"), "--no-sensors", "--profile",
                   f"vmaxpanel/profiles/{profile}.json"]
        subprocess.run(command, cwd=ROOT, env=env, check=True, timeout=45)


if __name__ == "__main__":
    main()
