//! Settings and the cached library, kept in `data\` next to the program, or in the user's own folder when a store installed it.
use crate::{Game, Res};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub backup_dir: PathBuf,
    /// Extra folders whose sub-folders are games.
    pub game_folders: Vec<PathBuf>,
    /// Games added by hand: folder or exe.
    pub added: Vec<PathBuf>,
    /// Game ids the user does not want listed.
    pub hidden: Vec<String>,
    /// Game names whose saves are never read or written.
    pub no_saves: Vec<String>,
    /// Save folders picked by hand, by game id. They replace the detected ones.
    pub save_dirs: BTreeMap<String, Vec<PathBuf>>,
    /// Exe picked by hand, by game id.
    pub exes: BTreeMap<String, PathBuf>,
    /// Banner picture picked by hand, by game id.
    pub pictures: BTreeMap<String, PathBuf>,
    /// Karo's program, when picked by hand instead of found.
    pub karo: Option<PathBuf>,
    /// How Karo opens for a game.
    pub karo_window: KaroWindow,
    /// Automatic backups kept per game. Manual ones are never removed.
    pub keep_auto: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KaroWindow {
    #[default]
    Tray,
    Minimized,
    Window,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            backup_dir: PathBuf::new(),
            game_folders: vec![],
            added: vec![],
            hidden: vec![],
            no_saves: vec![],
            save_dirs: BTreeMap::new(),
            exes: BTreeMap::new(),
            pictures: BTreeMap::new(),
            karo: None,
            karo_window: KaroWindow::Tray,
            keep_auto: 20,
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("GM_DATA") {
        return d.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    data_for(&exe, &std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default())
}

/// A copy in the Programs folder can be replaced or removed at any time, so its data lives outside it.
fn data_for(exe: &Path, local: &Path) -> PathBuf {
    let here = exe.parent().unwrap_or(Path::new(".")).join("data");
    if local.is_absolute() && exe.starts_with(local.join("Programs")) && !here.is_dir() {
        return local.join("GameManager").join("data");
    }
    here
}

impl Config {
    /// A missing file means defaults; a broken one is an error, so it is never overwritten.
    pub fn load() -> Res<Config> {
        let path = data_dir().join("config.json");
        let mut c: Config = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{} is not valid: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if c.backup_dir.as_os_str().is_empty() {
            c.backup_dir = data_dir().with_file_name("Backups");
        }
        Ok(c)
    }

    pub fn save(&self) -> Res<()> {
        write_json(&data_dir().join("config.json"), self)
    }
}

pub fn cached_library() -> Option<Vec<Game>> {
    serde_json::from_slice(&std::fs::read(data_dir().join("library.json")).ok()?).ok()
}

pub fn store_library(g: &[Game]) -> Res<()> {
    write_json(&data_dir().join("library.json"), &g)
}

/// When each game was last started from here (Unix seconds), by game id.
pub fn played() -> BTreeMap<String, u64> {
    read_map("played.json")
}
pub fn set_played(id: &str) -> Res<()> {
    let mut m = played();
    m.insert(id.into(), now());
    write_json(&data_dir().join("played.json"), &m)
}
/// Automatic backups that failed, by game id, so the window can show them.
pub fn failures() -> BTreeMap<String, String> {
    read_map("failed.json")
}
pub fn set_failure(id: &str, e: Option<String>) -> Res<()> {
    let mut m = failures();
    let changed = match e {
        Some(e) => m.insert(id.into(), e.clone()) != Some(e),
        None => m.remove(id).is_some(),
    };
    if changed { write_json(&data_dir().join("failed.json"), &m) } else { Ok(()) }
}
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
pub fn read_map<T: serde::de::DeserializeOwned>(f: &str) -> BTreeMap<String, T> {
    std::fs::read(data_dir().join(f)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn write_json<T: Serialize>(path: &Path, v: &T) -> Res<()> {
    let e = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(path.parent().unwrap()).map_err(e)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?).map_err(e)?;
    std::fs::rename(&tmp, path).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_copy_keeps_its_data_outside_the_programs_folder() {
        let local = Path::new(r"C:\Users\a\AppData\Local");
        assert_eq!(data_for(&local.join(r"Programs\GameManager\GameManager.exe"), local), local.join(r"GameManager\data"));
        assert_eq!(data_for(Path::new(r"D:\Tools\GameManager.exe"), local), Path::new(r"D:\Tools\data"));
        assert_eq!(data_for(&local.join(r"Programs\GameManager\GameManager.exe"), Path::new("")), local.join(r"Programs\GameManager\data"));
    }
}
