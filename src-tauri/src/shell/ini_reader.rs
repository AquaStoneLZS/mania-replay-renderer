// skin.ini parsing for shell-side commands (commands/skins.rs `skin_ini_read`) and
// integration tests: re-exports the core parser so every caller exercises
// the single production parser (a fork would drift — e.g. miss the UTF-8
// BOM strip and the `//` comment stripping).
pub use crate::ini_reader::*;
