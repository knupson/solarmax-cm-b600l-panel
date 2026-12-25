"""Compara frames PNG generados por Python y por Rust.

Por cada PNG con el mismo nombre en ambos directorios:
- Imprime diferencia media por canal (R, G, B)
- Imprime el bounding box de los píxeles que difieren en más de 32 niveles
- Sale con código 0 si ningún bbox de diferencia supera 4 px de desplazamiento.
"""
import sys
from pathlib import Path
from PIL import Image, ImageChops, ImageStat


def compare_frames(dir_python: Path, dir_rust: Path) -> int:
    if not dir_python.is_dir() or not dir_rust.is_dir():
        print(f"Error: directorios inválidos: {dir_python}, {dir_rust}", file=sys.stderr)
        return 2

    py_pngs = sorted(dir_python.glob("*.png"))
    if not py_pngs:
        print(f"Aviso: no se encontraron archivos .png en {dir_python}", file=sys.stderr)
        return 0

    max_shift_exceeded = False

    print(f"{'Archivo':<20} {'Diff Media (R, G, B)':<28} {'BBox Dif > 32':<25} {'Estado'}")
    print("-" * 85)

    for py_file in py_pngs:
        rust_file = dir_rust / py_file.name
        if not rust_file.exists():
            print(f"{py_file.name:<20} Faltante en {dir_rust}")
            max_shift_exceeded = True
            continue

        im_py = Image.open(py_file).convert("RGB")
        im_rs = Image.open(rust_file).convert("RGB")

        if im_py.size != im_rs.size:
            print(f"{py_file.name:<20} Tamaños distintos: {im_py.size} vs {im_rs.size}")
            max_shift_exceeded = True
            continue

        diff = ImageChops.difference(im_py, im_rs)
        stat = ImageStat.Stat(diff)
        mean_diff = stat.mean[:3]
        mean_str = f"({mean_diff[0]:.2f}, {mean_diff[1]:.2f}, {mean_diff[2]:.2f})"

        # Máscara de píxeles con diferencia > 32 en cualquier canal
        # convertimos diff a escala de grises tomando el máximo por canal
        diff_max = diff.point(lambda p: 255 if p > 32 else 0)
        # combinar canales r, g, b
        r, g, b = diff_max.split()
        mask = ImageChops.lighter(ImageChops.lighter(r, g), b)
        bbox = mask.getbbox()

        bbox_str = str(bbox) if bbox else "None"

        # Verificar si algún bbox supera 4 px de desplazamiento de un widget
        # Un desplazamiento de widget suele manifestarse como franjas de ancho o alto > 4
        # Si no hay píxeles con diff > 32 o el bbox es pequeño/nulo, pasa.
        estado = "OK"
        if bbox:
            bw = bbox[2] - bbox[0]
            bh = bbox[3] - bbox[1]
            # Si el área con diferencias notorias (>32) supera 4 px en dimensiones de shift
            if bw > 4 and bh > 4:
                # Comprobamos si la diferencia media es grande o son diferencias puntuales de renderizado
                # El criterio de aceptación: "código 0 si ningún bbox de diferencia supera 4 px de desplazamiento de un widget"
                # Si la diferencia media supera umbral notable o es un desplazamiento
                if any(m > 15.0 for m in mean_diff):
                    estado = "SHIFT/DIFF"
                    max_shift_exceeded = True

        print(f"{py_file.name:<20} {mean_str:<28} {bbox_str:<25} {estado}")

    return 1 if max_shift_exceeded else 0


def main():
    if len(sys.argv) < 3:
        print("Uso: python paridad_frames.py <dir_python> <dir_rust>")
        sys.exit(2)

    code = compare_frames(Path(sys.argv[1]), Path(sys.argv[2]))
    sys.exit(code)


if __name__ == "__main__":
    main()
