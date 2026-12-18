//! A bounded, process-local connection journal. Never retain raw core log lines.
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    net::IpAddr,
    sync::{Arc, Mutex},
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

const CAPACITY: usize = 500;
const MAX_LINE: u64 = 8192;

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub time: String,
    pub host: String,
    pub port: Option<u16>,
    pub network: &'static str,
    pub family: &'static str,
    pub status: &'static str,
    pub detail: &'static str,
    pub error: bool,
    connection: Option<(u64, u32)>,
}

#[derive(Default)]
struct History {
    revision: u64,
    rows: VecDeque<Entry>,
}

#[derive(Default, Clone)]
pub struct Journal(Arc<Mutex<History>>);

fn clock() -> String {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

// Accept destinations only, never URL paths, userinfo, subscription keys or arbitrary log text.
fn host(input: &str) -> Option<String> {
    let name = input.trim_end_matches('.');
    if let Ok(ip) = name.parse::<IpAddr>() {
        return Some(ip.to_string());
    }
    if name.len() > 253
        || name.split('.').any(|part| {
            part.is_empty()
                || part.len() > 63
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
    {
        return None;
    }
    Some(name.to_ascii_lowercase())
}

fn destination(s: &str) -> Option<(String, u16)> {
    let (name, port) = s
        .split_whitespace()
        .next()?
        .trim_end_matches([':', ','])
        .rsplit_once(':')?;
    let name = name
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(name);
    Some((host(name)?, port.parse().ok()?))
}

fn strip_color(line: &str) -> String {
    let mut result = String::new();
    let mut parts = line.split("\x1b[");
    result.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((_, text)) = part.split_once('m') {
            result.push_str(text);
        }
    }
    result
}

// Render known causes instead of forwarding arbitrary, possibly sensitive core diagnostics.
fn cause(message: &str) -> (&'static str, &'static str) {
    let m = message.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    if has(&[
        "no such host",
        "nxdomain",
        "name error",
        "non-existent domain",
    ]) {
        (
            "Домен не найден",
            "DNS не нашёл адрес этого домена. Проверьте написание имени сайта.",
        )
    } else if has(&["timeout", "timed out", "deadline exceeded", "истекло время"])
        && has(&["dns:", "lookup ", "resolve ", "exchange failed"])
    {
        (
            "Тайм-аут DNS",
            "Сервер DNS не ответил вовремя. Повторите запрос или переподключитесь к VPN.",
        )
    } else if has(&["timeout", "timed out", "deadline exceeded", "истекло время"]) {
        (
            "Тайм-аут",
            "Время ожидания ответа истекло. Повторите попытку или выберите другой сервер.",
        )
    } else if has(&["refused", "отверг", "отказано в подключении"]) {
        (
            "Отказ в подключении",
            "Удалённый узел отклонил соединение. Проверьте доступность сервера и порт.",
        )
    } else if has(&["certificate", "x509:"]) {
        (
            "Ошибка сертификата",
            "Не удалось проверить сертификат TLS. Проверьте время Windows и настройки профиля.",
        )
    } else if has(&["handshake", "tls:", "reality verification"]) {
        (
            "Ошибка рукопожатия",
            "Не удалось согласовать защищённое соединение. Проверьте настройки TLS и профиль.",
        )
    } else if has(&[
        "access is denied",
        "permission denied",
        "отказано в доступе",
    ]) {
        (
            "Нет доступа",
            "Windows не разрешила операцию. Для TUN проверьте права администратора.",
        )
    } else if has(&[
        "authentication",
        "unauthorized",
        "invalid user",
        "invalid password",
        "bad credentials",
    ]) {
        (
            "Ошибка авторизации",
            "Сервер отклонил данные доступа. Проверьте подписку и обновите список серверов.",
        )
    } else if has(&["unreachable", "no route", "network is down", "недоступн"]) {
        (
            "Сеть недоступна",
            "Нет маршрута до узла. Проверьте сеть и доступность VPN-сервера.",
        )
    } else if has(&[
        "reset by peer",
        "forcibly closed",
        "connection reset",
        "принудительно разорвал",
    ]) {
        (
            "Соединение сброшено",
            "Удалённая сторона разорвала соединение до окончания передачи данных.",
        )
    } else if has(&[
        "eof",
        "broken pipe",
        "closed by peer",
        "err_connection_closed",
        "connection closed",
        "connection has been closed",
    ]) {
        (
            "Обрыв соединения",
            "Соединение прервалось во время передачи данных.",
        )
    } else if has(&["dns:", "lookup ", "resolve ", "exchange failed"]) {
        (
            "Ошибка DNS",
            "Не удалось получить IP-адрес. Проверьте доступность DNS через выбранный сервер.",
        )
    } else if has(&["rejected", "blocked", "prohibited"]) {
        (
            "Запрос отклонён",
            "Подключение отклонено сервером или правилом маршрутизации.",
        )
    } else if has(&["tun device", "tun interface", "wintun"]) {
        (
            "Ошибка TUN",
            "Не удалось открыть интерфейс TUN. Проверьте права и отключите другие VPN.",
        )
    } else if has(&["config", "decode", "invalid field"]) {
        (
            "Ошибка профиля",
            "Ядро не смогло прочитать параметры профиля. Попробуйте обновить подписку.",
        )
    } else if has(&["dial ", "open connection", "connectex:"]) {
        (
            "Сбой подключения",
            "Не удалось установить соединение с удалённым узлом через выбранный сервер.",
        )
    } else {
        ("Ошибка ядра","sing-box сообщил о сбое без распознанной причины. Проверьте профиль и повторите попытку.")
    }
}

impl History {
    fn add(
        &mut self,
        connection: Option<(u64, u32)>,
        host: String,
        port: Option<u16>,
        network: &'static str,
    ) -> &mut Entry {
        self.revision += 1;
        if self.rows.len() == CAPACITY {
            self.rows.pop_back();
        }
        self.rows.push_front(Entry {
            id: self.revision,
            connection,
            time: clock(),
            family: match host.parse::<IpAddr>() {
                Ok(IpAddr::V4(_)) => "IPv4",
                Ok(IpAddr::V6(_)) => "IPv6",
                Err(_) => "",
            },
            host,
            port,
            network,
            status: "Запрос",
            error: false,
            detail: "Ядро получило запрос на соединение. Загрузку страницы проверяет браузер.",
        });
        self.rows.front_mut().unwrap()
    }
    fn find(&mut self, key: Option<(u64, u32)>) -> Option<&mut Entry> {
        let key = key?;
        self.rows.iter_mut().find(|row| row.connection == Some(key))
    }
}

impl Journal {
    pub fn snapshot(&self, revision: &mut u64) -> Option<Vec<Entry>> {
        let log = self.0.lock().unwrap();
        if *revision == log.revision {
            return None;
        }
        *revision = log.revision;
        Some(log.rows.iter().cloned().collect())
    }
    pub fn clear(&self) {
        let mut log = self.0.lock().unwrap();
        log.rows.clear();
        log.revision += 1;
    }
    pub fn error(&self, message: &'static str) {
        let mut log = self.0.lock().unwrap();
        let row = log.add(None, "Panel".into(), None, "Panel");
        row.error = true;
        row.status = "Ошибка Panel";
        row.detail = message;
    }
    pub fn read(&self, serial: u64, input: impl Read) {
        let mut reader = BufReader::new(input);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let Ok(n) = reader.by_ref().take(MAX_LINE).read_until(b'\n', &mut buf) else {
                break;
            };
            if n == 0 {
                break;
            }
            if n as u64 == MAX_LINE && buf.last() != Some(&b'\n') {
                if reader.skip_until(b'\n').is_err() {
                    break;
                }
                continue;
            }
            self.line(serial, &String::from_utf8_lossy(&buf));
        }
    }
    fn line(&self, serial: u64, line: &str) {
        if ![
            "connection to ",
            "sniffed",
            "download finished",
            "ERROR",
            "FATAL",
            "WARN",
            "PANIC",
        ]
        .iter()
        .any(|token| line.contains(token))
        {
            return;
        }
        let clean = strip_color(line.trim());
        let Some((level, rest)) = clean.split_once("] ") else {
            return;
        };
        let error =
            level.starts_with("ERROR") || level.starts_with("FATAL") || level.starts_with("PANIC");
        let (key, msg) =
            if let Some((prefix, msg)) = rest.strip_prefix('[').and_then(|s| s.split_once("] ")) {
                let id = prefix
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<u32>().ok());
                (id.map(|id| (serial, id)), msg)
            } else {
                (None, rest)
            };
        if !error && !level.starts_with("WARN") {
            if msg.starts_with("inbound/") || msg.starts_with("outbound/") {
                let Some((_, dest)) = msg.split_once("connection to ") else {
                    return;
                };
                let Some((name, port)) = destination(dest) else {
                    return;
                };
                if port == 53 && msg.starts_with("inbound/tun") {
                    return;
                }
                let network = if msg.contains("packet connection") {
                    "UDP"
                } else {
                    "TCP"
                };
                let mut log = self.0.lock().unwrap();
                if msg.starts_with("outbound/") && log.find(key).is_some() {
                    return;
                }
                log.add(key, name, Some(port), network);
            } else if msg.starts_with("router: sniffed") {
                let Some(domain) = msg
                    .split_once("domain: ")
                    .and_then(|(_, v)| host(v.split(',').next()?.trim()))
                else {
                    return;
                };
                let mut log = self.0.lock().unwrap();
                if let Some(row) = log.find(key) {
                    if row.host.parse::<IpAddr>().is_ok() {
                        row.host = domain;
                        log.revision += 1;
                    }
                }
            } else if msg.contains("connection download finished") {
                let mut log = self.0.lock().unwrap();
                if let Some(row) = log.find(key).filter(|r| !r.error) {
                    row.status = "Завершено";
                    row.detail="Ядро завершило передачу. Содержимое страницы и HTTP-статус не проверяются.";
                    log.revision += 1;
                }
            }
            return;
        }
        if !error && !msg.contains("failed") && !msg.contains("error") {
            return;
        }
        let (status, detail) = cause(msg);
        let mut log = self.0.lock().unwrap();
        let row = if let Some(row) = log.find(key) {
            row
        } else if let Some(name) = msg
            .split_once("exchange failed for ")
            .and_then(|(_, s)| host(s.split_whitespace().next()?))
        {
            log.add(key, name, None, "DNS")
        } else if let Some((name, port)) = msg
            .split_once("connection to ")
            .and_then(|(_, s)| destination(s))
        {
            log.add(
                key,
                name,
                Some(port),
                if msg.contains("packet connection") {
                    "UDP"
                } else {
                    "TCP"
                },
            )
        } else {
            log.add(key, "sing-box".into(), None, "Ядро")
        };
        row.status = status;
        row.detail = detail;
        row.error = true;
        log.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connects_tun_errors_to_the_correct_domain_and_session() {
        let log = Journal::default();
        let first = "\x1b[36mINFO\x1b[0m[0000] [\x1b[38;5;101m42\x1b[0m 0ms] inbound/tun[in]: inbound connection to 192.0.2.3:443\n\
            DEBUG[0000] [42 1ms] router: sniffed protocol: tls, domain: Chat.Example.org\n\
            INFO[0000] [42 2ms] outbound/vless[tunnel]: outbound connection to 192.0.2.3:443\n";
        log.read(1, first.as_bytes());
        log.line(
            2,
            "INFO[0000] [42 0ms] inbound/mixed[in]: inbound connection to example.net:443",
        );
        log.line(1,"ERROR[0001] [42 1s] connection: open connection to 192.0.2.3:443 using outbound/vless[tunnel]: context deadline exceeded");
        log.line(
            1,
            "DEBUG[0001] [42 2s] connection: connection download finished",
        );
        let rows = log.snapshot(&mut 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].host, "chat.example.org");
        assert_eq!(rows[1].family, "IPv4");
        assert_eq!(rows[1].status, "Тайм-аут");
        assert!(rows[1].error && !rows[0].error);
        assert_eq!(rows[0].status, "Запрос");
    }

    #[test]
    fn accepts_destinations_not_credentials_or_request_paths() {
        let log = Journal::default();
        log.line(
            1,
            "INFO[0001] [1 0ms] inbound/mixed[in]: inbound connection from 127.0.0.1:1234",
        );
        for bad in [
            "https://abc:443",
            "abc@server:443",
            "host/token:443",
            "sub?token:443",
        ] {
            assert!(destination(bad).is_none());
        }
        log.line(
            1,
            "INFO[0001] [2 0ms] inbound/tun[in]: inbound packet connection to [2001:db8::1]:19302",
        );
        log.line(
            1,
            "ERROR[0002] [2 1s] failed: https://user:password@example.org/path?key=secret",
        );
        log.line(
            1,
            "ERROR[0002] [3 1s] dns: exchange failed for www.example.com. IN A: no such host",
        );
        let rows = log.snapshot(&mut 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].status, "Домен не найден");
        assert_eq!(rows[0].host, "www.example.com");
        assert_eq!(rows[1].network, "UDP");
        assert_eq!(rows[1].host, "2001:db8::1");
        assert_eq!(rows[1].family, "IPv6");
        assert_eq!(cause("net::ERR_CONNECTION_CLOSED").0, "Обрыв соединения");
        assert!(!format!("{rows:?}").contains("secret"));
    }

    #[test]
    fn journal_is_bounded_and_clearable() {
        let log = Journal::default();
        let text = format!(
            "ERROR[0000] {}\nERROR[0001] permission denied\n",
            "x".repeat(9000)
        );
        log.read(1, text.as_bytes());
        let mut rev = 0;
        assert_eq!(log.snapshot(&mut rev).unwrap().len(), 1);
        for _ in 0..CAPACITY + 10 {
            log.error("Ошибка");
        }
        assert_eq!(log.snapshot(&mut rev).unwrap().len(), CAPACITY);
        assert!(log.snapshot(&mut rev).is_none());
        log.clear();
        assert!(log.snapshot(&mut rev).unwrap().is_empty());
    }
}
