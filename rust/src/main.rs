// Subsistema GUI: la tarea del logon no abre consola. `cli::adjuntar_consola` recupera
// la del padre para que los flags de consola impriman.
#![windows_subsystem = "windows"]

fn main() {
    vmaxpanel::cli::adjuntar_consola();
    let code = vmaxpanel::cli::main(std::env::args_os().skip(1).collect());
    // process::exit no vacía el buffer de stdout.
    let _ = std::io::Write::flush(&mut std::io::stdout());
    std::process::exit(code);
}
