//! Game Manager engine: finds games, finds their saves, backs up and restores them.
pub mod art;
pub mod backup;
pub mod cheat;
pub mod config;
pub mod db;
pub mod dbtool;
pub mod env;
pub mod launch;
pub mod play;
pub mod saves;
pub mod scan;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub store: String,
    pub dir: PathBuf,
    pub exe: Option<PathBuf>,
    /// Store link (steam://...) used instead of the exe when there is one.
    pub uri: Option<String>,
    pub steam_id: Option<String>,
    pub gog_id: Option<String>,
    pub saves: Vec<SaveRoot>,
    /// Registry keys that hold saves (some games keep them there).
    pub reg: Vec<String>,
    /// Steam id used to find covers; set for games from any store.
    #[serde(default)]
    pub art_id: Option<String>,
    /// Unix seconds, 0 when unknown.
    #[serde(default)]
    pub last_played: u64,
}

/// A folder of saves; with `pattern`, only the matching files directly in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SaveRoot {
    pub dir: PathBuf,
    pub pattern: Option<String>,
}

/// "Gears of War: E-Day" and "gears_of_war_eday" compare equal.
pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}
