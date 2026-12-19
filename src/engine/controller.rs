fn request(port: u16, token: &str, path: &str) -> Option<BufReader<TcpStream>> {
    controller_request(port, token, path, None)
}
fn controller_request(
    port: u16,
    token: &str,
    path: &str,
    patch: Option<&str>,
) -> Option<BufReader<TcpStream>> {
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    )
    .ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(8))).ok()?;
    sock.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    let (method, content, expected) = match patch {
        Some(body) => (
            "PATCH",
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
            "204",
        ),
        None => ("GET", "\r\n".to_owned(), "200"),
    };
    write!(sock,"{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n{content}").ok()?;
    let mut reader = BufReader::new(sock);
    let mut line = String::new();
    reader.by_ref().take(1024).read_line(&mut line).ok()?;
    if line.split_whitespace().nth(1) != Some(expected) {
        return None;
    }
    for _ in 0..64 {
        line.clear();
        reader.by_ref().take(4096).read_line(&mut line).ok()?;
        if line == "\r\n" {
            return Some(reader);
        }
    }
    None
}
// Both the overview and server list time the same request through an outbound.
// No endpoint ICMP or bare TCP handshakes are used as substitutes.
const CHECK_URL: &str = "https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204";

#[derive(Clone)]
pub(crate) struct Controller {
    port: u16,
    token: String,
}

impl Controller {
    fn use_ipv4(&self) -> bool {
        if controller_request(
            self.port,
            &self.token,
            "/configs",
            Some(r#"{"mode":"IPv4"}"#),
        )
        .is_none()
        {
            return false;
        }
        request(self.port, &self.token, "/configs")
            .and_then(|rd| serde_json::from_reader::<_, Value>(rd.take(16384)).ok())
            .is_some_and(|cfg| cfg["mode"] == "IPv4")
    }

    // Numeric HTTPS targets force the tested address family through the
    // selected outbound. A bare TCP connect to a proxy isn't sufficient.
    fn check(&self, tag: &str, url: &str) -> Option<u64> {
        let path = format!("/proxies/{tag}/delay?timeout=5000&url={url}");
        let rd = request(self.port, &self.token, &path)?;
        let result = serde_json::from_reader::<_, Value>(rd.take(4096)).ok()?;
        result["delay"].as_u64().filter(|ms| *ms > 0 && *ms <= 5000)
    }
    fn web_delay(&self, tag: &str) -> Option<u64> {
        let primary = self.check(tag, CHECK_URL);
        #[cfg(windows)]
        if cfg!(feature = "arch-desktop") && primary.is_none() {
            // Same outbound, independent HTTPS target with no hostname lookup.
            return self.check(tag, "https%3A%2F%2F1.1.1.1%2F");
        }
        primary
    }
    pub fn check_profile(&self, index: usize) -> Option<u64> {
        self.web_delay(&format!("probe{index}"))
    }
    pub fn delay(&self) -> Option<u64> {
        self.web_delay("tunnel")
    }
}
