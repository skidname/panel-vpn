//! Packaged Linux helper. Only the fixed TUN command needs polkit.
//! The GUI, profile storage, subscriptions and rule editor run as the user.
mod profiles;
#[allow(dead_code)]
#[path = "../../src/routes.rs"]
mod routes;
mod runtime;
mod zapret {
    use crate::routes::{Entry, CATALOG};
    use serde_json::{json, Value};
    include!("../../src/zapret/settings.rs");
}
use profiles::R;
use serde_json::{json, Value};
use std::io::{BufRead, Read};
use zeroize::Zeroizing;

fn rules(v: &Value) -> R<routes::Rules> {
    let rules = routes::Rules::from_json(v);
    if rules.custom.len() > 256 || rules.json() != *v {
        return Err("Проверьте правила. Пути Windows нужно заменить путями Linux.");
    }
    if rules.zap.enabled {
        return Err(
            "Компонент WinDivert доступен только в Windows. Отключите «Запрет» перед импортом.",
        );
    }
    Ok(rules)
}

fn run() -> R<Value> {
    let command = std::env::args().nth(1).ok_or("Не задана команда")?;
    let privileged = unsafe { libc::geteuid() == 0 };
    if (command == "tun") != privileged {
        return Err("Используйте обычный сеанс для Panel и polkit для TUN");
    }
    let limit = if privileged {
        512 * 1024
    } else {
        40 * 1024 * 1024
    };
    let mut line = Zeroizing::new(String::new());
    std::io::stdin()
        .lock()
        .take(limit)
        .read_line(&mut line)
        .map_err(|_| "Ошибка чтения")?;
    if line.len() >= limit as usize || !line.ends_with('\n') {
        return Err("Проверьте размер запроса");
    }
    let v: Value = serde_json::from_str(&line).map_err(|_| "Проверьте формат запроса")?;
    match command.as_str() {
        "merge" => {
            let mut merged = profiles::batch::merge(&v["data"], v["input"].as_str())?;
            let old = v["data"]["profiles"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            merged["remap"] = json!(profiles::batch::remap(
                old,
                merged["profiles"].as_array().unwrap()
            ));
            Ok(merged)
        }
        "catalog" => Ok(json!({
            "groups":routes::GROUPS,
            "apps":routes::CATALOG.iter().map(|e|json!([e.id,e.group,e.title])).collect::<Vec<_>>(),
            "presets":routes::PRESETS.iter().enumerate().map(|(i,(name,_))|{
                let mut r=routes::Rules::default(); r.preset(i); json!([name,r.json()])
            }).collect::<Vec<_>>()
        })),
        "rules" => {
            let mut r = rules(&v["routes"])?;
            if let Some(s) = v["add"].as_str() {
                r.add(s)?;
            }
            Ok(r.json())
        }
        "tun" | "local" | "check" => runtime::run(&command, &v),
        _ => Err("Неизвестная команда"),
    }
}
fn main() {
    match run() {
        Ok(v) => println!("{v}"),
        Err(message) => {
            println!("{}", json!({"error":message}));
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_custom_outbounds_and_windows_drivers() {
        let mut r = routes::Rules::default();
        r.zap.enabled = true;
        assert!(rules(&r.json()).is_err());
        let forbidden = json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":80,"bind_interface":"lo"});
        assert!(profiles::outbound(&forbidden).is_err());
    }
    #[test]
    fn linux_process_and_custom_routes() -> R<()> {
        let mut r = routes::Rules::default();
        r.add("/opt/game/dota2")?;
        r.add("work.test")?;
        r.selected.insert("telegram".to_string());
        assert_eq!(rules(&r.json())?, r);
        let mut config = runtime::configuration_for_test();
        r.apply(&mut config);
        let text = config.to_string();
        assert!(
            text.contains("telegram-desktop")
                && text.contains("work.test")
                && text.contains("/opt/game/dota2")
        );
        assert!(!text.contains(".exe"));
        Ok(())
    }
}
