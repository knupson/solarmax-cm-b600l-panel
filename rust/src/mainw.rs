// Binario sin consola (como `pythonw`): la tarea del logon, la bandeja y el editor no
// abren ventana negra. `adjuntar_consola` recupera la del padre si la hay.
#![windows_subsystem = "windows"]

fn main() {
    vmaxpanel::cli::adjuntar_consola();
    vmaxpanel::cli::correr_proceso();
}
