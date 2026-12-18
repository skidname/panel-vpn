pub const IDS: [&str; 4] = ["discord", "youtube", "openai", "telegram"];
pub fn item(i: usize) -> &'static Entry {
    CATALOG.iter().find(|e| e.id == IDS[i]).unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub enabled: bool,
    // Discord & YouTube: Zapret or VPN. ChatGPT & Telegram: VPN or normal rules.
    pub selected: [bool; 4],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            selected: [true; 4],
        }
    }
}
impl Settings {
    pub fn from_json(v: &Value) -> Self {
        let mut s = Self::default();
        for (i, key) in IDS.iter().enumerate() {
            s.selected[i] = v[*key].as_bool().unwrap_or(true);
        }
        s.enabled = v["enabled"] == true && s.valid();
        s
    }
    pub fn json(self) -> Value {
        let mut v = json!({"enabled":self.enabled});
        for (i, key) in IDS.iter().enumerate() {
            v[*key] = json!(self.selected[i]);
        }
        v
    }
    pub fn valid(self) -> bool {
        self.selected[0] || self.selected[1]
    }
    pub fn dest(self, i: usize) -> Option<&'static str> {
        if !self.enabled {
            None
        } else if i < 2 && self.selected[i] {
            Some("direct")
        } else if i < 2 || self.selected[i] {
            Some("tunnel")
        } else {
            None
        }
    }
}
