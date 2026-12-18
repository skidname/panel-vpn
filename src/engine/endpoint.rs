// Resolve only the VPN endpoint on the physical network, before TUN changes
// system DNS. Keep SNI, Reality and transport settings and never change the saved profile.
fn prepare_endpoint(cfg: &mut Value) -> R<()> {
    let server = cfg["outbounds"][0]["server"]
        .as_str()
        .ok_or(FAIL)?
        .to_owned();
    if server.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    let ips = resolve_endpoint(&server)?;
    apply_endpoint(cfg, 0, &server, &ips)
}

fn resolve_endpoint(server: &str) -> R<Vec<IpAddr>> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let hostname = server.to_owned();
    thread::spawn(move || {
        let addrs = (hostname.as_str(), 0)
            .to_socket_addrs()
            .map(|list| list.map(|s| s.ip()).collect::<Vec<_>>());
        let _ = tx.send(addrs);
    });
    rx.recv_timeout(Duration::from_secs(5))
        .map_err(|_| "DNS не ответил при поиске VPN-сервера")?
        .map_err(|_| "Не удалось определить адрес VPN-сервера")
}
fn apply_endpoint(cfg: &mut Value, index: usize, server: &str, ips: &[IpAddr]) -> R<()> {
    match ips {
        [] => Err("У VPN-сервера нет доступных адресов"),
        [ip] => {
            let out = &mut cfg["outbounds"][index];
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
            let tag = if index == 0 {
                "endpoint".to_owned()
            } else {
                format!("endpoint{index}")
            };
            cfg["dns"]["servers"]
                .as_array_mut()
                .ok_or(FAIL)?
                .push(json!({
                    "type":"hosts","tag":tag,"predefined":{(server):ips}
                }));
            cfg["outbounds"][index]["domain_resolver"] = json!({"server":tag,"strategy":strategy});
            Ok(())
        }
    }
}
