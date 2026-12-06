//! Einstellungen: Schema (`schema`), Schichten-Speicher (`store`), Suche und
//! Blättern für den Dialog (`browse`) und die Repo-Schicht (`repo_sync`).
//! Reine Logik, keine GPUI-Abhängigkeit.

pub mod browse;
pub mod repo_sync;
pub mod schema;
pub mod store;
pub mod transfer;

pub use schema::REGISTRY;
pub use store::{SettingsNotice, SettingsStore, Source};
