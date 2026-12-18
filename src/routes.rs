//! Split routing for the TUN inbound only. Profile probes and DNS keep their
//! own outbound. Custom apps are stored by image path, never by a reusable PID.
#[cfg(windows)]
pub mod transfer;
use crate::profiles::R;
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path, sync::LazyLock};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    },
};

pub const CUSTOM: usize = 4;
pub const SELECTED: usize = 5;
pub const GROUPS: [&str; 6] = [
    "Браузеры",
    "Мессенджеры",
    "Нейросети",
    "Сервисы",
    "Свои",
    "Выбранные",
];
pub const PRESETS: [(&str, &str); 5] = [
    (
        "Для России",
        "Discord, Telegram, YouTube и нейросети через VPN",
    ),
    ("Только нейросети", "Все сервисы ИИ из каталога через VPN"),
    ("Браузеры через VPN", "Остальные программы напрямую"),
    ("Браузеры напрямую", "Остальные программы через VPN"),
    ("Весь трафик через VPN", "Снять все исключения"),
];

pub struct Entry {
    pub id: &'static str,
    pub group: usize,
    pub title: &'static str,
    pub names: &'static str,
    pub domains: &'static str,
}
pub static CATALOG: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    include_str!("../assets/routes.txt")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
        .map(|s| {
            let p: Vec<_> = s.split('|').collect();
            Entry {
                id: p[0],
                group: p[1].parse().unwrap(),
                title: p[2],
                names: p[3],
                domains: p[4],
            }
        })
        .collect()
});

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub zap: crate::zapret::Settings,
    pub only: bool,
    pub selected: BTreeSet<String>,
    pub custom: Vec<String>,
}

#[cfg(windows)]
fn image_path(pid: u32) -> R<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err("Не удалось открыть процесс. Проверьте PID или выберите EXE");
        }
        let mut buf = vec![0u16; 32768];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 {
            return Err("Путь к процессу недоступен. Выберите EXE");
        }
        String::from_utf16(&buf[..size as usize])
            .map_err(|_| "Не удалось прочитать путь к процессу")
    }
}

#[cfg(windows)]
fn local_exe(s: &str) -> bool {
    if cfg!(feature = "arch-desktop") {
        return s.starts_with('/') && s.len() <= 4096 && !s.chars().any(char::is_control);
    }
    let path = Path::new(s);
    path.is_absolute()
        && s.as_bytes().get(1) == Some(&b':')
        && !s.chars().any(char::is_control)
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

fn domain(s: &str) -> Option<String> {
    let name = s.trim_end_matches('.');
    let url::Host::Domain(host) = url::Host::parse(name).ok()? else {
        return None;
    };
    (host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }))
    .then_some(host)
}

#[cfg(windows)]
fn custom_key(raw: &str) -> R<String> {
    #[cfg(feature = "arch-desktop")]
    {
        let s = raw.trim().trim_matches('"');
        if let Ok(pid) = s.parse::<u32>() {
            return crate::engine::pid_path(pid);
        }
        let linux = s
            .strip_prefix("Z:")
            .or_else(|| s.strip_prefix("z:"))
            .map(|p| p.replace('\\', "/"))
            .unwrap_or_else(|| s.into());
        if local_exe(&linux) {
            return Ok(linux);
        }
        return domain(s).ok_or("Укажите PID, путь Linux или домен");
    }
    #[cfg(not(feature = "arch-desktop"))]
    {
        let s = raw.trim().trim_matches('"').trim();
        if s.is_empty() {
            return Err("Введите PID, путь к EXE или домен");
        }
        if s.bytes().all(|c| c.is_ascii_digit()) {
            let path = image_path(s.parse().map_err(|_| "Проверьте номер PID")?)?;
            if !local_exe(&path) {
                return Err("У этого процесса нет локального EXE");
            }
            return Ok(path);
        }
        if local_exe(s) {
            let path = Path::new(s);
            if !path.is_file() {
                return Err("Файл не найден. Проверьте путь к EXE");
            }
            let full = std::path::absolute(path).map_err(|_| "Проверьте путь к EXE")?;
            return Ok(full.to_string_lossy().replace('/', r"\"));
        }
        if s.to_ascii_lowercase().ends_with(".exe") {
            return Err("Укажите полный путь к EXE");
        }
        domain(s).ok_or("Нужен PID, полный путь к EXE или домен без https://")
    }
}

fn quote(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if r"\.+*?()|[]{}^$".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(windows)]
fn app_patterns(item: &Entry, patterns: &mut Vec<String>) {
    // Opera and GX both run opera.exe. Yandex uses the generic browser.exe.
    let folder = match item.id {
        "opera" => r"(?:Opera|Opera Stable)\\(?:[0-9.]+\\)?",
        "opera-gx" => r"Opera GX(?: Stable)?\\(?:[0-9.]+\\)?",
        "yandex" => r"YandexBrowser\\(?:Application\\)?(?:[0-9.]+\\)?",
        _ => "",
    };
    for name in item.names.split_ascii_whitespace() {
        patterns.push(format!(r"(?i)\\{folder}{}$", quote(name)));
    }
}

#[cfg(target_os = "linux")]
include!("../arch/core/apps.rs");

impl Rules {
    pub fn from_json(v: &Value) -> Self {
        let mut rules = Self {
            zap: crate::zapret::Settings::from_json(&v["zapret"]),
            ..Self::default()
        };
        for key in v["custom"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if (local_exe(key) || domain(key).as_deref() == Some(key))
                && !rules.custom.iter().any(|k| k == key)
            {
                rules.custom.push(key.to_owned());
            }
        }
        for key in v["selected"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if CATALOG.iter().any(|e| e.id == key) || rules.custom.iter().any(|k| k == key) {
                rules.selected.insert(key.to_owned());
            }
        }
        rules.only = v["only"] == true && !rules.selected.is_empty();
        rules
    }

    pub fn json(&self) -> Value {
        json!({"only":self.only,"selected":self.selected,"custom":self.custom,"zapret":self.zap.json()})
    }

    pub fn len(&self) -> usize {
        CATALOG.len() + self.custom.len()
    }

    pub fn key(&self, id: usize) -> &str {
        CATALOG
            .get(id)
            .map(|e| e.id)
            .unwrap_or_else(|| &self.custom[id - CATALOG.len()])
    }
    pub fn checked(&self, id: usize) -> bool {
        self.selected.contains(self.key(id))
    }

    pub fn set(&mut self, id: usize, checked: bool) {
        if id >= self.len() {
            return;
        }
        let key = self.key(id).to_owned();
        if checked {
            self.selected.insert(key);
        } else {
            self.selected.remove(&key);
        }
    }

    pub fn add(&mut self, raw: &str) -> R<usize> {
        let key = custom_key(raw)?;
        let lower = key.to_lowercase();
        let pos = if let Some(i) = self.custom.iter().position(|k| k.to_lowercase() == lower) {
            i
        } else {
            if self.custom.len() >= 256 {
                return Err("Можно добавить до 256 своих правил");
            }
            self.custom.push(key);
            self.custom.len() - 1
        };
        let id = CATALOG.len() + pos;
        self.set(id, true);
        Ok(id)
    }

    pub fn remove(&mut self, id: usize) {
        if id >= CATALOG.len() && id < self.len() {
            let key = self.custom.remove(id - CATALOG.len());
            self.selected.remove(&key);
        }
    }

    pub fn list(&self, group: usize, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        (0..self.len())
            .filter(|&id| {
                let item = CATALOG.get(id);
                if q.is_empty() {
                    return if group == SELECTED {
                        self.checked(id)
                    } else {
                        group == item.map_or(CUSTOM, |e| e.group)
                    };
                }
                self.key(id).to_lowercase().contains(&q)
                    || item.is_some_and(|e| {
                        e.title.to_lowercase().contains(&q)
                            || e.names.to_lowercase().contains(&q)
                            || e.domains.contains(&q)
                    })
            })
            .collect()
    }

    pub fn preset(&mut self, index: usize) {
        if index >= PRESETS.len() {
            return;
        }
        self.only = index < 3;
        self.selected = CATALOG
            .iter()
            .filter(|e| match index {
                0 => e.group == 2 || matches!(e.id, "discord" | "telegram" | "youtube"),
                1 => e.group == 2,
                2 | 3 => e.group == 0,
                _ => false,
            })
            .map(|e| e.id.to_owned())
            .collect();
    }

    pub fn apply(&self, cfg: &mut Value) {
        self.apply_base(cfg);
        if !self.zap.enabled || cfg["inbounds"][0]["type"] != "tun" {
            return;
        }
        let out = cfg["outbounds"].as_array_mut().unwrap();
        if !out.iter().any(|o| o["tag"] == "direct") {
            out.push(json!({"type":"direct","tag":"direct"}));
        }
        let mut apps = Vec::new();
        let mut domains = Vec::new();
        for i in 0..crate::zapret::IDS.len() {
            let Some(dest) = self.zap.dest(i) else {
                continue;
            };
            let entry = crate::zapret::item(i);
            let mut patterns = Vec::new();
            app_patterns(entry, &mut patterns);
            if !patterns.is_empty() {
                apps.push(json!({"inbound":"in","process_path_regex":patterns,"action":"route","outbound":dest}));
            }
            domains.push(json!({"inbound":"in","domain_suffix":entry.domains.split_ascii_whitespace().collect::<Vec<_>>(),"action":"route","outbound":dest}));
        }
        cfg["route"]["find_process"] = json!(true);
        let rules = cfg["route"]["rules"].as_array_mut().unwrap();
        // Keep DNS interception first. Service-specific applications and domains
        // take precedence over a broad browser rule, never over DNS interception.
        let sniff = rules.remove(rules.iter().position(|r| r["action"] == "sniff").unwrap());
        rules.splice(1..1, apps.into_iter().chain([sniff]).chain(domains));
    }

    fn apply_base(&self, cfg: &mut Value) {
        if self.selected.is_empty() || cfg["inbounds"][0]["type"] != "tun" {
            return;
        }
        let mut patterns = Vec::new();
        let mut suffixes = BTreeSet::new();
        for i in 0..self.len() {
            if !self.checked(i) {
                continue;
            }
            if let Some(item) = CATALOG.get(i) {
                app_patterns(item, &mut patterns);
                suffixes.extend(item.domains.split_ascii_whitespace());
            } else {
                let key = self.key(i);
                if local_exe(key) {
                    let prefix = if cfg!(windows) { "(?i)" } else { "" };
                    patterns.push(format!("{prefix}^{}$", quote(key)));
                } else {
                    suffixes.insert(key);
                }
            }
        }
        if patterns.is_empty() && suffixes.is_empty() {
            return;
        }
        let (target, fallback) = if self.only {
            ("tunnel", "direct")
        } else {
            ("direct", "tunnel")
        };
        cfg["outbounds"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"direct","tag":"direct"}));
        cfg["route"]["final"] = json!(fallback);
        if !patterns.is_empty() {
            cfg["route"]["find_process"] = json!(true);
        }
        let rules = cfg["route"]["rules"].as_array_mut().unwrap();
        // Keep DNS interception first. A whole app can be routed immediately.
        // Service matches need the domain from HTTP, TLS or QUIC sniffing.
        if !patterns.is_empty() {
            rules.insert(1,json!({"inbound":"in","process_path_regex":patterns,"action":"route","outbound":target}));
        }
        if !suffixes.is_empty() {
            rules.push(
                json!({"inbound":"in","domain_suffix":suffixes,"action":"route","outbound":target}),
            );
            // A shared CDN address alone must never create a direct exception.
            if self.only {
                cfg["dns"]["reverse_mapping"] = json!(true);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::engine::{config, Mode};
    use std::{
        io::Write,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    #[test]
    fn zapret_before_browser_without_affecting_other_traffic() {
        let mut routes = Rules::default();
        routes.preset(2);
        routes.zap.enabled = true;
        let mut cfg = base(Mode::Tun);
        routes.apply(&mut cfg);
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "hijack-dns");
        let sniff = rules.iter().position(|v| v["action"] == "sniff").unwrap();
        for (domain, target) in [
            ("youtube.com", "direct"),
            ("discord.com", "direct"),
            ("chatgpt.com", "tunnel"),
            ("telegram.org", "tunnel"),
        ] {
            let i = rules
                .iter()
                .position(|v| {
                    v["domain_suffix"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|d| d == domain))
                })
                .unwrap();
            assert!(i > sniff && i < rules.len() - 1);
            assert_eq!(rules[i]["outbound"], target);
        }
        assert_eq!(cfg["route"]["final"], "direct");
        assert_eq!(
            cfg["outbounds"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["tag"] == "direct")
                .count(),
            1
        );
        assert_eq!(routes, Rules::from_json(&routes.json()));
        for mode in [Mode::Proxy, Mode::Local] {
            let mut cfg = base(mode);
            let unchanged = cfg.clone();
            routes.apply(&mut cfg);
            assert_eq!(cfg, unchanged);
        }
    }

    fn base(mode: Mode) -> Value {
        config(
            &json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":1080}),
            mode,
            19900,
            19901,
            "test",
        )
    }

    #[test]
    fn only_and_except_preserve_dns_and_other_modes() {
        let mut routes = Rules::default();
        for mode in [Mode::Tun, Mode::Proxy, Mode::Local] {
            let mut cfg = base(mode);
            routes.apply(&mut cfg);
            assert_eq!(cfg, base(mode));
        }
        routes.preset(0);
        assert!(routes.only);
        for id in [
            "telegram", "discord", "youtube", "openai", "claude", "gemini", "copilot", "grok",
        ] {
            assert!(routes.selected.contains(id));
        }
        for mode in [Mode::Proxy, Mode::Local] {
            let mut cfg = base(mode);
            routes.apply(&mut cfg);
            assert_eq!(cfg, base(mode));
        }
        for only in [true, false] {
            let mut cfg = base(Mode::Tun);
            routes.only = only;
            routes.apply(&mut cfg);
            assert_eq!(cfg["dns"]["final"], "remote");
            assert_eq!(cfg["dns"]["reverse_mapping"] == true, only);
            assert_eq!(
                cfg["route"]["final"],
                if only { "direct" } else { "tunnel" }
            );
            let r = &cfg["route"]["rules"];
            assert_eq!(r[0]["action"], "hijack-dns");
            assert!(r[1]["process_path_regex"].is_array());
            assert_eq!(r[2]["action"], "sniff");
            assert!(r[3]["domain_suffix"]
                .as_array()
                .unwrap()
                .contains(&json!("googlevideo.com")));
            for i in [1, 3] {
                assert_eq!(r[i]["outbound"], if only { "tunnel" } else { "direct" });
                assert_eq!(r[i]["inbound"], "in");
            }
        }
        routes.preset(4);
        assert_eq!(routes, Rules::default());
    }

    #[test]
    fn pid_becomes_stable_path_and_domains_are_validated() {
        let mut draft = Rules::default();
        let id = draft.add(&std::process::id().to_string()).unwrap();
        let path = std::env::current_exe().unwrap();
        assert_eq!(draft.add(path.to_str().unwrap()), Ok(id));
        assert_eq!(draft.custom.len(), 1);
        assert_eq!(
            quote(r"C:\Apps (1)\test+.exe"),
            r"C:\\Apps \(1\)\\test\+\.exe"
        );
        for bad in [
            "",
            "0",
            "999999999999",
            "file.exe",
            "https://example.com",
            "site.test/path",
            "*.com",
            "127.0.0.1",
            "a..com",
            "foo",
            "-bad.com",
            r"\\example.com\file.exe",
        ] {
            assert!(draft.add(bad).is_err(), "{bad}");
        }
        let site = draft.add("Example.COM.").unwrap();
        assert_eq!(draft.key(site), "example.com");
        assert_eq!(draft.add("example.com"), Ok(site));
        assert_eq!(draft.list(0, "example"), vec![site]);
        draft.only = true;
        assert_eq!(Rules::from_json(&draft.json()), draft);
        draft.remove(id);
        assert_eq!(draft.selected.len(), 1);
        draft.preset(1);
        assert_eq!(draft.custom, vec!["example.com"]);
        assert_eq!(draft.list(SELECTED, "example"), vec![id]);
        assert!(!draft.list(SELECTED, "").contains(&id));
        assert_eq!(draft.list(0, "яндекс").len(), 1);
    }

    fn core() -> Command {
        let mut cmd = Command::new(std::env::var_os("PANEL_TEST_CORE").expect("PANEL_TEST_CORE"));
        cmd.creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn packaged_core_accepts_every_template_and_custom_rules() {
        let mut draft = Rules::default();
        for index in 0..=PRESETS.len() {
            if index < PRESETS.len() {
                draft.preset(index);
            } else {
                for id in 0..CATALOG.len() {
                    draft.set(id, true);
                }
                draft.add("example.test").unwrap();
                draft.add(&std::process::id().to_string()).unwrap();
            }
            let mut cfg = base(Mode::Tun);
            draft.apply(&mut cfg);
            let mut child = core().args(["check", "-c", "stdin"]).spawn().unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(cfg.to_string().as_bytes())
                .unwrap();
            let result = child.wait_with_output().unwrap();
            assert!(result.status.success(), "preset {index}: {result:?}");
        }
    }

    // Exercise sing-box's actual process lookup, sniffing and fallback without
    // opening a TUN device. Both outbound tags terminate on local test sockets.
    #[test]
    #[ignore = "requires PANEL_TEST_CORE"]
    fn loopback_process_and_web_routes() {
        use std::{
            net::{TcpListener, TcpStream},
            thread,
            time::{Duration, Instant},
        };
        struct Guard(std::process::Child);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let bind = || TcpListener::bind("127.0.0.1:0").unwrap();
        let sockets = [bind(), bind()];
        for listener in &sockets {
            listener.set_nonblocking(true).unwrap();
        }
        for only in [true, false] {
            for by_process in [false, true] {
                let mut rules = Rules {
                    only,
                    ..Default::default()
                };
                if by_process {
                    rules.add(&std::process::id().to_string()).unwrap();
                } else {
                    rules.add("example.test").unwrap();
                }
                rules.zap.enabled = true;
                let mut cfg = base(Mode::Tun);
                rules.apply(&mut cfg);
                crate::engine::split_guard(&mut cfg, true);
                // Replace interfaces and outbound transports only. Keep the
                // actual rules and implicit final destination of the TUN config.
                let address = bind().local_addr().unwrap();
                cfg["inbounds"] = base(Mode::Local)["inbounds"].take();
                cfg["inbounds"][0]["listen_port"] = json!(address.port());
                for (i, s) in sockets.iter().enumerate() {
                    let tag = cfg["outbounds"][i]["tag"].clone();
                    cfg["outbounds"][i] = json!({"type":"socks","tag":tag,"server":"127.0.0.1","server_port":s.local_addr().unwrap().port()});
                }
                cfg["route"]
                    .as_object_mut()
                    .unwrap()
                    .remove("auto_detect_interface");
                cfg["experimental"]["clash_api"]["external_controller"] =
                    json!(bind().local_addr().unwrap().to_string());
                cfg["dns"] = base(Mode::Local)["dns"].take();
                let mut guard = Guard(core().args(["run", "-c", "stdin"]).spawn().unwrap());
                guard
                    .0
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(cfg.to_string().as_bytes())
                    .unwrap();
                for host in [
                    "app.example.test",
                    "unrelated.test",
                    "www.youtube.com",
                    "cdn.discordapp.com",
                    "chatgpt.com",
                    "web.telegram.org",
                    "rr1.googlevideo.com",
                    "notyoutube.com",
                ] {
                    let start = Instant::now();
                    let mut stream = loop {
                        if let Ok(stream) =
                            TcpStream::connect_timeout(&address, Duration::from_millis(100))
                        {
                            break stream;
                        }
                        assert!(start.elapsed() < Duration::from_secs(5), "startup failed");
                        thread::sleep(Duration::from_millis(10));
                    };
                    write!(stream,"CONNECT 192.0.2.1:80 HTTP/1.1\r\nHost: 192.0.2.1:80\r\n\r\nGET / HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
                    let chosen = loop {
                        if let Some(i) = sockets.iter().position(|s| s.accept().is_ok()) {
                            break i;
                        }
                        assert!(
                            start.elapsed() < Duration::from_secs(6),
                            "no outbound for {host}"
                        );
                        thread::sleep(Duration::from_millis(5));
                    };
                    let selected = by_process || host == "app.example.test";
                    let via_vpn = match host {
                        "www.youtube.com" | "rr1.googlevideo.com" | "cdn.discordapp.com" => false,
                        "chatgpt.com" | "web.telegram.org" => true,
                        _ => selected == only,
                    };
                    assert_eq!(
                        chosen == 0,
                        via_vpn,
                        "only={only} process={by_process} host={host}"
                    );
                }
            }
        }
    }
}
