//! Optional, session-scoped Flowseal integration. Only the two supported
//! services can opt into direct routing. Do not run shell scripts or install a service.
use crate::{
    profiles::R,
    routes::{Entry, CATALOG},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    mem::{size_of, zeroed},
    net::IpAddr,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{Diagnostics::ToolHelp::*, JobObjects::AssignProcessToJobObject},
};
pub const IDS: [&str; 4] = ["discord", "youtube", "openai", "telegram"];
const DAMAGED: &str = "Проверьте установку Panel. Компоненты «Запрета» отсутствуют или изменены";
const FAILED: &str = "Не удалось запустить «Запрет». Проверьте WinDivert и права администратора";
const CONFLICT: &str = "Другой Zapret уже работает. Закройте его или выключите «Запрет» в Panel";
pub fn item(i: usize) -> &'static Entry {
    CATALOG.iter().find(|e| e.id == IDS[i]).unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub enabled: bool,
    // Discord & YouTube: Zapret or VPN. ChatGPT & Telegram: VPN or normal rules.
    pub selected: [bool; 4],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            selected: [true; 4],
        }
    }
}
impl Settings {
    pub fn from_json(v: &Value) -> Self {
        let mut s = Self::default();
        for (i, key) in IDS.iter().enumerate() {
            s.selected[i] = v[*key].as_bool().unwrap_or(true);
        }
        s.enabled = v["enabled"] == true && s.valid();
        s
    }
    pub fn json(self) -> Value {
        let mut v = json!({"enabled":self.enabled});
        for (i, key) in IDS.iter().enumerate() {
            v[*key] = json!(self.selected[i]);
        }
        v
    }
    pub fn valid(self) -> bool {
        self.selected[0] || self.selected[1]
    }
    pub fn dest(self, i: usize) -> Option<&'static str> {
        if !self.enabled {
            None
        } else if i < 2 && self.selected[i] {
            Some("direct")
        } else if i < 2 || self.selected[i] {
            Some("tunnel")
        } else {
            None
        }
    }
}

// prepare_endpoint has already resolved the server. Exclude every A/AAAA
// candidate, including fallback addresses, even if its TLS name matches YouTube.
fn excluded(cfg: &Value) -> R<String> {
    let out = &cfg["outbounds"][0];
    let host = out["server"].as_str().ok_or(FAILED)?;
    let mut list = Vec::<IpAddr>::new();
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        list.push(ip);
    } else if let Some(servers) = cfg["dns"]["servers"].as_array() {
        for srv in servers {
            if srv["tag"] != out["domain_resolver"]["server"] {
                continue;
            }
            if let Some(ips) = srv["predefined"][host].as_array() {
                for ip in ips {
                    list.push(ip.as_str().ok_or(FAILED)?.parse().map_err(|_| FAILED)?);
                }
            }
        }
    }
    if list.is_empty() || list.len() > 64 {
        return Err(FAILED);
    }
    for ip in ["172.29.55.1", "fdfe:1234::1", "1.1.1.1", "1.0.0.1"] {
        list.push(ip.parse().unwrap());
    }
    list.sort();
    list.dedup();
    let mut parts = vec!["!loopback".to_string()];
    for ip in list {
        let proto = if ip.is_ipv4() { "ip" } else { "ipv6" };
        parts.push(format!(
            "(!{proto} or ({proto}.SrcAddr != {ip} and {proto}.DstAddr != {ip}))"
        ));
    }
    Ok(parts.join(" and "))
}

fn args(s: Settings, cfg: Option<&Value>) -> R<Vec<String>> {
    if !s.enabled || !s.valid() || cfg.is_some_and(|c| c["inbounds"][0]["type"] != "tun") {
        return Err(FAILED);
    }
    let [discord, youtube, ..] = s.selected;
    let hosts = |i| {
        item(i)
            .domains
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(",")
    };
    let domains = (0..2)
        .filter(|&i| s.selected[i])
        .map(hosts)
        .collect::<Vec<_>>()
        .join(",");
    // Service-specific profiles from Flowseal 2.0.0 general. No catch-all,
    // game filter, shared Google IP ranges, or list supplied by a subscription.
    let mut a = vec![
        if discord {
            "--wf-tcp-out=80,443,2053,2083,2087,2096,8443"
        } else {
            "--wf-tcp-out=443"
        }
        .into(),
        if discord {
            "--wf-udp-out=443,19294-19344,50000-50100"
        } else {
            "--wf-udp-out=443"
        }
        .into(),
        format!(
            "--wf-raw-filter={}",
            match cfg {
                Some(c) => excluded(c)?,
                None => "!loopback".to_owned(),
            }
        ),
        "--lua-init=@../lua/blobs.lua".into(),
        "--lua-init=@../lua/zapret-lib.lua".into(),
        "--lua-init=@../lua/zapret-antidpi.lua".into(),
        "--filter-udp=443".into(),
        format!("--hostlist-domains={domains}"),
        "--payload=quic_initial".into(),
        "--lua-desync=fake:blob=quic_google:repeats=6".into(),
    ];
    if discord {
        a.extend(
            [
                "--new",
                "--filter-udp=19294-19344,50000-50100",
                "--filter-l7=discord,stun",
                "--payload=discord_ip_discovery,stun",
                "--lua-desync=fake:blob=ACTIVE_DISCORD:repeats=6",
                "--new",
                "--filter-tcp=2053,2083,2087,2096,8443",
                "--hostlist-domains=discord.media",
                "--payload=tls_client_hello",
                "--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=tls_google",
                "--new",
                "--filter-tcp=80,443",
            ]
            .map(String::from),
        );
        a.push(format!("--hostlist-domains={}", hosts(0)));
        a.extend(
            [
                "--payload=tls_client_hello,http_req",
                "--lua-desync=multisplit:pos=1:seqovl=568:seqovl_pattern=tls_4pda",
            ]
            .map(String::from),
        );
    }
    if youtube {
        a.extend([
            "--new".into(),
            "--filter-tcp=443".into(),
            format!("--hostlist-domains={}", hosts(1)),
            "--payload=tls_client_hello".into(),
            "--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=tls_google:ip_id=zero".into(),
        ]);
    }
    Ok(a)
}

pub fn check_other() -> R<()> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(FAILED);
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry);
        let mut result = if ok == 0 { Err(FAILED) } else { Ok(()) };
        while ok != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if ["winws.exe", "winws2.exe"]
                .iter()
                .any(|e| name.eq_ignore_ascii_case(e))
            {
                result = Err(CONFLICT);
                break;
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        result
    }
}

pub fn verify(root: &Path) -> R<()> {
    for line in include_str!("../assets/zapret-2.0.0.sha256").lines() {
        let (hash, file) = line.split_once("  ").ok_or(DAMAGED)?;
        let path = root.join(file);
        if fs::metadata(&path).map_err(|_| DAMAGED)?.len() > 8 * 1024 * 1024 {
            return Err(DAMAGED);
        }
        if format!("{:x}", Sha256::digest(fs::read(path).map_err(|_| DAMAGED)?)) != hash {
            return Err(DAMAGED);
        }
    }
    Ok(())
}

fn command(root: &Path, s: Settings, cfg: Option<&Value>) -> R<Command> {
    verify(root)?;
    let dir = root.join("bin");
    let mut cmd = Command::new(dir.join("winws2.exe"));
    cmd.current_dir(&dir)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .env_remove("LUA_INIT")
        .env_remove("LUA_PATH")
        .env_remove("LUA_CPATH")
        .args(args(s, cfg)?);
    Ok(cmd)
}
// The manual session owns a separate kill-on-close job. It never needs a
// server address, a subscription, a controller, or a TUN device.
pub struct Standalone {
    runtime: Runtime,
    _job: std::os::windows::io::OwnedHandle,
}
impl Standalone {
    pub fn running(&mut self) -> bool {
        self.runtime.running()
    }
    pub fn start(mut settings: Settings) -> R<Self> {
        if !crate::engine::admin() {
            return Err("Для «Запрета» нужны права администратора");
        }
        settings.enabled = true;
        let job = crate::engine::process_job()?;
        let root = crate::engine::core_path().with_file_name("zapret");
        let runtime = Runtime::start(&root, settings, None, job.as_raw_handle())?;
        Ok(Self { runtime, _job: job })
    }
}
pub struct Runtime(Child);
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Runtime {
    pub fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
    pub fn start(root: &Path, s: Settings, cfg: Option<&Value>, job: HANDLE) -> R<Self> {
        check_other()?;
        let mut cmd = command(root, s, cfg)?;
        let mut child = Self(
            cmd.stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| FAILED)?,
        );
        if unsafe { AssignProcessToJobObject(job, child.0.as_raw_handle()) } == 0 {
            return Err(FAILED);
        }
        std::thread::sleep(Duration::from_millis(220));
        if !child.running() {
            return Err(FAILED);
        }
        Ok(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        crate::engine::config(
            &json!({"tag":"tunnel","server":"192.0.2.10"}),
            crate::engine::Mode::Tun,
            8080,
            9090,
            "test",
        )
    }
    #[test]
    fn manual_mode_has_no_endpoint_or_tun_dependency() {
        let mut s = Settings {
            enabled: true,
            selected: [true, false, true, true],
        };
        let line = args(s, None).unwrap().join(" ");
        assert!(line.contains("--wf-raw-filter=!loopback") && line.contains("discord.com"));
        assert!(!line.contains("youtube.com") && !line.contains("telegram.org"));
        assert!(args(s, Some(&Value::Null)).is_err());
        s.selected[0] = false;
        assert!(args(s, None).is_err());
    }
    #[test]
    fn endpoints_and_scopes() {
        let mut cfg = sample();
        cfg["outbounds"][0]["server"] = json!("vpn.example");
        assert!(excluded(&cfg).is_err());
        cfg["outbounds"][0]["domain_resolver"] = json!({"server":"endpoint"});
        cfg["dns"]["servers"].as_array_mut().unwrap().push(
            json!({"tag":"endpoint","predefined":{"vpn.example":["192.0.2.10","2001:db8::1"]}}),
        );
        let s = Settings {
            enabled: true,
            selected: [false, true, true, true],
        };
        let line = args(s, Some(&cfg)).unwrap().join(" ");
        for v in [
            "2001:db8::1",
            "192.0.2.10",
            "172.29.55.1",
            "googlevideo.com",
        ] {
            assert!(line.contains(v));
        }
        for v in [
            "discord",
            "telegram.org",
            "openai.com",
            "ipset-all",
            "50000",
        ] {
            assert!(!line.contains(v));
        }
        assert_eq!(s, Settings::from_json(&s.json()));
        assert!(!Settings::from_json(&Value::Null).enabled);
    }
    #[test]
    #[ignore = "requires PANEL_TEST_ZAPRET; offline DLL compiler, no driver"]
    fn check_filter() {
        use std::{
            ffi::CString,
            ptr::{null, null_mut},
        };
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let root = std::env::var("PANEL_TEST_ZAPRET").unwrap();
        let s = Settings {
            enabled: true,
            ..Default::default()
        };
        let cfg = sample();
        let _verified = command(Path::new(&root), s, Some(&cfg)).unwrap();
        let file = crate::profiles::wide(&format!(r"{}\bin\WinDivert.dll", root));
        unsafe {
            let lib = LoadLibraryW(file.as_ptr());
            assert!(!lib.is_null());
            type Compile =
                unsafe extern "C" fn(*const i8, u32, *mut i8, u32, *mut *const i8, *mut u32) -> i32;
            let compile: Compile = std::mem::transmute(
                GetProcAddress(lib, c"WinDivertHelperCompileFilter".as_ptr().cast()).unwrap(),
            );
            let mut message = null();
            let mut pos = 0;
            let standalone = args(s, None).unwrap();
            let manual = standalone
                .iter()
                .find_map(|v| v.strip_prefix("--wf-raw-filter="))
                .unwrap();
            let simple = CString::new(manual).unwrap();
            assert_ne!(
                compile(simple.as_ptr(), 0, null_mut(), 0, &mut message, &mut pos),
                0
            );
            let filter = CString::new(excluded(&cfg).unwrap()).unwrap();
            let result = compile(filter.as_ptr(), 0, null_mut(), 0, &mut message, &mut pos);
            if result == 0 && !message.is_null() {
                eprintln!("at {pos}: {:?}", std::ffi::CStr::from_ptr(message));
            }
            windows_sys::Win32::Foundation::FreeLibrary(lib);
            assert_ne!(result, 0);
        }
    }

    #[test]
    #[ignore = "requires PANEL_TEST_ZAPRET, validates arguments without opening WinDivert"]
    fn check_runtime() {
        let dir = std::env::var("PANEL_TEST_ZAPRET").unwrap();
        for selected in [
            [true, true, true, true],
            [true, false, true, true],
            [false, true, false, false],
        ] {
            let mut cmd = command(
                Path::new(&dir),
                Settings {
                    enabled: true,
                    selected,
                },
                Some(&sample()),
            )
            .unwrap();
            let out = cmd.arg("--dry-run").output().unwrap();
            assert!(out.status.success(), "{out:?}");
        }
    }
}
