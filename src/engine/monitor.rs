pub enum Sample {
    Traffic(u64, u64, u64),
    Latency(u64, Option<u64>),
}
include!("controller.rs");
fn traffic(ctrl: u16, key: String, serial: u64, tx: Sender<Sample>) {
    let Some(mut rd) = request(ctrl, &key, "/traffic") else {
        return;
    };
    loop {
        let mut line = String::new();
        if rd.by_ref().take(2048).read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            let data = Sample::Traffic(
                serial,
                v["down"].as_u64().unwrap_or(0),
                v["up"].as_u64().unwrap_or(0),
            );
            if tx.send(data).is_err() {
                break;
            }
        }
    }
}
impl Controller {
    fn check_families(&self, journal: Journal) {
        let reachable = |address: &str| {
            let url = format!("https://{address}/");
            let encoded: String = url::form_urlencoded::byte_serialize(url.as_bytes()).collect();
            let started = Instant::now();
            let delay = self.check("tunnel", &encoded);
            journal.debug().event(format_args!(
                "tun.probe endpoint={address} latency_ms={delay:?} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            delay.is_some()
        };
        let ipv6_ok = thread::scope(|scope| {
            let google = scope.spawn(|| reachable("[2001:4860:4860::8888]"));
            let cloudflare = reachable("[2606:4700:4700::1111]");
            google.join().unwrap_or(true) || cloudflare
        });
        if !ipv6_ok && (reachable("1.1.1.1") || reachable("8.8.8.8")) {
            if self.use_ipv4() {
                journal.ipv4_fallback();
            } else {
                journal
                    .debug()
                    .event(format_args!("tun.ipv4_fallback switch_failed"));
            }
        }
    }
}
