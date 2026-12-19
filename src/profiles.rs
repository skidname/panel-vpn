use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::c_void,
    fs,
    path::PathBuf,
    ptr::{null, null_mut},
};
use url::Url;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::LocalFree,
        Networking::WinHttp::*,
        Security::Cryptography::*,
        Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    },
};
use zeroize::Zeroizing;
pub type R<T> = Result<T, &'static str>;
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub const PARSE: &str = "Нет поддерживаемых серверов. Проверьте формат ссылки";
const BAD: &str = "Невозможно прочитать локальный профиль";
const SAVE: &str = "Не удалось безопасно сохранить данные";
const HTTP: &str = "Не удалось загрузить подписку по HTTPS";
const LIMIT: usize = 4 * 1024 * 1024;
#[cfg(test)]
pub fn dir() -> PathBuf {
    std::env::temp_dir().join(format!(
        "panel-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ))
}
fn storage_path(value: &str) -> Option<PathBuf> {
    let value = value.trim_start_matches('\u{feff}').trim();
    if value.contains(['\r', '\n', '\0']) || value.len() > 3072 {
        return None;
    }
    let path = PathBuf::from(value);
    let mut parts = path.components();
    match parts.next() {
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_)) => {}
        _ => return None,
    }
    if !path.is_absolute()
        || path.parent().is_none()
        || parts.any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(path)
}
#[cfg(not(test))]
pub fn dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .map(|exe| exe.with_file_name("Panel.storage"))
            .filter(|file| {
                file.metadata()
                    .is_ok_and(|m| m.is_file() && m.len() <= 3072)
            })
            .and_then(|file| fs::read_to_string(file).ok())
            .and_then(|s| storage_path(&s))
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
                    .join("LocalPanel")
            })
    })
    .clone()
}
fn protect(input: &[u8], decrypt: bool) -> R<Vec<u8>> {
    unsafe {
        let b = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_ptr() as _,
        };
        let mut out: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let ok = if decrypt {
            CryptUnprotectData(
                &b,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptProtectData(
                &b,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(if decrypt { BAD } else { SAVE });
        }
        let secret = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = secret.to_vec();
        zeroize::Zeroize::zeroize(secret);
        LocalFree(out.pbData.cast());
        Ok(copy)
    }
}
pub fn save(file: &str, v: &Value) -> R<()> {
    let path = dir();
    fs::create_dir_all(&path).map_err(|_| SAVE)?;
    let tmp = path.join(format!("{file}.tmp"));
    let full = path.join(file);
    let bytes = Zeroizing::new(serde_json::to_vec(v).map_err(|_| SAVE)?);
    let encrypted = protect(&bytes, false)?;
    fs::write(&tmp, encrypted).map_err(|_| SAVE)?;
    if unsafe {
        MoveFileExW(
            wide(&tmp.to_string_lossy()).as_ptr(),
            wide(&full.to_string_lossy()).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(SAVE);
    }
    Ok(())
}
pub fn load(file: &str) -> R<Value> {
    let p = dir().join(file);
    if !p.exists() {
        return Ok(Value::Null);
    }
    let data = fs::read(p).map_err(|_| BAD)?;
    if data.len() > 32 * 1024 * 1024 {
        return Err(BAD);
    }
    let bytes = Zeroizing::new(protect(&data, true)?);
    serde_json::from_slice(&bytes).map_err(|_| BAD)
}
struct Http(*mut c_void);
impl Http {
    fn new(h: *mut c_void) -> R<Self> {
        if h.is_null() {
            Err(HTTP)
        } else {
            Ok(Self(h))
        }
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
#[cfg(feature = "arch-desktop")]
pub(crate) fn get_https(u: &Url, limit: usize) -> R<String> {
    crate::engine::fetch(u.as_str(), limit)
}
#[cfg(not(feature = "arch-desktop"))]
pub(crate) fn get_https(u: &Url, limit: usize) -> R<String> {
    https(u, limit, None)
}

// A location check must never fall back to the system proxy or a direct request.
#[cfg(feature = "arch-desktop")]
pub(crate) fn exit_trace(port: u16) -> R<String> {
    crate::engine::exit_trace(port)
}
#[cfg(not(feature = "arch-desktop"))]
pub(crate) fn exit_trace(port: u16) -> R<String> {
    let url = Url::parse("https://www.cloudflare.com/cdn-cgi/trace").map_err(|_| HTTP)?;
    https(&url, 4096, Some(port))
}

fn https(u: &Url, limit: usize, tunnel: Option<u16>) -> R<String> {
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return Err("Для подписки нужна ссылка HTTPS");
    }
    let host = wide(u.host_str().ok_or(HTTP)?);
    let path = Zeroizing::new(wide(
        &u[url::Position::BeforePath..url::Position::AfterQuery],
    ));
    let proxy = tunnel.map(|port| wide(&format!("127.0.0.1:{port}")));
    unsafe {
        let session = Http::new(WinHttpOpen(
            w!("LocalPanel/1.0"),
            if proxy.is_some() {
                WINHTTP_ACCESS_TYPE_NAMED_PROXY
            } else {
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
            },
            proxy.as_ref().map_or(null(), |p| p.as_ptr()),
            null(),
            0,
        ))?;
        if proxy.is_some() {
            WinHttpSetTimeouts(session.0, 1500, 2000, 2500, 3500);
        } else {
            WinHttpSetTimeouts(session.0, 5000, 8000, 8000, 15000);
        }
        let c = Http::new(WinHttpConnect(
            session.0,
            host.as_ptr(),
            u.port_or_known_default().ok_or(HTTP)?,
            0,
        ))?;
        let req = Http::new(WinHttpOpenRequest(
            c.0,
            w!("GET"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let policy = if proxy.is_some() {
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER
        } else {
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
        };
        if WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&policy as *const u32).cast(),
            4,
        ) == 0
        {
            return Err(HTTP);
        }
        let decomp = 3u32;
        WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DECOMPRESSION,
            (&decomp as *const u32).cast(),
            4,
        );
        if WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req.0, null_mut()) == 0
        {
            return Err(HTTP);
        }
        let mut status = 0u32;
        let mut len = 4u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        ) == 0
            || status != 200
        {
            return Err("Подписка недоступна. Проверьте ссылку и срок действия");
        }
        let mut data = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 {
                return Err(HTTP);
            }
            if n == 0 {
                break;
            }
            if data.len() + n as usize > limit {
                return Err("Подписка больше 4 МиБ");
            }
            data.extend_from_slice(&buf[..n as usize]);
        }
        String::from_utf8(data).map_err(|_| PARSE)
    }
}
const EXTENDED_VLESS: bool = cfg!(feature = "arch-desktop");
include!("profiles/parse.rs");
mod batch;
pub use batch::{has_subscriptions, merge, remap};
#[cfg(test)]
fn import(text: &str) -> R<Value> {
    merge(&Value::Null, Some(text))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ss_websocket_preserves_plugin_tls_uot_and_multi_user_password() {
        let auth = URL_SAFE_NO_PAD.encode("2022-blake3-aes-256-gcm:first:second");
        let text=format!("ss://{auth}@ss.example:443/?plugin=v2ray-plugin%3Bmode%3Dwebsocket%3Btls%3Bhost%3Dcdn.example%3Bpath%3D%2Fws%3Bmux%3D0&uot=1#SS");
        let v = parse_uri(&text, 0).unwrap();
        let out = &v["out"];
        assert_eq!(out["password"], "first:second");
        assert_eq!(out["plugin"], "v2ray-plugin");
        assert_eq!(
            out["plugin_opts"],
            "mode=websocket;tls;host=cdn.example;path=/ws;mux=0"
        );
        assert_eq!(out["udp_over_tcp"], true);
        assert_eq!(json_profile(out, 0).unwrap()["out"], *out);
        for bad in [
            "other.exe",
            "v2ray-plugin%3Bcert%3Dlocal",
            "v2ray-plugin%3Bskip-cert-verify",
        ] {
            assert!(parse_uri(&text.replace("v2ray-plugin", bad), 0).is_none());
        }
    }
    #[test]
    fn storage_locations() {
        for value in [
            r".",
            r"settings",
            r"D:",
            r"D:\",
            r"\\host\share",
            r"D:\private\..\other",
            "D:\\bad\npath",
        ] {
            assert!(storage_path(value).is_none());
        }
        let local = r"D:\Мои файлы\Профили";
        assert_eq!(storage_path(local), Some(PathBuf::from(local)));
    }
    #[cfg(feature = "arch-desktop")]
    #[test]
    #[ignore = "read a downloaded subscription from stdin without storing credentials"]
    fn check_arch_body() {
        use std::io::Read;
        let mut data = Zeroizing::new(String::new());
        std::io::stdin().read_to_string(&mut data).unwrap();
        let (profiles, skipped) = parse_body(&data).unwrap();
        let usable = profiles
            .iter()
            .filter(|p| json_profile(&p["out"], 0).is_some_and(|r| r["out"] == p["out"]))
            .count();
        eprintln!(
            "parsed={} compatible={} skipped={skipped}",
            profiles.len(),
            usable
        );
        assert!(usable > 0);
    }
    #[test]
    fn country_metadata_stays_out_of_core_config() {
        let link = "vless://test@8.8.8.8:443?country_code=de#socket";
        let json = r#"{"type":"vless","tag":"socket","server":"8.8.8.8","server_port":443,"country":"de","uuid":"test"}"#;
        for source in [link, json] {
            let data = import(source).unwrap();
            let profile = &data["profiles"][0];
            assert_eq!(profile["country"], "de");
            assert!(profile["out"].get("country").is_none());
            assert_eq!(
                crate::country::Countries::new(&data).get(0).unwrap().code,
                "DE"
            );
        }
    }
    #[test]
    fn rejects_empty_profiles() {
        for body in ["", "  ", "{}", "[]", "null"] {
            assert!(parse_body(body).is_err());
        }
    }
    #[test]
    fn dpapi() {
        let encoded = protect(b"temporary", false).unwrap();
        assert_ne!(encoded, b"temporary");
        assert_eq!(protect(&encoded, true).unwrap(), b"temporary");
    }
}
