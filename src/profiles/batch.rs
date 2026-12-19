// Multiple independent subscriptions in one profile store.
// Owner zero denotes manually added servers. A server may have multiple owners.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const MAX_SOURCES: usize = 32;
const MAX_ROWS: usize = 2048;
const TOO_MANY: &str = "Можно сохранить до 2048 серверов";
pub fn has_subscriptions(data: &Value) -> bool {
    data["sources"].as_array().is_some_and(|s| !s.is_empty())
        || data["source"].as_str().is_some_and(|s| !s.is_empty())
}

fn key(p: &Value) -> [u8; 32] {
    Sha256::digest(Zeroizing::new(serde_json::to_vec(&p["out"]).unwrap_or_default()).as_slice())
        .into()
}

pub fn remap(old: &[Value], new: &[Value]) -> Vec<Option<usize>> {
    let ids: HashMap<_, _> = new
        .iter()
        .enumerate()
        .filter(|(_, p)| p["out"].is_object())
        .map(|(i, p)| (key(p), i))
        .collect();
    old.iter()
        .map(|p| {
            ids.get(&key(p)).copied().or_else(|| {
                // A subscription can rotate credentials. Only fall back to a unique
                // name in that same subscription, never a lookalike from another.
                let mut candidates = new.iter().enumerate().filter(|(_, n)| {
                    n["label"] == p["label"]
                        && (p["owners"].is_null() || p["owners"] == n["owners"])
                });
                let (i, _) = candidates.next()?;
                candidates.next().is_none().then_some(i)
            })
        })
        .collect()
}

// Chat apps may copy an HTTPS link as Markdown. Accept it only if the
// visible label and destination agree, so a hidden URL cannot be imported.
fn visible_url(s: &str) -> &str {
    if let Some((label, url)) = s
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.split_once("]("))
    {
        if label == url && url.starts_with("https://") {
            return url;
        }
    }
    s
}
fn merge_with(
    data: &Value,
    input: Option<&str>,
    fetch: impl Fn(&str) -> R<String> + Sync,
) -> R<Value> {
    let mut sources: Vec<&str> = data["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if sources.is_empty() {
        if let Some(old) = data["source"].as_str().filter(|s| !s.is_empty()) {
            sources.push(old);
        }
    }
    if sources.len() > MAX_SOURCES {
        return Err("Слишком много подписок");
    }
    let legacy_owner = usize::from(!sources.is_empty());
    let mut request = Vec::new();
    let mut manual = Vec::new();
    let mut skipped = 0usize;
    if let Some(input) = input {
        let t = input.trim().trim_start_matches('\u{feff}').trim();
        if t.is_empty() || t.len() > 65536 {
            return Err(PARSE);
        }
        let markdown = t.lines().next().is_some_and(|s| visible_url(s) != s);
        if (!markdown && t.starts_with(['[', '{'])) || !t.contains("://") {
            (manual, skipped) = parse_body(t)?;
        } else {
            for line in t
                .lines()
                .map(str::trim)
                .map(visible_url)
                .filter(|s| !s.is_empty() && !s.starts_with('#'))
            {
                if line.len() > 32768 {
                    skipped += 1;
                    continue;
                }
                if line.starts_with("https://") {
                    let i = if let Some(i) = sources.iter().position(|s| *s == line) {
                        i
                    } else {
                        if sources.len() >= MAX_SOURCES {
                            return Err("Можно сохранить до 32 подписок");
                        }
                        sources.push(line);
                        sources.len() - 1
                    };
                    if !request.contains(&i) {
                        request.push(i);
                    }
                } else if line.starts_with("http://") && !line.contains('@') {
                    skipped += 1;
                } else if let Some(p) = parse_uri(line, manual.len()) {
                    manual.push(p);
                } else {
                    skipped += 1;
                }
            }
        }
        if request.is_empty() && manual.is_empty() {
            return Err(PARSE);
        }
    } else {
        request.extend(0..sources.len());
        if request.is_empty() {
            return Err("Нет подписок для обновления");
        }
    }
    let mut fresh = Vec::new();
    let mut replaced = HashSet::new();
    let mut failed = 0usize;
    let mut last_err = PARSE;
    let mut total = manual.len();
    let mut size = 0usize;
    for chunk in request.chunks(4) {
        let batch = std::thread::scope(|scope| {
            let workers: Vec<_> = chunk
                .iter()
                .map(|&i| {
                    let url = sources[i];
                    let fetch = &fetch;
                    (
                        i,
                        scope.spawn(move || {
                            let body = Zeroizing::new(fetch(url)?);
                            parse_body(&body).map(|rows| (rows, body.len()))
                        }),
                    )
                })
                .collect();
            workers
                .into_iter()
                .map(|(i, h)| (i, h.join().unwrap_or(Err(HTTP))))
                .collect::<Vec<_>>()
        });
        for (i, result) in batch {
            match result {
                Ok(((rows, bad), len)) => {
                    size += len;
                    if size > LIMIT * 4 {
                        return Err("Слишком большой объём подписок");
                    }
                    total += rows.len();
                    if total > MAX_ROWS * MAX_SOURCES {
                        return Err(TOO_MANY);
                    }
                    skipped += bad;
                    replaced.insert(i + 1);
                    fresh.push((i + 1, rows));
                }
                Err(e) => {
                    failed += 1;
                    last_err = e;
                }
            }
        }
    }
    if manual.is_empty() && fresh.is_empty() {
        return Err(last_err);
    }
    let old_sources = data["sources"].as_array().map_or(legacy_owner, Vec::len);
    // Failed new links are not silently registered as future download targets.
    let mut keep = vec![0; sources.len() + 1];
    let mut saved = Vec::new();
    for (i, url) in sources.iter().enumerate() {
        if i < old_sources || replaced.contains(&(i + 1)) {
            saved.push(url);
            keep[i + 1] = saved.len();
        }
    }
    let mut rows: Vec<Value> = Vec::new();
    let mut index: HashMap<[u8; 32], usize> = HashMap::new();
    let mut insert = |mut p: Value, owner: usize| -> R<()> {
        let hash = key(&p);
        if let Some(&i) = index.get(&hash) {
            let owners = rows[i]["owners"].as_array_mut().ok_or(PARSE)?;
            let id = json!(owner);
            if !owners.contains(&id) {
                owners.push(id);
            }
        } else {
            if rows.len() >= MAX_ROWS {
                return Err(TOO_MANY);
            }
            p["owners"] = json!([owner]);
            index.insert(hash, rows.len());
            rows.push(p);
        }
        Ok(())
    };
    for p in data["profiles"].as_array().into_iter().flatten() {
        if let Some(owners) = p["owners"].as_array() {
            for owner in owners.iter().filter_map(Value::as_u64).map(|n| n as usize) {
                if owner <= old_sources && !replaced.contains(&owner) {
                    insert(p.clone(), owner)?;
                }
            }
        } else if !replaced.contains(&legacy_owner) {
            insert(p.clone(), legacy_owner)?;
        }
    }
    for p in manual {
        insert(p, 0)?;
    }
    for (owner, profiles) in fresh {
        for p in profiles {
            insert(p, keep[owner])?;
        }
    }
    let merged = json!({"sources":saved,"profiles":rows,"skipped":skipped,"failed":failed});
    if Zeroizing::new(serde_json::to_vec(&merged).map_err(|_| PARSE)?).len() > 30 * 1024 * 1024 {
        return Err("Список серверов слишком большой");
    }
    Ok(merged)
}
pub fn merge(data: &Value, input: Option<&str>) -> R<Value> {
    merge_with(data, input, |s| {
        get_https(&Url::parse(s).map_err(|_| PARSE)?, LIMIT)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "https://a.example/sub";
    const B: &str = "https://b.example/sub";
    const X: &str = "vless://test@1.2.3.4:443#VPN";
    const Y: &str = "vless://test@1.2.3.5:443#VPN";
    const Z: &str = "vless://test@1.2.3.6:443#VPN";
    #[test]
    fn import_visible_subscription_links() {
        let text = format!("[{A}]({A})\r\n{B}");
        let d = merge_with(&Value::Null, Some(&text), |_| Ok(X.into())).unwrap();
        assert_eq!(d["sources"], json!([A, B]));
        let hidden = format!("[{A}]({B})");
        assert!(merge_with(&Value::Null, Some(&hidden), |_| panic!(
            "unexpected request"
        ))
        .is_err());
    }
    #[test]
    fn mixed_sources_refresh_and_failure() {
        let text = format!("{A}\r\n{X}\n{B}\n{A}\n{X}");
        let d = merge_with(&Value::Null, Some(&text), |url| {
            Ok(if url == A {
                format!("{X}\n{Y}")
            } else {
                Z.into()
            })
        })
        .unwrap();
        assert_eq!(d["sources"], json!([A, B]));
        assert_eq!(d["profiles"].as_array().unwrap().len(), 3);
        assert_eq!(d["profiles"][0]["owners"], json!([0, 1]));
        let n = merge_with(
            &d,
            None,
            |url| if url == B { Err(HTTP) } else { Ok(X.into()) },
        )
        .unwrap();
        assert_eq!(n["failed"], 1);
        assert_eq!(n["profiles"].as_array().unwrap().len(), 2);
        assert_eq!(n["profiles"][1]["out"]["server"], "1.2.3.6");
        assert!(merge_with(&n, None, |_| Err(HTTP)).is_err());
    }
    #[test]
    fn append_legacy_and_remap_same_titles() {
        let old = json!({"source":A,"profiles":parse_body(Y).unwrap().0});
        let d = merge_with(&old, Some(&format!("{X}\n{B}")), |_| Err(HTTP)).unwrap();
        assert_eq!(d["sources"], json!([A]));
        let n = merge_with(&d, None, |_| Ok(Y.into())).unwrap();
        assert_eq!(
            remap(
                d["profiles"].as_array().unwrap(),
                n["profiles"].as_array().unwrap()
            ),
            vec![Some(1), Some(0)]
        );
        assert_eq!(n["profiles"][0]["owners"], json!([0]));
    }
}
