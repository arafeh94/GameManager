//! Backups are plain zip files in `<backup folder>\<game>\`, readable without this program.
//! `gm.json` inside each one says where its files came from.
use crate::env::{stamp, Env};
use crate::saves::wild;
use crate::{Game, Res, SaveRoot};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Manual,
    Auto,
    /// Taken just before a restore, so the restore can be undone.
    Undo,
}
impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Manual => "manual",
            Kind::Auto => "auto",
            Kind::Undo => "undo",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub path: PathBuf,
    /// "2026-12-26 07-30-12-345"
    pub time: String,
    pub kind: Kind,
    pub size: u64,
}

#[derive(Debug)]
pub enum Outcome {
    Saved(Backup),
    /// Same files as the newest backup.
    Unchanged,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    game: String,
    roots: Vec<MetaRoot>,
    reg: Vec<String>,
    /// Modified time in ms, by name inside the zip.
    times: HashMap<String, u64>,
}
#[derive(Serialize, Deserialize)]
struct MetaRoot {
    dir: String,
    pattern: Option<String>,
}

struct Item {
    path: PathBuf,
    name: String,
    size: u64,
    time: u64,
}

fn err(p: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

pub fn folder(root: &Path, g: &Game) -> PathBuf {
    let n: String = g.name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = n.trim_end_matches('.');
    root.join(if n.is_empty() { "Unnamed" } else { n })
}

/// Newest first.
pub fn list(root: &Path, g: &Game) -> Vec<Backup> {
    let mut v: Vec<Backup> = fs::read_dir(folder(root, g))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let (time, kind) = n.strip_suffix(".zip")?.rsplit_once(' ')?;
            let kind = [Kind::Manual, Kind::Auto, Kind::Undo].into_iter().find(|k| k.word() == kind)?;
            Some(Backup { path: e.path(), time: time.into(), kind, size: e.metadata().ok()?.len() })
        })
        .collect();
    v.sort_by(|a, b| b.time.cmp(&a.time));
    v
}

fn collect(dir: &Path, prefix: &str, pattern: Option<&str>, out: &mut Vec<Item>) -> Res<()> {
    for e in fs::read_dir(dir).map_err(err(dir))? {
        let e = e.map_err(err(dir))?;
        let m = e.metadata().map_err(err(&e.path()))?;
        let n = e.file_name().into_string().map_err(|n| format!("Unreadable file name: {n:?}"))?;
        let name = format!("{prefix}/{n}");
        if m.is_symlink() {
            continue;
        }
        if m.is_dir() {
            if pattern.is_none() {
                collect(&e.path(), &name, None, out)?;
            }
        } else if pattern.is_none_or(|p| wild(p, &n)) {
            let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            out.push(Item { path: e.path(), name, size: m.len(), time });
        }
    }
    Ok(())
}

/// Size of the saves in bytes, and when the newest one was written (Unix seconds).
pub fn usage(g: &Game) -> (u64, u64) {
    let mut v = vec![];
    for r in &g.saves {
        let _ = collect(&r.dir, "", r.pattern.as_deref(), &mut v);
    }
    (v.iter().map(|i| i.size).sum(), v.iter().map(|i| i.time / 1000).max().unwrap_or(0))
}

fn fnv(h: &mut u64, b: &[u8]) {
    for x in b {
        *h = (*h ^ *x as u64).wrapping_mul(0x100000001b3);
    }
}

fn reg_tool(args: &[&std::ffi::OsStr]) -> Res<()> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new("reg.exe").args(args).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else { Err(format!("Registry: {}", String::from_utf8_lossy(&o.stderr).trim())) }
}

pub fn create(root: &Path, g: &Game, env: &Env, kind: Kind, keep_auto: usize) -> Res<Outcome> {
    let dir = folder(root, g);
    let mut items = vec![];
    let mut roots = vec![];
    for r in g.saves.iter().filter(|r| r.dir.is_dir()) {
        if crate::env::strip(&dir, &r.dir).is_some() {
            return Err("The backup folder is inside the save folder".into());
        }
        collect(&r.dir, &roots.len().to_string(), r.pattern.as_deref(), &mut items)?;
        roots.push(MetaRoot { dir: env.tokenize(&r.dir, &g.dir), pattern: r.pattern.clone() });
    }
    let stamp = stamp();
    let tmp = dir.join(format!("{stamp}.tmp"));
    let mut regs = vec![];
    if !g.reg.is_empty() {
        fs::create_dir_all(&dir).map_err(err(&dir))?;
        for (i, k) in g.reg.iter().enumerate() {
            let f = dir.join(format!("{stamp}-{i}.reg"));
            reg_tool(&["export".as_ref(), k.as_ref(), f.as_ref(), "/y".as_ref()])?;
            let b = fs::read(&f).map_err(err(&f));
            let _ = fs::remove_file(&f);
            regs.push(b?);
        }
    }
    if items.is_empty() && regs.is_empty() {
        return Err("No saves found".into());
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let mut h = 0xcbf29ce484222325u64;
    for i in &items {
        fnv(&mut h, i.name.as_bytes());
        fnv(&mut h, &i.size.to_le_bytes());
        fnv(&mut h, &i.time.to_le_bytes());
    }
    roots.iter().for_each(|r| fnv(&mut h, r.dir.as_bytes()));
    regs.iter().for_each(|r| fnv(&mut h, r));
    let print = format!("{h:016x}");
    if kind != Kind::Manual {
        if let Some(b) = list(root, g).first() {
            if ZipArchive::new(File::open(&b.path).map_err(err(&b.path))?).is_ok_and(|z| z.comment() == print.as_bytes()) {
                return Ok(Outcome::Unchanged);
            }
        }
    }
    fs::create_dir_all(&dir).map_err(err(&dir))?;
    let done = write_zip(&tmp, g, roots, &items, &regs, &print).and_then(|_| check(&tmp));
    if let Err(e) = done {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let path = dir.join(format!("{stamp} {}.zip", kind.word()));
    fs::rename(&tmp, &path).map_err(err(&path))?;
    for (k, keep) in [(Kind::Auto, keep_auto.max(1)), (Kind::Undo, 5)] {
        for old in list(root, g).iter().filter(|b| b.kind == k).skip(keep) {
            let _ = fs::remove_file(&old.path);
        }
    }
    let size = fs::metadata(&path).map_or(0, |m| m.len());
    Ok(Outcome::Saved(Backup { path, time: stamp, kind, size }))
}

fn write_zip(tmp: &Path, g: &Game, roots: Vec<MetaRoot>, items: &[Item], regs: &[Vec<u8>], print: &str) -> Res<()> {
    let ze = |e: zip::result::ZipError| format!("Backup: {e}");
    let mut z = ZipWriter::new(BufWriter::with_capacity(1 << 20, File::create(tmp).map_err(err(tmp))?));
    let opt = SimpleFileOptions::default().compression_level(Some(1));
    for i in items {
        z.start_file(i.name.as_str(), opt.large_file(i.size > 0xF000_0000)).map_err(ze)?;
        let mut f = File::open(&i.path).map_err(err(&i.path))?;
        std::io::copy(&mut f, &mut z).map_err(err(&i.path))?;
    }
    for (i, r) in regs.iter().enumerate() {
        z.start_file(format!("reg/{i}.reg"), opt).map_err(ze)?;
        z.write_all(r).map_err(|e| e.to_string())?;
    }
    let times = items.iter().map(|i| (i.name.clone(), i.time)).collect();
    let meta = Meta { game: g.name.clone(), roots, reg: g.reg.clone(), times };
    z.start_file("gm.json", opt).map_err(ze)?;
    z.write_all(&serde_json::to_vec(&meta).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    z.set_comment(print);
    let f = z.finish().map_err(ze)?.into_inner().map_err(|e| e.to_string())?;
    f.sync_all().map_err(err(tmp))
}

/// Reads everything back; the zip checksums catch any damage.
pub fn check(p: &Path) -> Res<()> {
    let mut z = ZipArchive::new(File::open(p).map_err(err(p))?).map_err(|e| format!("Damaged backup: {e}"))?;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| format!("Damaged backup: {e}"))?;
        std::io::copy(&mut f, &mut std::io::sink()).map_err(|e| format!("Damaged backup: {e}"))?;
    }
    Ok(())
}

/// One finished move, undone in reverse order if a later one fails.
type Moves = Vec<(PathBuf, PathBuf)>;

fn mv(from: &Path, to: &Path, done: &mut Moves) -> Res<()> {
    fs::rename(from, to).map_err(|e| format!("{}: {e}. Is the game running?", from.display()))?;
    done.push((from.into(), to.into()));
    Ok(())
}

/// Puts a backup back. The current saves are backed up first, and nothing changes unless all of it can.
pub fn restore(root: &Path, g: &Game, env: &Env, b: &Path) -> Res<()> {
    if crate::play::running(g) {
        return Err("Close the game first".into());
    }
    check(b)?;
    let mut z = ZipArchive::new(File::open(b).map_err(err(b))?).map_err(|e| e.to_string())?;
    let mut s = String::new();
    z.by_name("gm.json").map_err(|_| "Not a Game Manager backup")?.read_to_string(&mut s).map_err(|e| e.to_string())?;
    let meta: Meta = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    let roots: Vec<SaveRoot> =
        meta.roots.iter().map(|r| SaveRoot { dir: env.expand(&r.dir, &g.dir), pattern: r.pattern.clone() }).collect();
    for r in &roots {
        if !r.dir.is_absolute() || (r.pattern.is_none() && (env.is_shared(&r.dir) || crate::env::strip(&g.dir, &r.dir).is_some())) {
            return Err(format!("Refusing to replace {}", r.dir.display()));
        }
    }
    // Back up what the restore will replace, which may differ from what is detected today.
    let mut now = g.clone();
    now.saves = roots.clone();
    now.reg = meta.reg.clone();
    now.reg.retain(|k| g.reg.contains(k));
    let has_files = roots.iter().any(|r| fs::read_dir(&r.dir).is_ok_and(|mut d| d.next().is_some()));
    if has_files || !now.reg.is_empty() {
        match create(root, &now, env, Kind::Undo, usize::MAX) {
            Err(e) if e != "No saves found" => return Err(format!("Could not back up the current saves first. {e}")),
            _ => {}
        }
    }

    let tag = stamp();
    let new = |r: &SaveRoot, i: usize| r.dir.with_file_name(format!(".gm-new-{tag}-{i}"));
    let old = |r: &SaveRoot, i: usize| r.dir.with_file_name(format!(".gm-old-{tag}-{i}"));
    let mut done: Moves = vec![];
    let result = (|| -> Res<()> {
        for (i, r) in roots.iter().enumerate() {
            fs::create_dir_all(new(r, i)).map_err(err(&r.dir))?;
        }
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|e| e.to_string())?;
            let name = f.name().to_string();
            let Some(p) = f.enclosed_name() else { return Err(format!("Unsafe path in backup: {name}")) };
            let mut c = p.components();
            let Some(n) = c.next().and_then(|c| c.as_os_str().to_str()?.parse::<usize>().ok()) else { continue };
            let Some(r) = roots.get(n) else { continue };
            let to = new(r, n).join(c.as_path());
            fs::create_dir_all(to.parent().unwrap()).map_err(err(&to))?;
            let mut w = File::create(&to).map_err(err(&to))?;
            std::io::copy(&mut f, &mut w).map_err(err(&to))?;
            if let Some(t) = meta.times.get(&name) {
                let _ = w.set_modified(UNIX_EPOCH + Duration::from_millis(*t));
            }
        }
        for (i, r) in roots.iter().enumerate() {
            let (new, old) = (new(r, i), old(r, i));
            match &r.pattern {
                None => {
                    if r.dir.exists() {
                        mv(&r.dir, &old, &mut done)?;
                    }
                    mv(&new, &r.dir, &mut done)?;
                }
                Some(p) => {
                    fs::create_dir_all(&r.dir).map_err(err(&r.dir))?;
                    fs::create_dir_all(&old).map_err(err(&old))?;
                    for (from, to) in [(&r.dir, &old), (&new, &r.dir)] {
                        let names: Vec<_> = fs::read_dir(from).map_err(err(from))?.flatten().collect();
                        for e in names {
                            if e.path().is_file() && wild(p, &e.file_name().to_string_lossy()) {
                                mv(&e.path(), &to.join(e.file_name()), &mut done)?;
                            }
                        }
                    }
                }
            }
        }
        for (i, k) in meta.reg.iter().enumerate() {
            if !g.reg.contains(k) {
                continue;
            }
            let mut b = vec![];
            z.by_name(&format!("reg/{i}.reg")).map_err(|e| e.to_string())?.read_to_end(&mut b).map_err(|e| e.to_string())?;
            let f = std::env::temp_dir().join(format!("gm-{tag}-{i}.reg"));
            fs::write(&f, b).map_err(err(&f))?;
            let r = reg_tool(&["import".as_ref(), f.as_ref()]);
            let _ = fs::remove_file(&f);
            r?;
        }
        Ok(())
    })();
    let mut stuck = None;
    if result.is_err() {
        for (from, to) in done.iter().rev() {
            if let Err(e) = fs::rename(to, from) {
                stuck = Some(format!("{} is now at {} ({e})", from.display(), to.display()));
            }
        }
    }
    if let Some(s) = stuck {
        // Leave every folder where it is: they hold the only copies outside the backup.
        return Err(format!("{}. Undoing it failed too: {s}", result.unwrap_err()));
    }
    for (i, r) in roots.iter().enumerate() {
        let _ = fs::remove_dir_all(new(r, i));
        let _ = fs::remove_dir_all(old(r, i));
    }
    result
}
