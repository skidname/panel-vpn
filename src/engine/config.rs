pub fn config(out: &Value, mode: Mode, port: u16, ctrl: u16, token: &str) -> Value {
    let mut v = json!({"log":{"level":"debug","timestamp":false},"outbounds":[out],
 "inbounds":[{"type":"mixed","tag":"in","listen":"127.0.0.1","listen_port":port}],
 "route":{"final":"tunnel","default_domain_resolver":"base"},
 "dns":{"servers":[{"type":"local","tag":"base"}]},
 "experimental":{"clash_api":{"external_controller":format!("127.0.0.1:{ctrl}"),"secret":token}}});
    if mode == Mode::Tun {
        v["inbounds"] = json!([{"type":"tun","tag":"in","address":["172.29.55.1/30","fdfe:1234::1/126"],"auto_route":true,"strict_route":true,"stack":"mixed","dns_mode":"hijack"}]);
        v["route"]["auto_detect_interface"] = json!(true);
        // Read a domain hint for web traffic without overriding the packet destination.
        v["route"]["rules"] = json!([
            {"port":53,"action":"hijack-dns"},
            {"port":[80,443,8080,8443],"action":"sniff","sniffer":["tls","http","quic"],"timeout":"100ms"}
        ]);
        // Use numeric DoH endpoints through the profile, including retries.
        // On Arch a route failure to Cloudflare can affect both of its IPs.
        // Consult the independent resolver only after the primary failed.
        let (backup_ip, backup_name) = if cfg!(target_os = "linux") {
            ("8.8.8.8", "dns.google")
        } else {
            ("1.0.0.1", "cloudflare-dns.com")
        };
        v["dns"]["servers"].as_array_mut().unwrap().extend([
            json!({"type":"https","tag":"remote","server":"1.1.1.1","detour":"tunnel"}),
            json!({"type":"https","tag":"backup","server":backup_ip,"detour":"tunnel",
                   "tls":{"server_name":backup_name}}),
        ]);
        v["dns"]["final"] = json!("remote");
        // Some VLESS exits accept the IPv6 connection but close it before TLS.
        // Let clients use the live A records for ChatGPT over the same tunnel.
        // No fixed service IPs, system DNS changes or direct routing exceptions.
        // Return valid negative and empty answers as-is. Query the second
        // endpoint only if the first timed out, failed or returned an error.
        v["dns"]["rules"] = json!([
            {"domain_suffix":["chatgpt.com","openai.com","oaistatic.com","oaiusercontent.com"],
             "query_type":["AAAA"],"action":"predefined","rcode":"NOERROR"},
            {"action":"evaluate","server":"remote","timeout":"1500ms"},
            {"match_response":true,"response_rcode":"NOERROR","action":"respond"},
            {"match_response":true,"response_rcode":"NXDOMAIN","action":"respond"},
            {"action":"route","server":"backup","timeout":"2500ms"}
        ]);
        v["dns"]["optimistic"] = json!({"enabled":true,"timeout":"1m"});
        v["dns"]["timeout"] = json!("5s");
    }
    v
}
