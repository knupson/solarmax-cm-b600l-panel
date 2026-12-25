//! Formateo de valores para widgets de texto: plantillas, humanizadores y reglas de color.
//! Port de `vmaxpanel/render/text_format.py`.

use crate::layout::model::TextWidget;
use crate::metrics::Value;

pub const DASH: &str = "--";

/// Extrae un número utilizable para reglas o humanizadores.
/// Rechaza valores no numéricos, NaN e infinito para evitar lecturas espurias.
pub fn _num(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Num(n)) if n.is_finite() => Some(*n),
        _ => None,
    }
}

/// 1258291 -> "1.2 MB/s": formato legible por humanos para tasas por segundo.
pub fn human_rate(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{:.1} MB/s", bps / 1_048_576.0)
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

/// 3221225472 -> "3.0 GiB": unidades binarias de almacenamiento.
pub fn human_bytes(b: f64) -> String {
    for (unit, div) in [("GiB", 1_073_741_824.0), ("MiB", 1_048_576.0), ("KiB", 1024.0)] {
        if b >= div {
            return format!("{:.1} {unit}", b / div);
        }
    }
    format!("{:.0} B", b)
}

/// 33098 -> "9h 11m": duración en tiempo legible con a lo sumo las dos unidades más significativas.
pub fn human_duration(segundos: f64) -> String {
    let s = (segundos.max(0.0)) as u64;
    let d = s / 86400;
    let resto = s % 86400;
    let h = resto / 3600;
    let resto = resto % 3600;
    let m = resto / 60;
    let seg = resto % 60;

    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {seg}s")
    } else {
        format!("{seg}s")
    }
}

/// Aplica el humanizador si corresponde, o la plantilla `w.format`.
pub fn format_value(w: &TextWidget, value: Option<&Value>) -> String {
    let humanizar: fn(f64) -> String = match w.humanize.as_str() {
        "rate" => human_rate,
        "bytes" => human_bytes,
        "duration" => human_duration,
        _ => {
            return value
                .and_then(|v| try_format(&w.format, &tipo_python(&w.metric, v)))
                .unwrap_or_else(|| _dashed(&w.format));
        }
    };
    _num(value).map_or_else(|| DASH.to_string(), humanizar)
}

/// Reemplaza el campo `{...}` de la plantilla con DASH conservando prefijo y sufijo.
pub fn _dashed(fmt: &str) -> String {
    render(fmt, |_, _| Some(DASH.to_string())).unwrap_or_else(|| DASH.to_string())
}

/// El valor tal como lo ve `str.format` en Python.
enum Dato<'a> {
    Int(f64),
    Float(f64),
    Texto(&'a str),
}

/// `Value::Num` no dice si el número era int o float, y "{}" o "{:d}" dan distinto. Lo
/// decide el origen: psutil y WMI entregan float; el resto llega por el JSON del sidecar,
/// donde PowerShell 5.1 escribe 45.0 como `45` y Python lo lee como int.
fn tipo_python<'a>(metric: &str, value: &'a Value) -> Dato<'a> {
    match value {
        Value::Text(s) => Dato::Texto(s),
        Value::Num(n) => {
            let de_psutil_o_wmi = matches!(
                metric,
                "cpu.load" | "cpu.clock" | "mem.load" | "mem.used" | "mem.total"
            ) || ["net.", "sys.", "vol."]
                .iter()
                .any(|p| metric.starts_with(p));
            if !de_psutil_o_wmi && n.is_finite() && n.fract() == 0.0 {
                Dato::Int(*n)
            } else {
                Dato::Float(*n)
            }
        }
    }
}

fn try_format(fmt: &str, dato: &Dato) -> Option<String> {
    render(fmt, |conversion, spec| formatear(dato, conversion, spec))
}

/// Recorre la plantilla como `str.format(valor)`: `{{`/`}}` son literales y cada campo
/// ("" o "0", con `!s`/`!r`/`!a` y `:spec` opcionales) se resuelve con `campo`. `None`
/// equivale a la excepción de Python (llave suelta, campo inexistente, anidado).
fn render(
    fmt: &str,
    mut campo: impl FnMut(Option<char>, &str) -> Option<String>,
) -> Option<String> {
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    let (mut automaticos, mut explicitos) = (0, false);
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' if chars.peek() == Some(&c) => {
                chars.next();
                out.push(c);
            }
            '}' => return None,
            '{' => {
                let mut interior = String::new();
                loop {
                    match chars.next()? {
                        '}' => break,
                        '{' => return None,
                        x => interior.push(x),
                    }
                }
                let corte = interior.find(['!', ':']).unwrap_or(interior.len());
                let (nombre, mut resto) = interior.split_at(corte);
                match nombre {
                    "" if automaticos == 0 && !explicitos => automaticos = 1,
                    "0" if automaticos == 0 => explicitos = true,
                    _ => return None,
                }
                let mut conversion = None;
                if let Some(tras) = resto.strip_prefix('!') {
                    let mut it = tras.chars();
                    conversion = Some(it.next().filter(|c| "sra".contains(*c))?);
                    resto = it.as_str();
                }
                let spec = match resto.strip_prefix(':') {
                    Some(spec) => spec,
                    None if resto.is_empty() => "",
                    None => return None,
                };
                out.push_str(&campo(conversion, spec)?);
            }
            x => out.push(x),
        }
    }
    Some(out)
}

/// Format spec de Python: `[[relleno]alineación][signo][z][#][0][ancho][,|_][.prec][tipo]`.
struct Spec {
    relleno: char,
    alineacion: Option<char>,
    signo: Option<char>,
    z: bool,
    alt: bool,
    ancho: usize,
    grupo: Option<char>,
    precision: Option<usize>,
    tipo: Option<char>,
}

/// Tope de ancho y precisión: un perfil ajeno no puede pedir gigabytes de relleno.
const MAX_ANCHO: usize = 4096;

fn parse_spec(spec: &str, es_texto: bool) -> Option<Spec> {
    let c: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let es_alineacion = |c: Option<&char>| c.is_some_and(|c| "<>=^".contains(*c));
    let (mut relleno, mut alineacion) = (None, None);
    if es_alineacion(c.get(1)) {
        (relleno, alineacion, i) = (Some(c[0]), Some(c[1]), 2);
    } else if es_alineacion(c.first()) {
        (alineacion, i) = (Some(c[0]), 1);
    }
    let mut comer = |opciones: &str| {
        let hallado = c.get(i).copied().filter(|x| opciones.contains(*x));
        i += usize::from(hallado.is_some());
        hallado
    };
    let signo = comer("+- ");
    let z = comer("z").is_some();
    let alt = comer("#").is_some();
    if relleno.is_none() && comer("0").is_some() {
        relleno = Some('0');
        if alineacion.is_none() && !es_texto {
            alineacion = Some('=');
        }
    }
    let numero = |i: &mut usize| -> Option<Option<usize>> {
        let desde = *i;
        while c.get(*i).is_some_and(char::is_ascii_digit) {
            *i += 1;
        }
        if desde == *i {
            return Some(None);
        }
        let n: usize = c[desde..*i].iter().collect::<String>().parse().ok()?;
        (n <= MAX_ANCHO).then_some(Some(n))
    };
    let ancho = numero(&mut i)?.unwrap_or(0);
    let grupo = c.get(i).copied().filter(|x| ",_".contains(*x));
    i += usize::from(grupo.is_some());
    let mut precision = None;
    if c.get(i) == Some(&'.') {
        i += 1;
        precision = Some(numero(&mut i)??);
    }
    let tipo = c.get(i).copied();
    i += usize::from(tipo.is_some());
    (i == c.len()).then_some(Spec {
        relleno: relleno.unwrap_or(' '),
        alineacion,
        signo,
        z,
        alt,
        ancho,
        grupo,
        precision,
        tipo,
    })
}

fn formatear(dato: &Dato, conversion: Option<char>, spec: &str) -> Option<String> {
    if let Some(conv) = conversion {
        let texto = match (dato, conv) {
            (Dato::Texto(s), 's') => (*s).to_string(),
            (Dato::Texto(s), 'r') => repr(s, false),
            (Dato::Texto(s), _) => repr(s, true),
            (Dato::Int(n), _) => int_str(*n),
            (Dato::Float(x), _) => float_str(*x),
        };
        return formatear_texto(&texto, spec);
    }
    match dato {
        Dato::Texto(s) => formatear_texto(s, spec),
        Dato::Int(n) if spec.is_empty() => Some(int_str(*n)),
        Dato::Float(x) if spec.is_empty() => Some(float_str(*x)),
        Dato::Int(n) => formatear_int(*n, &parse_spec(spec, false)?),
        Dato::Float(x) => formatear_float(*x, &parse_spec(spec, false)?),
    }
}

/// `str(int)`.
fn int_str(n: f64) -> String {
    // `+ 0.0` convierte -0.0 en 0.0: un int no tiene cero negativo.
    format!("{:.0}", n + 0.0)
}

/// `str(float)`: los dígitos más cortos, con exponente fuera de [1e-4, 1e16).
fn float_str(x: f64) -> String {
    if !x.is_finite() {
        return no_finito(x, false);
    }
    let corto = format!("{x:e}");
    let (mantisa, exp) = corto.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    if !(-4..16).contains(&exp) {
        return format!("{mantisa}e{exp:+03}");
    }
    let mut fijo = format!("{x}");
    if !fijo.contains('.') {
        fijo.push_str(".0");
    }
    fijo
}

fn no_finito(x: f64, mayusculas: bool) -> String {
    let s = if x.is_nan() {
        "nan"
    } else if x > 0.0 {
        "inf"
    } else {
        "-inf"
    };
    if mayusculas {
        s.to_uppercase()
    } else {
        s.to_string()
    }
}

/// `repr(str)` (o `ascii(str)` si `solo_ascii`).
fn repr(s: &str, solo_ascii: bool) -> String {
    let comilla = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(comilla);
    for c in s.chars() {
        let u = c as u32;
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c == comilla => {
                out.push('\\');
                out.push(c);
            }
            // Controles y espacios raros; alcanza para los nombres de hardware.
            _ if c.is_control() || (c.is_whitespace() && c != ' ') || (solo_ascii && u > 126) => {
                if u <= 0xff {
                    out.push_str(&format!("\\x{u:02x}"));
                } else if u <= 0xffff {
                    out.push_str(&format!("\\u{u:04x}"));
                } else {
                    out.push_str(&format!("\\U{u:08x}"));
                }
            }
            _ => out.push(c),
        }
    }
    out.push(comilla);
    out
}

fn formatear_texto(s: &str, spec: &str) -> Option<String> {
    let f = parse_spec(spec, true)?;
    if !matches!(f.tipo, None | Some('s'))
        || f.signo.is_some()
        || f.z
        || f.alt
        || f.grupo.is_some()
        || f.alineacion == Some('=')
    {
        return None;
    }
    let cuerpo: String = s.chars().take(f.precision.unwrap_or(usize::MAX)).collect();
    Some(alinear("", &cuerpo, &f, '<'))
}

fn alinear(prefijo: &str, cuerpo: &str, f: &Spec, por_defecto: char) -> String {
    let largo = prefijo.chars().count() + cuerpo.chars().count();
    let falta = f.ancho.saturating_sub(largo);
    let r = |n: usize| std::iter::repeat_n(f.relleno, n).collect::<String>();
    match f.alineacion.unwrap_or(por_defecto) {
        '<' => format!("{prefijo}{cuerpo}{}", r(falta)),
        '^' => format!("{}{prefijo}{cuerpo}{}", r(falta / 2), r(falta - falta / 2)),
        '=' => format!("{prefijo}{}{cuerpo}", r(falta)),
        _ => format!("{}{prefijo}{cuerpo}", r(falta)),
    }
}

/// Une signo, parte entera (agrupada de a `cada`) y cola, y aplica ancho y alineación.
fn componer(negativo: bool, base: &str, entero: &str, cola: &str, cada: usize, f: &Spec) -> String {
    let signo = match (negativo, f.signo) {
        (true, _) => "-",
        (false, Some('+')) => "+",
        (false, Some(' ')) => " ",
        _ => "",
    };
    let prefijo = format!("{signo}{base}");
    let mut entero = entero.to_string();
    if let Some(sep) = f.grupo
        && !entero.is_empty()
    {
        // Con relleno de ceros, Python agrupa también los ceros: "00,001,234".
        if f.relleno == '0' && f.alineacion == Some('=') {
            let minimo = f.ancho.saturating_sub(prefijo.len() + cola.len());
            let mut digitos = entero.len();
            while digitos + (digitos - 1) / cada < minimo {
                digitos += 1;
            }
            entero = format!("{entero:0>digitos$}");
        }
        let n = entero.len();
        let mut agrupado = String::new();
        for (i, c) in entero.chars().enumerate() {
            if i > 0 && (n - i).is_multiple_of(cada) {
                agrupado.push(sep);
            }
            agrupado.push(c);
        }
        entero = agrupado;
    }
    alinear(&prefijo, &format!("{entero}{cola}"), f, '>')
}

fn formatear_int(n: f64, f: &Spec) -> Option<String> {
    let tipo = f.tipo.unwrap_or('d');
    if "eEfFgG%".contains(tipo) {
        return formatear_float(n + 0.0, f);
    }
    if f.precision.is_some() || f.z {
        return None;
    }
    let negativo = n < 0.0;
    let abs = n.abs();
    // Más allá de u128 sólo se puede escribir en decimal.
    let en_base = || (abs <= u128::MAX as f64).then_some(abs as u128);
    let (base, digitos, cada) = match tipo {
        'd' | 'n' => ("", format!("{abs:.0}"), 3),
        'b' => ("0b", format!("{:b}", en_base()?), 4),
        'o' => ("0o", format!("{:o}", en_base()?), 4),
        'x' => ("0x", format!("{:x}", en_base()?), 4),
        'X' => ("0X", format!("{:X}", en_base()?), 4),
        'c' => {
            if f.signo.is_some() || f.alt || f.grupo.is_some() || negativo {
                return None;
            }
            let c = char::from_u32(u32::try_from(en_base()?).ok()?)?;
            return Some(alinear("", &c.to_string(), f, '>'));
        }
        _ => return None,
    };
    let grupo_invalido = match f.grupo {
        Some(',') => tipo != 'd',
        Some(_) => tipo == 'n',
        None => false,
    };
    if grupo_invalido {
        return None;
    }
    let base = if f.alt { base } else { "" };
    Some(componer(negativo, base, &digitos, "", cada, f))
}

/// `%.{p}e` sobre un valor no negativo: (mantisa, exponente).
fn cientifica(abs: f64, p: usize) -> (String, i32) {
    let s = format!("{abs:.p$e}");
    let (mantisa, exp) = s.split_once('e').unwrap();
    (mantisa.to_string(), exp.parse().unwrap())
}

/// Quita los ceros finales de la parte decimal (formato "g").
fn sin_ceros(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s.to_string()
    }
}

/// Tipo "g", y también el tipo vacío con precisión (`punto`: siempre deja un decimal y
/// pasa a exponente un orden antes).
fn general(abs: f64, precision: usize, alt: bool, punto: bool) -> String {
    let p = precision.max(1);
    let (mantisa, exp) = cientifica(abs, p - 1);
    let tope = p as i32 - i32::from(punto);
    let recortar = |s: String| match alt {
        false => sin_ceros(&s),
        true if s.contains('.') => s,
        true => s + ".",
    };
    if (-4..tope).contains(&exp) {
        let decimales = (p as i32 - 1 - exp) as usize;
        let mut s = recortar(format!("{abs:.decimales$}"));
        if punto && !s.contains('.') {
            s.push_str(".0");
        }
        s
    } else {
        format!("{}e{exp:+03}", recortar(mantisa))
    }
}

fn formatear_float(x: f64, f: &Spec) -> Option<String> {
    if f.tipo.is_some_and(|t| !"eEfFgGn%".contains(t))
        || (f.tipo == Some('n') && f.grupo.is_some())
        || f.precision.is_some_and(|p| p > 1000)
    {
        return None;
    }
    let mayusculas = matches!(f.tipo, Some('E' | 'F' | 'G'));
    let porciento = f.tipo == Some('%');
    let x = if porciento { x * 100.0 } else { x };
    let mut negativo = x.is_sign_negative() && !x.is_nan();
    let abs = x.abs();

    let mut cuerpo = if !abs.is_finite() {
        no_finito(abs, mayusculas)
    } else {
        match f.tipo {
            Some('f' | 'F' | '%') => {
                let p = f.precision.unwrap_or(6);
                let punto = if f.alt && p == 0 { "." } else { "" };
                format!("{abs:.p$}{punto}")
            }
            Some('e' | 'E') => {
                let p = f.precision.unwrap_or(6);
                let (mantisa, exp) = cientifica(abs, p);
                let punto = if f.alt && p == 0 { "." } else { "" };
                format!("{mantisa}{punto}e{exp:+03}")
            }
            Some(_) => general(abs, f.precision.unwrap_or(6), f.alt, false),
            None => match f.precision {
                Some(p) => general(abs, p, f.alt, true),
                None => float_str(abs),
            },
        }
    };
    if mayusculas {
        cuerpo = cuerpo.to_uppercase();
    }
    if porciento {
        cuerpo.push('%');
    }
    // "z": un cero redondeado no lleva signo.
    if f.z && abs.is_finite() {
        let mantisa = cuerpo.split(['e', 'E']).next().unwrap_or("");
        if !mantisa.chars().any(|c| ('1'..='9').contains(&c)) {
            negativo = false;
        }
    }
    let corte = cuerpo
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(cuerpo.len());
    let (entero, cola) = cuerpo.split_at(corte);
    Some(componer(negativo, "", entero, cola, 3, f))
}

/// Determina el color para el widget según las reglas configuradas y el valor medido.
pub fn color_for<'a>(w: &'a TextWidget, value: Option<&Value>) -> &'a str {
    if let Some(v) = _num(value) {
        for rule in &w.rules {
            if rule.matches(v) {
                return &rule.color;
            }
        }
    }
    &w.color
}
