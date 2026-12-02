//! A note of which Chrome windows are hidden, kept on disk so that a bar that
//! was killed does not leave them lost: the next one shows them again.

use std::path::{Path, PathBuf};

pub struct Ledger(PathBuf);

impl Ledger {
    pub fn for_user_data(user_data: &Path) -> Self {
        let name: String = user_data
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        Self(base.join("Mistilteinn").join(format!("hidden-{name}.json")))
    }

    /// The hidden windows, provided they belong to the Chrome running now.
    /// Window handles are reused, so another process's are not to be trusted.
    pub fn read(&self, pid: u32) -> Vec<isize> {
        let parsed = std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|t| serde_json::from_str::<(u32, Vec<isize>)>(&t).ok());
        match parsed {
            Some((owner, windows)) if owner == pid => windows,
            _ => Vec::new(),
        }
    }

    pub fn write(&self, pid: u32, windows: &[isize]) -> std::io::Result<()> {
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.0, serde_json::json!([pid, windows]).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_windows_are_remembered_for_the_same_chrome_only() {
        let path = std::env::temp_dir().join(format!("mistilteinn-{}.json", std::process::id()));
        let ledger = Ledger(path.clone());
        assert!(ledger.read(7).is_empty());
        ledger.write(7, &[11, 12]).unwrap();
        assert_eq!(ledger.read(7), [11, 12]);
        assert!(ledger.read(8).is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
