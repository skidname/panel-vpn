use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    process::{Command, Stdio},
};
use url::Url;

pub type R<T> = Result<T, &'static str>;
const PARSE: &str = "Нет поддерживаемых серверов. Проверьте формат ссылки";
const HTTP: &str = "Не удалось загрузить подписку по HTTPS";
const LIMIT: usize = 4 * 1024 * 1024;

const EXTENDED_VLESS: bool = true;
include!("../../src/profiles/parse.rs");
pub fn fetch(v: &Value) -> R<Value> {
    let url = Url::parse(v["url"].as_str().ok_or(HTTP)?).map_err(|_| HTTP)?;
    Ok(json!(get_https(&url, LIMIT)?))
}

// Only allow the structured outbound subset understood by Panel. Never pass
// user-supplied sing-box options, file references or log destinations through.
pub fn outbound(out: &Value) -> R<Value> {
    let clean = json_profile(out, 0).ok_or(PARSE)?;
    if clean["out"] != *out {
        return Err("Профиль содержит неподдерживаемые параметры");
    }
    Ok(clean["out"].clone())
}

fn get_https(url: &Url, limit: usize) -> R<String> {
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(HTTP);
    }
    let mut child = Command::new("/usr/bin/curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            // Subscription providers can require a session cookie even for
            // a 307 to the same URL. Keep curl's jar in memory per request.
            "--location",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "4",
            "--cookie",
            "/dev/null",
            "--max-filesize",
            &limit.to_string(),
            "--connect-timeout",
            "6",
            "--max-time",
            "20",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| HTTP)?;
    // Send subscription URLs over a pipe, never via process arguments.
    let sent = writeln!(
        child.stdin.take().ok_or(HTTP)?,
        "url = {}",
        json!(url.as_str())
    );
    let output = child.wait_with_output().map_err(|_| HTTP)?;
    if sent.is_err() || !output.status.success() || output.stdout.len() > limit {
        return Err(HTTP);
    }
    String::from_utf8(output.stdout).map_err(|_| HTTP)
}
