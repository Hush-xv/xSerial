#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    #[cfg(feature = "motion-bench")]
    if std::env::args_os().any(|a| a == "--motion-bench")
        && !std::env::args_os().any(|a| a == "--virtual-pair")
    {
        std::process::exit(2);
    }
    xserial_lab::run();
}
