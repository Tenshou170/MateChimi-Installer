#![windows_subsystem = "windows"]

mod backend;
mod cli;
mod detect;
mod gui;
mod i18n;
mod source;
mod theme_setup;

fn main() {
    i18n::init_system_locale();

    match cli::run() {
        Ok(true) => return,
        Ok(false) => {}
        Err(err) => {
            show_fatal_error(&err);
            std::process::exit(1);
        }
    }

    if let Err(err) = gui::run() {
        show_fatal_error(&err.to_string());
        std::process::exit(1);
    }
}

#[cfg(target_os = "windows")]
fn show_fatal_error(msg: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::HSTRING;
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(msg),
            &HSTRING::from("MateChimi Installer"),
            MB_ICONERROR | MB_OK,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_fatal_error(msg: &str) {
    eprintln!("MateChimi Installer error: {msg}");
}
