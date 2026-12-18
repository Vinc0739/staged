//! Git-Anbindung: Anmeldung, Repo-Anlage, Abgleich über die `git`-CLI.
//! Reine Logik ohne GPUI-Abhängigkeit (Tests laufen auch als Integrationstest).

pub mod account;
pub mod auth;
pub mod base;
pub mod branches;
pub mod changes;
pub mod cli;
pub mod diff;
pub mod history;
pub mod linediff;
pub mod loopback;
pub mod message;
#[cfg(test)]
pub mod mock;
pub mod plan;
pub mod remote;
pub mod sync;
pub mod view;
