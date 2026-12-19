//! A bounded, process-local connection journal. Never retain raw core log lines.
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

const CAPACITY: usize = 500;
const MAX_LINE: u64 = 8192;
const DNS_WINDOW: Duration = Duration::from_secs(10);
const DNS_RETRY: Duration = Duration::from_secs(5);

// A sing-box response summary contains the original name and RCODE but no
// query type. Only use it when the connection has one unambiguous question.
struct DnsQuery {
    at: Instant,
    name: String,
    kind: &'static str,
    failure: Option<u64>,
    backup: bool,
}

#[derive(Clone, Debug)]
struct DnsFault {
    session: u64,
    question: &'static str,
    at: Instant,
    terminal: bool,
}

pub(crate) fn question_type(text: &str) -> Option<&'static str> {
    [
        "A", "AAAA", "HTTPS", "SVCB", "PTR", "TXT", "SRV", "MX", "CNAME", "NS", "SOA",
    ]
    .into_iter()
    .find(|&q| q == text.trim_end_matches(':'))
}

fn dns_question(s: &str) -> Option<(String, &'static str)> {
    let mut fields = s.split_whitespace();
    let name = host(fields.next()?)?;
    let kind = if fields.next() == Some("IN") {
        fields.next().and_then(question_type)
    } else {
        None
    };
    Some((name, kind.unwrap_or("")))
}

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
    pub repeats: usize,
    dns: Option<DnsFault>,
    connection: Option<(u64, u32)>,
}

impl Entry {
    pub fn question(&self) -> &'static str {
        self.dns.as_ref().map_or("", |d| d.question)
    }
}

#[derive(Default)]
struct History {
    revision: u64,
    rows: VecDeque<Entry>,
    queries: HashMap<(u64, u32), DnsQuery>,
}

#[derive(Default, Clone)]
pub struct Journal(Arc<Mutex<History>>, crate::diagnostics::DebugLog);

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
pub(crate) fn cause(message: &str) -> (&'static str, &'static str) {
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
    } else if has(&["dns:"]) && has(&["context canceled", "context cancelled"]) {
        (
            "Запрос отменён",
            "Запрос DNS отменён до получения ответа. Это возможно при переподключении или закрытии приложения.",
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
            repeats: 1,
            dns: None,
            detail: "Ядро получило запрос на соединение. Загрузку страницы проверяет браузер.",
        });
        self.rows.front_mut().unwrap()
    }
    fn find(&mut self, key: Option<(u64, u32)>) -> Option<&mut Entry> {
        let key = key?;
        self.rows
            .iter_mut()
            .find(|row| row.connection == Some(key) && row.dns.is_none())
    }

    fn start_query(&mut self, key: (u64, u32), name: String, kind: &'static str) {
        if self.queries.len() >= CAPACITY {
            self.expire_queries();
            if self.queries.len() >= CAPACITY && !self.queries.contains_key(&key) {
                return;
            }
        }
        // Overlapping questions on one socket cannot be distinguished by
        // RCODE alone. Fall back to the typed resource records in that case.
        let overlap = self
            .queries
            .get(&key)
            .is_some_and(|q| q.at.elapsed() < DNS_RETRY);
        let old = self.queries.insert(
            key,
            DnsQuery {
                at: Instant::now(),
                name,
                kind: if overlap { "" } else { kind },
                failure: None,
                backup: false,
            },
        );
        if old.is_some_and(|q| q.backup && q.failure.is_some()) {
            self.revision += 1;
        }
    }

    fn expire_queries(&mut self) {
        self.queries.retain(|_, q| {
            let valid = q.at.elapsed() < DNS_RETRY;
            if !valid && q.backup && q.failure.is_some() {
                self.revision += 1;
            }
            valid
        });
    }

    fn dns_response(&mut self, key: (u64, u32), name: &str, code: &str) {
        let Some(q) = self.queries.get(&key) else {
            return;
        };
        if q.kind.is_empty() || !q.name.eq_ignore_ascii_case(name.trim_end_matches('.')) {
            return;
        }
        // A primary SERVFAIL may still be followed by a backup query.
        if !q.backup && !matches!(code, "NOERROR" | "NXDOMAIN") {
            return;
        }
        if q.backup
            && q.failure.is_none()
            && q.at.elapsed() < DNS_RETRY
            && !matches!(code, "NOERROR" | "NXDOMAIN")
        {
            // Neither SERVFAIL nor REFUSED needs to produce an ERROR line.
            // A final protocol error must still be visible to the user.
            let (query_name, kind) = (q.name.clone(), q.kind);
            let row = self.dns_failure(key.0, Some(key), query_name, kind);
            row.error = true;
            row.status = "Ошибка DNS";
            row.detail = "Основной и резервный DNS не смогли выполнить запрос.";
            return;
        }
        let q = self.queries.remove(&key).unwrap();
        let Some(id) = q.failure else { return };
        self.revision += 1;
        if !q.backup || q.at.elapsed() >= DNS_RETRY {
            return;
        }
        let Some(row) = self.rows.iter_mut().find(|row| row.id == id) else {
            return;
        };
        if let Some(d) = row.dns.as_mut() {
            d.terminal = code != "NOERROR";
        }
        match code {
            "NOERROR" => {
                // A CNAME points to a different owner. NODATA is also a
                // valid response, but neither proves the site was reached.
                row.status = "DNS ответил";
                row.detail = "Резервный DNS ответил без ошибки. Ответ может содержать другое имя или не содержать записей этого типа.";
                row.error = false;
            }
            "NXDOMAIN" => (row.status, row.detail) = cause("NXDOMAIN"),
            _ => {
                row.status = "Ошибка DNS";
                row.detail = "Основной DNS не смог выполнить запрос. Резервный DNS вернул ошибку.";
            }
        }
    }

    fn dns_failure(
        &mut self,
        serial: u64,
        key: Option<(u64, u32)>,
        name: String,
        question: &'static str,
    ) -> &mut Entry {
        let query = key.filter(|k| {
            self.queries.get(k).is_some_and(|q| {
                !question.is_empty()
                    && q.kind == question
                    && q.name == name
                    && q.at.elapsed() < DNS_RETRY
            })
        });
        let backup = query.filter(|k| self.queries[k].backup);
        let retry = backup.and_then(|k| self.queries.remove(&k)?.failure);
        // Primary and fallback failures belong to one user request.
        if let Some(i) = retry.and_then(|id| self.rows.iter().position(|row| row.id == id)) {
            self.rows[i].dns.as_mut().unwrap().terminal = true;
            return &mut self.rows[i];
        }
        self.add(key, name, None, "DNS");
        let row = self.rows.front_mut().unwrap();
        if let Some(q) = query.and_then(|k| self.queries.get_mut(&k)) {
            q.failure = Some(row.id);
        }
        row.family = match question {
            "A" => "IPv4",
            "AAAA" => "IPv6",
            _ => "",
        };
        row.dns = Some(DnsFault {
            session: serial,
            question,
            at: Instant::now(),
            terminal: backup.is_some(),
        });
        row
    }

    // Several questions can be multiplexed over one UDP connection. A later
    // answer for another name or address family must not clear a timeout.
    fn answered(&mut self, key: (u64, u32), question: &str, name: &str) {
        let Some(row) = self.rows.iter_mut().find(|row| {
            row.connection == Some(key)
                && row.question() == question
                && row.host.eq_ignore_ascii_case(name)
        }) else {
            return;
        };
        if (row.error || row.status == "DNS ответил")
            && row
                .dns
                .as_ref()
                .is_some_and(|d| !d.terminal && d.at.elapsed() < DNS_RETRY)
        {
            row.status = "Адрес получен";
            row.detail="После ошибки DNS получен ответ на повторный запрос. Доступность сайта проверяет приложение.";
            row.error = false;
            self.revision += 1;
        }
    }

    // Group for display only. Keep the individual attempts so a successful
    // retry can only update its own connection, even during a burst.
    fn display_rows(&self) -> Vec<Entry> {
        let mut result: Vec<Entry> = Vec::with_capacity(self.rows.len());
        let mut groups = HashMap::<_, (Instant, usize)>::new();
        for original in &self.rows {
            let mut row = original.clone();
            if let Some(d) = &row.dns {
                if row.error
                    && row
                        .connection
                        .and_then(|k| self.queries.get(&k))
                        .is_some_and(|q| q.backup && q.failure == Some(row.id))
                {
                    row.status = "Повтор DNS";
                    row.detail = "Panel повторяет запрос через резервный DNS.";
                    row.error = false;
                }
                let key = (d.session, original.host.as_str(), d.question, row.status);
                if let Some(&(last, index)) = groups.get(&key) {
                    if last.saturating_duration_since(d.at) < DNS_WINDOW {
                        result[index].repeats += 1;
                        continue;
                    }
                }
                groups.insert(key, (d.at, result.len()));
            }
            result.push(row);
        }
        result
    }
}

impl Journal {
    pub fn debug(&self) -> &crate::diagnostics::DebugLog {
        &self.1
    }
    pub fn snapshot(&self, revision: &mut u64) -> Option<Vec<Entry>> {
        let mut log = self.0.lock().unwrap();
        log.expire_queries();
        if *revision == log.revision {
            return None;
        }
        *revision = log.revision;
        Some(log.display_rows())
    }
    pub fn clear(&self) {
        let mut log = self.0.lock().unwrap();
        log.rows.clear();
        log.queries.clear();
        log.revision += 1;
    }
    pub fn error(&self, message: &'static str) {
        self.debug().event(format_args!("panel.error {message}"));
        let mut log = self.0.lock().unwrap();
        let row = log.add(None, "Panel".into(), None, "Panel");
        row.error = true;
        row.status = "Ошибка Panel";
        row.detail = message;
    }
    pub fn ipv4_fallback(&self) {
        self.debug()
            .event(format_args!("tun.ipv4_fallback enabled=true"));
        let mut log = self.0.lock().unwrap();
        let row = log.add(None, "Panel".into(), None, "TUN");
        row.family = "IPv4";
        row.status = "Переход на IPv4";
        row.detail="Две проверки IPv6 не прошли. До переподключения Panel использует IPv4 для трафика VPN.";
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
        let trace = self.debug();
        if !(trace.enabled() && (line.contains("dns: ") || line.contains("INFO")))
            && ![
                "connection to ",
                "sniffed",
                "download finished",
                "dns: exchange ",
                "dns: match[",
                "dns: exchanged ",
                "dns: cached ",
                "dns: optimistic ",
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
        let id = key.map(|(_, id)| id);
        trace.core(serial, id, msg, level);
        if !error && !level.starts_with("WARN") {
            if let Some(query) = msg.strip_prefix("dns: exchange ") {
                if let (Some(key), Some((name, kind))) = (key, dns_question(query)) {
                    self.0.lock().unwrap().start_query(key, name, kind);
                }
            } else if msg.starts_with("dns: match[") && msg.contains("=> route(backup") {
                if let Some(key) = key {
                    let mut log = self.0.lock().unwrap();
                    if let Some(q) = log.queries.get_mut(&key) {
                        q.backup = true;
                        if q.failure.is_some() {
                            log.revision += 1;
                        }
                    }
                }
            } else if let Some(answer) = msg
                .strip_prefix("dns: exchanged ")
                .or_else(|| msg.strip_prefix("dns: cached "))
                .or_else(|| msg.strip_prefix("dns: optimistic "))
            {
                let mut words = answer.split_whitespace();
                let (Some(key), Some(first), Some(name)) = (key, words.next(), words.next()) else {
                    return;
                };
                if level.starts_with("DEBUG")
                    && matches!(
                        name,
                        "NOERROR" | "NXDOMAIN" | "SERVFAIL" | "REFUSED" | "NOTIMP" | "FORMERR"
                    )
                {
                    self.0.lock().unwrap().dns_response(key, first, name);
                } else if let Some(kind) = question_type(first) {
                    if matches!(kind, "A" | "AAAA") && name.ends_with('.') {
                        if trace.enabled() {
                            trace.event(format_args!(
                                "s={serial} id={} dns.answer kind={kind} target={}",
                                id.unwrap_or(0),
                                trace.endpoint(name)
                            ));
                        }
                        self.0
                            .lock()
                            .unwrap()
                            .answered(key, kind, name.trim_end_matches('.'));
                    }
                }
            } else if msg.starts_with("inbound/") || msg.starts_with("outbound/") {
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
                if trace.enabled() {
                    let direction = if msg.starts_with("inbound/") {
                        "inbound"
                    } else if msg.starts_with("outbound/direct[") {
                        "direct"
                    } else if msg.contains("[tunnel]") {
                        "tunnel"
                    } else {
                        "outbound"
                    };
                    trace.event(format_args!("s={serial} id={} connection={direction} network={network} port={port} target={}",id.unwrap_or(0),trace.endpoint(&name)));
                }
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
                if trace.enabled() {
                    let protocol = if msg.contains("protocol: quic") {
                        "quic"
                    } else if msg.contains("protocol: tls") {
                        "tls"
                    } else if msg.contains("protocol: http") {
                        "http"
                    } else {
                        "other"
                    };
                    trace.event(format_args!(
                        "s={serial} id={} sniff={protocol} target={}",
                        id.unwrap_or(0),
                        trace.endpoint(&domain)
                    ));
                }
                let mut log = self.0.lock().unwrap();
                if let Some(row) = log.find(key) {
                    if row.host.parse::<IpAddr>().is_ok() {
                        row.host = domain;
                        log.revision += 1;
                    }
                }
            } else if msg.contains("connection download finished") {
                trace.event(format_args!(
                    "s={serial} id={} connection.finished",
                    id.unwrap_or(0)
                ));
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
        let dns = msg
            .strip_prefix("dns: exchange failed for ")
            .and_then(dns_question);
        let row = if let Some((name, question)) = dns {
            log.dns_failure(serial, key, name, question)
        } else if let Some(row) = log.find(key) {
            row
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
        row.detail = if status == "Сеть недоступна" && row.family == "IPv6" {
            "Для этого адреса нет маршрута IPv6. Проверьте доступность IPv4 и выбранный маршрут приложения."
        } else {
            detail
        };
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
    fn dns_bursts_and_retries_track_the_right_question() {
        let log = Journal::default();
        let failure = |session, id, domain: &str, kind: &str| {
            log.line(session,&format!(
            "ERROR[0001] [{id} 1s] dns: exchange failed for {domain}. IN {kind}: context deadline exceeded"))
        };
        for id in 1..=12 {
            failure(1, id, "dns.msftncsi.com", "A");
        }
        failure(1, 12, "dns.msftncsi.com", "AAAA");
        failure(1, 12, "dns.google", "A");
        failure(2, 12, "dns.msftncsi.com", "A");
        let rows = log.snapshot(&mut 0).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3].repeats, 12);
        assert_eq!(rows[2].family, "IPv6");
        log.line(
            1,
            "INFO[0001] [12 2s] dns: exchanged A dns.msftncsi.com. 30 IN A 192.0.2.1",
        );
        let rows = log.snapshot(&mut 0).unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[4].repeats, 11);
        assert_eq!(rows[3].status, "Адрес получен");
        assert!(!rows[3].error);
        assert!(rows[..3].iter().all(|r| r.error));
        log.clear();
        failure(1, 8, "example.org", "A");
        log.0.lock().unwrap().rows[0].dns.as_mut().unwrap().at -= DNS_WINDOW;
        failure(1, 9, "example.org", "A");
        assert_eq!(log.snapshot(&mut 0).unwrap().len(), 2);
    }

    fn pending(log: &Journal, id: u32, kind: &str) {
        let input = format!("DEBUG[0000] [{id} 0ms] dns: exchange weu.discord.media. IN {kind}\n\
            ERROR[0002] [{id} 1.50s] dns: exchange failed for weu.discord.media. IN {kind}: context deadline exceeded\n\
            DEBUG[0002] [{id} 1.50s] dns: match[7] => route(backup,timeout=2.5s)\n");
        log.read(9, input.as_bytes());
    }

    #[test]
    fn backup_accepts_cname_and_nodata_without_claiming_an_ip() {
        let log = Journal::default();
        pending(&log, 10, "A");
        pending(&log, 11, "AAAA");
        let mut rev = 0;
        let rows = log.snapshot(&mut rev).unwrap();
        assert!(rows.iter().all(|r| !r.error && r.status == "Повтор DNS"));
        log.line(
            9,
            "DEBUG[0002] [10 1.53s] dns: exchanged weu.discord.media NOERROR 60",
        );
        log.line(9, "INFO[0002] [10 1.53s] dns: exchanged CNAME weu.discord.media. 60 IN CNAME voice.example.");
        log.line(
            9,
            "INFO[0002] [10 1.53s] dns: exchanged A voice.example. 60 IN A 192.0.2.42",
        );
        let rows = log.snapshot(&mut rev).unwrap();
        assert_eq!(rows[1].status, "DNS ответил");
        assert_eq!(rows[0].status, "Повтор DNS");
        log.line(
            9,
            "DEBUG[0002] [11 1.53s] dns: cached weu.discord.media NOERROR 60",
        );
        let rows = log.snapshot(&mut rev).unwrap();
        assert!(rows.iter().all(|r| !r.error && r.status == "DNS ответил"));
    }

    #[test]
    fn failed_and_missing_retries_stay_visible() {
        let log = Journal::default();
        pending(&log, 10, "A");
        pending(&log, 11, "AAAA");
        log.line(9, "ERROR[0004] [10 4s] dns: exchange failed for weu.discord.media. IN A: context deadline exceeded");
        log.line(
            9,
            "DEBUG[0004] [10 4s] dns: exchanged weu.discord.media NOERROR 30",
        );
        log.line(
            9,
            "INFO[0004] [10 4s] dns: exchanged A weu.discord.media. 30 IN A 192.0.2.42",
        );
        log.line(
            8,
            "DEBUG[0004] [11 4s] dns: exchanged weu.discord.media NOERROR 30",
        );
        log.line(
            9,
            "DEBUG[0004] [11 4s] dns: exchanged steam.example NOERROR 30",
        );
        let mut rev = 0;
        let rows = log.snapshot(&mut rev).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[1].error && rows[1].repeats == 1);
        assert_eq!(rows[0].status, "Повтор DNS");
        log.0.lock().unwrap().queries.get_mut(&(9, 11)).unwrap().at -= DNS_RETRY;
        let rows = log.snapshot(&mut rev).unwrap();
        assert!(rows.iter().all(|r| r.error && r.status == "Тайм-аут DNS"));
        pending(&log, 12, "A");
        log.line(
            9,
            "DEBUG[0005] [12 2s] dns: exchanged weu.discord.media NXDOMAIN 45",
        );
        let rows = log.snapshot(&mut rev).unwrap();
        assert!(rows[0].error && rows[0].status == "Домен не найден");
        log.clear();
        assert!(log.0.lock().unwrap().queries.is_empty());
    }

    #[test]
    fn dns_server_errors_are_visible_even_without_a_transport_failure() {
        let log = Journal::default();
        log.line(
            1,
            "DEBUG[0000] [32 0ms] dns: exchange cmp2-fra1.steamserver.net. IN A",
        );
        log.line(
            1,
            "DEBUG[0000] [32 2ms] dns: exchanged cmp2-fra1.steamserver.net SERVFAIL 0",
        );
        log.line(
            1,
            "DEBUG[0000] [32 2ms] dns: match[4] => route(backup,timeout=2.5s)",
        );
        log.line(
            1,
            "DEBUG[0000] [32 8ms] dns: exchanged cmp2-fra1.steamserver.net REFUSED 0",
        );
        let rows = log.snapshot(&mut 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].error && rows[0].status == "Ошибка DNS");
        assert_eq!(rows[0].question(), "A");
    }

    #[test]
    fn ambiguous_dns_response_cannot_clear_a_different_question() {
        let log = Journal::default();
        pending(&log, 10, "AAAA");
        log.line(
            9,
            "DEBUG[0002] [10 2s] dns: exchange weu.discord.media. IN A",
        );
        log.line(
            9,
            "DEBUG[0002] [10 2s] dns: exchanged weu.discord.media NOERROR 30",
        );
        log.line(
            9,
            "INFO[0002] [10 2s] dns: exchanged A weu.discord.media. 30 IN A 192.0.2.42",
        );
        let rows = log.snapshot(&mut 0).unwrap();
        assert!(rows[0].error && rows[0].question() == "AAAA");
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
