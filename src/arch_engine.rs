//! Same desktop and controller on Arch. The installed Linux helper owns all
//! network processes. Its lifetime is bound to the private launcher connection.
use crate::{journal::Journal, profiles::R};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
include!("engine/mode.rs");
// Compile shared route fixtures without starting the native helper.
#[cfg(test)]
use std::net::IpAddr;
#[cfg(test)]
include!("engine/config.rs");
#[cfg(test)]
include!("engine/family.rs");
include!("engine/monitor.rs");
include!("engine/xray_kernel.rs");

const FAIL: &str = "Не удалось связаться с Panel. Запустите panel-vpn из меню Arch.";
pub fn admin() -> bool {
    true
} // TUN authorization is handled by polkit, never ShellExecute.
pub fn restore() -> R<()> {
    Ok(())
}
pub fn core_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn open(req: &Value) -> R<BufReader<TcpStream>> {
    let port = std::env::var("PANEL_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or(FAIL)?;
    let secret = std::env::var("PANEL_SESSION").map_err(|_| FAIL)?;
    let s = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(3),
    )
    .map_err(|_| FAIL)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|_| FAIL)?;
    s.set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|_| FAIL)?;
    let mut reader = BufReader::new(s);
    // Require proof of the launcher's identity before sending any profile data.
    let mut challenge = [0u8; 32];
    getrandom::getrandom(&mut challenge).map_err(|_| FAIL)?;
    use sha2::{Digest, Sha256};
    let challenge = format!("{:x}", Sha256::digest(challenge));
    let proof = |side: &str| {
        format!(
            "{:x}",
            Sha256::digest(format!("{side}:{challenge}:{secret}"))
        )
    };
    writeln!(reader.get_mut(), "{challenge} {}", proof("gui")).map_err(|_| FAIL)?;
    let mut response = String::new();
    reader
        .by_ref()
        .take(80)
        .read_line(&mut response)
        .map_err(|_| FAIL)?;
    if response.trim() != proof("host") {
        return Err(FAIL);
    }
    let s = reader.get_mut();
    s.set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|_| FAIL)?;
    let bytes = zeroize::Zeroizing::new(serde_json::to_vec(req).map_err(|_| FAIL)?);
    s.write_all(&bytes)
        .and_then(|_| s.write_all(b"\n"))
        .map_err(|_| FAIL)?;
    Ok(reader)
}

pub fn fetch(url: &str, limit: usize) -> R<String> {
    let mut body = String::new();
    open(&json!({"cmd":"https","url":url}))?
        .take((limit + 1) as u64)
        .read_to_string(&mut body)
        .map_err(|_| FAIL)?;
    if body.is_empty() || body.len() > limit {
        return Err("Не удалось загрузить подписку по HTTPS");
    }
    Ok(body)
}
pub fn exit_trace(port: u16) -> R<String> {
    let mut loc = String::new();
    open(&json!({"cmd":"exit-country","port":port}))?
        .take(7)
        .read_to_string(&mut loc)
        .map_err(|_| FAIL)?;
    if loc.len() != 6 || !loc.starts_with("loc=") {
        return Err(FAIL);
    }
    Ok(loc)
}
pub fn pid_path(pid: u32) -> R<String> {
    let mut path = String::new();
    open(&json!({"cmd":"pid","pid":pid}))?
        .take(4096)
        .read_to_string(&mut path)
        .map_err(|_| FAIL)?;
    if !path.starts_with('/') {
        return Err("Проверьте PID Linux");
    }
    Ok(path)
}

pub struct Core {
    pub port: u16,
    control: Controller,
    access: bool,
    link: TcpStream,
    alive: Arc<AtomicBool>,
    kernel: Kernel,
}
impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.link.shutdown(Shutdown::Write);
    }
}
impl Core {
    pub fn controller(&self) -> Controller {
        self.control.clone()
    }
    pub fn kernel(&self) -> Kernel {
        self.kernel
    }
    pub fn alive(&mut self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    pub fn zap_running(&self) -> bool {
        self.access
    }
    pub fn zap_lost(&mut self) -> bool {
        false
    }
    pub fn close(mut self) -> R<()> {
        let _ = self.link.shutdown(Shutdown::Write);
        let start = Instant::now();
        while self.alive() && start.elapsed() < Duration::from_secs(6) {
            thread::sleep(Duration::from_millis(40))
        }
        if self.alive() {
            return Err("Ядро не завершилось вовремя");
        }
        Ok(())
    }
    fn launch(
        req: Value,
        kernel: Kernel,
        log: Option<(Journal, u64)>,
        cancel: &AtomicBool,
    ) -> R<(Self, Vec<Option<u16>>)> {
        let mut reader = open(&req)?;
        let link = reader.get_ref().try_clone().map_err(|_| FAIL)?;
        let (send, recv) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            if reader.by_ref().take(16384).read_line(&mut line).is_ok() {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = send.send((reader, v));
                }
            }
        });
        let (mut input, info) = loop {
            if cancel.load(Ordering::Acquire) {
                let _ = link.shutdown(Shutdown::Both);
                return Err("Подключение отменено");
            }
            match recv.recv_timeout(Duration::from_millis(100)) {
                Ok(x) => break x,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(FAIL),
                _ => (),
            }
        };
        if info["ready"] != true {
            return Err(match info["reason"].as_str() {
                Some("auth") => "Запустите агент polkit и подтвердите запрос",
                Some("xray") => "Переустановите пакет Panel, не найден Xray",
                Some("busy") => "Интерфейс panel0 уже используется",
                _ if req["cmd"] == "access" => "Проверьте доступность TUN, nftables и sing-box",
                _ => "Проверьте профиль, sing-box и доступность TUN",
            });
        }
        link.set_read_timeout(None).map_err(|_| FAIL)?;
        let control = Controller {
            port: info["ctrl"].as_u64().ok_or(FAIL)? as u16,
            token: info["token"].as_str().ok_or(FAIL)?.into(),
        };
        let ports = serde_json::from_value(info["ports"].clone()).map_err(|_| FAIL)?;
        let alive = Arc::new(AtomicBool::new(true));
        let flag = alive.clone();
        thread::spawn(move || {
            if let Some((journal, serial)) = log {
                journal.read(serial, input)
            } else {
                let _ = std::io::copy(&mut input, &mut std::io::sink());
            }
            flag.store(false, Ordering::Release);
        });
        Ok((
            Self {
                port: info["port"].as_u64().unwrap_or_default() as u16,
                control,
                access: info["access"] == true,
                link,
                alive,
                kernel,
            },
            ports,
        ))
    }
    pub fn direct_access(settings: crate::zapret::Settings) -> R<Self> {
        let (session, _) = Self::launch(
            json!({"cmd":"access","access":settings.json()}),
            Kernel::SingBox,
            None,
            &AtomicBool::new(false),
        )?;
        if !session.zap_running() {
            return Err("Обновите пакет Panel целиком");
        }
        Ok(session)
    }
    pub fn probes(
        _: PathBuf,
        profiles: &[Value],
        locate: &[bool],
        kernel: Kernel,
    ) -> R<(Self, Vec<Option<u16>>)> {
        Self::launch(
            json!({"cmd":"probes","profiles":profiles,"locate":locate,"xray":kernel==Kernel::Xray}),
            kernel,
            None,
            &AtomicBool::new(false),
        )
    }
    pub fn start(
        _: PathBuf,
        profile: &Value,
        mode: Mode,
        kernel: Kernel,
        serial: u64,
        tx: Sender<Sample>,
        journal: Journal,
        latency_window: Option<usize>,
        locate: Option<crate::country::ExitProbe>,
        routes: &crate::routes::Rules,
        cancel: &AtomicBool,
    ) -> R<Self> {
        if mode == Mode::Proxy {
            return Err("Выберите VPN (TUN) или локальный прокси");
        }
        let kernel = kernel.effective(&profile["out"]);
        journal.debug().event(format_args!(
            "s={serial} linux.start kernel={} access={} locate={}",
            kernel.name(),
            mode == Mode::Tun && routes.zap.enabled,
            locate.is_some()
        ));
        let (core, _) = Self::launch(
            json!({"cmd":if mode==Mode::Tun{"tun"}else{"local"},"routes":routes.json(),
            "xray":kernel==Kernel::Xray,"locate":locate.is_some(),"out":profile["out"]}),
            kernel,
            Some((journal.clone(), serial)),
            cancel,
        )?;
        if mode == Mode::Tun && routes.zap.enabled && !core.zap_running() {
            return Err("Не удалось включить прямой доступ");
        }
        let tx2 = tx.clone();
        let stats = core.controller();
        thread::spawn(move || traffic(stats.port, stats.token, serial, tx2));
        if mode == Mode::Tun {
            let controller = core.controller();
            let journal = journal.clone();
            thread::spawn(move || controller.check_families(journal));
        }
        if let Some(hwnd) = latency_window {
            let controller = core.controller();
            let port = core.port;
            if let Some(probe) = locate {
                let log = journal.clone();
                thread::spawn(move || {
                    let verified = probe.check(port);
                    log.debug()
                        .event(format_args!("s={serial} exit.country verified={verified}"));
                    if verified {
                        crate::wake_window(hwnd);
                    }
                });
            }
            let alive = core.alive.clone();
            thread::spawn(move || {
                // Initial route installation can race the first probe. Retry a
                // failed connection once and stop immediately on disconnect.
                for attempt in 1..=2 {
                    if !alive.load(Ordering::Acquire) {
                        break;
                    }
                    let latency = controller.delay();
                    journal.debug().event(format_args!(
                        "s={serial} probe.https attempt={attempt} latency_ms={latency:?}"
                    ));
                    if !alive.load(Ordering::Acquire)
                        || tx.send(Sample::Latency(serial, latency)).is_err()
                    {
                        break;
                    }
                    crate::wake_window(hwnd);
                    if latency.is_some() || attempt == 2 {
                        break;
                    }
                    thread::sleep(Duration::from_secs(3));
                }
            });
        }
        Ok(core)
    }
}

#[cfg(test)]
mod arch_tests {
    use super::*;
    #[test]
    fn unavailable_google_retries_on_same_outbound() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let controller = Controller {
            port: listener.local_addr().unwrap().port(),
            token: "test".into(),
        };
        let test = thread::spawn(move || {
            for tag in ["tunnel", "probe2"] {
                for (target, status, body) in [
                    (CHECK_URL, "503 Service Unavailable", "{}"),
                    ("https%3A%2F%2F1.1.1.1%2F", "200 OK", r#"{"delay":73}"#),
                ] {
                    let mut stream = listener.accept().unwrap().0;
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut lines = BufReader::new(&stream).lines();
                    assert_eq!(
                        lines.next().unwrap().unwrap(),
                        format!("GET /proxies/{tag}/delay?timeout=5000&url={target} HTTP/1.0")
                    );
                    assert!(lines
                        .by_ref()
                        .map(Result::unwrap)
                        .take_while(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .iter()
                        .any(|s| s == "Authorization: Bearer test"));
                    let response=format!("HTTP/1.0 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len());
                    stream.write_all(response.as_bytes()).unwrap();
                }
            }
        });
        assert_eq!(controller.delay(), Some(73));
        assert_eq!(controller.check_profile(2), Some(73));
        test.join().unwrap();
    }
}
