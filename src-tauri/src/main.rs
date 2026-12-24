// Prevents an additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The update helper is a copy of this program: it must run before anything
    // else (error reports, single instance, windows).
    #[cfg(windows)]
    if azu_update::run_helper_if_asked() {
        return;
    }
    kiri_lib::run()
}
