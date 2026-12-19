// Process paths come from /proc on Linux. A desktop entry or wrapper script
// may have a different name from the actual binary.
fn local_exe(s: &str) -> bool {
    Path::new(s).is_absolute() && s.len() <= 4096 && !s.chars().any(char::is_control)
}
fn custom_key(raw: &str) -> R<String> {
    let s = raw.trim();
    if local_exe(s) {
        return Ok(s.into());
    }
    domain(s).ok_or("Укажите домен или полный путь Linux")
}
fn app_patterns(item: &Entry, patterns: &mut Vec<String>) {
    let names = match item.id {
        "chrome" => "chrome chromium google-chrome google-chrome-stable chromium-browser",
        // Match the native executable (including the release channels), never
        // all Electron clients. Voice packets often carry only a numeric IP.
        "discord" => "discord DiscordCanary DiscordPTB DiscordDevelopment discord-canary discord-ptb discord-development vesktop vesktop-bin",
        "telegram" => "Telegram telegram-desktop",
        "yandex" => "yandex_browser yandex-browser yandex-browser-stable",
        "edge" => "msedge microsoft-edge microsoft-edge-stable",
        "brave" => "brave brave-browser brave-browser-stable",
        "firefox" => "firefox firefox-bin firefox-esr",
        "opera" => "opera opera-stable",
        "opera-gx" => "opera-gx",
        "zenbrowser" => "zen zen-bin zen-browser",
        "vivaldi" => "vivaldi vivaldi-bin vivaldi-stable",
        _ => item.names,
    };
    for name in names.split_ascii_whitespace() {
        patterns.push(format!(r"(?i)/{}$", quote(name.trim_end_matches(".exe"))));
    }
}
