//! Keeping up with the releases on GitHub.
//!
//! An installed copy fetches the next version's installer in the background
//! and runs it the next time it is started, or when told to. A copy that was
//! not installed only says that there is something newer.

use semver::Version;
use serde_json::Value;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, Result, w};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const DOWNLOADS: PCWSTR = w!("https://github.com/kurone-hinamori/Mistilteinn/releases");
/// Set for the program that the installer starts, by way of the installer:
/// the data folder, if not the usual one, and whether to keep what is hidden.
pub const ENV_USER_DATA: &str = "MISTILTEINN_USER_DATA";
pub const ENV_RESUME: &str = "MISTILTEINN_RESUME";

const API: &str = "https://api.github.com/repos/kurone-hinamori/Mistilteinn/releases?per_page=20";
const FILES: &str = "https://github.com/kurone-hinamori/Mistilteinn/releases/download/";
const INSTALLER: &str = "Mistilteinn-setup.exe";
/// The installer being run, so that one that fails is not run for ever.
const IN_USE: &str = "installing.exe";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Latest,
    /// There is something newer, to be fetched by hand.
    Newer(String),
    /// Something newer has been fetched and can be installed.
    Ready(String),
    /// Nothing has been released yet.
    Unreleased,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: Version,
    url: String,
    sha256: String,
}

/// Blocks for as long as the network takes.
pub fn check() -> Outcome {
    // One at a time: the background check and the button may coincide.
    static BUSY: Mutex<()> = Mutex::new(());
    let _busy = BUSY.lock();
    let newest = match fetch(API, false, 4 << 20) {
        Ok((200, body)) => match newest(&body, &current()) {
            Ok(Some(release)) => release,
            Ok(None) => return Outcome::Unreleased,
            Err(_) => return Outcome::Failed,
        },
        // The repository's old name once led to the retired engine, whose
        // releases are not ours, so a redirect counts as nothing there.
        Ok((301 | 302 | 307 | 308 | 404, _)) => return Outcome::Unreleased,
        _ => return Outcome::Failed,
    };
    let name = newest.version.to_string();
    if newest.version <= current() {
        Outcome::Latest
    } else if !is_installed() {
        Outcome::Newer(name)
    } else if pending().is_some_and(|(v, _)| v == newest.version) || download(&newest).is_some() {
        Outcome::Ready(name)
    } else {
        Outcome::Failed
    }
}

/// Check now and then for as long as the program runs.
pub fn watch() {
    if is_installed() {
        std::thread::spawn(|| {
            loop {
                check();
                std::thread::sleep(CHECK_EVERY);
            }
        });
    }
}

/// The version that has been fetched and waits to be installed.
pub fn ready() -> Option<String> {
    pending()
        .filter(|_| is_installed())
        .map(|(version, _)| version.to_string())
}

/// Start the installer of the waiting version. This program then has to leave
/// for it to go on; it starts the new one. `resume` is for when there are
/// windows hidden that the new one should take over as they are.
pub fn install(user_data: Option<&Path>, resume: bool) -> bool {
    let Some((_, installer)) = pending().filter(|_| is_installed()) else {
        return false;
    };
    // Windows stops to complain about a program file that is damaged.
    if !is_intact(&installer) {
        let _ = std::fs::remove_file(installer);
        return false;
    }
    let in_use = installer.with_file_name(IN_USE);
    if std::fs::rename(&installer, &in_use).is_err() {
        return false;
    }
    let mut command = std::process::Command::new(in_use);
    command.args(["/S", "/UPDATE"]);
    command.env_remove(ENV_USER_DATA).env_remove(ENV_RESUME);
    if let Some(dir) = user_data {
        command.env(ENV_USER_DATA, dir);
    }
    if resume {
        command.env(ENV_RESUME, "1");
    }
    command.spawn().is_ok()
}

fn current() -> Version {
    Version::parse(CURRENT).expect("Cargo checks the version")
}

/// Whether this is the copy the installer put in place.
fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("uninstall.exe").exists())
}

fn folder() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(base.join("Mistilteinn").join("update"))
}

fn pending() -> Option<(Version, PathBuf)> {
    newest_installer(&folder()?, &current())
}

/// The newest installer in the folder; those no longer of use are deleted.
fn newest_installer(folder: &Path, current: &Version) -> Option<(Version, PathBuf)> {
    let mut found: Vec<(Version, PathBuf)> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter_map(|path| {
            let (version, _) = split_name(&path)?;
            Some((version, path))
        })
        .collect();
    found.sort();
    let newest = found.pop_if(|(v, _)| *v > *current);
    for (_, old) in found {
        let _ = std::fs::remove_file(old);
    }
    newest
}

/// Fetched installers are named for their version and checksum.
fn file_name(version: &Version, sha256: &str) -> String {
    format!("{version}_{sha256}.exe")
}

fn split_name(path: &Path) -> Option<(Version, &str)> {
    let name = path.file_name()?.to_str()?.strip_suffix(".exe")?;
    let (version, sha256) = name.split_once('_')?;
    Some((Version::parse(version).ok()?, sha256))
}

fn is_intact(installer: &Path) -> bool {
    let actual = std::fs::read(installer).ok().and_then(|d| sha256(&d));
    actual.is_some_and(|a| split_name(installer).is_some_and(|(_, named)| a == named))
}

fn download(release: &Release) -> Option<()> {
    let (status, body) = fetch(&release.url, true, 64 << 20).ok()?;
    if status != 200 || sha256(&body)? != release.sha256 {
        return None;
    }
    let path = folder()?.join(file_name(&release.version, &release.sha256));
    // Under its own name only once it is all there.
    let part = path.with_extension("part");
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&part, body).ok()?;
    std::fs::rename(part, path).ok()
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut hash = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
        .ok()
        .ok()?;
    Some(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// The newest release that comes with an installer.
fn newest(body: &[u8], current: &Version) -> serde_json::Result<Option<Release>> {
    let releases: Vec<Value> = serde_json::from_slice(body)?;
    Ok(releases
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(read_release)
        // Trial versions are only for those already on one.
        .filter(|r| r.version.pre.is_empty() || !current.pre.is_empty())
        .max_by(|a, b| a.version.cmp(&b.version)))
}

fn read_release(release: &Value) -> Option<Release> {
    let tag = release["tag_name"].as_str()?;
    let asset = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == INSTALLER)?;
    Some(Release {
        version: Version::parse(tag.trim_start_matches('v')).ok()?,
        url: asset["browser_download_url"]
            .as_str()
            .filter(|u| u.starts_with(FILES))?
            .into(),
        sha256: asset["digest"].as_str()?.strip_prefix("sha256:")?.into(),
    })
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Get an https address. What goes beyond `limit` bytes is left out.
fn fetch(url: &str, follow: bool, limit: usize) -> Result<(u32, Vec<u8>)> {
    let address = url.trim_start_matches("https://");
    let (host, path) = address.split_at(address.find('/').unwrap_or(address.len()));
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Mistilteinn"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        if !follow {
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
            )?;
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut _ as *mut _),
            &mut size,
            std::ptr::null_mut(),
        )?;
        let mut body = Vec::new();
        let mut chunk = [0u8; 16384];
        while body.len() < limit {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Ok((status, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn release(tag: &str) -> Value {
        json!({"tag_name": tag, "assets": [{
            "name": INSTALLER,
            "browser_download_url": format!("{FILES}{tag}/{INSTALLER}"),
            "digest": "sha256:ab",
        }]})
    }

    fn found(releases: &[Value], current: &str) -> Option<String> {
        let body = serde_json::to_vec(releases).unwrap();
        let newest = newest(&body, &v(current)).unwrap();
        newest.map(|r| r.version.to_string())
    }

    #[test]
    fn the_newest_release_is_found_by_number_not_by_place() {
        let mut draft = release("v3.0.0");
        draft["draft"] = true.into();
        let all = ["v1.1.0-beta.1", "v1.0.9", "v1.0.10", "nightly"].map(release);
        let all = [all.as_slice(), &[draft]].concat();
        assert_eq!(found(&all, "1.0.9").as_deref(), Some("1.0.10"));
        assert_eq!(found(&all, "1.0.0-a").as_deref(), Some("1.1.0-beta.1"));
    }

    #[test]
    fn a_release_is_no_use_without_an_installer_of_ours() {
        let bare = json!({"tag_name": "v9.0.0", "assets": []});
        let mut elsewhere = release("v9.0.1");
        elsewhere["assets"][0]["browser_download_url"] = "https://example.com/x.exe".into();
        let mut unsummed = release("v9.0.2");
        unsummed["assets"][0]["digest"] = Value::Null;
        assert_eq!(found(&[bare, elsewhere, unsummed], "1.0.0"), None);
        assert!(newest(b"<html>", &v("1.0.0")).is_err());
    }

    #[test]
    fn only_a_newer_installer_is_kept() {
        let dir = std::env::temp_dir().join(format!("mistilteinn-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["0.9.0", "1.0.0", "1.2.0", "1.10.0"] {
            std::fs::write(dir.join(file_name(&v(name), "ab")), "").unwrap();
        }
        std::fs::write(dir.join(IN_USE), "").unwrap();
        let newest = newest_installer(&dir, &v("1.0.0")).unwrap();
        assert_eq!(newest.0, v("1.10.0"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(newest_installer(&dir, &v("1.10.0")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_installer_is_noticed() {
        let good = file_name(&v("1.0.0-a"), &sha256(b"abc").unwrap());
        let path = std::env::temp_dir().join(good);
        std::fs::write(&path, "abc").unwrap();
        assert!(is_intact(&path));
        std::fs::write(&path, "ab").unwrap();
        assert!(!is_intact(&path));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_checksum_is_the_usual_one() {
        assert_eq!(
            sha256(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
