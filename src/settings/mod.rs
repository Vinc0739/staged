//! Einstellungen: Schema (`schema`) und Schichten-Speicher (`store`).
//! Reine Logik, keine GPUI-Abhängigkeit.

pub mod schema;
pub mod store;

#[allow(
    unused_imports,
    reason = "öffentliche Schnittstelle, wird ab Task 4 genutzt"
)]
pub use schema::{validate, Kind, Scope, SettingDef, REGISTRY};
#[allow(
    unused_imports,
    reason = "öffentliche Schnittstelle, wird ab Task 4 genutzt"
)]
pub use store::{RepoSyncMode, SetError, SettingsNotice, SettingsStore, Source};
