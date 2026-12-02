//! Asking GitHub whether a newer version has been released.

use semver::Version;
use serde_json::Value;
use std::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, Result, w};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const DOWNLOADS: PCWSTR = w!("https://github.com/kurone-hinamori/Mistilteinn/releases");
const HOST: PCWSTR = w!("api.github.com");
const PATH: PCWSTR = w!("/repos/kurone-hinamori/Mistilteinn/releases?per_page=20");
const MAX_ANSWER: usize = 4 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Latest,
    Newer(String),
    /// Nothing has been released yet.
    Unreleased,
    Failed,
}

/// Blocks for as long as the network takes.
pub fn check() -> Outcome {
    match fetch() {
        Ok((200, body)) => judge(&body, CURRENT),
        // The repository's old name leads to the retired engine, whose
        // releases are not ours, so a redirect counts as nothing there.
        Ok((301 | 302 | 307 | 308 | 404, _)) => Outcome::Unreleased,
        _ => Outcome::Failed,
    }
}

fn judge(body: &[u8], current: &str) -> Outcome {
    let (Ok(Value::Array(releases)), Ok(current)) =
        (serde_json::from_slice(body), Version::parse(current))
    else {
        return Outcome::Failed;
    };
    let newest = releases
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| Version::parse(r["tag_name"].as_str()?.trim_start_matches('v')).ok())
        // Trial versions are only for those already on one.
        .filter(|v| v.pre.is_empty() || !current.pre.is_empty())
        .max();
    match newest {
        None => Outcome::Unreleased,
        Some(v) if v > current => Outcome::Newer(v.to_string()),
        Some(_) => Outcome::Latest,
    }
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

fn fetch() -> Result<(u32, Vec<u8>)> {
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Mistilteinn"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000)?;
        let server = Handle::new(WinHttpConnect(session.0, HOST, 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            PATH,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
        )?;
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
        while body.len() < MAX_ANSWER {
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

    const RELEASES: &str = r#"[
        {"tag_name":"v3.0.0","draft":true},
        {"tag_name":"v1.1.0-beta.1"},
        {"tag_name":"v1.0.9"},
        {"tag_name":"v1.0.10"},
        {"tag_name":"nightly"}]"#;

    #[test]
    fn the_newest_release_is_found_by_number_not_by_place() {
        let judged = |current| judge(RELEASES.as_bytes(), current);
        assert_eq!(judged("1.0.9"), Outcome::Newer("1.0.10".into()));
        assert_eq!(judged("1.0.10"), Outcome::Latest);
        assert_eq!(judged("1.2.0"), Outcome::Latest);
    }

    #[test]
    fn trial_versions_are_offered_to_those_on_one() {
        let judged = judge(RELEASES.as_bytes(), "1.0.0-alpha.1");
        assert_eq!(judged, Outcome::Newer("1.1.0-beta.1".into()));
        let done = judge(br#"[{"tag_name":"v1.0.0"}]"#, "1.0.0-alpha.1");
        assert_eq!(done, Outcome::Newer("1.0.0".into()));
    }

    #[test]
    fn no_releases_and_no_sense_are_told_apart() {
        assert_eq!(judge(b"[]", "1.0.0"), Outcome::Unreleased);
        assert_eq!(judge(b"<html>", "1.0.0"), Outcome::Failed);
    }
}
