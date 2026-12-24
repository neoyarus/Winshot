#![windows_subsystem = "windows"]
mod action;
mod capture;
mod commands;
mod diagnostics;
mod document;
mod editor;
mod encoder_crashes;
mod gallery;
mod history_queue;
mod host;
mod media;
mod ocr;
mod operations;
mod output;
mod palette;
mod platform;
mod preferences;
mod scroll;
mod selection;
mod selftest;
mod settings;
mod style;
fn main() {
    let args = std::env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    if let Some(result) = winshot_vision::device_timing_worker(&args) {
        if let Err(error) = result {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    let init = unsafe { windows_sys::Win32::System::Ole::OleInitialize(std::ptr::null_mut()) };
    let diagnostic = args.first().is_some_and(|s| s == "--selftest");
    let result = if diagnostic {
        selftest::run(&args[1..])
    } else {
        host::launch(args)
    };
    winshot_canvas::release_thread_resources();
    if init >= 0 {
        unsafe {
            windows_sys::Win32::System::Ole::OleUninitialize();
        }
    }
    if let Err(error) = result {
        if diagnostic {
            eprintln!("{error:#}");
        } else {
            diagnostics::error("Application startup or shutdown failed", &error);
            platform::error(&format!("{error:#}"));
        }
        std::process::exit(1);
    }
}
