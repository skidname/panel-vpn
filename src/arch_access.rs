//! Desktop handle for the native Arch session. Reuse the portable .panel schema.
use crate::{
    engine::Core,
    profiles::R,
    routes::{Entry, CATALOG},
};
use serde_json::{json, Value};
include!("zapret/settings.rs");

pub struct Standalone(Core);
impl Standalone {
    pub fn start(mut settings: Settings) -> R<Self> {
        settings.enabled = true;
        if !settings.valid() {
            return Err("Выберите Discord или YouTube");
        }
        Core::direct_access(settings).map(Self)
    }
    pub fn running(&mut self) -> bool {
        self.0.alive()
    }
}
