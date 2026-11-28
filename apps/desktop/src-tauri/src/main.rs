// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    // SAFETY: first thing in main, before any other thread starts.
    unsafe { cs_core::legacy::adopt_old_env() };
    cs_core::platform::set_home();
    // `<app> cs ...` is the `cs` command-line tool (see resources/bin/cs), so the
    // app ships as one binary.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let mut args = std::env::args_os().skip(1).peekable();
        if args.peek().is_some_and(|a| a == "cs") {
            return cs_cli::main_with_args(args);
        }
        // On Windows `cs` is `bin\cs.exe`, a hard link to this program (see
        // `microbrowser::cs_command`): run as the command-line tool under that name.
        let named_cs = std::env::current_exe()
            .ok()
            .and_then(|e| e.file_stem().map(|s| s.eq_ignore_ascii_case("cs")))
            .unwrap_or(false);
        if named_cs {
            return cs_cli::main_with_args(std::env::args_os());
        }
    }
    cs_desktop_lib::run();
    std::process::ExitCode::SUCCESS
}
