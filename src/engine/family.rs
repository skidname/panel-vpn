fn full_tun_guard(cfg: &mut Value) {
    cfg["experimental"]["clash_api"]["default_mode"] = json!("Rule");
    // Keep interception of DNS (including the TUN IPv6 DNS address) first.
    // Reject cached IPv6 destinations promptly so apps can retry over IPv4.
    cfg["route"]["rules"].as_array_mut().unwrap().insert(
        1,
        json!({
            "clash_mode":"IPv4","inbound":"in","ip_version":6,"action":"reject","no_drop":true
        }),
    );
    cfg["dns"]["rules"].as_array_mut().unwrap().insert(
        0,
        json!({
            "clash_mode":"IPv4","query_type":["AAAA"],"action":"predefined","rcode":"NOERROR"
        }),
    );
}

// Call before creating the TUN. UDP connect selects a source without sending traffic.
// A local-only or link-local address is not a route to the public Internet.
fn direct_ipv4_only() -> bool {
    use std::net::UdpSocket;
    let source = |bind: &str, peer: &str| {
        let sock = UdpSocket::bind(bind).ok()?;
        sock.connect(peer).ok()?;
        Some(sock.local_addr().ok()?.ip())
    };
    matches!(source("0.0.0.0:0", "1.1.1.1:443"), Some(IpAddr::V4(ip)) if !ip.is_unspecified())
        && !["[2606:4700:4700::1111]:443","[2001:4860:4860::8888]:443"].iter().any(|addr|
            matches!(source("[::]:0",addr), Some(IpAddr::V6(ip)) if ip.segments()[0] & 0xe000 == 0x2000))
}

// Match the same ordered policy as Rules::apply. Never switch an outbound.
// A direct IPv4-only link and an IPv4-only VPN exit are independent conditions.
pub(crate) fn split_guard(cfg: &mut Value, direct_off: bool) {
    cfg["experimental"]["clash_api"]["default_mode"] = json!("Rule");
    let fallback = cfg["route"]["final"].clone();
    let rules = cfg["route"]["rules"].as_array_mut().unwrap();
    let mut previous = Vec::new();
    let mut dns = Vec::new();
    let ordered = std::mem::take(rules);
    for route in ordered.into_iter().map(Some).chain([None]) {
        if let Some(r) = &route {
            if r["action"] != "route" {
                rules.push(r.clone());
                continue;
            }
        }
        let dest = route.as_ref().map_or(&fallback, |r| &r["outbound"]);
        let mut predicate = json!({});
        for key in ["domain_suffix", "process_path_regex"] {
            if let Some(value) = route.as_ref().and_then(|r| r.get(key)) {
                predicate[key] = value.clone();
            }
        }
        if dest == "tunnel" || (dest == "direct" && direct_off) {
            // A flat domain_suffix + ip_cidr is an OR in sing-box. Keep them
            // separate so a matching domain can never reject IPv4 traffic.
            let mut scope = json!({"inbound":"in","ip_cidr":["2000::/3"]});
            let mut conditions = vec![json!({"query_type":["AAAA"]})];
            if dest == "tunnel" {
                scope["clash_mode"] = json!("IPv4");
                conditions.push(json!({"clash_mode":"IPv4"}));
            }
            if route.is_some() {
                conditions.push(predicate.clone());
            }
            if !previous.is_empty() {
                conditions
                    .push(json!({"type":"logical","mode":"or","rules":previous,"invert":true}));
            }
            let mut targets = vec![scope];
            if route.is_some() {
                targets.push(predicate.clone());
            }
            rules.push(json!({"type":"logical","mode":"and","rules":targets,"action":"reject","no_drop":true}));
            dns.push(json!({"type":"logical","mode":"and","rules":conditions,"action":"predefined","rcode":"NOERROR"}));
        }
        if let Some(r) = route {
            previous.push(predicate);
            rules.push(r);
        }
    }
    cfg["dns"]["rules"]
        .as_array_mut()
        .unwrap()
        .splice(0..0, dns);
}
