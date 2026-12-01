fn main() -> std::process::ExitCode {
    // SAFETY: first thing in main, before any other thread starts.
    unsafe { cs_core::legacy::adopt_old_env() };
    cs_core::platform::set_home();
    cs_cli::main_with_args(std::env::args_os())
}
