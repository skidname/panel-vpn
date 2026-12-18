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
