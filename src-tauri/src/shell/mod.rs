//! App shell: infrastructure ported from Sisurtic/osu-skin-configurator
//! (MIT) — skin.ini parsing, osu! install discovery, skin scanning, config
//! persistence. Business logic (their preset system) intentionally not
//! ported; i18n comes with the Phase 1 UI.

pub mod config_store;
pub mod import;
pub mod osu_path;
pub mod skin_scanner;

pub use crate::ini_reader;
