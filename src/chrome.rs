//! Everything that has to be known about Chrome from the outside: where its
//! accounts are listed, which process owns them, and whose window is whose.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, GetWindowThreadProcessId, HWND_MESSAGE,
};
use windows::core::{BOOL, HSTRING, w};

/// The Chrome installation and the data folder whose accounts are shown.
#[derive(Clone, Debug)]
pub struct Chrome {
    pub exe: PathBuf,
    pub user_data: PathBuf,
    /// Whether `user_data` has to be spelled out when launching.
    pub custom_data: bool,
}

impl Chrome {
    pub fn locate(user_data: Option<PathBuf>) -> Option<Self> {
        let exe = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|base| PathBuf::from(base).join(r"Google\Chrome\Application\chrome.exe"))
            .find(|p| p.exists())?;
        let custom_data = user_data.is_some();
        let user_data = match user_data {
            Some(dir) => dir,
            None => {
                PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Google\Chrome\User Data")
            }
        };
        Some(Self {
            exe,
            user_data,
            custom_data,
        })
    }

    /// The data folder, when it is not the usual one.
    pub fn own_folder(&self) -> Option<&Path> {
        self.custom_data.then_some(self.user_data.as_path())
    }

    /// The browser process serving this data folder. Chrome keeps a hidden
    /// message window titled with the folder's path, which is how a second
    /// `chrome.exe` finds the first; the same lookup works for anyone.
    pub fn process_id(&self) -> Option<u32> {
        let title = HSTRING::from(self.user_data.as_os_str());
        let hwnd = unsafe {
            FindWindowExW(Some(HWND_MESSAGE), None, w!("Chrome_MessageWindow"), &title).ok()?
        };
        Some(window_process(hwnd))
    }

    /// Top-level Chrome frames of this data folder, front to back.
    pub fn frames(&self) -> Vec<HWND> {
        let Some(pid) = self.process_id() else {
            return Vec::new();
        };
        top_level_windows()
            .into_iter()
            .filter(|&h| window_process(h) == pid && class_name(h) == "Chrome_WidgetWin_1")
            .collect()
    }

    /// Chrome's own window for adding, choosing and deleting accounts. Only
    /// shown when there are two accounts or more; Chrome opens an empty
    /// window otherwise.
    pub fn open_profile_picker(&self) -> std::io::Result<()> {
        let mut cmd = std::process::Command::new(&self.exe);
        if self.custom_data {
            cmd.arg(format!("--user-data-dir={}", self.user_data.display()));
        }
        cmd.arg("chrome://profile-picker").spawn().map(|_| ())
    }

    pub fn launch(&self, profile_dir: &str) -> std::io::Result<()> {
        let mut cmd = std::process::Command::new(&self.exe);
        if self.custom_data {
            cmd.arg(format!("--user-data-dir={}", self.user_data.display()))
                .args(["--no-first-run", "--no-default-browser-check"]);
        }
        cmd.arg(format!("--profile-directory={profile_dir}"))
            .spawn()
            .map(|_| ())
    }
}

pub fn window_process(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn top_level_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
        unsafe { (*(out.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all
}

fn window_property(hwnd: HWND, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let value = store.GetValue(key).ok()?;
        if value.is_empty() {
            return None;
        }
        let text = PropVariantToStringAlloc(&value).ok()?;
        let result = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        result.filter(|s| !s.is_empty())
    }
}

pub fn app_id(hwnd: HWND) -> Option<String> {
    window_property(hwnd, &PKEY_AppUserModel_ID)
}

pub fn relaunch_command(hwnd: HWND) -> Option<String> {
    window_property(hwnd, &PKEY_AppUserModel_RelaunchCommand)
}
