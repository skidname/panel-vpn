#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub enum Kernel {
    #[default]
    SingBox,
    Xray,
}
impl Kernel {
    pub fn name(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Xray => "Xray",
        }
    }
    pub fn effective(self, o: &Value) -> Self {
        if o["type"] == "vless"
            && (o["transport"]["type"] == "xhttp" || o["encryption"].is_string())
        {
            return Self::Xray;
        }
        if self == Self::Xray
            && matches!(
                o["type"].as_str(),
                Some("vless" | "vmess" | "trojan" | "shadowsocks" | "http" | "socks")
            )
            && o["plugin"].is_null()
            && o["udp_over_tcp"].is_null()
            && matches!(
                o["transport"]["type"].as_str(),
                None | Some("ws" | "grpc" | "httpupgrade")
            )
            && o["alter_id"].as_u64().unwrap_or(0) == 0
            && !matches!(o["version"].as_str(), Some("4" | "4a"))
        {
            Self::Xray
        } else {
            Self::SingBox
        }
    }
}
