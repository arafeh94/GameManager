//! Opens Cheat Engine on a running game, through its own "attach automatically" setting and a table given as its file.
use crate::{config, play, Game, Res};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use winreg::{enums::*, RegKey};

pub const SITE: &str = "https://www.cheatengine.org/";

/// Its settings. Tests keep away from the real ones.
const KEY: &str = if cfg!(feature = "testing") { r"Software\Game Manager Test" } else { r"Software\Cheat Engine" };

const PROGRAMS: [&str; 2] = ["cheatengine-x86_64.exe", "Cheat Engine.exe"];

static FOUND: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Cheat Engine's program, when there is one: the one picked in Settings, or else the one found.
/// That one is remembered, as this is asked often.
pub fn engine() -> Option<PathBuf> {
    #[cfg(feature = "testing")]
    if let Some(p) = std::env::var_os("GM_CHEAT_ENGINE") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    if let Some(p) = config::Config::load().ok().and_then(|c| c.cheat_engine).filter(|p| p.is_file()) {
        return Some(p);
    }
    let mut f = FOUND.lock().unwrap();
    if !f.as_ref().is_some_and(|p| p.is_file()) {
        *f = find();
    }
    f.clone()
}

/// The same as `engine`, but never searches, so a window can ask it while drawing.
pub fn known(picked: Option<&Path>) -> Option<PathBuf> {
    picked.filter(|p| p.is_file()).map(Path::to_path_buf).or_else(|| FOUND.lock().unwrap().clone().filter(|p| p.is_file()))
}

/// Whether a program picked by hand is Cheat Engine: one of its usual names, or its `autorun` folder is beside it.
pub fn is_engine(p: &Path) -> bool {
    let usual = p.file_name().is_some_and(|n| PROGRAMS.iter().any(|x| n.eq_ignore_ascii_case(x)));
    p.is_file() && (usual || p.with_file_name("autorun").is_dir())
}

/// Looks in Program Files, then follows Start menu shortcuts, then tries every folder at the top of each drive,
/// where copies without an installer usually are.
fn find() -> Option<PathBuf> {
    let under = |r: PathBuf| std::fs::read_dir(r).into_iter().flatten().flatten().map(|e| e.path());
    let inside = |d: PathBuf| PROGRAMS.iter().map(|n| d.join(n)).find(|p| p.is_file());
    let var = |v: &str| std::env::var_os(v).map(PathBuf::from);
    let named = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("cheat engine"));

    let mut dirs: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|v| var(v)).flat_map(under).filter(named).collect();
    // The newest version first.
    dirs.sort();
    if let Some(p) = dirs.into_iter().rev().find_map(inside) {
        return Some(p);
    }
    let menus = ["APPDATA", "ProgramData"].iter().filter_map(|v| var(v)).map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs"));
    let links = menus.flat_map(under).flat_map(|p| if named(&p) && p.is_dir() { under(p).collect() } else { vec![p] });
    let linked = links.filter(named).filter_map(|l| target(&std::fs::read(l).ok()?)).filter_map(|t| t.parent().map(Path::to_path_buf));
    let mut linked = linked.collect::<Vec<_>>().into_iter();
    linked.find_map(inside).or_else(|| crate::env::drives().into_iter().flat_map(under).find_map(inside))
}

/// The program a shortcut file points to: its bytes hold the full path as plain text.
fn target(b: &[u8]) -> Option<PathBuf> {
    let end = b.windows(4).position(|w| w.eq_ignore_ascii_case(b".exe"))? + 4;
    let start = b[..end].iter().rposition(|c| *c < 32)? + 1;
    let s = std::str::from_utf8(&b[start..end]).ok()?;
    (s.get(1..3) == Some(":\\")).then(|| s.into())
}

/// The names in Cheat Engine's list: split at ; or spaces, unless quoted.
fn names(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (vec![], String::new(), false);
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            ';' | ' ' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.retain(|n| !n.is_empty());
    out
}

fn joined(v: &[String]) -> String {
    v.iter().map(|n| if n.contains([' ', ';']) { format!("\"{n}\"") } else { n.clone() }).collect::<Vec<_>>().join(";")
}

/// Puts a program first in the list of what to attach to, or takes it out. True when that changed the list.
fn auto_attach(name: &str, on: bool) -> Res<bool> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY).map_err(|e| e.to_string())?;
    let mut v = names(&k.get_value::<String, _>("AutoAttach").unwrap_or_default());
    let had = v.iter().any(|n| n.eq_ignore_ascii_case(name));
    if had == on {
        return Ok(false);
    }
    if on {
        v.insert(0, name.into());
    } else {
        v.retain(|n| !n.eq_ignore_ascii_case(name));
    }
    k.set_value("AutoAttach", &joined(&v)).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Makes Cheat Engine follow the game to its next run; otherwise it stays on the closed one. Read when it starts.
/// True when that changed the setting.
fn follow(on: bool) -> Res<bool> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY).map_err(|e| e.to_string())?;
    if (k.get_value::<u32, _>("Always AutoAttach").unwrap_or(0) != 0) == on {
        return Ok(false);
    }
    k.set_value("Always AutoAttach", &(on as u32)).map_err(|e| e.to_string())?;
    Ok(true)
}

/// A cheat that works in every game: a Lua file in the `cheats` folder, named by its first line.
/// A second line `-- range 0.5 1 0.75` gives it an amount to choose: lowest, highest, usual.
#[derive(Clone, Debug, PartialEq)]
pub struct Cheat {
    pub id: String,
    pub name: String,
    pub range: Option<[f32; 3]>,
}

impl Cheat {
    /// The amount chosen for a game, when this cheat has one.
    pub fn amount(&self, o: &crate::launch::Options) -> Option<f32> {
        let [lo, hi, usual] = self.range?;
        Some(o.amounts.get(&self.id).copied().unwrap_or(usual).clamp(lo, hi))
    }
}

fn scripts_dir() -> PathBuf {
    config::data_dir().with_file_name("cheats")
}

pub fn list() -> Vec<Cheat> {
    let dir = scripts_dir();
    // A copy that came as one file brings its own first cheat.
    if !dir.exists() && std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join("focus-shot.lua"), include_str!("../cheats/focus-shot.lua"));
    }
    list_in(&dir)
}

fn list_in(dir: &Path) -> Vec<Cheat> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut v: Vec<Cheat> = files
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lua")))
        .filter_map(|p| {
            let id = p.file_stem()?.to_str()?.to_string();
            let s = std::fs::read_to_string(&p).ok()?;
            let name = s.lines().next().and_then(|l| l.strip_prefix("--")).map(str::trim).filter(|n| !n.is_empty());
            let range = s.lines().nth(1).and_then(|l| l.strip_prefix("-- range ")).and_then(|l| {
                let v: Vec<f32> = l.split_whitespace().filter_map(|n| n.parse().ok()).collect();
                <[f32; 3]>::try_from(v).ok().filter(|[lo, hi, usual]| lo < hi && (lo..=hi).contains(&usual))
            });
            Some(Cheat { range, name: name.unwrap_or(&id).into(), id })
        })
        .collect();
    v.sort_by_key(|c| c.name.to_lowercase());
    v
}

/// Where each Cheat Engine opened here finds the names of its cheats, in a file named by its process id.
fn lists_dir() -> PathBuf {
    config::data_dir().join("cheat-engine")
}

/// Puts the script that runs the cheats where Cheat Engine starts it from.
fn install_loader(ce: &Path) -> Res<()> {
    let text = include_str!("loader.lua")
        .replace("{lists}", &lists_dir().display().to_string())
        .replace("{cheats}", &scripts_dir().display().to_string());
    let to = ce.with_file_name("autorun").join("game-manager.lua");
    if std::fs::read_to_string(&to).is_ok_and(|s| s == text) {
        return Ok(());
    }
    std::fs::write(&to, text).map_err(|e| format!("{}: {e}", to.display()))
}

/// Tells the Cheat Engines open for this game which cheats are on. They notice within a second.
pub fn sync(id: &str) -> Res<()> {
    let (Some(ce), Some(o)) = (engine(), config::read_map::<Opened>(OPENED).remove(id)) else { return Ok(()) };
    let open = windows(&ce);
    let dir = lists_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Windows gives process ids out again, so the lists of closed ones must not stay.
    for p in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()) {
        let pid = p.file_stem().and_then(|s| s.to_str()?.parse::<u32>().ok());
        if pid.is_some_and(|n| !open.iter().any(|w| w.0 == n)) {
            let _ = std::fs::remove_file(p);
        }
    }
    let (chosen, all) = (crate::launch::options(id)?, list());
    let amount = |s: &String| all.iter().find(|c| c.id == *s).and_then(|c| c.amount(&chosen)).map_or(String::new(), |n| format!(" {n}"));
    let text: String = chosen.scripts.iter().map(|s| format!("{s}{}\n", amount(s))).chain(["end\n".into()]).collect();
    for w in o.windows.iter().filter(|w| open.contains(w)) {
        let f = dir.join(format!("{}.txt", w.0));
        std::fs::write(&f, &text).map_err(|e| format!("{}: {e}", f.display()))?;
    }
    Ok(())
}

/// Asks the Cheat Engines opened for this game to close, and gives them a moment to. Its script does it, as Cheat Engine
/// runs as administrator and this does not. One with addresses added by hand stays open.
fn close(id: &str, ce: &Path) {
    let Some(o) = config::read_map::<Opened>(OPENED).remove(id).filter(|o| o.loader) else { return };
    let left = || windows(ce).into_iter().filter(|w| o.windows.contains(w)).collect::<Vec<_>>();
    for w in left() {
        let _ = std::fs::write(lists_dir().join(format!("{}.txt", w.0)), "/close\nend\n");
    }
    let start = Instant::now();
    while !left().is_empty() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// A Cheat Engine opened for a game, which attaches by itself each time that program starts.
#[derive(Serialize, Deserialize)]
struct Opened {
    program: String,
    table: Option<PathBuf>,
    windows: Vec<(u32, u64)>,
    /// It started with the script that runs the built-in cheats.
    #[serde(default)]
    loader: bool,
}

const OPENED: &str = "engine.json";

/// The Cheat Engines that are open now.
fn windows(ce: &Path) -> Vec<(u32, u64)> {
    play::started(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        p.parent() == ce.parent() && (name.starts_with("cheatengine") || p == ce)
    })
}

/// Remembers the windows that were not there before. It can take a moment for one to show up.
fn remember(id: &str, mut o: Opened, ce: &Path, before: &[(u32, u64)]) -> Res<()> {
    for _ in 0..10 {
        std::thread::sleep(Duration::from_secs(1));
        let mut new = windows(ce);
        new.retain(|w| !before.contains(w));
        if !new.is_empty() {
            let mut all = config::read_map::<Opened>(OPENED);
            o.windows = new;
            all.insert(id.into(), o);
            return config::write_json(&config::data_dir().join(OPENED), &all);
        }
    }
    Ok(())
}

/// The game's own process: the one using the most memory, once that has been the same one for a while.
fn main_process(g: &Game) -> Option<PathBuf> {
    let start = Instant::now();
    let (mut last, mut same) = (None, 0);
    while start.elapsed() < Duration::from_secs(240) {
        let now = play::biggest(g);
        same = if now.is_some() && now == last { same + 1 } else { 0 };
        if same == 3 {
            return now.map(|n| n.1);
        }
        last = now;
        std::thread::sleep(Duration::from_secs(1));
    }
    None
}

/// Waits for the game, opens Cheat Engine attached to it, and closes it once the game closed.
/// One still open for this game is used again, as it attaches by itself, or closed first when it does not fit.
pub fn attach(g: &Game, table: Option<&Path>) -> Res<()> {
    let ce = engine().ok_or("Cheat Engine is not installed")?;
    let Some(p) = main_process(g) else { return Err("Cheat Engine was not opened, because the game did not start".into()) };
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let table = table.filter(|t| t.is_file());
    let open = windows(&ce);
    let cheats = !crate::launch::options(&g.id)?.scripts.is_empty();
    if config::read_map::<Opened>(OPENED)
        .get(&g.id)
        .is_some_and(|o| o.program == name && o.table.as_deref() == table && (o.loader || !cheats) && o.windows.iter().any(|w| open.contains(w)))
    {
        let r = sync(&g.id);
        play::wait_closed(g, Duration::from_secs(5));
        close(&g.id, &ce);
        return r;
    }
    close(&g.id, &ce);
    let loader = install_loader(&ce);
    let added = auto_attach(&name, true)?;
    let follows = follow(true)?;
    let file = table.map(|t| format!("\"{}\"", t.display())).unwrap_or_default();
    let opened = play::shell(&ce, &file, ce.parent()).map_err(|e| format!("Cheat Engine did not open. {e}"));
    if opened.is_ok() {
        let o = Opened { program: name.clone(), table: table.map(Path::to_path_buf), windows: vec![], loader: loader.is_ok() };
        let _ = remember(&g.id, o, &ce, &open).and_then(|_| sync(&g.id));
        play::wait_closed(g, Duration::from_secs(5));
        close(&g.id, &ce);
    }
    if added {
        auto_attach(&name, false)?;
    }
    if follows {
        follow(false)?;
    }
    opened?;
    if cheats { loader.map_err(|e| format!("The cheats were not loaded. {e}")) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_keeps_what_was_there() {
        let v = names(r#"a.exe;"my game.exe" b.exe;"#);
        assert_eq!(v, ["a.exe", "my game.exe", "b.exe"]);
        assert_eq!(joined(&v), r#"a.exe;"my game.exe";b.exe"#);
        assert!(names("").is_empty());
    }
    #[test]
    fn built_in_cheats() {
        let v = list_in(&Path::new(env!("CARGO_MANIFEST_DIR")).join("cheats"));
        let c = v.iter().find(|c| c.id == "focus-shot").unwrap();
        assert_eq!((c.name.as_str(), c.range), ("Focus Shot", Some([0.5, 1.0, 0.75])));
        assert!(list_in(Path::new("no such folder")).is_empty());
        let mut o = crate::launch::Options::default();
        o.set_script("a", true);
        o.set_script("b", true);
        o.set_script("a", false);
        assert_eq!(o.scripts, ["b"]);
        assert_eq!(c.amount(&o), Some(0.75));
        o.amounts.insert(c.id.clone(), 0.2);
        assert_eq!(c.amount(&o), Some(0.5));
    }
    #[test]
    fn picked_program() {
        let d = std::env::temp_dir().join(format!("gm-picked-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (usual, other) = (d.join("CheatEngine-x86_64.exe"), d.join("mine.exe"));
        assert!(!is_engine(&usual));
        std::fs::write(&usual, "").unwrap();
        std::fs::write(&other, "").unwrap();
        assert!(is_engine(&usual) && !is_engine(&other));
        std::fs::create_dir(d.join("autorun")).unwrap();
        assert!(is_engine(&other));
        assert_eq!(known(Some(&other)), Some(other.clone()));
        std::fs::remove_dir_all(&d).unwrap();
        assert_ne!(known(Some(&other)), Some(other));
    }
    #[test]
    fn shortcut_target() {
        assert_eq!(target(b"L\0\0\x01D:\\CE\\cheatengine-x86_64.exe\0\0"), Some(r"D:\CE\cheatengine-x86_64.exe".into()));
        assert_eq!(target(b"L\0\0nothing here"), None);
    }
    #[test]
    #[ignore = "looks at this PC"]
    fn here() {
        let t = Instant::now();
        println!("{:?} in {:?}", find(), t.elapsed());
        println!("{:?}", engine());
    }
}
