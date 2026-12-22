//! osu!lazer render mode support (decision D14).
//!
//! lazer's textures, samples and fonts (osu-resources, CC-BY-NC; Torus and
//! Venera need a commercial licence) are read at run time from the user's
//! own lazer install and are never copied into the repo or the release.

pub(crate) mod cli;
pub mod install;
mod leaderboard;
pub mod carousel;
mod folder_set;
pub mod fonts;
pub mod library;
pub mod localisation;
pub mod play;
pub mod realm;
pub mod resources;
pub mod select;
pub mod skin;
pub mod types;
