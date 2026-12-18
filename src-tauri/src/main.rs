// Boetos es una app gráfica también en debug: Explorer no debe abrir una consola.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() -> tauri::Result<()> {
    boetos::run()
}
