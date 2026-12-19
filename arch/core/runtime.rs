use crate::{
    profiles::{self, R},
    rules,
};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const START: &str = "Не удалось запустить сетевое ядро. Проверьте профиль и установку.";
const FAIL: &str = START;
const IFACE: &str = "Нет сетевого интерфейса для Xray";
const SING: &str = "/usr/bin/sing-box";
const XRAY: &str = "/usr/lib/panel-vpn/xray";
const TUN_OUTPUT_MARK: u32 = 0x2024;

#[derive(PartialEq, Copy, Clone)]
pub enum Mode {
    Tun,
    Local,
}
fn listen() -> R<TcpListener> {
    TcpListener::bind(("127.0.0.1", 0)).map_err(|_| START)
}
fn interface(ip: IpAddr) -> Option<String> {
    let out = Command::new("/usr/bin/ip")
        .env_clear()
        .args(["-j", "route", "get", &ip.to_string()])
        .output()
        .ok()?;
    let result: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(result[0]["dev"].as_str()?.to_owned())
}
include!("../../src/engine/config.rs");
include!("../../src/engine/endpoint.rs");
include!("../../src/engine/family.rs");
include!("../../src/engine/probes.rs");
include!("../../src/engine/controller.rs");
include!("../../src/engine/xray_kernel.rs");
include!("../../src/engine/xray_config.rs");

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            unsafe {
                libc::kill(self.0.id() as i32, libc::SIGTERM);
            }
            for _ in 0..50 {
                if let Ok(Some(_)) = self.0.try_wait() {
                    return;
                }
                thread::sleep(Duration::from_millis(40));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
impl Process {
    fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
    fn spawn(bin: &str, args: &[&str], cfg: &Value) -> R<Self> {
        let mut cmd = Command::new(bin);
        cmd.env_clear()
            .env("PATH", "/usr/bin")
            .current_dir("/")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let parent = std::process::id() as i32;
        // The helper also watches the GUI pipe. If the helper itself dies,
        // notify the child even if it is still starting up.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) != 0
                    || libc::getppid() != parent
                {
                    return Err(std::io::Error::from_raw_os_error(libc::EPIPE));
                }
                Ok(())
            });
        }
        let mut child = Process(cmd.spawn().map_err(|_| START)?);
        serde_json::to_writer(child.0.stdin.take().ok_or(START)?, cfg).map_err(|_| START)?;
        Ok(child)
    }
}

#[cfg(test)]
pub fn configuration_for_test() -> Value {
    config(
        &json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":4444}),
        Mode::Tun,
        0,
        9999,
        "test",
    )
}

// Serialize the short teardown/startup overlap when switching between
// standalone and paired operation. The kernel releases this lock on exit.
fn session_lock() -> R<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open("/proc/self/exe").map_err(|_| START)?;
    for _ in 0..75 {
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(f);
        }
        thread::sleep(Duration::from_millis(40));
    }
    Err("Интерфейс panel0 уже используется")
}

pub fn run(action: &str, v: &Value) -> R<Value> {
    let tun = matches!(action, "tun" | "check");
    let standalone = matches!(action, "access" | "check-access");
    let _session = if matches!(action, "tun" | "access") {
        Some(session_lock()?)
    } else {
        None
    };
    if _session.is_some() && std::path::Path::new("/sys/class/net/panel0").exists() {
        return Err("Интерфейс panel0 уже используется");
    }
    let socket = listen()?;
    let ctrl = Controller {
        port: socket.local_addr().map_err(|_| START)?.port(),
        token: id()?,
    };
    let mut listeners = Vec::new();
    let mut ports = Vec::<Option<u16>>::new();
    let mut reserve = || -> R<u16> {
        let sock = listen()?;
        let port = sock.local_addr().map_err(|_| START)?.port();
        listeners.push(sock);
        Ok(port)
    };
    let mut port = 10808;
    let mut paired = false;
    let mut cfg = if standalone {
        port = 0;
        crate::access::standalone(
            crate::access::selected(&v["access"])?,
            ctrl.port,
            &ctrl.token,
        )
    } else if action == "probes" {
        let list = v["profiles"]
            .as_array()
            .filter(|l| (1..=6).contains(&l.len()))
            .ok_or(START)?;
        let entries = list.iter().map(profiles::outbound).collect::<R<Vec<_>>>()?;
        let mut cfg = probe_config(&entries, 0, ctrl.port, &ctrl.token);
        prepare_probes(&mut cfg);
        for i in 0..list.len() {
            let slot = if v["locate"][i] == true {
                let p = reserve()?;
                add_trace_route(&mut cfg, p, &format!("probe{i}"));
                Some(p)
            } else {
                None
            };
            ports.push(slot);
        }
        cfg
    } else {
        let out = profiles::outbound(&v["out"])?;
        let mut cfg = config(
            &out,
            if tun { Mode::Tun } else { Mode::Local },
            port,
            ctrl.port,
            &ctrl.token,
        );
        prepare_endpoint(&mut cfg)?;
        cfg
    };
    if tun {
        cfg["inbounds"][0]["auto_redirect"] = json!(true);
        cfg["inbounds"][0]["auto_redirect_output_mark"] = json!(TUN_OUTPUT_MARK);
        cfg["inbounds"][0]["interface_name"] = json!("panel0");
        let policy = rules(&v["routes"])?;
        // Give fragmented ClientHello/QUIC and applications that write
        // after connect time to supply the hostname before the default rule.
        if !policy.selected.is_empty() || policy.zap.enabled {
            if let Some(sniff) = cfg["route"]["rules"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r["action"] == "sniff")
            {
                sniff["timeout"] = json!("600ms");
            }
        }
        policy.apply(&mut cfg);
        paired = policy.zap.enabled;
        if policy.selected.is_empty() && !paired {
            full_tun_guard(&mut cfg);
        } else {
            split_guard(&mut cfg, direct_ipv4_only());
            if paired {
                crate::access::apply(&mut cfg, policy.zap);
            }
        }
    }
    if tun && v["locate"] == true {
        port = reserve()?;
        add_trace_route(&mut cfg, port, "tunnel");
    }
    if matches!(action, "check" | "check-access") {
        let mut p = Process::spawn(SING, &["check", "-c", "stdin"], &cfg)?;
        if !p.0.wait().map_err(|_| START)?.success() {
            return Err(START);
        }
        return Ok(json!({"checked":true}));
    }
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        let _ = tx.send(());
    });
    if rx.try_recv().is_ok() {
        return Ok(json!({"stopped":true}));
    }
    let mut sidecar = None;
    let kernel = if v["xray"] == true {
        Kernel::Xray
    } else {
        Kernel::SingBox
    };
    if !standalone
        && cfg["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|out| kernel.effective(out) == Kernel::Xray)
    {
        let (xray, ports) = bridge_for(&mut cfg, tun, kernel)?;
        let addr = ports
            .first()
            .ok_or("Для этого профиля нет совместимого ядра")?
            .local_addr()
            .map_err(|_| START)?;
        drop(ports);
        let mut p = Process::spawn(XRAY, &["run", "-format", "json", "-c", "stdin:"], &xray)?;
        let start = Instant::now();
        while TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err() {
            if !p.running() || start.elapsed() > Duration::from_secs(4) {
                return Err("Проверьте установку и профиль Xray");
            }
            thread::sleep(Duration::from_millis(40));
        }
        sidecar = Some(p);
    }
    drop(listeners);
    drop(socket);
    let mut child = Process::spawn(SING, &["run", "-c", "stdin"], &cfg)?;
    let start = Instant::now();
    loop {
        if !child.running() {
            return Err(if tun || standalone {
                "Не удалось запустить TUN. Проверьте /dev/net/tun, nftables и профиль."
            } else {
                "Проверьте профиль и доступность порта 10808."
            });
        }
        if request(ctrl.port, &ctrl.token, "/version").is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(10) {
            return Err("Ядро не ответило. Проверьте поддержку Clash API в sing-box.");
        }
        if rx.recv_timeout(Duration::from_millis(50)).is_ok() {
            return Ok(json!({"stopped":true}));
        }
    }
    println!(
        "{}",
        json!({"ready":true,"access":paired||standalone,"token":ctrl.token,"ctrl":ctrl.port,"port":port,"ports":ports})
    );
    while rx.recv_timeout(Duration::from_millis(200)).is_err() {
        if !child.running() || sidecar.as_mut().is_some_and(|p| !p.running()) {
            return Err("Ядро остановлено");
        }
    }
    Ok(json!({"stopped":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extended_profiles_keep_their_own_transport_in_a_mixed_batch() {
        let mut a = json!({"type":"vless","tag":"tunnel","server":"127.0.0.1","server_port":80,
            "uuid":"00000000-0000-4000-8000-000000000001"});
        let normal = a.clone();
        a["transport"] = json!({"type":"xhttp","mode":"auto","path":"/","host":""});
        let mut b = normal.clone();
        b["encryption"] = json!("mlkem768x25519plus.test");
        b["transport"] = json!({"type":"ws","path":"/ws"});
        let entries = [
            normal,
            profiles::outbound(&a).unwrap(),
            profiles::outbound(&b).unwrap(),
        ];
        let mut cfg = probe_config(&entries, 0, 9090, "test");
        let (xr, listeners) = bridge_for(&mut cfg, false, Kernel::SingBox).unwrap();
        assert_eq!(listeners.len(), 2);
        assert_eq!(cfg["outbounds"][0]["server_port"], 80);
        assert_eq!(xr["outbounds"][0]["streamSettings"]["network"], "xhttp");
        assert_eq!(
            xr["outbounds"][1]["settings"]["encryption"],
            b["encryption"]
        );
        assert!(!cfg.to_string().contains("mlkem768x25519plus"));
        assert!(!cfg.to_string().contains("xhttp"));
    }
}
