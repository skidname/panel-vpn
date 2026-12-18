use crate::{
    journal::Journal,
    profiles::{dir, load, save, wide, R},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    mem::{size_of, zeroed},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Networking::WinInet::*, System::JobObjects::*, UI::Shell::IsUserAnAdmin,
};

const PROXY: &str = "Не удалось переключить системный прокси";
const FAIL: &str = "Не удалось запустить ядро. Проверьте профиль и режим";
const RESTORE: &str = "Проверьте системный прокси в параметрах Windows";
const FILE: &str = "proxy-backup.dat";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Proxy,
    Tun,
    Local,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Proxy => "Системный прокси",
            Self::Tun => "VPN (TUN)",
            Self::Local => "Локальный прокси",
        }
    }
}
pub fn admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}
fn proxy_opts(set: Option<&Value>) -> R<Value> {
    unsafe {
        let mut options: [INTERNET_PER_CONN_OPTIONW; 3] = zeroed();
        options[0].dwOption = INTERNET_PER_CONN_FLAGS;
        options[1].dwOption = INTERNET_PER_CONN_PROXY_SERVER;
        options[2].dwOption = INTERNET_PER_CONN_PROXY_BYPASS;
        let mut size = size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32;
        let mut list = INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: size,
            pszConnection: null_mut(),
            dwOptionCount: 3,
            dwOptionError: 0,
            pOptions: options.as_mut_ptr(),
        };
        if let Some(data) = set {
            let mut server = wide(data["server"].as_str().ok_or(PROXY)?);
            let mut bypass = wide(data["bypass"].as_str().ok_or(PROXY)?);
            options[0].Value.dwValue = data["flags"].as_u64().ok_or(PROXY)? as u32;
            options[1].Value.pszValue = server.as_mut_ptr();
            options[2].Value.pszValue = bypass.as_mut_ptr();
            list.pOptions = options.as_mut_ptr();
            if InternetSetOptionW(
                null(),
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                (&list as *const INTERNET_PER_CONN_OPTION_LISTW).cast(),
                size,
            ) == 0
            {
                return Err(PROXY);
            }
            for n in [INTERNET_OPTION_SETTINGS_CHANGED, INTERNET_OPTION_REFRESH] {
                InternetSetOptionW(null(), n, null(), 0);
            }
            return Ok(Value::Null);
        }
        if InternetQueryOptionW(
            null(),
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            (&mut list as *mut INTERNET_PER_CONN_OPTION_LISTW).cast(),
            &mut size,
        ) == 0
        {
            return Err(PROXY);
        }
        unsafe fn take(w: *mut u16) -> String {
            if w.is_null() {
                return String::new();
            }
            let mut n = 0;
            while *w.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(w, n));
            GlobalFree(w.cast());
            s
        }
        Ok(
            json!({"flags":options[0].Value.dwValue,"server":take(options[1].Value.pszValue),"bypass":take(options[2].Value.pszValue)}),
        )
    }
}
pub fn restore() -> R<()> {
    let state = load(FILE)?;
    if state.is_null() {
        return Ok(());
    }
    let cur = proxy_opts(None)?;
    if cur["server"] == state["ours"] && cur["flags"].as_u64().unwrap_or(0) & 2 != 0 {
        proxy_opts(Some(&state["before"])).map_err(|_| RESTORE)?;
    }
    std::fs::remove_file(dir().join(FILE)).map_err(|_| RESTORE)
}
fn enable_proxy(port: u16) -> R<()> {
    restore()?;
    let addr = format!("127.0.0.1:{port}");
    let before = proxy_opts(None)?;
    if before["flags"].as_u64().unwrap_or(0) & 6 != 0 {
        return Err("Уже включён другой системный прокси или сценарий PAC");
    }
    save(FILE, &json!({"before":before,"ours":addr}))?;
    if proxy_opts(Some(&json!({"flags":PROXY_TYPE_DIRECT|PROXY_TYPE_PROXY,"server":addr,"bypass":"localhost;127.*;[::1];<local>"}))).is_err(){
  let _=restore();return Err(PROXY)
 }
    Ok(())
}
pub struct Core {
    child: Child,
    job: HANDLE,
    pub port: u16,
    proxy: bool,
}
unsafe impl Send for Core {}
impl Drop for Core {
    fn drop(&mut self) {
        if self.proxy {
            let _ = restore();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe {
            CloseHandle(self.job);
        }
    }
}
fn listen() -> R<TcpListener> {
    TcpListener::bind(("127.0.0.1", 0)).map_err(|_| FAIL)
}
// Resolve only the VPN endpoint on the physical network, before TUN changes
// Windows DNS. Keep SNI, Reality and transport settings and never change the saved profile.
fn prepare_endpoint(cfg: &mut Value) -> R<()> {
    let server = cfg["outbounds"][0]["server"]
        .as_str()
        .ok_or(FAIL)?
        .to_owned();
    if server.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let hostname = server.clone();
    thread::spawn(move || {
        let addrs = (hostname.as_str(), 0)
            .to_socket_addrs()
            .map(|list| list.map(|s| s.ip()).collect::<Vec<_>>());
        let _ = tx.send(addrs);
    });
    let ips = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "DNS не ответил при поиске VPN-сервера")?
        .map_err(|_| "Windows не нашла адрес VPN-сервера")?;
    apply_endpoint(cfg, &server, &ips)
}
fn apply_endpoint(cfg: &mut Value, server: &str, ips: &[IpAddr]) -> R<()> {
    match ips {
        [] => Err("У VPN-сервера нет доступных адресов"),
        [ip] => {
            let out = &mut cfg["outbounds"][0];
            if out["tls"]["enabled"] == true
                && out["tls"]["server_name"].as_str().is_none_or(str::is_empty)
            {
                out["tls"]["server_name"] = json!(server);
            }
            out["server"] = json!(ip);
            Ok(())
        }
        _ => {
            // Preserve all A/AAAA answers for sing-box's connection fallback.
            let strategy = if ips.iter().all(IpAddr::is_ipv4) {
                "ipv4_only"
            } else if ips.iter().all(IpAddr::is_ipv6) {
                "ipv6_only"
            } else {
                "prefer_ipv4"
            };
            cfg["dns"]["servers"]
                .as_array_mut()
                .ok_or(FAIL)?
                .push(json!({
                    "type":"hosts","tag":"endpoint","predefined":{(server):ips}
                }));
            cfg["outbounds"][0]["domain_resolver"] =
                json!({"server":"endpoint","strategy":strategy});
            Ok(())
        }
    }
}
pub fn config(out: &Value, mode: Mode, port: u16, ctrl: u16, token: &str) -> Value {
    let mut v = json!({"log":{"level":"debug","timestamp":false},"outbounds":[out],
 "inbounds":[{"type":"mixed","tag":"in","listen":"127.0.0.1","listen_port":port}],
 "route":{"final":"tunnel","default_domain_resolver":"base"},
 "dns":{"servers":[{"type":"local","tag":"base"}]},
 "experimental":{"clash_api":{"external_controller":format!("127.0.0.1:{ctrl}"),"secret":token}}});
    if mode == Mode::Tun {
        v["inbounds"] = json!([{"type":"tun","tag":"in","address":["172.29.55.1/30","fdfe:1234::1/126"],"auto_route":true,"strict_route":true,"stack":"mixed","dns_mode":"hijack"}]);
        v["route"]["auto_detect_interface"] = json!(true);
        // Read a domain hint for web traffic without overriding the packet destination.
        v["route"]["rules"] = json!([
            {"port":53,"action":"hijack-dns"},
            {"port":[80,443,8080,8443],"action":"sniff","sniffer":["tls","http","quic"],"timeout":"100ms"}
        ]);
        v["dns"]["servers"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"https","tag":"remote","server":"1.1.1.1","detour":"tunnel"}));
        v["dns"]["final"] = json!("remote");
        v["dns"]["optimistic"] = json!({"enabled":true,"timeout":"1m"});
        v["dns"]["timeout"] = json!("5s");
    }
    v
}
pub enum Sample {
    Traffic(u64, u64, u64),
    Latency(u64, Option<u64>),
}
fn request(port: u16, token: &str, path: &str) -> Option<BufReader<TcpStream>> {
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(if path == "/version" { 20 } else { 300 }),
    )
    .ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(8))).ok()?;
    sock.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    write!(sock,"GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n").ok()?;
    let mut reader = BufReader::new(sock);
    let mut line = String::new();
    reader.by_ref().take(1024).read_line(&mut line).ok()?;
    if !line.contains(" 200 ") {
        return None;
    }
    for _ in 0..64 {
        line.clear();
        reader.by_ref().take(4096).read_line(&mut line).ok()?;
        if line == "\r\n" {
            return Some(reader);
        }
    }
    None
}
fn traffic(ctrl: u16, key: String, serial: u64, tx: Sender<Sample>) {
    let Some(mut rd) = request(ctrl, &key, "/traffic") else {
        return;
    };
    loop {
        let mut line = String::new();
        if rd.by_ref().take(2048).read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            let data = Sample::Traffic(
                serial,
                v["down"].as_u64().unwrap_or(0),
                v["up"].as_u64().unwrap_or(0),
            );
            if tx.send(data).is_err() {
                break;
            }
        }
    }
}
pub fn core_path() -> PathBuf {
    std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("sing-box.exe")
}
impl Core {
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn close(mut self) -> R<()> {
        if self.proxy {
            restore()?;
            self.proxy = false;
        }
        Ok(())
    }
    pub fn start(
        exe: PathBuf,
        profile: &Value,
        mode: Mode,
        serial: u64,
        tx: Sender<Sample>,
        journal: Journal,
        measure: bool,
    ) -> R<Self> {
        if mode == Mode::Tun && !admin() {
            return Err("Для TUN откройте приложение от имени администратора");
        }
        if !exe.is_file() {
            return Err("Рядом с программой не найден sing-box.exe");
        }
        let first = listen()?;
        let second = listen()?;
        let port = first.local_addr().map_err(|_| FAIL)?.port();
        let ctrl = second.local_addr().map_err(|_| FAIL)?.port();
        let mut bytes = [0u8; 32];
        getrandom::getrandom(&mut bytes).map_err(|_| FAIL)?;
        let key = URL_SAFE_NO_PAD.encode(bytes);
        let mut cfg = config(&profile["out"], mode, port, ctrl, &key);
        prepare_endpoint(&mut cfg)?;
        let job = unsafe {
            let j = CreateJobObjectW(null(), null());
            if j.is_null() {
                return Err(FAIL);
            }
            let mut lim: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                j,
                JobObjectExtendedLimitInformation,
                (&lim as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                CloseHandle(j);
                return Err(FAIL);
            }
            j
        };
        let spawn = Command::new(&exe)
            .current_dir(exe.parent().unwrap())
            .args(["run", "-c", "stdin"])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(child) = spawn else {
            unsafe {
                CloseHandle(job);
            }
            return Err(FAIL);
        };
        let mut core = Self {
            child,
            job,
            port,
            proxy: false,
        };
        if unsafe { AssignProcessToJobObject(job, core.child.as_raw_handle()) } == 0 {
            return Err(FAIL);
        }
        let stderr = core.child.stderr.take().ok_or(FAIL)?;
        thread::spawn(move || journal.read(serial, stderr));
        drop(first);
        drop(second);
        {
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&cfg).map_err(|_| FAIL)?);
            core.child
                .stdin
                .take()
                .ok_or(FAIL)?
                .write_all(&bytes)
                .map_err(|_| FAIL)?;
        }
        let now = Instant::now();
        loop {
            if !core.alive() || now.elapsed() > Duration::from_secs(9) {
                return Err(FAIL);
            }
            if request(ctrl, &key, "/version").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(8));
        }
        if mode == Mode::Proxy {
            enable_proxy(port)?;
            core.proxy = true;
        }
        let tx2 = tx.clone();
        let key2 = key.clone();
        thread::spawn(move || traffic(ctrl, key2, serial, tx2));
        if measure {
            thread::spawn(move || {
                let latency=request(ctrl,&key,"/proxies/tunnel/delay?timeout=5000&url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204")
    .and_then(|rd|serde_json::from_reader::<_,Value>(rd.take(4096)).ok()).and_then(|v|v["delay"].as_u64());
                let _ = tx.send(Sample::Latency(serial, latency));
            });
        }
        Ok(core)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bootstrap_preserves_tls_and_tunneled_dns() {
        let out = json!({"type":"vless","tag":"tunnel","server":"node.example","server_port":443,
            "tls":{"enabled":true,"server_name":"sni.example","reality":{"enabled":true}}});
        let mut cfg = config(&out, Mode::Tun, 13000, 13001, "test");
        apply_endpoint(&mut cfg, "node.example", &["192.0.2.3".parse().unwrap()]).unwrap();
        assert_eq!(cfg["outbounds"][0]["server"], "192.0.2.3");
        assert_eq!(cfg["outbounds"][0]["tls"], out["tls"]);
        assert_eq!(out["server"], "node.example");
        assert_eq!(cfg["dns"]["final"], "remote");
        assert_eq!(cfg["dns"]["servers"][1]["detour"], "tunnel");
        assert_eq!(cfg["route"]["rules"][0]["action"], "hijack-dns");
        assert_eq!(cfg["inbounds"][0]["strict_route"], true);
    }

    #[test]
    fn bootstrap_keeps_all_candidates_on_dual_stack() {
        let out = json!({"type":"socks","tag":"tunnel","server":"node.example","server_port":1080});
        let mut cfg = config(&out, Mode::Local, 13000, 13001, "test");
        assert!(apply_endpoint(&mut cfg, "node.example", &[]).is_err());
        let ips = ["2001:db8::1".parse().unwrap(), "192.0.2.1".parse().unwrap()];
        apply_endpoint(&mut cfg, "node.example", &ips).unwrap();
        assert_eq!(
            cfg["dns"]["servers"][1]["predefined"]["node.example"],
            json!(ips)
        );
        assert_eq!(cfg["outbounds"][0]["domain_resolver"]["server"], "endpoint");
        assert_eq!(cfg["outbounds"][0]["server"], "node.example");
    }
}
