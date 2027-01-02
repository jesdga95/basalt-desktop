#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ui;

fn main() {
    basalt_desktop::host::Updates::startup();
    // One Basalt per data folder: a second start brings the open window forward and ends.
    let _instance;
    let raises = match basalt_desktop::host::profile().map(|dir| basalt_desktop::host::claim(&dir)) {
        Some(basalt_desktop::host::Claim::Mine { guard, raises }) => {
            _instance = guard;
            Some(raises)
        }
        Some(basalt_desktop::host::Claim::Taken) => return,
        Some(basalt_desktop::host::Claim::Stuck) => {
            eprintln!("Basalt is already open and did not answer.");
            ui::launch::still_open();
            std::process::exit(1);
        }
        Some(basalt_desktop::host::Claim::Unchecked(e)) => {
            eprintln!("Could not check whether Basalt is already open: {e}");
            None
        }
        None => None,
    };
    ui::launch::run(raises);
}
