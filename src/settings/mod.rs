//! Einstellungen: Schema (`schema`) und Schichten-Speicher (`store`).
//! Reine Logik, keine GPUI-Abhängigkeit.

pub mod repo_sync;
pub mod schema;
pub mod store;

#[allow(
    unused_imports,
    reason = "öffentliche Schnittstelle; die App bindet sie erst mit der Einstellungs-UI an"
)]
pub use schema::{validate, Kind, Scope, SettingDef, REGISTRY};
#[allow(
    unused_imports,
    reason = "öffentliche Schnittstelle; die App bindet sie erst mit der Einstellungs-UI an"
)]
pub use store::{RepoSyncMode, SetError, SettingsNotice, SettingsStore, Source};
