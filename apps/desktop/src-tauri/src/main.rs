// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    // `<app> pf ...` is the `pf` command-line tool (see resources/bin/pf), so the
    // app ships as one binary.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let mut args = std::env::args_os().skip(1).peekable();
        if args.peek().is_some_and(|a| a == "pf") {
            return pf_cli::main_with_args(args);
        }
    }
    pf_desktop_lib::run();
    std::process::ExitCode::SUCCESS
}
