fn decode(s: &str) -> Option<String> {
    let b: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    for engine in [STANDARD, URL_SAFE, STANDARD_NO_PAD, URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(&b) {
            return String::from_utf8(bytes).ok();
        }
    }
    None
}
fn pct(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .to_string()
}
fn name(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control()
                && !('\u{202a}'..='\u{202e}').contains(c)
                && !('\u{2066}'..='\u{2069}').contains(c)
        })
        .take(95)
        .collect::<String>()
        .trim()
        .to_string()
}
pub fn label(v: &Value) -> String {
    let text = v["label"].as_str().unwrap_or("Сервер");
    let s = text
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim();
    if s.is_empty() {
        "Сервер".into()
    } else {
        s.into()
    }
}
fn profile(index: usize, tag: &str, mut out: Value) -> Value {
    let title = name(tag);
    out["tag"] = json!("tunnel");
    json!({"label":if title.is_empty(){format!("Сервер {}",index+1)}else{title},"out":out})
}
// Additional Xray-only fields are retained in the profile and removed
// from the sing-box configuration when building the local bridge.
fn encryption(value: &str) -> Option<Option<&str>> {
    if matches!(value, "" | "none") {
        return Some(None);
    }
    if !EXTENDED_VLESS
        || value.len() > 4096
        || !value.starts_with("mlkem768x25519plus.")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+/=".contains(&b))
    {
        return None;
    }
    Some(Some(value))
}
fn xhttp(host: &str, path: &str, mode: &str) -> Option<Value> {
    let mode = if mode.is_empty() { "auto" } else { mode };
    if !EXTENDED_VLESS
        || !matches!(mode, "auto" | "packet-up" | "stream-up" | "stream-one")
        || host.len() > 255
        || path.len() > 4096
        || host.chars().chain(path.chars()).any(char::is_control)
    {
        return None;
    }
    Some(json!({"type":"xhttp","host":host,"path":if path.is_empty(){"/"}else{path},"mode":mode}))
}
fn transport(t: &str, host: &str, path: &str, service: &str) -> Option<Option<Value>> {
    Some(match t {
        "" | "tcp" | "raw" | "none" => None,
        "ws" => {
            let mut w = json!({"type":"ws","path":if path.is_empty(){"/"}else{path}});
            if !host.is_empty() {
                w["headers"] = json!({"Host":host});
            }
            Some(w)
        }
        "grpc" => Some(json!({"type":"grpc","service_name":service.trim_start_matches('/')})),
        "http" | "h2" => Some(
            json!({"type":"http","host":host.split(',').filter(|v|!v.is_empty()).collect::<Vec<_>>(),"path":path}),
        ),
        "httpupgrade" => Some(json!({"type":"httpupgrade","host":host,"path":path})),
        _ => return None,
    })
}
// Only accept the built-in SIP003 WebSocket implementation. A subscription
// must never select an external program, local path, CA file or script.
fn ss_plugin(out: &mut Value, spec: &str, options: Option<&str>) -> Option<()> {
    let (plugin, inline) = spec.split_once(';').unwrap_or((spec, ""));
    if plugin.is_empty() {
        return options.is_none().then_some(());
    }
    if !matches!(plugin, "v2ray-plugin" | "xray-plugin") {
        return None;
    }
    let options = options.unwrap_or(inline);
    if options.len() > 4096 || options.chars().any(|c| c.is_control() || c == '\\') {
        return None;
    }
    let mut keys = std::collections::HashSet::new();
    for token in options.split(';').filter(|s| !s.is_empty()) {
        let (key, value) = token.split_once('=').unwrap_or((token, ""));
        if !keys.insert(key) {
            return None;
        }
        match key {
            "mode" if value == "websocket" => (),
            "tls" if value.is_empty() => (),
            "host" if !value.is_empty() && !value.contains(['/', ' ']) => (),
            "path" if value.starts_with('/') => (),
            "mux" if value.is_empty() || value.parse::<u16>().is_ok() => (),
            _ => return None,
        }
    }
    out["plugin"] = json!("v2ray-plugin");
    out["plugin_opts"] = json!(options);
    Some(())
}
fn parse_uri(s: &str, i: usize) -> Option<Value> {
    if let Some(b) = s.strip_prefix("vmess://") {
        let v: Value = serde_json::from_str(&decode(b.split('#').next()?)?).ok()?;
        let get = |key: &str| v[key].as_str().unwrap_or("");
        let port = v["port"].as_u64().or_else(|| get("port").parse().ok())?;
        if get("add").is_empty() || get("id").is_empty() {
            return None;
        }
        let mut out = json!({"type":"vmess","server":get("add"),"server_port":port,"uuid":get("id"),"security":if get("scy").is_empty(){"auto"}else{get("scy")},"alter_id":v["aid"].as_u64().or_else(||get("aid").parse().ok()).unwrap_or(0)});
        if get("tls") == "tls" {
            out["tls"] = json!({"enabled":true,"server_name":if get("sni").is_empty(){get("host")}else{get("sni")}});
        }
        if let Some(tx) = transport(get("net"), get("host"), get("path"), get("path"))? {
            out["transport"] = tx
        }
        return Some(profile(i, get("ps"), out));
    }
    let mut normalized = s.to_owned();
    if let Some(rest) = s.strip_prefix("ss://") {
        let base = rest.split(['#', '?']).next()?;
        if !base.contains('@') {
            normalized = format!("ss://{}{}", decode(base)?, &rest[base.len()..])
        }
    }
    let u = Url::parse(&normalized).ok()?;
    let protocol = match u.scheme() {
        "hy2" => "hysteria2",
        "ss" => "shadowsocks",
        other => other,
    };
    let host = u.host_str()?.trim_matches(['[', ']']);
    let port = u
        .port()
        .or_else(|| matches!(protocol, "tuic" | "hysteria2").then_some(443))?;
    if port == 0 || host.is_empty() {
        return None;
    }
    let username = pct(u.username());
    let p = u.query_pairs().collect::<HashMap<_, _>>();
    let q = |key: &str| p.get(key).map(|x| x.as_ref()).unwrap_or("");
    let mut out = json!({"type":protocol,"server":host,"server_port":port});
    match protocol {
        "vless" => {
            if username.is_empty() {
                return None;
            }
            if let Some(value) = encryption(q("encryption"))? {
                out["encryption"] = json!(value);
            }
            out["uuid"] = json!(username);
            if !q("flow").is_empty() {
                out["flow"] = json!(q("flow"))
            }
            if q("packetEncoding") == "xudp" {
                out["packet_encoding"] = json!("xudp")
            }
        }
        "trojan" | "hysteria2" => {
            if username.is_empty() {
                return None;
            }
            out["password"] = json!(username);
            if protocol == "hysteria2" && !q("obfs").is_empty() {
                out["obfs"] = json!({"type":q("obfs"),"password":q("obfs-password")})
            }
        }
        "tuic" => {
            out["uuid"] = json!(username);
            out["password"] = json!(pct(u.password()?));
            if !q("congestion_control").is_empty() {
                out["congestion_control"] = json!(q("congestion_control"))
            }
        }
        "shadowsocks" => {
            ss_plugin(
                &mut out,
                q("plugin"),
                p.get("plugin-opts").map(|v| v.as_ref()),
            )?;
            if !out["plugin"].is_null() && !matches!(q("security"), "" | "none") {
                return None;
            }
            if matches!(q("uot"), "1" | "true" | "2") {
                out["udp_over_tcp"] = json!(true);
            }
            let auth = match u.password() {
                Some(pass) => format!("{username}:{}", pct(pass)),
                None => decode(&username)?,
            };
            let (method, password) = auth.split_once(':')?;
            out["method"] = json!(method);
            out["password"] = json!(password)
        }
        "socks" | "socks5" | "http" => {
            if protocol == "socks5" {
                out["type"] = json!("socks")
            }
            if !username.is_empty() {
                out["username"] = json!(username);
                out["password"] = json!(pct(u.password().unwrap_or("")))
            }
        }
        _ => return None,
    }
    if matches!(protocol, "vless" | "trojan") {
        if protocol == "vless" && q("type") == "xhttp" {
            if !q("extra").is_empty() {
                return None;
            }
            out["transport"] = xhttp(q("host"), q("path"), q("mode"))?;
        } else if let Some(tx) = transport(q("type"), q("host"), q("path"), q("serviceName"))? {
            out["transport"] = tx
        }
    }
    let sec = q("security");
    if !matches!(sec, "" | "tls" | "reality" | "none") {
        return None;
    }
    if matches!(sec, "tls" | "reality")
        || matches!(protocol, "hysteria2" | "tuic")
        || protocol == "trojan" && sec != "none"
    {
        let sni = if !q("sni").is_empty() {
            q("sni")
        } else if !q("serverName").is_empty() {
            q("serverName")
        } else {
            host
        };
        let mut tls = json!({"enabled":true,"server_name":sni});
        if !q("alpn").is_empty() {
            tls["alpn"] = json!(q("alpn").split(',').collect::<Vec<_>>())
        }
        if sec == "reality" || (!q("fp").is_empty() && !matches!(protocol, "hysteria2" | "tuic")) {
            tls["utls"] =
                json!({"enabled":true,"fingerprint":if q("fp").is_empty(){"chrome"}else{q("fp")}});
        }
        if sec == "reality" {
            if q("pbk").is_empty() {
                return None;
            }
            tls["reality"] = json!({"enabled":true,"public_key":q("pbk"),"short_id":q("sid")})
        }
        out["tls"] = tls;
    }
    let mut entry = profile(i, &pct(u.fragment().unwrap_or("")), out);
    if let Some(country) = p.get("country_code").or_else(|| p.get("country")) {
        entry["country"] = json!(name(country));
    }
    Some(entry)
}
fn json_profile(v: &Value, i: usize) -> Option<Value> {
    let kind = v["type"].as_str()?;
    let addr = v["server"].as_str()?;
    let port = u16::try_from(v["server_port"].as_u64()?).ok()?;
    if addr.is_empty()
        || port == 0
        || addr
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "/\\@".contains(c))
    {
        return None;
    }
    let mut out = json!({"type":kind,"server":addr,"server_port":port});
    let required: &[&str] = match kind {
        "vless" | "vmess" => &["uuid"],
        "trojan" | "hysteria2" => &["password"],
        "tuic" => &["uuid", "password"],
        "shadowsocks" => &["method", "password"],
        "socks" | "http" => &[],
        _ => return None,
    };
    if !v["detour"].is_null() || !v["plugin"].is_null() && kind != "shadowsocks" {
        return None;
    }
    if kind == "shadowsocks" {
        if let Some(plugin) = v.get("plugin").filter(|p| !p.is_null()) {
            ss_plugin(&mut out, plugin.as_str()?, v["plugin_opts"].as_str())?;
        }
        let udp = &v["udp_over_tcp"];
        if udp == true || udp["enabled"] == true {
            out["udp_over_tcp"] = match udp["version"].as_u64() {
                Some(version @ (1 | 2)) => json!({"enabled":true,"version":version}),
                None => json!(true),
                _ => return None,
            };
        }
    }
    for &field in required {
        let val = v[field].as_str()?;
        if val.is_empty() {
            return None;
        }
        out[field] = json!(val);
    }
    let fields: &[&str] = match kind {
        "vless" => &["flow", "packet_encoding"],
        "vmess" => &["security", "packet_encoding"],
        "socks" | "http" => &["username", "password"],
        "tuic" => &["congestion_control", "udp_relay_mode"],
        _ => &[],
    };
    for &field in fields {
        if let Some(s) = v[field].as_str() {
            out[field] = json!(s)
        }
    }
    if kind == "vless" && EXTENDED_VLESS {
        if let Some(value) = encryption(v["encryption"].as_str().unwrap_or(""))? {
            out["encryption"] = json!(value);
        }
    }
    if kind == "vmess" {
        if let Some(n) = v["alter_id"].as_u64() {
            out["alter_id"] = json!(n)
        }
    }
    if kind == "hysteria2" && !v["obfs"].is_null() {
        let obfs = &v["obfs"];
        if obfs["type"] != "salamander" {
            return None;
        }
        out["obfs"] = json!({"type":"salamander","password":obfs["password"].as_str()?});
    }
    let tls = &v["tls"];
    if tls["enabled"] == true {
        if tls["insecure"] == true
            || !tls["certificate_path"].is_null()
            || !tls["certificate"].is_null()
            || !tls["certificate_public_key_sha256"].is_null()
        {
            return None;
        }
        let mut copy =
            json!({"enabled":true,"server_name":tls["server_name"].as_str().unwrap_or(addr)});
        if let Some(alpn) = tls["alpn"].as_array() {
            copy["alpn"] = json!(alpn.iter().filter_map(Value::as_str).collect::<Vec<_>>());
        }
        if tls["utls"]["enabled"] == true || tls["reality"]["enabled"] == true {
            copy["utls"] = json!({"enabled":true,"fingerprint":tls["utls"]["fingerprint"].as_str().unwrap_or("chrome")});
        }
        if tls["reality"]["enabled"] == true {
            copy["reality"] = json!({"enabled":true,"public_key":tls["reality"]["public_key"].as_str()?,"short_id":tls["reality"]["short_id"].as_str().unwrap_or("")});
        }
        out["tls"] = copy;
    }
    if let Some(tx) = v.get("transport").filter(|val| !val.is_null()) {
        let host = &tx["headers"]["Host"];
        let host = if host.is_null() { &tx["host"] } else { host };
        let host = host.as_str().or_else(|| host[0].as_str()).unwrap_or("");
        if kind == "vless" && tx["type"] == "xhttp" {
            if tx.get("extra").is_some() {
                return None;
            }
            out["transport"] = xhttp(
                host,
                tx["path"].as_str().unwrap_or("/"),
                tx["mode"].as_str().unwrap_or("auto"),
            )?;
        } else if let Some(t) = transport(
            tx["type"].as_str()?,
            host,
            tx["path"].as_str().unwrap_or(""),
            tx["service_name"].as_str().unwrap_or(""),
        )? {
            out["transport"] = t;
        }
    }
    let mut entry = profile(i, v["tag"].as_str().unwrap_or(""), out);
    if let Some(country) = v["country_code"].as_str().or_else(|| v["country"].as_str()) {
        entry["country"] = json!(name(country));
    }
    Some(entry)
}
fn parse_json(raw: &str) -> R<(Vec<Value>, usize)> {
    let parsed: Value = serde_json::from_str(raw).map_err(|_| PARSE)?;
    let docs = parsed
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&parsed));
    let mut result = Vec::new();
    let mut skipped = 0;
    for doc in docs {
        let rows = doc["outbounds"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(doc));
        for r in rows {
            if result.len() >= 2048 {
                return Err("Слишком много серверов");
            }
            if matches!(
                r["type"].as_str(),
                Some("urltest" | "selector" | "block" | "direct" | "dns")
            ) {
                continue;
            }
            match json_profile(r, result.len()) {
                Some(p) => result.push(p),
                None => skipped += 1,
            }
        }
    }
    if result.is_empty() {
        return Err(PARSE);
    }
    Ok((result, skipped))
}
fn parse_body(text: &str) -> R<(Vec<Value>, usize)> {
    let t = text.trim().trim_start_matches('\u{feff}').trim();
    let raw = if !t.contains("://") && !t.starts_with(['{', '[']) {
        decode(t).unwrap_or_default()
    } else {
        t.to_owned()
    };
    let raw = raw.trim().trim_start_matches('\u{feff}').trim();
    if raw.starts_with(['{', '[']) {
        return parse_json(raw);
    }
    let mut skipped = 0;
    let mut result = Vec::new();
    for line in raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        if result.len() >= 2048 {
            return Err("Слишком много серверов");
        }
        if line.len() > 32768
            || line.starts_with("https://")
            || line.starts_with("http://") && !line.contains('@')
        {
            skipped += 1;
            continue;
        }
        match parse_uri(line, result.len()) {
            Some(p) => result.push(p),
            None => skipped += 1,
        }
    }
    if result.is_empty() {
        return Err(PARSE);
    }
    Ok((result, skipped))
}
