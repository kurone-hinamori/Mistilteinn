//! What the user has chosen, kept apart from Chrome's own data.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub struct Settings {
    path: PathBuf,
    /// Account folders in the order they are shown. Ones not in it come last.
    pub order: Vec<String>,
}

impl Settings {
    pub fn for_user_data(user_data: &Path) -> Self {
        Self::read(data_file("settings", user_data))
    }

    fn read(path: PathBuf) -> Self {
        let stored: Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let order = stored["order"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        Self { path, order }
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, json!({ "order": self.order }).to_string())
    }
}

/// Our own file for a Chrome data folder.
pub fn data_file(kind: &str, user_data: &Path) -> PathBuf {
    let name: String = user_data
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Mistilteinn").join(format!("{kind}-{name}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("mistilteinn-set-{}", std::process::id()));
        let mut s = Settings::read(path.clone());
        assert!(s.order.is_empty());
        s.order = vec!["Profile 2".into(), "Default".into()];
        s.save().unwrap();
        assert_eq!(Settings::read(path.clone()).order, s.order);
        std::fs::write(&path, "{broken").unwrap();
        assert!(Settings::read(path.clone()).order.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
