#[cfg(windows)]
fn main() {
    use openmouse_chords::HookStatus;

    let cfg = openmouse_chords::get_config();
    let _guard = openmouse_chords::spawn();
    let status = openmouse_chords::hook_status();

    println!("=======================================================");
    println!(" OpenMouse Chords");
    println!(" - Hook status: {}", status_label(&status));
    println!(
        " - Chording: {}",
        if cfg.enabled { "ENABLED" } else { "DISABLED" }
    );
    println!(" - Middle + Right Click   -> {}", cfg.middle_right.label());
    println!(" - Middle + Button 4      -> {}", cfg.middle_btn4.label());
    println!(" - Middle + Button 5      -> {}", cfg.middle_btn5.label());
    println!(" - Middle + Left Click    -> {}", cfg.middle_left.label());
    println!(" - Wheel Scrolling        -> 100% Uninterrupted");
    println!(" Press Ctrl+C in this terminal to exit.");
    println!("=======================================================");

    if matches!(status, HookStatus::Failed(_) | HookStatus::AlreadyRunning) {
        std::process::exit(1);
    }
    std::thread::park();
}

#[cfg(windows)]
fn status_label(status: &openmouse_chords::HookStatus) -> String {
    use openmouse_chords::HookStatus;

    match status {
        HookStatus::NotStarted => "not started".to_string(),
        HookStatus::Active => "active".to_string(),
        HookStatus::AlreadyRunning => "already running in another OpenMouse instance".to_string(),
        HookStatus::Failed(error) => format!("failed: {error}"),
    }
}

#[cfg(not(windows))]
fn main() {
    println!("openmouse-chords only runs on Windows");
    std::process::exit(1);
}
