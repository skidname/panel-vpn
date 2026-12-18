mod startup;
mod xray;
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
    sync::{atomic::AtomicBool, mpsc::Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Networking::WinInet::*, System::JobObjects::*, UI::Shell::IsUserAnAdmin,
};
pub use xray::Kernel;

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
pub(crate) fn process_job() -> R<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::FromRawHandle;
    unsafe {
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

        Ok(std::os::windows::io::OwnedHandle::from_raw_handle(j))
    }
}
pub struct Core {
    xray: Option<xray::Runtime>,
    zap: Option<crate::zapret::Runtime>,
    child: Child,
    _job: std::os::windows::io::OwnedHandle,
    pub port: u16,
    control: Controller,
    proxy: bool,
}
unsafe impl Send for Core {}
impl Drop for Core {
    fn drop(&mut self) {
        if self.proxy {
            let _ = restore();
        }
        drop(self.zap.take());
        drop(self.xray.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn listen() -> R<TcpListener> {
    TcpListener::bind(("127.0.0.1", 0)).map_err(|_| FAIL)
}
include!("engine/endpoint.rs");
include!("engine/config.rs");
include!("engine/family.rs");
pub enum Sample {
    Traffic(u64, u64, u64),
    Latency(u64, Option<u64>),
}
include!("engine/controller.rs");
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
impl Controller {
    fn check_families(&self, journal: Journal) {
        let reachable = |address: &str| {
            let url = format!("https://{address}/");
            let encoded: String = url::form_urlencoded::byte_serialize(url.as_bytes()).collect();
            let started = Instant::now();
            let delay = self.check("tunnel", &encoded);
            journal.debug().event(format_args!(
                "tun.probe endpoint={address} latency_ms={delay:?} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            delay.is_some()
        };
        let ipv6_ok = thread::scope(|scope| {
            let google = scope.spawn(|| reachable("[2001:4860:4860::8888]"));
            let cloudflare = reachable("[2606:4700:4700::1111]");
            google.join().unwrap_or(true) || cloudflare
        });
        if !ipv6_ok && (reachable("1.1.1.1") || reachable("8.8.8.8")) {
            if self.use_ipv4() {
                journal.ipv4_fallback();
            } else {
                journal
                    .debug()
                    .event(format_args!("tun.ipv4_fallback switch_failed"));
            }
        }
    }
}

fn prepare_probes(cfg: &mut Value) {
    // Resolve each distinct server once per batch. A failed lookup must not
    // prevent the other profiles from being measured.
    let mut pending = std::collections::HashMap::<String, Vec<usize>>::new();
    for (i, p) in cfg["outbounds"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(host) = p["server"]
            .as_str()
            .filter(|s| s.trim_matches(['[', ']']).parse::<IpAddr>().is_err())
        {
            pending.entry(host.into()).or_default().push(i);
        }
    }
    thread::scope(|scope| {
        let jobs: Vec<_> = pending
            .into_iter()
            .map(|(host, ids)| {
                scope.spawn(move || {
                    let result = resolve_endpoint(&host);
                    (host, ids, result)
                })
            })
            .collect();
        for job in jobs {
            if let Ok((host, ids, Ok(ips))) = job.join() {
                for i in ids {
                    let _ = apply_endpoint(cfg, i, &host, &ips);
                }
            }
        }
    });
}

fn probe_config(profiles: &[Value], port: u16, ctrl: u16, key: &str) -> Value {
    let mut cfg = config(&profiles[0], Mode::Local, port, ctrl, key);
    // Only the authenticated loopback controller is listening. No proxy
    // listener, TUN interface, changes to Windows routes or system proxy.
    cfg["inbounds"] = json!([]);
    cfg["log"] = json!({"disabled":true});
    cfg["outbounds"] = Value::Array(
        profiles
            .iter()
            .enumerate()
            .map(|(index, out)| {
                let mut out = out.clone();
                out["tag"] = json!(format!("probe{index}"));
                out
            })
            .collect(),
    );
    cfg["route"]["final"] = json!("probe0");
    cfg
}

// A trace request must use the exact outbound being tested. This dedicated
// loopback listener accepts CONNECT only for the HTTPS location endpoint.
fn add_trace_route(cfg: &mut Value, port: u16, outbound: &str) {
    let tag = format!("trace-{port}");
    cfg["inbounds"].as_array_mut().unwrap().push(json!({
        "type":"http","tag":tag,"listen":"127.0.0.1","listen_port":port
    }));
    let rules = cfg["route"]
        .as_object_mut()
        .unwrap()
        .entry("rules")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .unwrap();
    rules.insert(0, json!({"inbound":tag,"action":"reject"}));
    rules.insert(0,json!({"inbound":tag,"domain":"www.cloudflare.com","port":443,"action":"route","outbound":outbound}));
}

impl Core {
    pub fn controller(&self) -> Controller {
        self.control.clone()
    }
    pub fn probes(
        exe: PathBuf,
        profiles: &[Value],
        locate: &[bool],
        kernel: Kernel,
    ) -> R<(Self, Vec<Option<u16>>)> {
        if profiles.is_empty() {
            return Err(FAIL);
        }
        let reservations: Vec<_> = (0..profiles.len())
            .map(|i| {
                if locate.get(i) == Some(&true) {
                    listen().ok()
                } else {
                    None
                }
            })
            .collect();
        let ports: Vec<_> = reservations
            .iter()
            .map(|r| r.as_ref()?.local_addr().ok().map(|a| a.port()))
            .collect();
        let core = Self::launch(
            exe,
            None,
            None,
            kernel,
            &AtomicBool::new(false),
            |port, ctrl, key| {
                let mut cfg = probe_config(profiles, port, ctrl, key);
                prepare_probes(&mut cfg);
                for (i, p) in ports.iter().enumerate() {
                    if let Some(p) = p {
                        add_trace_route(&mut cfg, *p, &format!("probe{i}"));
                    }
                }
                drop(reservations);
                Ok(cfg)
            },
        )?;
        Ok((core, ports))
    }
    pub fn zap_running(&self) -> bool {
        self.zap.is_some()
    }
    pub fn zap_lost(&mut self) -> bool {
        if self.zap.as_mut().is_some_and(|s| !s.running()) {
            self.zap.take();
            return true;
        }
        false
    }
    pub fn kernel(&self) -> Kernel {
        if self.xray.is_some() {
            Kernel::Xray
        } else {
            Kernel::SingBox
        }
    }
    pub fn alive(&mut self) -> bool {
        self.xray.as_mut().is_none_or(xray::Runtime::running)
            && matches!(self.child.try_wait(), Ok(None))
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
        kernel: Kernel,
        serial: u64,
        tx: Sender<Sample>,
        journal: Journal,
        latency_window: Option<usize>,
        locate: Option<crate::country::ExitProbe>,
        routes: &crate::routes::Rules,
        cancel: &AtomicBool,
    ) -> R<Self> {
        if mode == Mode::Tun && !admin() {
            return Err("Для TUN откройте приложение от имени администратора");
        }
        let zap = (mode == Mode::Tun && routes.zap.enabled).then_some(routes.zap);
        let full_tun = mode == Mode::Tun && routes.selected.is_empty() && zap.is_none();
        let started = Instant::now();
        journal.debug().event(format_args!(
            "s={serial} core.start mode={mode:?} full_tun={full_tun} admin={}",
            admin()
        ));
        let mut core = Self::launch(
            exe,
            Some((journal.clone(), serial)),
            zap,
            kernel,
            cancel,
            |port, ctrl, key| {
                let mut cfg = config(&profile["out"], mode, port, ctrl, key);
                let endpoint = prepare_endpoint(&mut cfg);
                journal.debug().event(format_args!(
                    "s={serial} endpoint.ready={} elapsed_ms={}",
                    endpoint.is_ok(),
                    started.elapsed().as_millis()
                ));
                endpoint?;
                routes.apply(&mut cfg);
                if full_tun {
                    full_tun_guard(&mut cfg);
                } else if mode == Mode::Tun {
                    let direct = direct_ipv4_only();
                    journal.debug().event(format_args!("s={serial} tun.split direct_ipv4_only={direct}"));
                    split_guard(&mut cfg, direct);
                }
                if mode == Mode::Tun && locate.is_some() {
                    add_trace_route(&mut cfg, port, "tunnel");
                }
                Ok(cfg)
            },
        )?;
        journal.debug().event(format_args!(
            "s={serial} core.ready elapsed_ms={}",
            started.elapsed().as_millis()
        ));
        if mode == Mode::Proxy {
            enable_proxy(core.port)?;
            core.proxy = true;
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
            thread::spawn(move || {
                let latency = controller.delay();
                journal.debug().event(format_args!(
                    "s={serial} probe.gstatic latency_ms={latency:?}"
                ));
                if tx.send(Sample::Latency(serial, latency)).is_ok() {
                    crate::wake_window(hwnd);
                    if let Some(probe) = locate.filter(|_| latency.is_some()) {
                        probe.check(port);
                    }
                }
            });
        }
        Ok(core)
    }

    fn launch(
        exe: PathBuf,
        log: Option<(Journal, u64)>,
        zap: Option<crate::zapret::Settings>,
        kernel: Kernel,
        cancel: &AtomicBool,
        build: impl FnOnce(u16, u16, &str) -> R<Value>,
    ) -> R<Self> {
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
        let mut cfg = build(port, ctrl, &key)?;
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(startup::CANCELLED);
        }
        let tun = cfg["inbounds"]
            .as_array()
            .is_some_and(|list| list.iter().any(|inbound| inbound["type"] == "tun"));
        let started = Instant::now();
        let job = process_job()?;
        let handle = job.as_raw_handle();
        let spawn = Command::new(&exe)
            .current_dir(exe.parent().unwrap())
            .args(["run", "-c", "stdin"])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(if log.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .spawn();
        let child = spawn.map_err(|e| {
            if let Some((journal, serial)) = &log {
                journal.debug().event(format_args!(
                    "s={serial} core.spawn_failed os_error={:?}",
                    e.raw_os_error()
                ));
            }

            FAIL
        })?;
        let mut core = Self {
            zap: None,
            xray: None,
            child,
            _job: job,
            port,
            control: Controller {
                port: ctrl,
                token: key.clone(),
            },
            proxy: false,
        };
        if unsafe { AssignProcessToJobObject(handle, core.child.as_raw_handle()) } == 0 {
            let err = unsafe { GetLastError() };
            if let Some((journal, serial)) = &log {
                journal
                    .debug()
                    .event(format_args!("s={serial} core.job_failed os_error={err}"));
            }
            return Err(FAIL);
        }
        if let Some((journal, serial)) = log.clone() {
            journal.debug().event(format_args!(
                "s={serial} core.spawned elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            let stderr = core.child.stderr.take().ok_or(FAIL)?;
            thread::spawn(move || journal.read(serial, stderr));
        }
        // sing-box is still waiting for its config on stdin. No direct
        // exception is installed if the companion cannot start.
        if let Some(settings) = zap {
            let root = exe.with_file_name("zapret");
            let result = crate::zapret::Runtime::start(&root, settings, Some(&cfg), handle);
            if let Some((journal, serial)) = &log {
                journal.debug().event(format_args!(
                    "s={serial} zapret.start ok={}",
                    result.is_ok()
                ));
            }
            core.zap = Some(result?);
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Err(startup::CANCELLED);
            }
        }
        if kernel == Kernel::Xray {
            let xr = xray::Runtime::start(
                exe.with_file_name("xray.exe"),
                &mut cfg,
                tun,
                handle,
                cancel,
            );
            if let Some((journal, serial)) = &log {
                journal.debug().event(format_args!(
                    "s={serial} xray.start ok={} active={}",
                    xr.is_ok(),
                    matches!(xr, Ok(Some(_)))
                ));
            }
            core.xray = xr?;
        }
        drop(first);
        drop(second);
        {
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&cfg).map_err(|_| FAIL)?);
            core.child
                .stdin
                .take()
                .ok_or(FAIL)?
                .write_all(&bytes)
                .map_err(|e| {
                    if let Some((journal, serial)) = &log {
                        journal.debug().event(format_args!(
                            "s={serial} core.config_failed os_error={:?}",
                            e.raw_os_error()
                        ));
                    }
                    FAIL
                })?;
        }
        if let Some((journal, serial)) = &log {
            journal.debug().event(format_args!(
                "s={serial} core.config_sent tun={tun} find_process={} elapsed_ms={}",
                cfg["route"]["find_process"] == true,
                started.elapsed().as_millis()
            ));
        }
        startup::wait(&mut core.child, &core.control, log.as_ref(), cancel, tun)?;
        if core.zap_lost() {
            return Err("«Запрет» остановился при запуске. Проверьте WinDivert");
        }
        Ok(core)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exit_route_is_limited_to_https_and_its_own_profile() {
        let out = json!({"type":"socks","tag":"tunnel","server":"node.example","server_port":1080});
        let mut cfg = probe_config(&[out.clone(), out], 9000, 9001, "secret");
        let ips = ["192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap()];
        for i in [0, 1] {
            apply_endpoint(&mut cfg, i, "node.example", &ips).unwrap();
            add_trace_route(&mut cfg, 9100 + i as u16, &format!("probe{i}"));
        }
        assert_ne!(
            cfg["outbounds"][0]["domain_resolver"],
            cfg["outbounds"][1]["domain_resolver"]
        );
        let rules = cfg["route"]["rules"].as_array().unwrap();
        for (i, pair) in rules.chunks_exact(2).rev().enumerate() {
            let listener = &cfg["inbounds"][i];
            assert_eq!(listener["listen"], "127.0.0.1");
            assert_eq!(pair[0]["inbound"], listener["tag"]);
            assert_eq!(pair[0]["domain"], "www.cloudflare.com");
            assert_eq!(pair[0]["port"], 443);
            assert_eq!(pair[0]["outbound"], cfg["outbounds"][i]["tag"]);
            assert_eq!(pair[1]["inbound"], listener["tag"]);
            assert_eq!(pair[1]["action"], "reject");
        }
    }
    #[test]
    fn probes_have_distinct_routes_and_no_system_listener() {
        let a = json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":1080});
        let mut b = a.clone();
        b["username"] = json!("second");
        let cfg = probe_config(&[a, b], 9000, 9001, "secret");
        assert_eq!(cfg["inbounds"], json!([]));
        assert_eq!(cfg["outbounds"][0]["tag"], "probe0");
        assert_eq!(cfg["outbounds"][1]["tag"], "probe1");
        assert_eq!(cfg["outbounds"][1]["username"], "second");
    }

    #[test]
    #[ignore = "requires PANEL_TEST_CORE pointing to sing-box.exe and access to www.gstatic.com"]
    fn measure_two_local_profiles() {
        // Each local SOCKS endpoint forwards only to the same fixed HTTPS check
        // destination. No installed profiles, TUN or system proxy changes.
        fn responder(delay: u64) -> Value {
            let socket = listen().unwrap();
            let port = socket.local_addr().unwrap().port();
            thread::spawn(move || {
                let (mut stream, _) = socket.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut header = [0; 2];
                stream.read_exact(&mut header).unwrap();
                assert_eq!(header[0], 5);
                stream.read_exact(&mut vec![0; header[1] as usize]).unwrap();
                stream.write_all(&[5, 0]).unwrap();
                let mut connect = [0; 4];
                stream.read_exact(&mut connect).unwrap();
                let length = match connect[3] {
                    1 => 4,
                    4 => 16,
                    3 => {
                        let mut b = [0];
                        stream.read_exact(&mut b).unwrap();
                        b[0] as usize
                    }
                    _ => panic!(),
                };
                stream.read_exact(&mut vec![0; length + 2]).unwrap();
                let mut remote = TcpStream::connect(("www.gstatic.com", 443)).unwrap();
                remote
                    .set_read_timeout(Some(Duration::from_secs(8)))
                    .unwrap();
                thread::sleep(Duration::from_millis(delay));
                stream
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 1, 187])
                    .unwrap();
                let mut up = remote.try_clone().unwrap();
                let mut read = stream.try_clone().unwrap();
                thread::spawn(move || {
                    let _ = std::io::copy(&mut read, &mut up);
                    let _ = up.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut remote, &mut stream);
            });
            json!({"type":"socks","server":"127.0.0.1","version":"5","server_port":port,"tag":"tunnel"})
        }
        let exe = PathBuf::from(std::env::var_os("PANEL_TEST_CORE").unwrap());
        let profiles = [responder(40), responder(550), json!({"type":"block"})];
        let (client, _) = Core::probes(exe, &profiles, &[], Kernel::SingBox).unwrap();
        let url = CHECK_URL;
        let a = client.control.check("probe0", url);
        let b = client.control.check("probe1", url);
        let c = client.control.check("probe2", url);
        eprintln!("loopback delay results {a:?}, {b:?}, {c:?}");
        assert!(a.is_some_and(|v| v >= 35));
        assert!(b.is_some_and(|v| v >= 540 && v > a.unwrap() + 150));
        assert!(c.is_none());
    }

    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn full_tun_configuration_passes_core_check() {
        let out = json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":1080});
        let mut cfg = config(&out, Mode::Tun, 19900, 19901, "test");
        full_tun_guard(&mut cfg);
        add_trace_route(&mut cfg, 19902, "tunnel");
        let rules = &cfg["route"]["rules"];
        assert_eq!(rules[2]["action"], "hijack-dns");
        assert_eq!(rules[3]["clash_mode"], "IPv4");
        assert_eq!(rules[3]["ip_version"], 6);
        assert_eq!(rules[3]["inbound"], "in");
        check_config(&cfg);
    }

    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn split_tun_with_one_rule_and_reality_passes_core_check() {
        let out = json!({
            "type":"vless", "tag":"tunnel", "server":"192.0.2.1", "server_port":443,
            "uuid":"00000000-0000-4000-8000-000000000001",
            "tls":{"enabled":true, "server_name":"example.test",
                "utls":{"enabled":true,"fingerprint":"chrome"},
                "reality":{"enabled":true,"public_key":URL_SAFE_NO_PAD.encode([37u8;32]),"short_id":"abcd"}}
        });
        for by_app in [true, false] {
            let mut cfg = config(&out, Mode::Tun, 19900, 19901, "test");
            let mut rules = crate::routes::Rules {
                only: true,
                ..Default::default()
            };
            if by_app {
                rules.set(0, true);
            } else {
                rules.add("example.test").unwrap();
            }
            assert_eq!(rules.selected.len(), 1);
            rules.apply(&mut cfg);
            split_guard(&mut cfg, true);
            assert_eq!(cfg["route"]["final"], "direct");
            check_config(&cfg);
        }
    }

    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn zapret_profiles_pass_core_check() {
        let out = json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":1080});
        for policy in [None, Some(true), Some(false)] {
            let mut cfg = config(&out, Mode::Tun, 19900, 19901, "test");
            let mut routes = crate::routes::Rules::default();
            if let Some(only) = policy {
                routes.only = only;
                routes.set(0, true);
            }
            routes.zap.enabled = true;
            routes.apply(&mut cfg);
            split_guard(&mut cfg, true);
            add_trace_route(&mut cfg, 19902, "tunnel");
            check_config(&cfg);
        }
    }

    fn check_config(cfg: &Value) {
        let mut child = Command::new(std::env::var_os("PANEL_TEST_CORE").unwrap())
            .args(["check", "-c", "stdin"])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(cfg.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    // Real sing-box rule matching with two simulated resolvers. Bind loopback
    // only: no TUN, system DNS, outbound requests or user profiles.
    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn split_dns_respects_both_ipv6_paths() {
        use std::net::UdpSocket;
        let exe = PathBuf::from(std::env::var_os("PANEL_TEST_CORE").unwrap());
        for only in [false,true] {
            for direct_off in [false,true] {
                let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
                sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let addr = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
                let core = Core::launch(exe.clone(),None,None,Kernel::SingBox,&AtomicBool::new(false),|port,ctrl,key|{
                    let mut cfg=config(&json!({"type":"direct","tag":"tunnel"}),Mode::Tun,port,ctrl,key);
                    let mut policy=crate::routes::Rules::default();
                    policy.add("a.example").unwrap();
                    policy.only=only;
                    policy.apply(&mut cfg);
                    split_guard(&mut cfg,direct_off);
                    cfg["inbounds"]=json!([{"type":"direct","network":"udp","tag":"in","listen":"127.0.0.1","listen_port":addr.port()}]);
                    cfg["route"].as_object_mut().unwrap().remove("auto_detect_interface");
                    cfg["route"]["rules"][0]=json!({"action":"hijack-dns"});
                    cfg["dns"]["servers"][1]=json!({"type":"hosts","tag":"remote","predefined":{
                        "a.example":["2001:db8::1","192.0.2.1"],"b.example":["2001:db8::2","192.0.2.2"]}});
                    cfg["dns"]["servers"][2]=json!({"type":"hosts","tag":"backup","predefined":{"a.example":"192.0.2.3"}});
                    check_config(&cfg);
                    Ok(cfg)
                }).unwrap();
                for tunnel_off in [false,true] {
                    if tunnel_off { assert!(core.controller().use_ipv4()); }
                    for letter in [b'a',b'b'] {
                        let blocked=if (letter==b'a')==only {tunnel_off} else {direct_off};
                        for typ in [28,1] {
                            let mut q=*b"\0\x01\x01\0\0\x01\0\0\0\0\0\0\x01a\x07example\0\0\x01\0\x01";
                            q[13]=letter;
                            q[24]=typ;
                            sock.send_to(&q,addr).unwrap();
                            let mut buf=[0u8;512];
                            sock.recv(&mut buf).unwrap();
                            assert_eq!((buf[3]&15,buf[7]),(0,u8::from(typ==1 || !blocked)),
                                "only={only} direct_off={direct_off} tunnel_off={tunnel_off} letter={letter} type={typ}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn dns_timeout_retry_and_ipv4_switch() {
        use std::net::UdpSocket;
        let bind = || {
            let s = UdpSocket::bind("127.0.0.1:0").unwrap();
            s.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
            s
        };
        let (primary, backup, client) = (bind(), bind(), bind());
        let addr = bind().local_addr().unwrap();
        let log = Journal::default();
        log.debug().start().unwrap();
        let exe = PathBuf::from(std::env::var_os("PANEL_TEST_CORE").unwrap());
        let core=Core::launch(exe,Some((log.clone(),1)),None,Kernel::SingBox,&AtomicBool::new(false),|port,ctrl,key|{
            let mut cfg=config(&json!({"type":"direct","tag":"tunnel"}),Mode::Tun,port,ctrl,key);
            full_tun_guard(&mut cfg);
            cfg["inbounds"]=json!([{"type":"direct","network":"udp","tag":"in","listen":"127.0.0.1","listen_port":addr.port()}]);
            cfg["route"].as_object_mut().unwrap().remove("auto_detect_interface");
            cfg["route"]["rules"][0]=json!({"action":"hijack-dns"});
            for (index,s) in [&primary,&backup].iter().enumerate(){
                let server=&mut cfg["dns"]["servers"][index+1];
                *server=json!({"type":"udp","tag":server["tag"],"server":"127.0.0.1","server_port":s.local_addr().unwrap().port()});
            }
            Ok(cfg)
        }).unwrap();
        let send = |name: u8, typ: u8| {
            let mut q = *b"\0\x01\x01\0\0\x01\0\0\0\0\0\0\x01a\x07example\0\0\x01\0\x01";
            q[1] = name;
            q[13] = name;
            q[24] = typ;
            client.send_to(&q, addr).unwrap();
        };
        // None simulates a black hole. An actual NXDOMAIN or NODATA is final.
        let reply = |socket: &UdpSocket, letter: u8, rcode: Option<u8>| {
            let mut q = [0u8; 512];
            let (len, peer) = socket.recv_from(&mut q).unwrap();
            assert!(len >= 27);
            assert_eq!(q[13], letter);
            let Some(code) = rcode else {
                return;
            };
            let mut answer = q[..27].to_vec();
            answer[2..4].copy_from_slice(&[0x81, 0x80 | code]);
            answer[6..12].fill(0);
            if code == 0 && q[24] == 1 {
                answer[7] = 1;
                answer.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 1]);
            }
            socket.send_to(&answer, peer).unwrap();
        };
        let receive = |letter: u8, code: u8, answers: u8| {
            let mut buf = [0u8; 512];
            let (len, _) = client.recv_from(&mut buf).unwrap();
            assert!(len >= 27);
            assert_eq!((buf[1], buf[3] & 15, buf[7]), (letter, code, answers));
        };
        send(b'a', 1);
        reply(&primary, b'a', Some(0));
        receive(b'a', 0, 1);
        send(b'b', 1);
        reply(&primary, b'b', Some(3));
        receive(b'b', 3, 0);
        send(b'c', 28);
        reply(&primary, b'c', Some(0));
        receive(b'c', 0, 0);
        send(b'd', 1);
        reply(&primary, b'd', Some(2));
        reply(&backup, b'd', Some(0));
        receive(b'd', 0, 1);
        send(b'e', 1);
        reply(&primary, b'e', None);
        reply(&backup, b'e', Some(0));
        receive(b'e', 0, 1);
        assert!(core.controller().use_ipv4());
        send(b'f', 28);
        receive(b'f', 0, 0);
        send(b'f', 1);
        reply(&primary, b'f', Some(0));
        receive(b'f', 0, 1);
        let mut rev = 0;
        for _ in 0..50 {
            if let Some(rows) = log.snapshot(&mut rev) {
                if rows
                    .iter()
                    .any(|r| r.host == "e.example" && !r.error && r.status == "Адрес получен")
                {
                    log.debug().stop().unwrap();
                    let file = crate::profiles::dir().join("Logs/Panel-debug.log");
                    let trace = std::fs::read_to_string(&file).unwrap();
                    std::fs::remove_file(file).unwrap();
                    let (_, retry) = trace.split_once("reason=timeout").expect("missing timeout");
                    let (_, answer) = retry
                        .split_once("dns.route=backup")
                        .expect("missing backup");
                    assert!(trace.contains("dns.route=primary"));
                    assert!(answer.contains("dns.answer kind=A target=host#"));
                    assert!(!trace.contains(".example"));
                    return;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "missing successful fallback in journal: {:?}",
            log.snapshot(&mut 0)
        );
    }

    #[test]
    fn chatgpt_dns_fallback_is_scoped_to_aaaa_in_tun() {
        let out = json!({"type":"socks","tag":"tunnel","server":"192.0.2.1","server_port":1080});
        for mode in [Mode::Proxy, Mode::Local, Mode::Tun] {
            let cfg = config(&out, mode, 13000, 13001, "test");
            assert_eq!(cfg["route"]["final"], "tunnel");
            if mode != Mode::Tun {
                assert!(cfg["dns"].get("rules").is_none());
                continue;
            }
            let rules = cfg["dns"]["rules"].as_array().unwrap();
            assert_eq!(
                rules.iter().filter(|r| r["action"] == "predefined").count(),
                1
            );
            let rule = &rules[0];
            assert_eq!(rule["query_type"], json!(["AAAA"]));
            assert_eq!(
                rule["domain_suffix"],
                json!([
                    "chatgpt.com",
                    "openai.com",
                    "oaistatic.com",
                    "oaiusercontent.com"
                ])
            );
            assert_eq!(rule["rcode"], "NOERROR");
            assert!(rule.get("answer").is_none());
            for server in &cfg["dns"]["servers"].as_array().unwrap()[1..] {
                assert_eq!(server["type"], "https");
                assert_eq!(server["detour"], "tunnel");
                assert!(server["server"].as_str().unwrap().parse::<IpAddr>().is_ok());
                assert_ne!(server["tls"]["insecure"], true);
            }
            assert_ne!(
                cfg["dns"]["servers"][1]["server"],
                cfg["dns"]["servers"][2]["server"]
            );
        }
    }

    #[test]
    fn bootstrap_preserves_tls_and_tunneled_dns() {
        let out = json!({"type":"vless","tag":"tunnel","server":"node.example","server_port":443,
            "tls":{"enabled":true,"server_name":"sni.example","reality":{"enabled":true}}});
        let mut cfg = config(&out, Mode::Tun, 13000, 13001, "test");
        apply_endpoint(&mut cfg, 0, "node.example", &["192.0.2.3".parse().unwrap()]).unwrap();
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
        assert!(apply_endpoint(&mut cfg, 0, "node.example", &[]).is_err());
        let ips = ["2001:db8::1".parse().unwrap(), "192.0.2.1".parse().unwrap()];
        apply_endpoint(&mut cfg, 0, "node.example", &ips).unwrap();
        assert_eq!(
            cfg["dns"]["servers"][1]["predefined"]["node.example"],
            json!(ips)
        );
        assert_eq!(cfg["outbounds"][0]["domain_resolver"]["server"], "endpoint");
        assert_eq!(cfg["outbounds"][0]["server"], "node.example");
    }
}
