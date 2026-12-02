#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mistilteinn::{bar, chrome::Chrome};
use std::path::PathBuf;

fn main() {
    // `--user-data-dir=<folder>` points at another Chrome data folder, so that
    // the bar can be tried without touching the everyday one.
    let user_data = std::env::args()
        .skip(1)
        .find_map(|a| a.strip_prefix("--user-data-dir=").map(PathBuf::from));
    let Some(chrome) = Chrome::locate(user_data) else {
        bar::complain("Google Chrome が見つかりません。");
        return;
    };
    if let Err(e) = bar::run(chrome) {
        bar::complain(&format!("起動できませんでした: {e}"));
    }
}
