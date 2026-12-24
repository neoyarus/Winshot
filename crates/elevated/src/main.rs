#![windows_subsystem = "windows"]
fn main() -> std::process::ExitCode {
    match winshot_elevated::helper_main() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
