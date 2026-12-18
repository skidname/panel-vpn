//! Direct HTTPS for selected services. Keep the existing VPN routing decision
//! and the original destination. No injected certificates or system proxy.
use crate::{
    profiles::R,
    zapret::{self, Settings},
};
use serde_json::{json, Value};

pub fn selected(v: &Value) -> R<Settings> {
    let s = Settings::from_json(v);
    if !s.enabled || s.json() != *v {
        return Err("Выберите Discord или YouTube");
    }
    Ok(s)
}
fn ports(s: Settings) -> Value {
    if s.selected[0] {
        json!([443, 2053, 2083, 2087, 2096, 8443])
    } else {
        json!([443])
    }
}

pub fn standalone(s: Settings, ctrl: u16, token: &str) -> Value {
    let mut cfg = json!({
        "log":{"level":"warn"},
        "inbounds":[{"type":"tun","tag":"in","interface_name":"panel0",
            "address":["172.29.55.1/30","fdfe:1234::1/126"],
            "auto_route":true,"auto_redirect":true,"stack":"mixed",
            "dns_mode":"disabled",
            "route_exclude_address":["10.0.0.0/8","172.16.0.0/12","192.168.0.0/16","169.254.0.0/16","fc00::/7","fe80::/10"]}],
        "outbounds":[{"type":"direct","tag":"direct"}],
        "route":{"auto_detect_interface":true,"final":"direct","rules":[
            {"port":ports(s),"invert":true,"action":"bypass"},
            {"inbound":"in","action":"route","outbound":"direct"}
        ]},
        "experimental":{"clash_api":{"external_controller":format!("127.0.0.1:{ctrl}"),"secret":token}}
    });
    apply(&mut cfg, s);
    cfg
}

// Run after Rules::apply and the address-family guards. Only a flow that
// already matched a direct rule may enter this handler. In particular a
// higher-priority app routed to the VPN must never become a direct exception.
pub fn apply(cfg: &mut Value, s: Settings) {
    let domains: Vec<_> = (0..2)
        .filter(|&i| s.selected[i])
        .flat_map(|i| zapret::item(i).domains.split_ascii_whitespace())
        .collect();
    let rules = cfg["route"]["rules"].as_array_mut().unwrap();
    let original = std::mem::take(rules);
    let mut sniff = original
        .iter()
        .find(|r| r["action"] == "sniff")
        .cloned()
        .unwrap_or_else(
            || json!({"port":[],"action":"sniff","sniffer":["tls","quic"],"timeout":"100ms"}),
        );
    let list = sniff["port"].as_array_mut().unwrap();
    for port in ports(s).as_array().unwrap() {
        if !list.contains(port) {
            list.push(port.clone());
        }
    }
    // Even application matches need SNI before routing a direct connection.
    // Leave the DNS hijack and non-target interface bypass first.
    let mut pending = Some(sniff);
    for rule in original {
        if rule["action"] == "sniff" {
            continue;
        }
        if matches!(rule["action"].as_str(), Some("hijack-dns" | "bypass")) {
            rules.push(rule);
            continue;
        }
        if let Some(sniff) = pending.take() {
            rules.push(sniff);
        }
        if rule["action"] == "route" && rule["outbound"] == "direct" {
            let mut scope = rule.clone();
            scope.as_object_mut().unwrap().remove("action");
            scope.as_object_mut().unwrap().remove("outbound");
            // HTTP/3 has no TLS records. Only recognized QUIC for these
            // services gets a prompt refusal, allowing HTTP/2 over TCP.
            rules.push(json!({"type":"logical","mode":"and","rules":[scope,
                {"network":"udp","port":443,"protocol":"quic","domain_suffix":domains}],
                "action":"reject","no_drop":true}));
            rules.push(json!({"type":"logical","mode":"and","rules":[scope,
                {"network":"tcp","port":ports(s),"protocol":"tls","domain_suffix":domains}],
                "action":"route","outbound":"direct","tls_record_fragment":true}));
        }
        rules.push(rule);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verify_tls_records_and_vpn_routing() {
        use std::process::{Command, Stdio};
        let s = Settings {
            enabled: true,
            selected: [true, true, true, true],
        };
        let mut cfg = crate::runtime::configuration_for_test();
        let r = crate::routes::Rules {
            zap: Settings {
                selected: [true, false, true, true],
                ..s
            },
            ..Default::default()
        };
        r.apply(&mut cfg);
        crate::runtime::split_guard(&mut cfg, true);
        apply(&mut cfg, r.zap);
        let mut p = Command::new("/usr/bin/python")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/access_test.py"))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(p.stdin.take().unwrap(), &[standalone(s, 9999, "test"), cfg])
            .unwrap();
        assert!(p.wait().unwrap().success());
    }
    #[test]
    fn direct_only_is_independent_and_scoped() {
        let s = Settings {
            enabled: true,
            selected: [false, true, true, true],
        };
        let cfg = standalone(s, 9999, "test");
        assert_eq!(cfg["outbounds"], json!([{"type":"direct","tag":"direct"}]));
        assert!(cfg.get("dns").is_none());
        assert_eq!(cfg["inbounds"][0]["dns_mode"], "disabled");
        assert_eq!(cfg["route"]["rules"][0]["action"], "bypass");
        let text = cfg.to_string();
        assert!(text.contains("googlevideo.com"));
        assert!(!text.contains("discord.com") && !text.contains("chatgpt.com"));
        assert!(selected(&Settings::default().json()).is_err());
    }
    #[test]
    fn service_overrides_keep_their_destinations() {
        for only in [false, true] {
            let mut r = crate::routes::Rules {
                only,
                ..Default::default()
            };
            r.selected.insert("chrome".into());
            r.zap = Settings {
                enabled: true,
                selected: [true, false, true, true],
            };
            let mut cfg = crate::runtime::configuration_for_test();
            r.apply(&mut cfg);
            crate::runtime::split_guard(&mut cfg, true);
            apply(&mut cfg, r.zap);
            let rules = cfg["route"]["rules"].as_array().unwrap();
            assert_eq!(rules[0]["action"], "hijack-dns");
            assert!(rules.iter().any(|r| r["tls_record_fragment"] == true));
            for rule in rules.iter().filter(|r| r["tls_record_fragment"] == true) {
                assert_eq!(rule["outbound"], "direct");
                assert!(rule["rules"][1]["domain_suffix"]
                    .to_string()
                    .contains("discord.com"));
                assert!(!rule["rules"][1]["domain_suffix"]
                    .to_string()
                    .contains("youtube.com"));
            }
            for domain in ["youtube.com", "chatgpt.com", "telegram.org"] {
                let target = rules
                    .iter()
                    .find(|r| {
                        r["domain_suffix"]
                            .as_array()
                            .is_some_and(|ds| ds.iter().any(|d| d == domain))
                    })
                    .unwrap();
                assert_eq!(target["outbound"], "tunnel");
            }
        }
    }
}
