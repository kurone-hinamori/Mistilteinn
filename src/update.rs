//! Keeping up with the releases on GitHub.
//!
//! An installed copy fetches the next version's installer in the background
//! and runs it the next time it is started, or when told to. A copy that was
//! not installed only says that there is something newer.
//!
//! Installers are signed with a key that is not on GitHub, so that getting
//! into the account there is not enough to get a program onto people's
//! computers. The signature is for the version as well as the contents.

use semver::Version;
use serde_json::Value;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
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
const SIGNATURE: &str = "Mistilteinn-setup.exe.sig";
/// The X and Y of a P-256 key, made by installer/new-key.ps1.
const PUBLIC_KEY: &str = include_str!("../installer/update-key.pub");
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
    installer: String,
    signature: String,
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
    // One fetched earlier may have been withdrawn since.
    let waiting = pending().filter(|(version, path)| {
        let wanted = *version == newest.version;
        if !wanted {
            let _ = std::fs::remove_file(path);
        }
        wanted
    });
    let name = newest.version.to_string();
    if newest.version <= current() {
        Outcome::Latest
    } else if !is_installed() {
        Outcome::Newer(name)
    } else if waiting.is_some() || download(&newest).is_some() {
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
    // Not only when fetched: it has been lying on the disk since.
    if !is_genuine(&installer) {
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

/// Fetched installers are named for their version and signature.
fn file_name(version: &Version, signature: &str) -> String {
    format!("{version}_{signature}.exe")
}

fn split_name(path: &Path) -> Option<(Version, &str)> {
    let name = path.file_name()?.to_str()?.strip_suffix(".exe")?;
    let (version, signature) = name.split_once('_')?;
    Some((Version::parse(version).ok()?, signature))
}

fn is_genuine(installer: &Path) -> bool {
    let check = || {
        let (version, signature) = split_name(installer)?;
        let contents = std::fs::read(installer).ok()?;
        verify(PUBLIC_KEY, &version, &contents, signature)
    };
    check().is_some()
}

fn download(release: &Release) -> Option<()> {
    let get = |url: &str, limit| match fetch(url, true, limit) {
        Ok((200, body)) => Some(body),
        _ => None,
    };
    let signature = String::from_utf8(get(&release.signature, 1024)?).ok()?;
    let signature = signature.trim();
    let contents = get(&release.installer, 64 << 20)?;
    verify(PUBLIC_KEY, &release.version, &contents, signature)?;
    let path = folder()?.join(file_name(&release.version, signature));
    // Under its own name only once it is all there.
    let part = path.with_extension("part");
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&part, contents).ok()?;
    std::fs::rename(part, path).ok()
}

/// `Some` if the installer was signed, as this version, with the key.
/// installer/build.ps1 does the signing.
fn verify(key: &str, version: &Version, contents: &[u8], signature: &str) -> Option<()> {
    let key = from_hex(key.trim()).filter(|k| k.len() == 64)?;
    let signature = from_hex(signature).filter(|s| s.len() == 64)?;
    let statement = format!("Mistilteinn {version} {}", to_hex(&sha256(contents)?));
    let hash = sha256(statement.as_bytes())?;

    let mut blob = BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes().to_vec();
    blob.extend(32u32.to_le_bytes());
    blob.extend(key);
    unsafe {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            &blob,
            0,
        )
        .ok()
        .ok()?;
        let verdict = BCryptVerifySignature(handle, None, &hash, &signature, BCRYPT_FLAGS(0));
        let _ = BCryptDestroyKey(handle);
        verdict.ok().ok()
    }
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) };
    status.ok().ok().map(|_| hash)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lower case only, so that a signature has one spelling. It becomes part of a
/// file name, and nothing but these digits can get into that.
fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let bytes = pairs
        .iter()
        .map(|[a, b]| Some(digit(*a)? << 4 | digit(*b)?));
    bytes.collect::<Option<_>>().filter(|_| rest.is_empty())
}

/// The newest release that comes with a signed installer.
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
    let assets = release["assets"].as_array()?;
    let address = |name: &str| {
        let asset = assets.iter().find(|a| a["name"] == name)?;
        let url = asset["browser_download_url"].as_str()?;
        url.starts_with(FILES).then(|| url.to_string())
    };
    Some(Release {
        version: Version::parse(tag.trim_start_matches('v')).ok()?,
        installer: address(INSTALLER)?,
        signature: address(SIGNATURE)?,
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
        let asset =
            |name| json!({"name": name, "browser_download_url": format!("{FILES}{tag}/{name}")});
        json!({"tag_name": tag, "assets": [asset(INSTALLER), asset(SIGNATURE)]})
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
    fn a_release_is_no_use_without_a_signed_installer_of_ours() {
        let bare = json!({"tag_name": "v9.0.0", "assets": []});
        let mut elsewhere = release("v9.0.1");
        elsewhere["assets"][0]["browser_download_url"] = "https://example.com/x.exe".into();
        let mut unsigned = release("v9.0.2");
        unsigned["assets"].as_array_mut().unwrap().pop();
        assert_eq!(found(&[bare, elsewhere, unsigned], "1.0.0"), None);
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

    // A key made for this test, and its signature for "abc" as 1.2.3.
    const TEST_KEY: &str = "c7d57b4760aabe4e09b64f268ead3f13936d0fe4261fb1613166fc40267e8e72688e1b6363c535f298814c0e69b3459347c880cff0c39e1ff503d9f7853d169c";
    const TEST_SIGNATURE: &str = "3ad524922cd7e316db00b4d8fee6a542ecbdd670dcbc938b8e081972d8a805fafb52b1180aa836e2bcdc3c9ae3919fde80090f341b646d9b1af60245a7b0fb96";

    #[test]
    fn only_what_was_signed_passes() {
        let check = |key, version, contents, signature| {
            verify(key, &v(version), contents, signature).is_some()
        };
        assert!(check(TEST_KEY, "1.2.3", b"abc", TEST_SIGNATURE));
        assert!(!check(TEST_KEY, "1.2.3", b"abd", TEST_SIGNATURE));
        // An old installer passed off as a new version.
        assert!(!check(TEST_KEY, "1.2.4", b"abc", TEST_SIGNATURE));
        assert!(!check(PUBLIC_KEY, "1.2.3", b"abc", TEST_SIGNATURE));
        for bad in ["", "00", &"0".repeat(128), &TEST_SIGNATURE.to_uppercase()] {
            assert!(!check(TEST_KEY, "1.2.3", b"abc", bad));
        }
    }

    #[test]
    fn the_key_that_is_built_in_is_one() {
        assert_eq!(from_hex(PUBLIC_KEY.trim()).unwrap().len(), 64);
    }
}
