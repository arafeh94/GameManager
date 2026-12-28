//! Opens Karo on a running game, with a table and the built-in cheats. Karo attaches by itself, follows the game when it
//! starts again, and closes after it.
use crate::config::KaroWindow;
use crate::{config, play, Game, Res};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PACKAGE: &str = "com.arafeh.karo";
/// Where My Apps itself comes from.
const STORE: &str = "https://apps.ngrol.de";

fn programs() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Programs")
}

/// Karo's program, when there is one: the one picked in Settings, or else the one My Apps installed.
pub fn known(picked: Option<&Path>) -> Option<PathBuf> {
    #[cfg(feature = "testing")]
    if let Some(p) = std::env::var_os("GM_KARO") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    picked.map(Path::to_path_buf).into_iter().chain([programs().join(r"Karo\Karo.exe")]).find(|p| p.is_file())
}

pub fn engine() -> Option<PathBuf> {
    known(config::Config::load().ok().and_then(|c| c.karo).as_deref())
}

/// Whether a program picked by hand is Karo.
pub fn is_engine(p: &Path) -> bool {
    p.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("karo.exe"))
}

/// What to open to get Karo: its page in My Apps, or the place My Apps comes from.
fn source(programs: &Path) -> (PathBuf, String) {
    let store = programs.join(r"MyApps\MyApps.exe");
    if store.is_file() { (store, format!("--app {PACKAGE}")) } else { (STORE.into(), String::new()) }
}

pub fn get() -> Res<()> {
    let (what, args) = source(&programs());
    play::shell(&what, &args, None)
}

/// A cheat that works in every game: a speed while a key is held.
#[derive(Clone, Debug, PartialEq)]
pub struct Cheat {
    pub id: String,
    pub name: String,
    /// The amounts to choose from: lowest, highest, usual.
    pub range: Option<[f32; 3]>,
    /// The key, by its Windows number.
    key: u16,
}

impl Cheat {
    /// The amount chosen for a game, when this cheat has one.
    pub fn amount(&self, o: &crate::launch::Options) -> Option<f32> {
        let [lo, hi, usual] = self.range?;
        Some(o.amounts.get(&self.id).copied().unwrap_or(usual).clamp(lo, hi))
    }
}

pub fn list() -> Vec<Cheat> {
    let c = |id: &str, name: &str, range, key| Cheat { id: id.into(), name: name.into(), range: Some(range), key };
    vec![
        // Slows the game while right click is held.
        c("focus-shot", "Focus Shot", [0.5, 1.0, 0.75], 2),
        // Speeds it up while the upper thumb button (Mouse 5) is held.
        c("speed-up", "Speed Up", [1.0, 100.0, 2.0], 6),
    ]
}

/// One line of the file Karo reads.
#[derive(Debug, PartialEq, Serialize)]
struct Hold {
    keys: Vec<u16>,
    speed: f32,
}

fn holds(o: &crate::launch::Options) -> Vec<Hold> {
    let on = list().into_iter().filter(|c| o.cheats && o.scripts.contains(&c.id));
    on.filter_map(|c| Some(Hold { keys: vec![c.key], speed: c.amount(o)? })).collect()
}

fn keys_file(id: &str) -> PathBuf {
    config::data_dir().join("karo").join(format!("{}.json", crate::norm(id)))
}

/// Tells the Karo open for this game which cheats are on. It notices within a second.
pub fn sync(id: &str) -> Res<()> {
    let f = keys_file(id);
    let now = holds(&crate::launch::options(id)?);
    // Nothing to say, and nothing said before.
    if now.is_empty() && !f.exists() {
        return Ok(());
    }
    config::write_json(&f, &now)
}

/// The game's own process: the one using the most memory, once that has been the same one for a while.
fn main_process(g: &Game) -> Option<u32> {
    let start = Instant::now();
    let (mut last, mut same) = (None, 0);
    while start.elapsed() < Duration::from_secs(240) {
        let now = play::biggest(g);
        same = if now.is_some() && now == last { same + 1 } else { 0 };
        if same == 3 {
            return now.map(|n| n.0);
        }
        last = now;
        std::thread::sleep(Duration::from_secs(1));
    }
    None
}

/// The words that keep Karo's window away from the game. Versions before 1.1 would take them for a table.
fn quietly(karo: &Path) -> &'static str {
    let how = config::Config::load().map(|c| c.karo_window).unwrap_or_default();
    match how {
        _ if version(karo) < (1, 1) => "",
        KaroWindow::Tray => "--tray ",
        KaroWindow::Minimized => "--minimized ",
        KaroWindow::Window => "",
    }
}

/// A program's version, from its file. (0, 0) when it doesn't say.
fn version(p: &Path) -> (u32, u32) {
    use windows_sys::Win32::Storage::FileSystem::*;
    let p: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0]).collect();
    unsafe {
        let mut b = vec![0u8; GetFileVersionInfoSizeW(p.as_ptr(), std::ptr::null_mut()) as usize];
        let (mut at, mut n) = (std::ptr::null_mut(), 0);
        if b.is_empty()
            || GetFileVersionInfoW(p.as_ptr(), 0, b.len() as u32, b.as_mut_ptr() as _) == 0
            || VerQueryValueW(b.as_ptr() as _, [b'\\' as u16, 0].as_ptr(), &mut at, &mut n) == 0
        {
            return (0, 0);
        }
        let v = (*(at as *const VS_FIXEDFILEINFO)).dwFileVersionMS;
        (v >> 16, v & 0xFFFF)
    }
}

/// Waits for the game and opens Karo on it. One still open for the same game and table goes on instead.
pub fn attach(g: &Game, table: Option<&Path>) -> Res<()> {
    let karo = engine().ok_or("Karo is not installed")?;
    let pid = main_process(g).ok_or("Karo was not opened, because the game did not start")?;
    sync(&g.id)?;
    let mut args = format!("{}--game {pid} --keys \"{}\"", quietly(&karo), keys_file(&g.id).display());
    if let Some(t) = table.filter(|t| t.is_file()) {
        args += &format!(" \"{}\"", t.display());
    }
    play::shell_as(&karo, &args, karo.parent(), play::needs_admin(pid)).map_err(|e| format!("Karo did not open. {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn built_in_cheats() {
        let c = &list()[0];
        let mut o = crate::launch::Options { cheats: true, ..Default::default() };
        o.set_script("a", true);
        o.set_script("focus-shot", true);
        o.set_script("a", false);
        assert_eq!(o.scripts, ["focus-shot"]);
        assert_eq!(c.amount(&o), Some(0.75));
        o.amounts.insert(c.id.clone(), 0.2);
        assert_eq!(c.amount(&o), Some(0.5));
        assert_eq!(serde_json::to_string(&holds(&o)).unwrap(), r#"[{"keys":[2],"speed":0.5}]"#);
        o.set_script("speed-up", true);
        assert_eq!(serde_json::to_string(&holds(&o)).unwrap(), r#"[{"keys":[2],"speed":0.5},{"keys":[6],"speed":2.0}]"#);
        o.cheats = false;
        assert!(holds(&o).is_empty());
    }
    #[test]
    fn versions() {
        let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap());
        assert!(version(&windows.join("explorer.exe")) >= (6, 2));
        assert_eq!(version(&windows.join("win.ini")), (0, 0));
    }
    #[test]
    fn where_karo_comes_from() {
        let d = std::env::temp_dir().join(format!("gm-karo-{}", std::process::id()));
        std::fs::create_dir_all(d.join("MyApps")).unwrap();
        assert_eq!(source(&d), (STORE.into(), String::new()));
        let store = d.join(r"MyApps\MyApps.exe");
        std::fs::write(&store, "").unwrap();
        assert_eq!(source(&d), (store.clone(), "--app com.arafeh.karo".into()));
        assert!(!is_engine(&store) && !is_engine(&d.join("karo.exe")));
        std::fs::write(d.join("karo.exe"), "").unwrap();
        assert!(is_engine(&d.join("Karo.exe")));
        assert_eq!(known(Some(&d.join("karo.exe"))), Some(d.join("karo.exe")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
