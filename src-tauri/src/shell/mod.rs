//! App shell: infrastructure ported from Sisurtic/osu-skin-configurator
//! (MIT) — skin.ini parsing, osu! install discovery, skin scanning, config
//! persistence. Business logic (their preset system) intentionally not
//! ported; i18n lives in the UI layer.

pub(crate) mod aspect;
pub mod config_store;
pub mod import;
pub mod log;
pub mod osu_path;
pub mod skin_scanner;
pub mod volumes;

pub use crate::ini_reader;
