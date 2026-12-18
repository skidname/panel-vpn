//! Public GitHub Releases only. Never open a URL from release text or run the installer.
use crate::profiles::{get_https, wide, R};
use serde_json::Value;
use std::{
    ptr::null,
    sync::mpsc::{channel, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use url::Url;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/skidname/panel-vpn/releases/latest";
const RELEASES: &str = "https://github.com/skidname/panel-vpn/releases";
const UNAVAILABLE: &str = "Не удалось связаться с GitHub";
const BAD_RELEASE: &str = "Не удалось проверить данные выпуска";
const NO_INSTALLER: &str = "Установщик ещё недоступен";
const INTERVAL: Duration = Duration::from_secs(12 * 3600);
const RETRY: Duration = Duration::from_secs(3600);

#[derive(Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub summary: Vec<String>,
    pub bytes: u64,
}

fn version(s: &str) -> R<[u32; 3]> {
    let mut parts = s.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let p = parts.next().ok_or(BAD_RELEASE)?;
        if p.len() > 5
            || p.len() > 1 && p.starts_with('0')
            || !p.bytes().all(|c| c.is_ascii_digit())
        {
            return Err(BAD_RELEASE);
        }
        *n = p.parse().map_err(|_| BAD_RELEASE)?;
    }
    if parts.next().is_some() {
        return Err(BAD_RELEASE);
    }
    Ok(result)
}
fn download_url(v: &str) -> String {
    format!("{RELEASES}/download/v{v}/Panel-{v}-setup-x64.exe")
}
fn parse(body: &str, installed: &str) -> R<Option<Release>> {
    let r: Value = serde_json::from_str(body).map_err(|_| BAD_RELEASE)?;
    if r["draft"] != false || r["prerelease"] != false {
        return Err(BAD_RELEASE);
    }
    let v = r["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .ok_or(BAD_RELEASE)?;
    if version(v)? <= version(installed)? {
        return Ok(None);
    }
    let expected = download_url(v);
    let name = format!("Panel-{v}-setup-x64.exe");
    let bytes = r["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| {
            a["state"] == "uploaded" && a["name"] == name && a["browser_download_url"] == expected
        })
        .and_then(|a| a["size"].as_u64())
        .filter(|n| *n > 0)
        .ok_or(NO_INSTALLER)?;
    let summary = r["body"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")))
        .map(|s| {
            s.chars()
                .filter(|c| {
                    !c.is_control()
                        && !matches!(c,'*'|'\x60'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(200)
                .collect::<String>()
        })
        .filter(|s| !s.trim().is_empty() && !s.contains("://"))
        .take(3)
        .collect();
    Ok(Some(Release {
        version: v.into(),
        summary,
        bytes,
    }))
}
fn fetch() -> R<Option<Release>> {
    let u = Url::parse(API).map_err(|_| BAD_RELEASE)?;
    let body = get_https(&u, 512 * 1024).map_err(|_| UNAVAILABLE)?;
    parse(&body, VERSION)
}

pub struct Updates {
    pub automatic: bool,
    pub dismissed: String,
    pub available: Option<Release>,
    pub error: Option<&'static str>,
    pub checked: bool,
    next: Instant,
    pending: Option<Receiver<R<Option<Release>>>>,
}
impl Updates {
    pub fn new(prefs: &Value) -> Self {
        Self {
            automatic: !cfg!(feature = "arch-desktop")
                && prefs["auto_updates"].as_bool().unwrap_or(true),
            dismissed: prefs["dismissed_version"]
                .as_str()
                .unwrap_or_default()
                .into(),
            available: None,
            error: None,
            checked: false,
            next: Instant::now() + Duration::from_secs(4),
            pending: None,
        }
    }
    pub fn banner(&self) -> Option<&Release> {
        self.available
            .as_ref()
            .filter(|r| r.version != self.dismissed)
    }
    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }
    pub fn check(&mut self) {
        if self.checking() {
            return;
        }
        let (tx, rx) = channel();
        self.pending = Some(rx);
        self.error = None;
        thread::spawn(move || {
            let _ = tx.send(fetch());
        });
    }
    pub fn poll(&mut self, idle: bool) -> bool {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Disconnected) => Err(UNAVAILABLE),
                Err(TryRecvError::Empty) => return false,
            };
            self.pending = None;
            self.next = Instant::now() + if result.is_ok() { INTERVAL } else { RETRY };
            match result {
                Ok(release) => {
                    self.available = release;
                    self.checked = true;
                }
                Err(e) => self.error = Some(e),
            }
            return true;
        }
        if idle && self.automatic && Instant::now() >= self.next {
            self.check();
            return true;
        }
        false
    }
    pub fn open(&self, hwnd: HWND, download: bool) -> R<()> {
        let url = match (&self.available, download) {
            (Some(r), true) => download_url(&r.version),
            (Some(r), false) => format!("{RELEASES}/tag/v{}", r.version),
            (None, false) if cfg!(feature = "arch-desktop") => RELEASES.to_string(),
            (None, false) => format!("{RELEASES}/latest"),
            (None, true) => return Err(NO_INSTALLER),
        };
        let result = unsafe {
            ShellExecuteW(
                hwnd,
                w!("open"),
                wide(&url).as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize > 32 {
            Ok(())
        } else {
            Err("Не удалось открыть браузер")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn release() -> Value {
        json!({"tag_name":"v1.10.0","draft":false,"prerelease":false,
          "body":"### Changes\n\n- **First**\n- [link](https://example.org/)\n- Second",
          "assets":[{"state":"uploaded","size":33400123,"name":"Panel-1.10.0-setup-x64.exe",
          "browser_download_url":download_url("1.10.0")}]})
    }
    #[test]
    fn only_a_newer_stable_release_is_offered() {
        let body = release().to_string();
        let r = parse(&body, "1.9.9").unwrap().unwrap();
        assert_eq!(r.summary, ["First", "Second"]);
        assert_eq!(parse(&body, "1.10.0"), Ok(None));
        assert_eq!(parse(&body, "2.0.0"), Ok(None));
        for v in [
            "",
            "1.2",
            "1.02.3",
            "1.2.3-beta",
            "1.+3.4",
            "1.2.3/../../",
            "1.2.3.4",
        ] {
            assert!(version(v).is_err());
        }
    }
    #[test]
    fn rejects_drafts_and_misdirected_or_missing_installers() {
        for flag in ["draft", "prerelease"] {
            let mut r = release();
            r[flag] = json!(true);
            assert!(parse(&r.to_string(), "1.5.0").is_err());
        }
        for (field, val) in [
            (
                "browser_download_url",
                json!("https://example.com/Panel.exe"),
            ),
            ("state", json!("new")),
            ("size", json!(0)),
            ("name", json!("Panel.zip")),
        ] {
            let mut r = release();
            r["assets"][0][field] = val;
            assert_eq!(parse(&r.to_string(), "1.5.0"), Err(NO_INSTALLER));
        }
    }
    #[test]
    fn check_is_independent_of_vpn_and_dismissal_is_per_version() {
        let mut u = Updates::new(&json!({"auto_updates":false,"dismissed_version":"1.10.0"}));
        u.next = Instant::now();
        assert!(!u.poll(true));
        let (tx, rx) = channel();
        u.pending = Some(rx);
        tx.send(parse(&release().to_string(), "1.5.0")).unwrap();
        assert!(u.poll(false));
        assert!(u.banner().is_none() && u.available.is_some());
        u.available.as_mut().unwrap().version = "1.11.0".into();
        assert!(u.banner().is_some());
        let (tx, rx) = channel();
        u.pending = Some(rx);
        drop(tx);
        assert!(u.poll(false) && u.error.is_some() && u.banner().is_some());
        assert!(!u.checking());
    }
    #[test]
    #[ignore = "requires public GitHub access"]
    fn public_release_is_downloadable() {
        let body = get_https(&Url::parse(API).unwrap(), 512 * 1024).unwrap();
        let r = parse(&body, "0.0.0").unwrap().unwrap();
        assert!(r.bytes > 0);
        println!("GitHub v{} ({} bytes)", r.version, r.bytes);
    }
}
