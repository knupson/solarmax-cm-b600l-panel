"""Compuerta de paridad entre los frames PNG de Python y los de Rust.

Uso: python paridad_frames.py <dir_python> <dir_rust> [--profile layout.json]
     python paridad_frames.py --selftest

En cada par de PNG busca la "tinta" (los bordes, así un fondo con gradiente no cuenta),
la separa en componentes conexas y compara las cajas de los dos lados:

- sin --profile, cada grupo de componentes que se tocan entre Python y Rust;
- con --profile, la caja de la tinta de cada widget del layout.

Salida: 0 si ningún borde de ninguna caja difiere más de 4 px; 1 si alguno difiere, falta
tinta de un lado o cambian los tamaños; 2 si un directorio no tiene PNG, un archivo no
tiene pareja o los argumentos no sirven.
"""
import argparse
import json
import re
import sys
import tempfile
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

TOLERANCIA = 4
# Contraste local (en niveles, sobre 3x3) a partir del cual un píxel es tinta: un gradiente
# de fondo queda muy por debajo y la pista de una barra, por encima.
CONTRASTE = 16
# Sin layout, radio con el que se unen letras vecinas en una sola componente.
UNION = 3
# Componentes con menos píxeles que esto son ruido de antialias.
MINIMO = 4
CON_CAJA = ("bar", "rect", "graph", "image", "arc")


def mascara_de_tinta(imagen: Image.Image) -> Image.Image:
    bordes = None
    for canal in imagen.convert("RGB").split():
        rango = ImageChops.difference(canal.filter(ImageFilter.MaxFilter(3)),
                                      canal.filter(ImageFilter.MinFilter(3)))
        bordes = rango if bordes is None else ImageChops.lighter(bordes, rango)
    return bordes.point(lambda p: 255 if p > CONTRASTE else 0)


def componentes(imagen: Image.Image, union: int):
    """[(caja, tramos)] con 8-conectividad; un tramo es (fila, x0, x1) con x1 excluido."""
    mascara = mascara_de_tinta(imagen)
    if union:
        mascara = mascara.filter(ImageFilter.MaxFilter(2 * union + 1))
    ancho, alto = mascara.size
    datos = mascara.tobytes()
    padre, tramos, previos = [], [], []

    for y in range(alto):
        actuales = []
        for m in re.finditer(rb"\xff+", datos[y * ancho:(y + 1) * ancho]):
            i = len(tramos)
            tramos.append((y, m.start(), m.end()))
            padre.append(i)
            for j in previos:
                if tramos[j][1] <= m.end() and m.start() <= tramos[j][2]:
                    padre[_raiz(padre, j)] = _raiz(padre, i)
            actuales.append(i)
        previos = actuales

    grupos = {}
    for i, tramo in enumerate(tramos):
        grupos.setdefault(_raiz(padre, i), []).append(tramo)
    return [(unir([(x0, y, x1, y + 1) for y, x0, x1 in g]), g)
            for g in grupos.values() if sum(x1 - x0 for _, x0, x1 in g) >= MINIMO]


def _raiz(padre, i):
    while padre[i] != i:
        padre[i] = padre[padre[i]]
        i = padre[i]
    return i


def unir(cajas):
    if not cajas:
        return None
    x0, y0, x1, y1 = zip(*cajas)
    return (min(x0), min(y0), max(x1), max(y1))


def difieren(a, b) -> bool:
    if a is None or b is None:
        return a is not b
    return any(abs(p - q) > TOLERANCIA for p, q in zip(a, b))


def por_solapamiento(py, rs):
    """Agrupa las componentes que comparten píxeles entre los dos lados. Así una palabra que
    de un lado quedó partida en dos no cuenta como diferencia, y algo corrido o ausente sí.
    """
    total = [("py", c) for c in py] + [("rs", c) for c in rs]
    padre = list(range(len(total)))
    filas = {}
    for i, (lado, (_, tramos)) in enumerate(total):
        for y, x0, x1 in tramos:
            if lado == "py":
                filas.setdefault(y, []).append((x0, x1, i))
                continue
            for a0, a1, j in filas.get(y, ()):
                if a0 < x1 and x0 < a1:
                    padre[_raiz(padre, j)] = _raiz(padre, i)

    grupos = {}
    for i, (lado, (caja, _)) in enumerate(total):
        grupos.setdefault(_raiz(padre, i), {"py": [], "rs": []})[lado].append(caja)
    for g in grupos.values():
        a, b = unir(g["py"]), unir(g["rs"])
        yield f"componente en {(a or b)[:2]}", a, b


def cajas_del_layout(layout: dict, tamano):
    """[(id, tipo, align, caja nominal)] en píxeles de la imagen."""
    diseno = layout.get("designed_for") or {"width": tamano[0], "height": tamano[1]}
    escala = min(tamano[0] / diseno["width"], tamano[1] / diseno["height"])
    fuentes = layout.get("fonts", {})
    cajas = []
    for n, w in enumerate(layout.get("widgets", [])):
        tipo = w.get("type")
        x, y = w.get("x", 0), w.get("y", 0)
        align = w.get("align", "left")
        if tipo == "arc":
            r = w.get("r", 0)
            caja = (x - r, y - r, x + r, y + r)
        elif tipo in CON_CAJA:
            caja = (x, y, x + w.get("w", 0), y + w.get("h", 0))
        else:
            alto = fuentes.get(w.get("font"), {}).get("size", 20) * 1.35
            izquierda, derecha = {"right": (0, x), "center": (0, diseno["width"])}.get(
                align, (x, diseno["width"]))
            caja = (izquierda, y, derecha, y + alto)
        cajas.append((w.get("id", f"widget {n}"), tipo, align,
                      tuple(v * escala for v in caja)))
    return cajas


def widget_de(caja, cajas) -> str:
    """A qué widget pertenece una componente: a la figura que la contiene; si no, al texto
    cuyo anclaje queda más cerca; si no, a la caja más próxima."""
    cx, cy = (caja[0] + caja[2]) / 2, (caja[1] + caja[3]) / 2
    margen = TOLERANCIA + 8
    figuras = [c for c in cajas if c[1] in CON_CAJA
               and caja[0] >= c[3][0] - margen and caja[1] >= c[3][1] - margen
               and caja[2] <= c[3][2] + margen and caja[3] <= c[3][3] + margen]
    if figuras:
        return min(figuras, key=lambda c: sum(abs(p - q) for p, q in zip(caja, c[3])))[0]

    def distancia_al_anclaje(c):
        x0, y0, x1, y1 = c[3]
        if c[2] == "right":
            dx = abs(caja[2] - x1)
        elif c[2] == "center":
            dx = abs(cx - (x0 + x1) / 2)
        else:
            dx = abs(caja[0] - x0)
        return dx + abs(cy - (y0 + y1) / 2)

    textos = [c for c in cajas if c[1] not in CON_CAJA
              and c[3][0] - margen <= cx <= c[3][2] + margen and c[3][1] <= cy <= c[3][3]]
    if textos:
        return min(textos, key=distancia_al_anclaje)[0]

    def separacion(c):
        x0, y0, x1, y1 = c[3]
        return max(x0 - cx, 0, cx - x1) + max(y0 - cy, 0, cy - y1)

    return min(cajas, key=separacion)[0] if cajas else "?"


def por_widget(py, rs, cajas):
    lados = {}
    for lado, comps in (("py", py), ("rs", rs)):
        for caja, _ in comps:
            lados.setdefault(widget_de(caja, cajas), {"py": [], "rs": []})[lado].append(caja)
    for nombre, g in lados.items():
        yield f"widget {nombre}", unir(g["py"]), unir(g["rs"])


def comparar_par(py_file: Path, rs_file: Path, layout) -> list[str]:
    with Image.open(py_file) as a, Image.open(rs_file) as b:
        if a.size != b.size:
            return [f"tamaños distintos: {a.size} vs {b.size}"]
        union = 0 if layout else UNION
        py, rs = componentes(a, union), componentes(b, union)
        pares = (por_widget(py, rs, cajas_del_layout(layout, a.size)) if layout
                 else por_solapamiento(py, rs))
        return [f"{nombre}: python={p} rust={r}" for nombre, p, r in pares if difieren(p, r)]


def compare_frames(dir_python: Path, dir_rust: Path, profile: Path | None = None) -> int:
    for d in (dir_python, dir_rust):
        if not d.is_dir():
            print(f"Error: no es un directorio: {d}", file=sys.stderr)
            return 2
    py, rs = ({p.name for p in d.glob("*.png")} for d in (dir_python, dir_rust))
    if not py or not rs:
        print(f"Error: sin PNG en {dir_python if not py else dir_rust}", file=sys.stderr)
        return 2
    if py != rs:
        for nombre in sorted(py ^ rs):
            print(f"Error: {nombre} no tiene pareja en "
                  f"{dir_rust if nombre in py else dir_python}", file=sys.stderr)
        return 2
    try:
        layout = json.loads(profile.read_text(encoding="utf-8-sig")) if profile else None
    except (OSError, ValueError) as e:
        print(f"Error: no se pudo leer el layout {profile}: {e}", file=sys.stderr)
        return 2

    codigo = 0
    for nombre in sorted(py):
        fallas = comparar_par(dir_python / nombre, dir_rust / nombre, layout)
        print(f"{nombre}: {'DIFIERE' if fallas else 'OK'}")
        for falla in fallas:
            print(f"    {falla}")
        codigo = max(codigo, 1 if fallas else 0)
    return codigo


def _frame(corrimiento: int) -> Image.Image:
    """Gradiente, una barra quieta y un bloque de "texto" que se puede correr."""
    im = Image.new("RGB", (320, 200))
    g = ImageDraw.Draw(im)
    for y in range(200):
        g.line([(0, y), (319, y)], fill=(10 + y // 10, 15 + y // 10, 25 + y // 8))
    g.rectangle([24, 120, 296, 136], fill=(57, 135, 229))
    for x in (40, 58, 76):
        g.rectangle([x + corrimiento, 40, x + 12 + corrimiento, 62], fill=(255, 255, 255))
    return im


def selftest() -> int:
    layout = {"designed_for": {"width": 320, "height": 200}, "fonts": {"f": {"size": 24}},
              "widgets": [
                  {"id": "texto", "type": "text", "x": 40, "y": 36, "font": "f"},
                  {"id": "barra", "type": "bar", "x": 24, "y": 120, "w": 272, "h": 16}]}
    fallas = 0
    with tempfile.TemporaryDirectory() as tmp:
        raiz = Path(tmp)
        perfil = raiz / "layout.json"
        perfil.write_text(json.dumps(layout), encoding="utf-8")
        for nombre, corrimientos in {"base": [0], "igual": [0], "cerca": [3], "lejos": [10],
                                     "vacio": [], "sobra": [0, 0]}.items():
            (raiz / nombre).mkdir()
            for i, corrimiento in enumerate(corrimientos):
                _frame(corrimiento).save(raiz / nombre / f"{i}.png")
        casos = [("idénticas", "igual", 0), ("corridas 3 px", "cerca", 0),
                 ("corridas 10 px", "lejos", 1), ("directorio sin PNG", "vacio", 2),
                 ("archivo sin pareja", "sobra", 2)]
        for modo, p in (("componentes", None), ("widgets", perfil)):
            for caso, otro, esperado in casos:
                with redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                    obtenido = compare_frames(raiz / "base", raiz / otro, p)
                bien = obtenido == esperado
                fallas += not bien
                print(f"{'ok   ' if bien else 'FALLA'} [{modo}] {caso}: "
                      f"salida {obtenido}, esperada {esperado}")
    print("selftest OK" if not fallas else f"selftest: {fallas} fallas")
    return 1 if fallas else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("dir_python", type=Path, nargs="?")
    ap.add_argument("dir_rust", type=Path, nargs="?")
    ap.add_argument("--profile", type=Path, help="layout JSON para comparar por widget")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()
    if args.selftest:
        sys.exit(selftest())
    if args.dir_python is None or args.dir_rust is None:
        ap.error("faltan los dos directorios")
    sys.exit(compare_frames(args.dir_python, args.dir_rust, args.profile))


if __name__ == "__main__":
    main()
