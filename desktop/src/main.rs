#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ui;

fn main() {
    basalt_desktop::host::Updates::startup();
    ui::run();
}
