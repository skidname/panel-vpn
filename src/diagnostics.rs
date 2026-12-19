//! Opt-in support log. Only structured events go to disk. Never write raw
//! sing-box messages, profile values, request paths or application arguments.
use crate::profiles::{wide, R};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    net::IpAddr,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    ptr::null,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT},
        System::SystemInformation::{GetLocalTime, GetSystemTime},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

pub const WRITE_ERROR: &str = "Не удалось записать лог. Проверьте доступ и место на диске";
const LOG: &str = "Panel-debug.log";
const PREVIOUS: &str = "Panel-debug.previous.log";
const MAX: u64 = 2 * 1024 * 1024;

#[cfg(not(test))]
fn folder() -> R<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(WRITE_ERROR)?;
    Ok(base.join("LocalPanel").join("Logs"))
}

#[cfg(test)]
fn folder() -> R<PathBuf> {
    Ok(crate::profiles::dir().join("Logs"))
}

pub fn open_folder(hwnd: HWND) -> R<()> {
    let dir = folder()?;
    fs::create_dir_all(&dir).map_err(|_| WRITE_ERROR)?;
    let path = wide(&dir.to_string_lossy());
    if unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize
        > 32
    {
        Ok(())
    } else {
        Err("Не удалось открыть папку логов")
    }
}

fn clock(utc: bool) -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        if utc {
            GetSystemTime(&mut t)
        } else {
            GetLocalTime(&mut t)
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
}

fn windows_build() -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buffer = [0u16; 16];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != 0 {
        return None;
    }
    String::from_utf16_lossy(&buffer)
        .trim_end_matches('\0')
        .parse()
        .ok()
}

fn header() -> String {
    format!(
        "{} log.start panel={} utc={} arch={} windows_build={} admin={} startup_check=2\r\n",
        clock(false),
        crate::updates::VERSION,
        clock(true),
        std::env::consts::ARCH,
        windows_build().unwrap_or_default(),
        crate::engine::admin()
    )
}

struct Output {
    dir: PathBuf,
    file: File,
    len: u64,
}

impl Output {
    fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir.join(LOG))?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            dir,
            file,
            len: meta.len(),
        })
    }
    fn append(&mut self, line: &str) -> io::Result<()> {
        if self.len + line.len() as u64 > MAX {
            fs::rename(self.dir.join(LOG), self.dir.join(PREVIOUS))?;
            *self = Self::open(self.dir.clone())?;
            if !line.contains(" log.start ") {
                let mark = header();
                self.file.write_all(mark.as_bytes())?;
                self.len = mark.len() as u64;
            }
        }
        self.file.write_all(line.as_bytes())?;
        self.len += line.len() as u64;
        Ok(())
    }
}

struct Session {
    tx: SyncSender<String>,
    task: JoinHandle<io::Result<()>>,
    dropped: usize,
}

#[derive(Default)]
struct State {
    enabled: AtomicBool,
    session: Mutex<Option<Session>>,
    salt: RandomState,
}

#[derive(Default, Clone)]
pub struct DebugLog(Arc<State>);

impl DebugLog {
    pub fn enabled(&self) -> bool {
        self.0.enabled.load(Ordering::Acquire)
    }
    pub fn start(&self) -> R<()> {
        let mut slot = self.0.session.lock().unwrap();
        if slot.is_some() {
            return Ok(());
        }
        let mut output = Output::open(folder()?).map_err(|_| WRITE_ERROR)?;
        output.append(&header()).map_err(|_| WRITE_ERROR)?;
        let (tx, rx) = mpsc::sync_channel::<String>(1024);
        let state = Arc::downgrade(&self.0);
        let task = thread::Builder::new()
            .name("panel-log".into())
            .spawn(move || {
                for line in rx {
                    if let Err(e) = output.append(&line) {
                        if let Some(state) = state.upgrade() {
                            state.enabled.store(false, Ordering::Release);
                        }
                        return Err(e);
                    }
                }
                output.append(&format!("{} log.stop\r\n", clock(false)))?;
                output.file.flush()
            })
            .map_err(|_| WRITE_ERROR)?;
        *slot = Some(Session {
            tx,
            task,
            dropped: 0,
        });
        self.0.enabled.store(true, Ordering::Release);
        Ok(())
    }
    pub fn stop(&self) -> R<()> {
        self.0.enabled.store(false, Ordering::Release);
        let session = self.0.session.lock().unwrap().take();
        if let Some(Session { tx, task, dropped }) = session {
            if dropped > 0 {
                let _ = tx.send(format!(
                    "{} queue.dropped count={dropped}\r\n",
                    clock(false)
                ));
            }
            drop(tx);
            task.join()
                .map_err(|_| WRITE_ERROR)?
                .map_err(|_| WRITE_ERROR)?;
        }
        Ok(())
    }

    // Only pass trusted literals, counters and the labels below. Work on
    // the UI and core stderr threads must never wait for disk I/O.
    pub fn event(&self, args: fmt::Arguments<'_>) {
        if !self.enabled() {
            return;
        }
        let mut slot = self.0.session.lock().unwrap();
        let Some(s) = slot.as_mut() else {
            return;
        };
        let stamp = clock(false);
        if s.dropped > 0
            && s.tx
                .try_send(format!("{stamp} queue.dropped count={}\r\n", s.dropped))
                .is_ok()
        {
            s.dropped = 0;
        }
        if s.tx.try_send(format!("{stamp} {args}\r\n")).is_err() {
            s.dropped += 1;
        }
    }
    // Only public connectivity checks and the reported test endpoints are
    // recognizable. Use a process-local random key for all other names/IPs.
    pub fn endpoint(&self, host: &str) -> String {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match host.as_str() {
            "1.1.1.1"
            | "1.0.0.1"
            | "8.8.8.8"
            | "cloudflare-dns.com"
            | "mozilla.cloudflare-dns.com"
            | "dns.google"
            | "dns.google.com"
            | "www.google.com"
            | "www.gstatic.com"
            | "dns.msftncsi.com"
            | "ipv6.msftconnecttest.com"
            | "www.msftconnecttest.com" => host,
            _ => {
                let kind = match host.parse::<IpAddr>() {
                    Ok(IpAddr::V4(_)) => "ipv4",
                    Ok(IpAddr::V6(_)) => "ipv6",
                    Err(_) => "host",
                };
                format!("{kind}#{:08x}", self.0.salt.hash_one(host) as u32)
            }
        }
    }

    pub fn core(&self, serial: u64, conn: Option<u32>, msg: &str, level: &str) {
        if !self.enabled() {
            return;
        }
        let id = conn.unwrap_or(0);
        if level.starts_with("INFO") {
            if cfg!(feature = "arch-desktop") && msg.starts_with("outbound/") {
                // Only record fixed route tags, never hosts, paths or profiles.
                if let Some((prefix, _)) = msg.split_once("]: ") {
                    let route = if prefix.ends_with("[tunnel") {
                        Some("vpn")
                    } else if prefix.ends_with("[direct") {
                        Some("direct")
                    } else {
                        None
                    };
                    if let Some(route) = route {
                        self.event(format_args!("s={serial} id={id} route.selected={route}"));
                    }
                }
            }
            let stage = if msg.starts_with("network: updated default interface") {
                Some("default_interface")
            } else if msg.starts_with("inbound/tun[") && msg.contains("started") {
                Some("tun_started")
            } else if msg.starts_with("clash-api: restful api listening") {
                Some("controller_listening")
            } else if msg.starts_with("sing-box started") {
                Some("started")
            } else {
                None
            };
            if let Some(stage) = stage {
                self.event(format_args!("s={serial} core.stage={stage}"));
            }
        }
        if level.starts_with("ERROR")
            || level.starts_with("FATAL")
            || level.starts_with("PANIC")
            || level.starts_with("WARN")
        {
            let detail = reason(msg);
            let area = if msg.starts_with("dns:") {
                "dns"
            } else if msg.starts_with("inbound/") {
                "inbound"
            } else if msg.starts_with("outbound/") {
                "outbound"
            } else if msg.contains("connection:") {
                "connection"
            } else {
                "core"
            };
            let code = crate::journal::cause(msg).0;
            let severity = if level.starts_with("WARN") {
                "warn"
            } else if level.starts_with("FATAL") || level.starts_with("PANIC") {
                "fatal"
            } else {
                "error"
            };
            let transport = if msg.contains("1.0.0.1:443") || msg.contains("https://1.0.0.1/") {
                " doh=backup"
            } else if msg.contains("1.1.1.1:443") || msg.contains("https://1.1.1.1/") {
                " doh=primary"
            } else {
                ""
            };
            self.event(format_args!(
                "s={serial} id={id} {severity} source={area}{transport} reason={detail} status={code}"
            ));
        }
        if let Some(dns) = msg.strip_prefix("dns: ") {
            if dns.starts_with("match[") {
                let stage = if dns.contains("evaluate(remote") {
                    "primary"
                } else if dns.contains("route(backup") {
                    "backup"
                } else if dns.contains("=> predefined") {
                    "predefined"
                } else {
                    return;
                };
                self.event(format_args!("s={serial} id={id} dns.route={stage}"));
            } else if let Some(question) = dns
                .strip_prefix("exchange failed for ")
                .or_else(|| dns.strip_prefix("exchange "))
            {
                let mut fields = question.split_whitespace();
                let Some(host) = fields.next() else {
                    return;
                };
                if fields.next() != Some("IN") {
                    return;
                }
                let kind = fields
                    .next()
                    .and_then(crate::journal::question_type)
                    .unwrap_or("other");
                let action = if dns.starts_with("exchange failed") {
                    "failed"
                } else {
                    "query"
                };
                self.event(format_args!(
                    "s={serial} id={id} dns.{action} kind={kind} target={}",
                    self.endpoint(host)
                ));
            } else if let Some(answer) = dns
                .strip_prefix("exchanged ")
                .or_else(|| dns.strip_prefix("cached "))
            {
                let mut words = answer.split_whitespace();
                let (Some(name), Some(result)) = (words.next(), words.next()) else {
                    return;
                };
                if matches!(
                    result,
                    "NOERROR" | "NXDOMAIN" | "SERVFAIL" | "REFUSED" | "FORMERR" | "NOTIMP"
                ) {
                    self.event(format_args!(
                        "s={serial} id={id} dns.response code={result} cached={} target={}",
                        dns.starts_with("cached "),
                        self.endpoint(name)
                    ));
                }
            }
        }
    }
}

pub fn protocol(out: &serde_json::Value) -> &str {
    match out["type"].as_str() {
        Some(
            kind @ ("vless" | "vmess" | "trojan" | "shadowsocks" | "socks" | "http" | "hysteria2"
            | "tuic" | "anytls" | "hysteria" | "shadowtls" | "naive"),
        ) => kind,
        _ => "other",
    }
}

fn reason(raw: &str) -> &'static str {
    let line = raw.to_ascii_lowercase();
    let cert = line.contains("certificate") || line.contains("x509") || line.contains("cert_e_");
    if cert {
        if line.contains("expired")
            || line.contains("not yet valid")
            || line.contains("cert_e_expired")
        {
            if line.contains("is before") || line.contains("before the notbefore") {
                "cert_not_yet_valid"
            } else if line.contains("is after") || line.contains("after the notafter") {
                "cert_expired"
            } else {
                "cert_time_invalid"
            }
        } else if line.contains("unknown authority")
            || line.contains("untrusted")
            || line.contains("unknown ca")
            || line.contains("cert_e_chaining")
            || line.contains("not trusted")
        {
            "cert_untrusted"
        } else if line.contains("valid for")
            || line.contains("ip sans")
            || line.contains("not valid for")
            || line.contains("doesn't contain")
            || line.contains("name mismatch")
            || line.contains("cert_e_cn_no_match")
            || line.contains("principal name is incorrect")
        {
            "cert_name_mismatch"
        } else if line.contains("revoked") {
            "cert_revoked"
        } else if line.contains("reality") {
            "reality_verification"
        } else {
            "cert_other"
        }
    } else if line.contains("access is denied")
        || line.contains("permission denied")
        || line.contains("отказано в доступе")
    {
        "permission_denied"
    } else if line.contains("address already in use") || line.contains("only one usage") {
        "address_in_use"
    } else if line.contains("wintun")
        || line.contains("tun device")
        || line.contains("tun interface")
    {
        "tun_adapter"
    } else if line.contains("decode config") || line.contains("initialize outbound") {
        "configuration"
    } else if line.contains("reality verification") {
        "reality_verification"
    } else if line.contains("deadline exceeded")
        || line.contains("timed out")
        || line.contains("timeout")
    {
        "timeout"
    } else if line.contains("quic") {
        "quic"
    } else if line.contains("tls") || line.contains("handshake") {
        "handshake"
    } else if line.contains("reset by peer") || line.contains("forcibly closed") {
        "reset"
    } else if line.contains("unreachable") || line.contains("no route") {
        "unreachable"
    } else if line.contains("refused") {
        "refused"
    } else if line.contains("eof") {
        "eof"
    } else if line.contains("canceled") {
        "canceled"
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_stays_off_until_enabled_then_records_only_structured_events() {
        let dir = folder().unwrap();
        let file = dir.join(LOG);
        let journal = crate::journal::Journal::default();
        let debug = journal.debug();
        let raw = "INFO[0000] network: updated default interface PrivateNetwork, index 8\n\
            INFO[0000] clash-api: restful api listening at 127.0.0.1:55333\n\
            INFO[0000] sing-box started (0.18s)\n\
            DEBUG[0001] [12 1ms] dns: exchange www.google.com. IN AAAA\n\
            DEBUG[0001] [12 1ms] dns: match[1] => evaluate(remote)\n\
            DEBUG[0001] [12 1ms] dns: match[4] => route(backup)\n\
            ERROR[0001] [12 25ms] dns: exchange failed for www.google.com. IN AAAA: Post \"https://1.0.0.1/dns-query\": tls: failed to verify certificate: x509: certificate signed by unknown authority\n\
            ERROR[0002] [45 5s] dns: exchange failed for Private.example. IN A: context deadline exceeded\n\
            INFO[0002] [32 0ms] inbound/tun[in]: inbound packet connection to 203.0.113.12:443\n\
            DEBUG[0002] [32 1ms] router: sniffed protocol: quic, domain: private.example\n\
            INFO[0002] [32 1ms] outbound/vless[tunnel]: outbound connection to 1.1.1.1:443\n\
            ERROR[0002] [32 2ms] connection: x509: certificate is valid for hidden.example, not private.example\n\
            WARN[0003] vless://FAKEKEY@hidden.example:443?token=TOKEN https://private.example/config?token=FAKEKEY\n\
            FATAL[0003] outbound/fake[FAKEKEY]: C:\\Users\\PrivateUser\\profile.dat Authorization: Bearer FAKEKEY\n";
        journal.read(7, raw.as_bytes());
        assert!(!debug.enabled() && !file.exists());
        debug.start().unwrap();
        journal.read(7, raw.as_bytes());
        journal.clear();
        debug.stop().unwrap();
        let log = fs::read_to_string(&file).unwrap();
        for token in [
            "log.start",
            "core.stage=default_interface",
            "core.stage=controller_listening",
            "core.stage=started",
            "utc=",
            "s=7 id=12",
            "dns.route=primary",
            "dns.route=backup",
            "dns.failed kind=AAAA target=www.google.com",
            "doh=backup reason=cert_untrusted",
            "reason=timeout",
            "network=UDP port=443 target=ipv4#",
            "connection=tunnel network=TCP",
            "sniff=quic target=host#",
            "reason=cert_name_mismatch",
            "log.stop",
        ] {
            assert!(log.contains(token), "{token} missing from {log}");
        }
        let label = debug.endpoint("private.example");
        assert_eq!(log.matches(&label).count(), 2);
        for secret in [
            "private",
            "55333",
            "hidden",
            "203.0.113",
            "fakekey",
            "token",
            "profile.dat",
            "vless://",
            "https://",
            "bearer",
        ] {
            assert!(!log.to_lowercase().contains(secret));
        }
        journal.read(9, raw.as_bytes());
        assert_eq!(log, fs::read_to_string(&file).unwrap());
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn debug_rotation_replaces_previous_and_drains_queue() {
        let dir = folder().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(LOG);
        let previous = dir.join(PREVIOUS);
        fs::write(&previous, b"older").unwrap();
        File::create(&file).unwrap().set_len(MAX).unwrap();
        let debug = DebugLog::default();
        debug.start().unwrap();
        for i in 0..200 {
            debug.event(format_args!("event={i}"));
        }
        debug.stop().unwrap();
        assert_eq!(fs::metadata(&previous).unwrap().len(), MAX);
        let data = fs::read_to_string(&file).unwrap();
        assert!(
            data.contains("log.start")
                && data.contains("event=199")
                && data.ends_with("log.stop\r\n")
        );
        fs::remove_file(file).unwrap();
        fs::remove_file(previous).unwrap();
    }

    #[test]
    fn debug_separates_clock_errors_from_name_and_trust_failures() {
        for (msg,expected) in [
            ("x509: certificate has expired or is not yet valid: current time is before ...","cert_not_yet_valid"),
            ("x509: certificate has expired or is not yet valid: current time is after ...","cert_expired"),
            ("tls: failed to verify certificate: x509: certificate signed by unknown authority","cert_untrusted"),
            ("x509: cannot validate certificate for 1.1.1.1 because it doesn't contain any IP SANs","cert_name_mismatch"),
            ("TLS handshake timeout","timeout"),("REALITY verification failed","reality_verification")
        ] {assert_eq!(reason(msg),expected);}
        assert_eq!(
            protocol(&serde_json::json!({"type":"private.example"})),
            "other"
        );
    }
}
