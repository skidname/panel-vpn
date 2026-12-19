fn remote(o: &Value, dns: &Value, tun: bool, tag: &str) -> R<Value> {
    let proto = o["type"].as_str().ok_or(START)?;
    let server = o["server"].as_str().ok_or(START)?.trim_matches(['[', ']']);
    let mut settings = json!({"address":server,"port":o["server_port"]});
    match proto {
        "vless" => {
            settings["id"] = o["uuid"].clone();
            settings["encryption"] = json!(o["encryption"].as_str().unwrap_or("none"));
            if let Some(flow) = o.get("flow") {
                settings["flow"] = flow.clone();
            }
        }
        "vmess" => {
            settings["id"] = o["uuid"].clone();
            settings["security"] = json!(o["security"].as_str().unwrap_or("auto"));
        }
        "trojan" | "shadowsocks" => {
            settings["password"] = o["password"].clone();
            if proto == "shadowsocks" {
                settings["method"] = o["method"].clone();
            }
        }
        "socks" | "http" => {
            if o["username"].is_string() {
                settings["user"] = o["username"].clone();
                settings["pass"] = o["password"].clone();
            }
        }
        _ => return Err(START),
    }
    let t = &o["transport"];
    let mut stream = json!({"network":t["type"].as_str().unwrap_or("raw")});
    match t["type"].as_str() {
        Some("xhttp") => {
            stream["xhttpSettings"] = json!({"host":t["host"],"path":t["path"],"mode":t["mode"]})
        }
        Some("ws") => {
            stream["wsSettings"] =
                json!({"path":t["path"],"host":t["headers"]["Host"].as_str().unwrap_or_default()});
        }
        Some("grpc") => stream["grpcSettings"] = json!({"serviceName":t["service_name"]}),
        Some("httpupgrade") => {
            stream["httpupgradeSettings"] = json!({"host":t["host"],"path":t["path"]})
        }
        _ => (),
    }
    let tls = &o["tls"];
    if tls["enabled"] == true {
        let mut opts = json!({"serverName":tls["server_name"].as_str().filter(|s|!s.is_empty()).unwrap_or(server)});
        if let Some(fp) = tls["utls"]["fingerprint"].as_str() {
            opts["fingerprint"] = json!(fp);
        }
        let r = &tls["reality"];
        if r["enabled"] == true {
            opts["password"] = r["public_key"].clone();
            opts["shortId"] = r["short_id"].clone();
            if opts["fingerprint"].is_null() {
                opts["fingerprint"] = json!("chrome");
            }
            stream["security"] = json!("reality");
            stream["realitySettings"] = opts;
        } else {
            if tls["alpn"].is_array() {
                opts["alpn"] = tls["alpn"].clone();
            }
            stream["security"] = json!("tls");
            stream["tlsSettings"] = opts;
        }
    }
    // Resolve and bind before the TUN takes ownership of the default route.
    // Avoid a system-wide exception for the VPN server or for xray.exe.
    if tun {
        let mut ips = if let Ok(ip) = server.parse::<IpAddr>() {
            vec![ip]
        } else {
            let hosts = dns["servers"]
                .as_array()
                .ok_or(IFACE)?
                .iter()
                .find(|h| h["tag"] == o["domain_resolver"]["server"])
                .ok_or(IFACE)?;
            hosts["predefined"][server]
                .as_array()
                .ok_or(IFACE)?
                .iter()
                .filter_map(|v| v.as_str()?.parse().ok())
                .collect()
        };
        ips.sort_by_key(IpAddr::is_ipv6);
        let (ip, name) = ips
            .into_iter()
            .find_map(|ip| Some((ip, interface(ip)?)))
            .ok_or(IFACE)?;
        settings["address"] = json!(ip);
        stream["sockopt"] = json!({"interface":name});
        // With strict_route, SO_BINDTODEVICE alone is recaptured by the
        // Linux TUN. Only the sidecar's VPN connection gets the output mark.
        #[cfg(target_os = "linux")]
        {
            stream["sockopt"]["mark"] = json!(TUN_OUTPUT_MARK);
        }
    }
    Ok(json!({"tag":tag,"protocol":proto,"settings":settings,"streamSettings":stream}))
}
fn id() -> R<String> {
    let mut b = [0; 16];
    getrandom::getrandom(&mut b).map_err(|_| START)?;
    b[6] = b[6] & 15 | 64;
    b[8] = b[8] & 63 | 128;
    let s = format!("{:032x}", u128::from_be_bytes(b));
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}
#[cfg(windows)]
fn bridge(cfg: &mut Value, tun: bool) -> R<(Value, Vec<TcpListener>)> {
    bridge_for(cfg, tun, Kernel::Xray)
}
fn bridge_for(cfg: &mut Value, tun: bool, kernel: Kernel) -> R<(Value, Vec<TcpListener>)> {
    let mut reserved = Vec::new();
    let mut inbound = Vec::new();
    let mut outbound = Vec::new();
    let mut rules = Vec::new();
    let dns = cfg["dns"].clone();
    for (i, o) in cfg["outbounds"]
        .as_array_mut()
        .ok_or(START)?
        .iter_mut()
        .enumerate()
    {
        let tag = o["tag"].as_str().unwrap_or("");
        if !(tag == "tunnel" || tag.starts_with("probe")) || kernel.effective(o) != Kernel::Xray {
            continue;
        }
        let socket = listen()?;
        let port = socket.local_addr().map_err(|_| START)?.port();
        let uuid = id()?;
        let local = format!("local{i}");
        let target = format!("remote{i}");
        outbound.push(remote(o, &dns, tun, &target)?);
        inbound.push(json!({"tag":local,"listen":"127.0.0.1","port":port,"protocol":"vless","settings":{"clients":[{"id":uuid}],"decryption":"none"}}));
        rules.push(json!({"type":"field","inboundTag":[local],"outboundTag":target}));
        *o = json!({"tag":tag,"type":"vless","server":"127.0.0.1","server_port":port,"uuid":uuid,"packet_encoding":"xudp"});
        reserved.push(socket);
    }
    Ok((
        json!({"log":{"loglevel":"none"},"inbounds":inbound,"outbounds":outbound,"routing":{"rules":rules}}),
        reserved,
    ))
}
