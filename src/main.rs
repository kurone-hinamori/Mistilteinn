#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mistilteinn::{bar, chrome::Chrome, update};
use std::path::PathBuf;

fn main() {
    // `--user-data-dir=<folder>` points at another Chrome data folder, so that
    // the bar can be tried without touching the everyday one.
    let user_data = std::env::args()
        .skip(1)
        .find_map(|a| a.strip_prefix("--user-data-dir=").map(PathBuf::from))
        .or_else(|| std::env::var_os(update::ENV_USER_DATA).map(PathBuf::from));
    let Some(chrome) = Chrome::locate(user_data) else {
        bar::complain("Google Chrome が見つかりません。");
        return;
    };
    if bar::is_running(&chrome) {
        return;
    }
    // Before there is anything on the screen is the time to change versions.
    if update::install(chrome.own_folder(), false) {
        return;
    }
    update::watch();
    let resume = std::env::var_os(update::ENV_RESUME).is_some();
    if let Err(e) = bar::run(chrome, resume) {
        bar::complain(&format!("起動できませんでした: {e}"));
    }
}
