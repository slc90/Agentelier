#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(all(not(debug_assertions), feature = "dev"))]
compile_error!("Agentelier's dev feature requires a development build");

fn main() -> std::process::ExitCode {
    agentelier_ui_bootstrap::run()
}
