fn main() {
    // Gancho oculto para la paridad de métricas; el CLI completo lo absorbe después.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "--volcar-metricas") {
        let Some(destino) = args.next() else {
            eprintln!("--volcar-metricas necesita un archivo de salida");
            std::process::exit(2);
        };
        if let Err(e) = vmaxpanel::providers::volcar_metricas(destino.as_ref()) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    }
    std::process::exit(0);
}
