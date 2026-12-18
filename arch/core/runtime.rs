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
const XRAY: &str = "/usr/bin/xray";

#[derive(PartialEq, Copy, Clone)]
enum Mode {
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
            .stderr(Stdio::null());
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

fn probe(ctrl: Controller) {
    let reachable = |address: &str| {
        let url = format!("https://{address}/");
        ctrl.check(
            "tunnel",
            &url::form_urlencoded::byte_serialize(url.as_bytes()).collect::<String>(),
        )
        .is_some()
    };
    let ipv6 = thread::scope(|s| {
        let a = s.spawn(|| reachable("[2001:4860:4860::8888]"));
        reachable("[2606:4700:4700::1111]") || a.join().unwrap_or(true)
    });
    if !ipv6 && (reachable("1.1.1.1") || reachable("8.8.8.8")) && ctrl.use_ipv4() {
        println!("{}", json!({"ipv4":true}));
    }
}

fn report(ctrl: Controller) {
    if let Some(mut rd) = request(ctrl.port, &ctrl.token, "/traffic") {
        loop {
            let mut line = String::new();
            if rd
                .by_ref()
                .take(2048)
                .read_line(&mut line)
                .unwrap_or_default()
                == 0
            {
                break;
            }
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                println!(
                    "{}",
                    json!({"down":v["down"].as_u64().unwrap_or(0),"up":v["up"].as_u64().unwrap_or(0)})
                );
            }
        }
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

pub fn run(action: &str, v: &Value) -> R<Value> {
    let tun = action != "local";
    let out = profiles::outbound(&v["out"])?;
    let policy = rules(&v["routes"])?;
    let socket = listen()?;
    let ctrl = Controller {
        port: socket.local_addr().map_err(|_| START)?.port(),
        token: id()?,
    };
    let mut cfg = config(
        &out,
        if tun { Mode::Tun } else { Mode::Local },
        10808,
        ctrl.port,
        &ctrl.token,
    );
    cfg["log"] = json!({"level":"error"});
    prepare_endpoint(&mut cfg)?;
    if tun {
        cfg["inbounds"][0]["auto_redirect"] = json!(true);
        cfg["inbounds"][0]["interface_name"] = json!("panel0");
        policy.apply(&mut cfg);
        if policy.selected.is_empty() {
            full_tun_guard(&mut cfg);
        } else {
            split_guard(&mut cfg, direct_ipv4_only());
        }
    }
    if action == "check" {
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
    if v["xray"] == true {
        let (xray, ports) = bridge(&mut cfg, tun)?;
        let addr = ports
            .first()
            .ok_or("Для этого профиля выберите sing-box")?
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
    drop(socket);
    let mut child = Process::spawn(SING, &["run", "-c", "stdin"], &cfg)?;
    let start = Instant::now();
    loop {
        if !child.running() {
            return Err(if tun {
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
    println!("{}", json!({"ready":true}));
    let traffic = ctrl.clone();
    thread::spawn(move || report(traffic));
    if tun {
        let c = ctrl.clone();
        thread::spawn(move || probe(c));
    }
    thread::spawn(move || loop {
        println!("{}", json!({"delay":ctrl.delay()}));
        thread::sleep(Duration::from_secs(30));
    });
    while rx.recv_timeout(Duration::from_millis(200)).is_err() {
        if !child.running() || sidecar.as_mut().is_some_and(|p| !p.running()) {
            return Err("Ядро остановлено");
        }
    }
    Ok(json!({"stopped":true}))
}
