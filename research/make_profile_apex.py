"""Genera vmaxpanel/profiles/apex.json y vmaxpanel/profiles/apex-es.json.

Embers fue el primer intento: funciona, pero los seis arcos para los núcleos
ocupan un tercio del panel para mostrar dos números cada uno, la GPU no dice
ni a qué reloj va ni cuánto consume ni dónde está el hotspot, la RAM es una
sola línea al pie y los discos muestran gigas libres sin barra.

Apex aprovecha los 1480 px verticales: todo apilado, barras horizontales a
todo el ancho (288 px útiles sobre 320), números grandes con unidad pegada y
cada componente con su bloque propio.

Estilo: industrial cálido (negro obsidiana, cobre/ocre y naranja brasa) —
inspirado en la estética de hardware gaming y en los instrumentos de cabina:
fondo en gradiente vertical cobre-obsidiana, tarjetas oscuras con borde de
cobre bruñido y filo superior naranja (#FF4D00), jerarquía por tamaño antes
que por color, y el color reservado para "qué tan caliente/cargado está".
"""
import json
from pathlib import Path

W, H = 320, 1480
M = 16                      # margen lateral
UW = W - 2 * M              # 288 px de ancho útil

# --- paleta ---
# Escala térmica en cuatro pasos: metal calentándose — blanco cálido en calma,
# ámbar/ocre cuando empieza a trabajar, naranja brasa cuando exige atención y
# rojo incandescente cuando urge.
FONDO_STOPS = [
    {"at": 0.0, "color": "#2E1D14"},
    {"at": 0.5, "color": "#22150E"},
    {"at": 1.0, "color": "#140C08"},
]
BANDA = "#150F0B"           # tarjeta sobre el fondo: obsidiana cálida
BORDE_BANDA = "#382316"     # marco de 1 px cobre viejo en cada tarjeta
PISTA = "#33190C"           # surco de barras: cobre oscuro
PISTA_TRAZA = "#26130A"     # fondo de gráficas de red
BORDE_TRAZA = "#4A2816"     # marco de 1 px de las gráficas de red
DIVISOR = "#2E1E15"         # línea interna entre subsecciones

TEXTO = "#F6EEE8"           # blanco cálido: lecturas en calma
GRIS = "#9A8578"            # etiquetas: arena/cobre apagado
APAGADO = "#7A6558"         # unidades secundarias y totales

ACENTO = "#FF4D00"          # naranja intenso: barras, filos y cabeceras
ACENTO_ALT = "#FFC400"      # ámbar/cobre: subida de red y escalón templado
ADVERTENCIA = "#FF4D00"     # naranja brasa: carga/temperatura alta
CRITICO = "#FF1E00"         # rojo brasa: umbral crítico

# Importante: color_for() evalúa las reglas en orden y devuelve la primera que
# coincide, por lo que los umbrales van de MAYOR a MENOR.
REGLAS_TEMP = [
    {"when": "> 85", "color": CRITICO},
    {"when": "> 75", "color": ADVERTENCIA},
    {"when": "> 62", "color": ACENTO_ALT},
]
REGLAS_HOTSPOT = [
    {"when": "> 95", "color": CRITICO},
    {"when": "> 85", "color": ADVERTENCIA},
    {"when": "> 72", "color": ACENTO_ALT},
]
REGLAS_CARGA = [
    {"when": "> 90", "color": CRITICO},
    {"when": "> 75", "color": ADVERTENCIA},
    {"when": "> 55", "color": ACENTO_ALT},
]
REGLAS_CAPACIDAD = [
    {"when": "> 92", "color": CRITICO},
    {"when": "> 85", "color": ADVERTENCIA},
    {"when": "> 75", "color": ACENTO_ALT},
]
REGLAS_DISCO_TEMP = [
    {"when": "> 65", "color": CRITICO},
    {"when": "> 55", "color": ADVERTENCIA},
    {"when": "> 48", "color": ACENTO_ALT},
]
REGLAS_MB_TEMP = [
    {"when": "> 75", "color": CRITICO},
    {"when": "> 65", "color": ADVERTENCIA},
    {"when": "> 55", "color": ACENTO_ALT},
]

# Franklin Gothic Medium Cond viene con Office; la cadena de fallbacks asegura
# que en máquinas sin Office caiga a Bahnschrift SemiCondensed / Arial Narrow.
FALLBACKS_COND = [
    "Bahnschrift SemiCondensed",
    "Bahnschrift Condensed",
    "Bahnschrift",
    "Arial Narrow",
    "Segoe UI",
    "Consolas",
]

FUENTES = {
    "hero":  {"family": "Franklin Gothic Medium Cond", "size": 74, "bold": False, "fallbacks": FALLBACKS_COND},
    "big":   {"family": "Franklin Gothic Medium Cond", "size": 60, "bold": False, "fallbacks": FALLBACKS_COND},
    "mid":   {"family": "Franklin Gothic Medium Cond", "size": 30, "bold": False, "fallbacks": FALLBACKS_COND},
    "num":   {"family": "Franklin Gothic Medium Cond", "size": 22, "bold": False, "fallbacks": FALLBACKS_COND},
    "stat":  {"family": "Franklin Gothic Medium Cond", "size": 19, "bold": False, "fallbacks": FALLBACKS_COND},
    "small": {"family": "Franklin Gothic Medium Cond", "size": 16, "bold": False, "fallbacks": FALLBACKS_COND},
    "tiny":  {"family": "Franklin Gothic Medium Cond", "size": 14, "bold": False, "fallbacks": FALLBACKS_COND},
}

TEXTOS = {
    "en": {
        "name": "Apex",
        "date": "DATE",
        "uptime": "UPTIME",
        "clock": "CLOCK",
        "power": "POWER",
        "vcore": "VCORE",
        "fan": "FAN",
        "cores_hdr": "PER-CORE LOAD & TEMP",
        "hotspot": "HOTSPOT",
        "mem_hdr": "MEMORY",
        "in_use": "IN USE",
        "installed_fmt": "/ {:.0f} GB INSTALLED",
        "storage_hdr": "STORAGE",
        "vol_c": "C: SYSTEM",
        "vol_d": "D: GAMES",
        "vol_e": "E: DATA",
        "free_fmt": "{:.0f} GB FREE",
        "drive_temps_hdr": "DRIVE TEMPERATURES",
        "net_hdr": "NETWORK",
        "session": "SESSION",
        "down": "DOWNLOAD",
        "up": "UPLOAD",
        "sys_hdr": "SYSTEM",
        "processes": "PROCESSES",
    },
    "es": {
        "name": "Apex (castellano)",
        "date": "FECHA",
        "uptime": "ENCENDIDA",
        "clock": "RELOJ",
        "power": "CONSUMO",
        "vcore": "VCORE",
        "fan": "VENT.",
        "cores_hdr": "CARGA Y TEMPERATURA POR NÚCLEO",
        "hotspot": "HOTSPOT",
        "mem_hdr": "MEMORIA",
        "in_use": "EN USO",
        "installed_fmt": "/ {:.0f} GB INSTALADOS",
        "storage_hdr": "ALMACENAMIENTO",
        "vol_c": "C: SISTEMA",
        "vol_d": "D: JUEGOS",
        "vol_e": "E: DATOS",
        "free_fmt": "{:.0f} GB LIBRES",
        "drive_temps_hdr": "TEMPERATURA DE DISCOS",
        "net_hdr": "RED",
        "session": "SESIÓN",
        "down": "BAJADA",
        "up": "SUBIDA",
        "sys_hdr": "SISTEMA",
        "processes": "PROCESOS",
    },
}


def build_profile(lang: str) -> dict:
    t = TEXTOS[lang]
    widgets: list[dict] = []

    def w(d: dict):
        widgets.append(d)

    def banda(id_base: str, y: int, h: int, titulo: str | None = None,
              sufijo_metric: str | None = None, sufijo_fmt: str = "{}"):
        """Tarjeta oscura con marco de cobre y filo naranja arriba."""
        w({"id": f"{id_base}-banda", "type": "rect",
           "x": 8, "y": y, "w": W - 16, "h": h,
           "fill": BANDA, "stroke": BORDE_BANDA, "stroke_width": 1})
        w({"id": f"{id_base}-filo", "type": "rect",
           "x": 8, "y": y, "w": W - 16, "h": 2, "fill": ACENTO})
        if titulo:
            w({"id": f"{id_base}-hdr", "type": "label",
               "x": M, "y": y + 8, "text": titulo,
               "font": "small", "color": ACENTO})
        if sufijo_metric:
            w({"id": f"{id_base}-sub", "type": "text",
               "x": W - M, "y": y + 10, "metric": sufijo_metric,
               "font": "tiny", "color": GRIS, "format": sufijo_fmt,
               "align": "right"})

    def par_dato(id_base: str, x: int, y: int, etiqueta: str, metric: str,
                 fmt: str, align: str = "left", reglas=None, humanize=None,
                 font: str = "stat"):
        """Etiqueta chica arriba + número abajo."""
        w({"id": f"{id_base}-lbl", "type": "label",
           "x": x, "y": y, "text": etiqueta,
           "font": "tiny", "color": GRIS, "align": align})
        d = {"id": id_base, "type": "text",
             "x": x, "y": y + 16, "metric": metric,
             "font": font, "color": TEXTO, "format": fmt, "align": align}
        if reglas:
            d["rules"] = reglas
        if humanize:
            d["humanize"] = humanize
        w(d)

    # =========================================================================
    # 1. RELOJ  (y = 14..126, h = 112)
    # Mitad interior útil: y = 16..126 (centro en Y + 57 = 71).
    # Tanto la hora (ink_y = [45..96], centro 70.5) como el bloque derecho de
    # fecha + uptime (ink_y = [30..108], centro 69.0) quedan centrados en el
    # mismo eje horizontal de la tarjeta.
    # =========================================================================
    Y = 14
    banda("reloj", Y, 112)
    w({"id": "hora", "type": "text",
       "x": M, "y": Y + 13, "metric": "clock.time",
       "font": "hero", "color": TEXTO, "format": "{}"})
    w({"id": "fecha-lbl", "type": "label",
       "x": W - M, "y": Y + 12, "text": t["date"],
       "font": "tiny", "color": GRIS, "align": "right"})
    w({"id": "fecha", "type": "text",
       "x": W - M, "y": Y + 27, "metric": "clock.date",
       "font": "num", "color": TEXTO, "format": "{}", "align": "right"})
    w({"id": "up-lbl", "type": "label",
       "x": W - M, "y": Y + 64, "text": t["uptime"],
       "font": "tiny", "color": GRIS, "align": "right"})
    w({"id": "uptime", "type": "text",
       "x": W - M, "y": Y + 79, "metric": "sys.uptime",
       "font": "small", "color": GRIS, "format": "{}",
       "humanize": "duration", "align": "right"})

    # Grilla universal de 4 columnas simétricas sobre los 288 px útiles
    # (4 celdas de 72 px: centros en x = 52, 124, 196, 268). Todas las filas de
    # 4 datos del panel (CPU, GPU y SISTEMA) usan exactamente estos 4 ejes con
    # align="center", de modo que cada etiqueta queda centrada sobre su valor y
    # las columnas mantienen alineación vertical entre tarjetas.
    COLS_4 = (52, 124, 196, 268)

    # =========================================================================
    # 2. CPU  (y = 134..510, h = 376)
    # =========================================================================
    Y = 134
    banda("cpu", Y, 376, "CPU", sufijo_metric="cpu.name_short")

    w({"id": "cpu-temp", "type": "text",
       "x": M, "y": Y + 28, "metric": "cpu.temp",
       "font": "big", "color": TEXTO, "format": "{:.0f}°C",
       "rules": REGLAS_TEMP})
    w({"id": "cpu-load", "type": "text",
       "x": W - M, "y": Y + 28, "metric": "cpu.load",
       "font": "big", "color": TEXTO, "format": "{:.0f}%", "align": "right",
       "rules": REGLAS_CARGA})

    w({"id": "cpu-barra", "type": "bar",
       "x": M, "y": Y + 92, "w": UW, "h": 8,
       "metric": "cpu.load", "fill": ACENTO, "track": PISTA})

    fila_y = Y + 108
    par_dato("cpu-clk", COLS_4[0], fila_y, t["clock"], "cpu.clock", "{:.0f}MHz",
             align="center")
    par_dato("cpu-pwr", COLS_4[1], fila_y, t["power"], "cpu.power", "{:.0f}W",
             align="center")
    par_dato("cpu-vc",  COLS_4[2], fila_y, t["vcore"], "cpu.vcore", "{:.2f}V",
             align="center")
    par_dato("cpu-fan", COLS_4[3], fila_y, t["fan"],   "cpu.fan",   "{:.0f}RPM",
             align="center")

    w({"id": "cpu-sep", "type": "rect",
       "x": M, "y": Y + 152, "w": UW, "h": 1, "fill": DIVISOR})
    w({"id": "cpu-nucleos-lbl", "type": "label",
       "x": M, "y": Y + 158, "text": t["cores_hdr"],
       "font": "tiny", "color": GRIS})

    # En cada fila de núcleo, x = (16, 109, 190, 304) deja exactamente 50 px de
    # aire entre las 4 columnas (C1 — 50 px — 37% — 50 px — 4090 MHz — 51 px — 45°C).
    cy0 = Y + 178
    paso = 32
    for i in range(1, 7):
        ry = cy0 + (i - 1) * paso
        w({"id": f"c{i}-lbl", "type": "label",
           "x": M, "y": ry, "text": f"C{i}",
           "font": "small", "color": GRIS})
        w({"id": f"c{i}-load", "type": "text",
           "x": 109, "y": ry, "metric": f"core.{i}.load",
           "font": "small", "color": TEXTO, "format": "{:.0f}%",
           "align": "right", "rules": REGLAS_CARGA})
        w({"id": f"c{i}-clk", "type": "text",
           "x": 190, "y": ry, "metric": f"core.{i}.clock",
           "font": "small", "color": APAGADO, "format": "{:.0f} MHz",
           "align": "center"})
        w({"id": f"c{i}-temp", "type": "text",
           "x": W - M, "y": ry, "metric": f"core.{i}.temp",
           "font": "small", "color": TEXTO, "format": "{:.0f}°C",
           "align": "right", "rules": REGLAS_TEMP})
        w({"id": f"c{i}-barra", "type": "bar",
           "x": M, "y": ry + 18, "w": UW, "h": 6,
           "metric": f"core.{i}.load", "fill": ACENTO, "track": PISTA})

    # =========================================================================
    # 3. GPU  (y = 518..720, h = 202)
    # =========================================================================
    Y = 518
    banda("gpu", Y, 202, "GPU", sufijo_metric="gpu.name")

    w({"id": "gpu-temp", "type": "text",
       "x": M, "y": Y + 28, "metric": "gpu.temp",
       "font": "big", "color": TEXTO, "format": "{:.0f}°C",
       "rules": REGLAS_TEMP})
    w({"id": "gpu-load", "type": "text",
       "x": W - M, "y": Y + 28, "metric": "gpu.load",
       "font": "big", "color": TEXTO, "format": "{:.0f}%", "align": "right",
       "rules": REGLAS_CARGA})

    w({"id": "gpu-barra", "type": "bar",
       "x": M, "y": Y + 92, "w": UW, "h": 8,
       "metric": "gpu.load", "fill": ACENTO, "track": PISTA})

    fila_y = Y + 108
    par_dato("gpu-hs",  COLS_4[0], fila_y, t["hotspot"], "gpu.hotspot", "{:.0f}°C",
             align="center", reglas=REGLAS_HOTSPOT)
    par_dato("gpu-clk", COLS_4[1], fila_y, t["clock"],   "gpu.clock",   "{:.0f}MHz",
             align="center")
    par_dato("gpu-pwr", COLS_4[2], fila_y, t["power"],   "gpu.power",   "{:.0f}W",
             align="center")
    par_dato("gpu-fan", COLS_4[3], fila_y, t["fan"],     "gpu.fan",     "{:.0f}RPM",
             align="center")

    # Fila de VRAM con el mismo criterio que las filas de volumen de disco:
    # etiqueta small a la izquierda (x=16), detalle tiny centrado en la barra
    # (x=154/158 -> centro visual exacto en x=160) y porcentaje small a la derecha.
    vy = Y + 156
    w({"id": "gpu-vram-lbl", "type": "label",
       "x": M, "y": vy, "text": "VRAM", "font": "small", "color": TEXTO})
    w({"id": "gpu-vram-used", "type": "text",
       "x": 154, "y": vy + 2, "metric": "gpu.vram_used",
       "font": "tiny", "color": GRIS, "format": "{:.1f} GB", "align": "right"})
    w({"id": "gpu-vram-tot", "type": "text",
       "x": 158, "y": vy + 2, "metric": "gpu.vram_total",
       "font": "tiny", "color": APAGADO, "format": "/ {:.0f} GB", "align": "left"})
    w({"id": "gpu-vram", "type": "text",
       "x": W - M, "y": vy, "metric": "gpu.vram",
       "font": "small", "color": TEXTO, "format": "{:.0f}%", "align": "right",
       "rules": REGLAS_CAPACIDAD})
    w({"id": "gpu-vram-barra", "type": "bar",
       "x": M, "y": vy + 22, "w": UW, "h": 8,
       "metric": "gpu.vram", "fill": ACENTO, "track": PISTA})

    # =========================================================================
    # 4. MEMORIA  (y = 728..848, h = 120)
    # El bloque derecho apila EN USO + 11.7 GB + / 32 GB INSTALADOS con aire
    # respecto al subtítulo de velocidad (6000 MT/s) y dejando la barra al pie.
    # =========================================================================
    Y = 728
    banda("mem", Y, 120, t["mem_hdr"], sufijo_metric="mem.speed",
          sufijo_fmt="{:.0f} MT/s")

    w({"id": "mem-load", "type": "text",
       "x": M, "y": Y + 30, "metric": "mem.load",
       "font": "big", "color": TEXTO, "format": "{:.0f}%",
       "rules": REGLAS_CAPACIDAD})
    w({"id": "mem-used-lbl", "type": "label",
       "x": W - M, "y": Y + 34, "text": t["in_use"],
       "font": "tiny", "color": GRIS, "align": "right"})
    w({"id": "mem-used", "type": "text",
       "x": W - M, "y": Y + 47, "metric": "mem.used",
       "font": "mid", "color": TEXTO, "format": "{:.1f} GB",
       "align": "right"})
    w({"id": "mem-total", "type": "text",
       "x": W - M, "y": Y + 76, "metric": "mem.total",
       "font": "tiny", "color": APAGADO, "format": t["installed_fmt"],
       "align": "right"})
    w({"id": "mem-barra", "type": "bar",
       "x": M, "y": Y + 96, "w": UW, "h": 8,
       "metric": "mem.load", "fill": ACENTO, "track": PISTA})

    # =========================================================================
    # 5. ALMACENAMIENTO  (y = 856..1108, h = 252)
    # =========================================================================
    Y = 856
    banda("dsk", Y, 252, t["storage_hdr"])

    vols = [("C", t["vol_c"]), ("D", t["vol_d"]), ("E", t["vol_e"])]
    vy0 = Y + 34
    vpaso = 46
    for idx, (letra, nombre) in enumerate(vols):
        vy = vy0 + idx * vpaso
        lid = letra.lower()
        w({"id": f"vol-{lid}-lbl", "type": "label",
           "x": M, "y": vy, "text": nombre,
           "font": "small", "color": TEXTO})
        w({"id": f"vol-{lid}-free", "type": "text",
           "x": W // 2, "y": vy + 2, "metric": f"vol.{letra}.free",
           "font": "tiny", "color": GRIS, "format": t["free_fmt"],
           "align": "center"})
        w({"id": f"vol-{lid}-pct", "type": "text",
           "x": W - M, "y": vy, "metric": f"vol.{letra}.load",
           "font": "small", "color": TEXTO, "format": "{:.0f}%",
           "align": "right", "rules": REGLAS_CAPACIDAD})
        w({"id": f"vol-{lid}-barra", "type": "bar",
           "x": M, "y": vy + 26, "w": UW, "h": 8,
           "metric": f"vol.{letra}.load", "fill": ACENTO, "track": PISTA})

    ty0 = Y + 172
    w({"id": "dsk-sep", "type": "rect",
       "x": M, "y": ty0, "w": UW, "h": 1, "fill": DIVISOR})
    w({"id": "dsk-t-lbl", "type": "label",
       "x": M, "y": ty0 + 6, "text": t["drive_temps_hdr"],
       "font": "tiny", "color": GRIS})

    # Grilla simétrica de 3 columnas en x = (52, 160, 268), todas con align="center":
    # - C: (52) y E: (268) comparten exactamente el mismo eje vertical que las
    #   columnas exteriores de CPU, GPU y SISTEMA (COLS_4[0]=52 y COLS_4[3]=268).
    # - D: (160) comparte el eje central del panel con los textos libres de disco
    #   y el uso/total de VRAM.
    for i, dx in enumerate((COLS_4[0], W // 2, COLS_4[3])):
        w({"id": f"dsk-{i}-nom", "type": "text",
           "x": dx, "y": ty0 + 26, "metric": f"disk.name.{i}",
           "font": "tiny", "color": GRIS, "format": "{}", "align": "center"})
        w({"id": f"dsk-{i}-temp", "type": "text",
           "x": dx, "y": ty0 + 42, "metric": f"disk.temp.{i}",
           "font": "num", "color": TEXTO, "format": "{:.0f}°C",
           "align": "center", "rules": REGLAS_DISCO_TEMP})

    # =========================================================================
    # 6. RED  (y = 1116..1374, h = 258)
    # Izquierda: etiqueta SESIÓN + acumulado (align="left").
    # Derecha: etiqueta BAJADA/SUBIDA + velocidad en vivo (align="right").
    # Ambas etiquetas superiores comparten la misma línea (y = Y+30 / Y+138) y
    # ambos valores comparten exactamente la misma línea base sobre cada gráfica.
    # =========================================================================
    Y = 1116
    banda("net", Y, 258, t["net_hdr"], sufijo_metric="net.name")

    w({"id": "net-d-tot-lbl", "type": "label",
       "x": M, "y": Y + 30, "text": t["session"],
       "font": "tiny", "color": GRIS})
    w({"id": "net-d-tot", "type": "text",
       "x": M, "y": Y + 52, "metric": "net.down_total",
       "font": "stat", "color": GRIS, "format": "{}",
       "humanize": "bytes"})
    w({"id": "net-d-lbl", "type": "label",
       "x": W - M, "y": Y + 30, "text": t["down"],
       "font": "tiny", "color": GRIS, "align": "right"})
    w({"id": "net-d", "type": "text",
       "x": W - M, "y": Y + 42, "metric": "net.down",
       "font": "mid", "color": TEXTO, "format": "{}",
       "humanize": "rate", "align": "right"})
    w({"id": "net-d-marco", "type": "rect",
       "x": M, "y": Y + 78, "w": UW, "h": 48,
       "fill": PISTA_TRAZA, "stroke": BORDE_TRAZA, "stroke_width": 1})
    w({"id": "net-d-traza", "type": "graph",
       "x": M + 2, "y": Y + 80, "w": UW - 4, "h": 44,
       "metric": "net.down", "color": ACENTO, "track": PISTA_TRAZA,
       "min": 0, "max": 10485760, "samples": 90})

    w({"id": "net-u-tot-lbl", "type": "label",
       "x": M, "y": Y + 138, "text": t["session"],
       "font": "tiny", "color": GRIS})
    w({"id": "net-u-tot", "type": "text",
       "x": M, "y": Y + 160, "metric": "net.up_total",
       "font": "stat", "color": GRIS, "format": "{}",
       "humanize": "bytes"})
    w({"id": "net-u-lbl", "type": "label",
       "x": W - M, "y": Y + 138, "text": t["up"],
       "font": "tiny", "color": GRIS, "align": "right"})
    w({"id": "net-u", "type": "text",
       "x": W - M, "y": Y + 150, "metric": "net.up",
       "font": "mid", "color": TEXTO, "format": "{}",
       "humanize": "rate", "align": "right"})
    w({"id": "net-u-marco", "type": "rect",
       "x": M, "y": Y + 186, "w": UW, "h": 48,
       "fill": PISTA_TRAZA, "stroke": BORDE_TRAZA, "stroke_width": 1})
    w({"id": "net-u-traza", "type": "graph",
       "x": M + 2, "y": Y + 188, "w": UW - 4, "h": 44,
       "metric": "net.up", "color": ACENTO_ALT, "track": PISTA_TRAZA,
       "min": 0, "max": 2097152, "samples": 90})

    # =========================================================================
    # 7. SISTEMA / PLACA MADRE  (y = 1382..1466, h = 84)
    # Usa exactamente la misma grilla COLS_4 = (52, 124, 196, 268) con align="center"
    # que las filas secundarias de CPU y GPU.
    # =========================================================================
    Y = 1382
    ALTO_MB = 84
    assert Y + ALTO_MB <= H - 14, f"se pasa de 1480: llega a {Y + ALTO_MB}"
    banda("mb", Y, ALTO_MB, t["sys_hdr"], sufijo_metric="mb.name")

    fy = Y + 36
    for col_idx, sensor_i in enumerate((4, 1, 3)):
        cx = COLS_4[col_idx]
        w({"id": f"mb-t{sensor_i}-lbl", "type": "text",
           "x": cx, "y": fy, "metric": f"mb.temp.name.{sensor_i}",
           "font": "tiny", "color": GRIS, "format": "{}", "align": "center"})
        w({"id": f"mb-t{sensor_i}", "type": "text",
           "x": cx, "y": fy + 16, "metric": f"mb.temp.{sensor_i}",
           "font": "stat", "color": TEXTO, "format": "{:.0f}°C",
           "align": "center", "rules": REGLAS_MB_TEMP})

    par_dato("mb-procs", COLS_4[3], fy, t["processes"], "sys.procs", "{:.0f}",
             align="center", font="stat")

    return {
        "version": 1,
        "name": t["name"],
        "designed_for": {"width": W, "height": H},
        "panel": {"rotate": 180, "brightness": 95, "fps": 1, "jpeg_quality": 90},
        "fonts": FUENTES,
        "background": {
            "type": "gradient",
            "angle": 90.0,
            "color": "#22150E",
            "stops": FONDO_STOPS,
        },
        "widgets": widgets,
    }


def main():
    perfiles_dir = Path(__file__).resolve().parent.parent / "vmaxpanel" / "profiles"
    salidas = [
        ("en", perfiles_dir / "apex.json"),
        ("es", perfiles_dir / "apex-es.json"),
    ]
    for lang, ruta in salidas:
        layout = build_profile(lang)
        ruta.write_text(
            json.dumps(layout, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
        print(f"escrito {ruta.name} con {len(layout['widgets'])} widgets")


if __name__ == "__main__":
    main()
