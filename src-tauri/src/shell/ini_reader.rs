// skin.ini parsing for shell-side commands (lib.rs `skin_ini_read`) and
// integration tests. This used to be a hand-copied fork of the core parser
// and had already drifted (no UTF-8 BOM strip, and it would have missed the
// `//` comment stripping); it now re-exports the core module so every caller
// exercises the single production parser.
pub use crate::ini_reader::*;
