// Prevents an additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The update helper is a copy of this program: it must run before anything
    // else (error reports, single instance, windows).
    #[cfg(windows)]
    if azu_update::run_helper_if_asked() {
        return;
    }
    // The uninstaller runs this before deleting the program: undo this copy's
    // one-click registration, then exit. 1 tells the uninstaller it failed.
    #[cfg(windows)]
    if std::env::args_os().nth(1).is_some_and(|arg| arg == kiri_lib::UNINSTALL_ARG) {
        std::process::exit(i32::from(kiri_lib::azu_uninstall().is_err()));
    }
    kiri_lib::run()
}
