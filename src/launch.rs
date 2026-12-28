//! Named ways to start a game: a mod loader, extra arguments, steps before and after.
//! Kept in `data\launch.json`, which only the command line writes, so it can change while the window is open.
use crate::{config, Game, Res};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launch {
    pub name: String,
    /// A path (relative ones start at the game's folder), a program on PATH, or a link such as steam://...
    pub program: String,
    pub args: Vec<String>,
    /// Working folder. Without one: the program's own folder.
    pub dir: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
    /// Command lines run in order before the game; one that fails stops the launch.
    pub before: Vec<String>,
    /// Command lines run once the game has closed.
    pub after: Vec<String>,
    /// Another folder whose programs count as this game running, for games started from elsewhere.
    pub watch: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// The option Play uses. None: the normal launch.
    pub default: Option<String>,
    pub list: Vec<Launch>,
    /// Play also opens Cheat Engine on the game, with this table when there is one.
    pub cheats: bool,
    pub table: Option<PathBuf>,
    /// The built-in cheats that are on, by file name. See `cheat::list`.
    pub scripts: Vec<String>,
    /// How strong a built-in cheat is, when it is not at its usual amount. Kept while it is off.
    pub amounts: BTreeMap<String, f32>,
}

type All = BTreeMap<String, Options>;

fn load() -> Res<All> {
    let p = config::data_dir().join("launch.json");
    match std::fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{} is not valid: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(All::new()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn options(id: &str) -> Res<Options> {
    Ok(load()?.remove(id).unwrap_or_default())
}

pub fn store(id: &str, o: Options) -> Res<()> {
    let mut all = load()?;
    if o == Options::default() { all.remove(id) } else { all.insert(id.into(), o) };
    config::write_json(&config::data_dir().join("launch.json"), &all)
}

impl Options {
    /// Switches a built-in cheat on or off.
    pub fn set_script(&mut self, id: &str, on: bool) {
        self.scripts.retain(|s| s != id);
        if on {
            self.scripts.push(id.into());
        }
    }

    /// `None` asks for the default, "normal" for the game's own launch.
    pub fn pick(&self, name: Option<&str>) -> Res<Option<&Launch>> {
        let Some(n) = name.or(self.default.as_deref()) else { return Ok(None) };
        if n.eq_ignore_ascii_case("normal") {
            return Ok(None);
        }
        let l = self.list.iter().find(|l| l.name.eq_ignore_ascii_case(n));
        l.map(Some).ok_or_else(|| format!("No launch option called \"{n}\""))
    }
}

/// Extra folders to look in when deciding whether the game is running.
pub fn watched(id: &str) -> Vec<PathBuf> {
    options(id).map(|o| o.list.into_iter().filter_map(|l| l.watch).collect()).unwrap_or_default()
}

fn has_path(s: &str) -> bool {
    s.contains(['\\', '/'])
}

/// The program's full path, or the bare name when it is one to be found on PATH.
pub fn resolve(l: &Launch, base: &Path) -> Res<PathBuf> {
    let p = base.join(&l.program);
    if p.is_file() {
        return Ok(p);
    }
    let dirs = std::env::var_os("PATH").map(|v| std::env::split_paths(&v).collect::<Vec<_>>()).unwrap_or_default();
    let named = [l.program.clone(), format!("{}.exe", l.program)];
    if !has_path(&l.program) {
        if let Some(f) = dirs.iter().flat_map(|d| named.iter().map(move |n| d.join(n))).find(|f| f.is_file()) {
            return Ok(f);
        }
    }
    Err(format!("{} was not found", p.display()))
}

/// Runs command lines one after the other, hidden, in the game's folder.
pub fn steps(lines: &[String], g: &Game, env: &BTreeMap<String, String>) -> Res<()> {
    for s in lines {
        let out = Command::new("cmd.exe")
            .raw_arg(format!("/D /S /C \"{s}\""))
            .current_dir(&g.dir)
            .envs(env)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("{s}: {e}"))?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
            return Err(format!("This step failed: {s}. {why}"));
        }
    }
    Ok(())
}

pub fn start(l: &Launch, g: &Game) -> Res<()> {
    let link = l.program.contains("://");
    let program = if link { PathBuf::from(&l.program) } else { resolve(l, &g.dir)? };
    steps(&l.before, g, &l.env)?;
    if link {
        return crate::play::shell(&program, "", None);
    }
    let inside = has_path(&l.program) || g.dir.join(&l.program).is_file();
    let dir = l.dir.as_ref().map(|d| g.dir.join(d)).or_else(|| program.parent().filter(|_| inside).map(Path::to_path_buf)).unwrap_or(g.dir.clone());
    match Command::new(&program).args(&l.args).current_dir(&dir).envs(&l.env).spawn() {
        Ok(_) => Ok(()),
        // 740: the program needs admin rights, which only the shell can ask for.
        Err(e) if e.raw_os_error() == Some(740) => {
            if !l.env.is_empty() {
                return Err("This program needs admin rights, so it cannot be given environment variables".into());
            }
            let args: Vec<String> = l.args.iter().map(|a| quote(a)).collect();
            crate::play::shell(&program, &args.join(" "), Some(&dir))
        }
        Err(e) => Err(format!("{}: {e}", program.display())),
    }
}

/// Quotes one argument the way Windows programs read it back.
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.into();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out + &"\\".repeat(slashes * 2) + "\""
}

#[cfg(test)]
mod tests {
    #[test]
    fn quoting() {
        assert_eq!(super::quote("-windowed"), "-windowed");
        assert_eq!(super::quote("a b"), "\"a b\"");
        assert_eq!(super::quote(r"C:\my dir\"), r#""C:\my dir\\""#);
        assert_eq!(super::quote(r#"say "hi""#), r#""say \"hi\"""#);
    }
}
