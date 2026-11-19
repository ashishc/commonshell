// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    // SAFETY: first thing in main, before any other thread starts.
    unsafe { cs_core::legacy::adopt_old_env() };
    // `<app> cs ...` is the `cs` command-line tool (see resources/bin/cs), so the
    // app ships as one binary.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let mut args = std::env::args_os().skip(1).peekable();
        if args.peek().is_some_and(|a| a == "cs") {
            return cs_cli::main_with_args(args);
        }
    }
    cs_desktop_lib::run();
    std::process::ExitCode::SUCCESS
}
