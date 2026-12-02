//! The accounts Chrome knows about, read from its `Local State` file.

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    /// Folder name, which is also what `--profile-directory` takes.
    pub dir: String,
    pub name: String,
    /// 0xRRGGBB, for when there is no picture.
    pub color: u32,
    pub picture: Option<PathBuf>,
    /// The taskbar identity Chrome gives this account's browser windows.
    pub app_id: String,
}

const FALLBACK_COLOR: u32 = 0x5f6368;
/// Folders made from here have a name of their own. Chrome numbers "Profile N"
/// by a count that it does not raise for folders named on its command line, so
/// it would one day hand out a number of that kind again.
const OWN_PREFIX: &str = "Mistilteinn ";

pub fn load(user_data: &Path, custom_data: bool) -> Vec<Account> {
    std::fs::read_to_string(user_data.join("Local State"))
        .map(|text| parse(&text, user_data, custom_data))
        .unwrap_or_default()
}

pub fn parse(local_state: &str, user_data: &Path, custom_data: bool) -> Vec<Account> {
    let Ok(root) = serde_json::from_str::<Value>(local_state) else {
        return Vec::new();
    };
    let Some(cache) = root["profile"]["info_cache"].as_object() else {
        return Vec::new();
    };
    let mut accounts: Vec<Account> = cache
        .iter()
        .map(|(dir, info)| Account {
            dir: dir.clone(),
            name: info["name"].as_str().unwrap_or(dir).to_string(),
            // Stored as a signed 32-bit ARGB.
            color: info["default_avatar_fill_color"]
                .as_i64()
                .map(|c| c as u32 & 0xff_ffff)
                // Dark themes give a colour that is lost against the bar.
                .filter(|c| c.to_be_bytes().into_iter().any(|part| part >= 0x50))
                .unwrap_or(FALLBACK_COLOR),
            picture: info["gaia_picture_file_name"]
                .as_str()
                .filter(|f| !f.is_empty())
                .map(|f| user_data.join(dir).join(f))
                .filter(|p| p.exists()),
            app_id: app_id(user_data, dir, custom_data),
        })
        .collect();
    // "Default" first, then "Profile 2" before "Profile 10", then our own.
    accounts.sort_by_key(|a| {
        let number = a.dir.rsplit(' ').next().and_then(|n| n.parse::<u32>().ok());
        (
            a.dir != "Default",
            a.dir.starts_with(OWN_PREFIX),
            number.unwrap_or(u32::MAX),
            a.dir.clone(),
        )
    });
    accounts
}

/// Put accounts in the chosen order; the rest follow as they were.
pub fn arrange(accounts: &mut [Account], order: &[String]) {
    accounts.sort_by_key(|a| order.iter().position(|d| *d == a.dir).unwrap_or(usize::MAX));
}

/// An account for Chrome to make when it is started with it. `used` are the
/// folder names that are, or once were, taken.
pub fn newcomer(
    user_data: &Path,
    custom_data: bool,
    used: impl Iterator<Item = String>,
) -> Account {
    let last = used
        .filter_map(|d| d.strip_prefix(OWN_PREFIX)?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let dir = format!("{OWN_PREFIX}{}", last + 1);
    Account {
        name: "新しいアカウント".into(),
        color: FALLBACK_COLOR,
        picture: None,
        app_id: app_id(user_data, &dir, custom_data),
        dir,
    }
}

/// Chrome's own recipe: the bare "Chrome" for the default account, and
/// otherwise the data folder and account folder with punctuation dropped.
/// Web-app windows carry an extra part, so an exact match leaves them out.
fn app_id(user_data: &Path, dir: &str, custom_data: bool) -> String {
    if !custom_data && dir == "Default" {
        return "Chrome".into();
    }
    let plain = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    let folder = user_data
        .file_name()
        .map(|f| f.to_string_lossy())
        .unwrap_or_default();
    format!("Chrome.{}.{}", plain(&folder), plain(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"profile":{"info_cache":{
        "Profile 10":{"name":"Ten"},
        "Profile 2":{"name":"Two","default_avatar_fill_color":-16711936},
        "Default":{"name":"Main","gaia_picture_file_name":"missing.png"}}}}"#;

    #[test]
    fn accounts_come_in_the_order_they_were_made() {
        let dirs: Vec<_> = parse(STATE, Path::new(r"C:\x\User Data"), false)
            .into_iter()
            .map(|a| a.dir)
            .collect();
        assert_eq!(dirs, ["Default", "Profile 2", "Profile 10"]);
    }

    #[test]
    fn window_identities_match_what_chrome_assigns() {
        let ids = |folder: &str, custom| {
            parse(STATE, Path::new(folder), custom)
                .into_iter()
                .map(|a| a.app_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(r"C:\x\User Data", false)[..2],
            ["Chrome", "Chrome.UserData.Profile2"]
        );
        assert_eq!(
            ids(r"C:\x\chrome-test", true)[0],
            "Chrome.chrometest.Default"
        );
    }

    #[test]
    fn the_chosen_order_wins_and_strangers_come_last() {
        let mut a = parse(STATE, Path::new("x"), false);
        arrange(
            &mut a,
            &["Profile 10".into(), "gone".into(), "Default".into()],
        );
        let dirs: Vec<_> = a.iter().map(|a| a.dir.as_str()).collect();
        assert_eq!(dirs, ["Profile 10", "Default", "Profile 2"]);
    }

    #[test]
    fn a_new_account_never_gets_a_used_folder() {
        let new = |used: &[&str]| {
            let used = used.iter().map(|s| s.to_string());
            newcomer(Path::new(r"C:\x\User Data"), false, used)
        };
        assert_eq!(new(&["Default", "Profile 9"]).dir, "Mistilteinn 1");
        let third = new(&["Mistilteinn 2", "Mistilteinn x"]);
        assert_eq!(third.dir, "Mistilteinn 3");
        assert_eq!(third.app_id, "Chrome.UserData.Mistilteinn3");
    }

    #[test]
    fn a_signed_colour_is_read_as_rgb() {
        let a = parse(STATE, Path::new("x"), false);
        assert_eq!(a[1].color, 0x00ff00);
        assert_eq!(a[2].color, FALLBACK_COLOR);
    }

    #[test]
    fn a_colour_too_dark_to_see_is_replaced() {
        let state =
            r#"{"profile":{"info_cache":{"Default":{"default_avatar_fill_color":-14803426}}}}"#;
        let a = parse(state, Path::new("x"), false);
        assert_eq!(a[0].color, FALLBACK_COLOR);
    }

    #[test]
    fn a_picture_that_is_not_there_is_not_offered() {
        assert_eq!(parse(STATE, Path::new("x"), false)[0].picture, None);
    }

    #[test]
    fn a_broken_file_is_no_accounts() {
        assert!(parse("{", Path::new("x"), false).is_empty());
        assert!(parse("{}", Path::new("x"), false).is_empty());
    }
}
