use crate::profiles::wide;
use serde_json::Value;
use std::{
    collections::HashMap,
    net::IpAddr,
    ptr::null_mut,
    sync::{mpsc, LazyLock},
    thread,
};
use windows_sys::Win32::NetworkManagement::Dns::*;

#[derive(Clone, Copy, Debug)]
pub struct Country {
    pub tile: usize,
    pub code: &'static str,
    pub name: &'static str,
    english: &'static str,
}

static COUNTRIES: LazyLock<Vec<Country>> = LazyLock::new(|| {
    include_str!("../assets/countries.tsv")
        .lines()
        .enumerate()
        .map(|(tile, row)| {
            let mut fields = row.split('\t');
            Country {
                tile,
                code: fields.next().unwrap(),
                name: fields.next().unwrap(),
                english: fields.next().unwrap(),
            }
        })
        .collect()
});

fn by_code(s: &str) -> Option<Country> {
    let code = if s.eq_ignore_ascii_case("uk") {
        "GB".into()
    } else {
        s.to_ascii_uppercase()
    };
    COUNTRIES
        .binary_search_by_key(&code.as_str(), |c| c.code)
        .ok()
        .map(|i| COUNTRIES[i])
}

fn words(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

static NAMES: LazyLock<HashMap<String, Country>> = LazyLock::new(|| {
    let mut names = HashMap::new();
    for &c in COUNTRIES.iter() {
        names.insert(words(c.name), c);
        names.insert(words(c.english), c);
    }
    for (code, aliases) in [
        ("NL", "голландия|holland|амстердам|amsterdam|ams"),
        (
            "DE",
            "deutschland|берлин|berlin|франкфурт|frankfurt|fra|nuremberg",
        ),
        (
            "US",
            "сша|usa|америка|нью йорк|new york|los angeles|chicago",
        ),
        ("FI", "хельсинки|helsinki|suomi"),
        ("PL", "варшава|warsaw|warszawa"),
        ("GB", "англия|england|лондон|london|британия"),
        ("RU", "москва|moscow|санкт петербург|спб"),
        ("SE", "стокгольм|stockholm"),
        ("FR", "париж|paris"),
        ("TR", "turkey|стамбул|istanbul"),
        ("CH", "цюрих|zurich"),
        ("CA", "торонто|toronto"),
        ("JP", "токио|tokyo"),
        ("KZ", "алматы|almaty|астана|astana"),
        ("HK", "гонконг|hong kong"),
        ("KR", "южная корея|сеул|seoul"),
        ("AE", "дубай|dubai|uae"),
        ("LV", "рига|riga"),
        ("EE", "таллин|таллинн|tallinn"),
        ("AT", "вена|vienna"),
        ("CZ", "прага|prague|czech republic"),
        ("ES", "мадрид|madrid"),
        ("IT", "милан|milan"),
    ] {
        for alias in aliases.split('|') {
            names.insert(alias.into(), by_code(code).unwrap());
        }
    }
    names
});

fn from_label(text: &str) -> Option<Country> {
    let mut chars = text.chars().peekable();
    while let Some(a @ '🇦'..='🇿') = chars.find(|c| ('🇦'..='🇿').contains(c)) {
        if let Some(&b @ '🇦'..='🇿') = chars.peek() {
            let code: String = [a, b]
                .map(|c| (b'A' + (c as u32 - '🇦' as u32) as u8) as char)
                .into_iter()
                .collect();
            if let Some(c) = by_code(&code) {
                return Some(c);
            }
        }
    }
    let normalized = words(text);
    let parts: Vec<_> = normalized.split_whitespace().collect();
    for n in (1..=4).rev() {
        for group in parts.windows(n) {
            if let Some(&c) = NAMES.get(&group.join(" ")) {
                return Some(c);
            }
        }
    }
    // Transport names and common English prepositions aren't location hints.
    text.split(|c: char| !c.is_alphabetic())
        .filter(|s| s.len() == 2 && s.is_ascii())
        .filter(|s| !matches!(s.to_ascii_lowercase().as_str(), "ws" | "ss" | "ip"))
        .filter(|s| {
            parts.len() == 1 || !matches!(*s, "in" | "to" | "by" | "is" | "at" | "no" | "it")
        })
        .find_map(by_code)
}

fn by_ip(ip: IpAddr) -> Option<Country> {
    by_code(utopia_geo::lookup(ip)?.code)
}

fn detect(profile: &Value, host: &str) -> Option<Country> {
    profile["country"]
        .as_str()
        .and_then(|s| by_code(s).or_else(|| from_label(s)))
        .or_else(|| from_label(profile["label"].as_str().unwrap_or_default()))
        .or_else(|| host.parse().ok().and_then(by_ip))
        .or_else(|| {
            // Only inspect a location prefix, never assume the domain suffix is the exit country.
            let (prefix, rest) = host.split_once('.')?;
            if !rest.contains('.') {
                return None;
            }
            from_label(prefix)
        })
}

// Use only existing Windows cache entries. Never resolve a subscription's hosts over the wire.
fn cached_country(host: &str) -> Option<Country> {
    let host = wide(host);
    for kind in [DNS_TYPE_A, DNS_TYPE_AAAA] {
        unsafe {
            let mut first = null_mut();
            let options = DNS_QUERY_NO_WIRE_QUERY | DNS_QUERY_TREAT_AS_FQDN;
            if DnsQuery_W(
                host.as_ptr(),
                kind,
                options,
                null_mut(),
                &mut first,
                null_mut(),
            ) != 0
            {
                continue;
            }
            let mut next = first;
            let mut result = None;
            while let Some(record) = next.as_ref() {
                next = record.pNext;
                let ip = match record.wType {
                    DNS_TYPE_A => IpAddr::from(record.Data.A.IpAddress.to_ne_bytes()),
                    DNS_TYPE_AAAA => IpAddr::from(record.Data.AAAA.Ip6Address.IP6Byte),
                    _ => continue,
                };
                result = by_ip(ip);
                if result.is_some() {
                    break;
                }
            }
            if !first.is_null() {
                DnsFree(first.cast(), DnsFreeRecordList);
            }
            if result.is_some() {
                return result;
            }
        }
    }
    None
}

pub struct Countries {
    items: Vec<Option<Country>>,
    tx: mpsc::Sender<(usize, Country)>,
    rx: mpsc::Receiver<(usize, Country)>,
}

impl Countries {
    pub fn new(data: &Value) -> Self {
        let mut pending = HashMap::<String, Vec<usize>>::new();
        let (tx, rx) = mpsc::channel();
        let mut items = Vec::new();
        for p in data["profiles"].as_array().into_iter().flatten() {
            let host = p["out"]["server"]
                .as_str()
                .unwrap_or_default()
                .trim_matches(['[', ']']);
            let country = detect(p, host);
            if country.is_none()
                && host.len() <= 253
                && host.contains('.')
                && host.parse::<IpAddr>().is_err()
            {
                pending.entry(host.into()).or_default().push(items.len());
            }
            items.push(country);
        }
        let table = Self { items, tx, rx };
        if !pending.is_empty() {
            let sender = table.tx.clone();
            thread::spawn(move || {
                for (host, ids) in pending {
                    if let Some(c) = cached_country(&host) {
                        for i in ids {
                            if sender.send((i, c)).is_err() {
                                return;
                            }
                        }
                    }
                }
            });
        }
        table
    }
    pub fn get(&self, i: usize) -> Option<Country> {
        self.items.get(i).copied().flatten()
    }
    pub fn retry(&self, i: usize, profile: &Value) {
        if self.get(i).is_some() {
            return;
        }
        let Some(host) = profile["out"]["server"].as_str() else {
            return;
        };
        if host.len() > 253 || host.parse::<IpAddr>().is_ok() {
            return;
        }
        let host = host.to_owned();
        let tx = self.tx.clone();
        thread::spawn(move || {
            if let Some(c) = cached_country(&host) {
                let _ = tx.send((i, c));
            }
        });
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((i, country)) = self.rx.try_recv() {
            self.items[i] = Some(country);
            changed = true;
        }
        changed
    }
}

impl Country {
    pub fn matches(self, query: &str) -> bool {
        [self.code, self.name, self.english]
            .iter()
            .any(|s| s.to_lowercase().contains(query))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn country_hints_and_fallbacks() {
        assert_eq!(COUNTRIES.len(), 251);
        for c in COUNTRIES.iter() {
            assert_eq!(by_code(c.code).unwrap().tile, c.tile);
        }
        for (text, expected) in [
            ("🇫🇮 London", "FI"),
            ("[de-12] Reality", "DE"),
            ("Москва", "RU"),
            ("VIP · Франкфурт", "DE"),
            ("UK_4", "GB"),
            ("Казахстан", "KZ"),
            ("South Korea", "KR"),
            ("🇯🇵", "JP"),
            ("WS AT 2", "AT"),
        ] {
            assert_eq!(from_label(text).unwrap().code, expected, "{text}");
        }
        let profile = json!({"label":"reality-skidname"});
        assert_eq!(detect(&profile, "8.8.8.8").unwrap().code, "US");
        assert_eq!(detect(&profile, "nl01.example.com").unwrap().code, "NL");
        assert_eq!(detect(&profile, "it01.example.com").unwrap().code, "IT");
        assert!(detect(&profile, "2001:4860:4860::8888").is_some());
        assert_eq!(detect(&profile, "::ffff:8.8.8.8").unwrap().code, "US");
        assert!(detect(&profile, "10.0.0.1").is_none());
        assert!(detect(&json!({"label":"socket WS"}), "sample.io").is_none());
        assert!(by_code("GB").unwrap().matches("брит"));
    }
}
