//! Finds where a game keeps its saves.
use crate::db::Entry;
use crate::env::{same, strip, Env};
use crate::{norm, Game, SaveRoot};
use std::fs;
use std::path::{Path, PathBuf};

/// Case-insensitive match with `*` and `?`.
pub fn wild(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let s: Vec<char> = s.to_lowercase().chars().collect();
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < s.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if let Some((a, b)) = star {
            i = a + 1;
            j = b + 1;
            star = Some((a, j));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

fn dirs(p: &Path) -> Vec<(PathBuf, String)> {
    let Ok(rd) = fs::read_dir(p) else { return vec![] };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.path(), e.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// Expands one database path into the save folders that exist on this PC.
fn resolve(pat: &str, g: &Game, env: &Env, out: &mut Vec<SaveRoot>) {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let folder = g.dir.file_name().unwrap_or_default().to_string_lossy();
    let mut s = pat.replace("<storeUserId>", "*").replace("<osUserName>", &user).replace("<game>", &folder);
    s = s.replace("<storeGameId>", g.steam_id.as_deref().or(g.gog_id.as_deref()).unwrap_or("?*"));
    let mut start = PathBuf::new();
    for (t, r) in [
        ("<base>", Some(&g.dir)),
        ("<root>", env.steam.as_ref()),
        ("<home>", Some(&env.home)),
        ("<winLocalAppDataLow>", Some(&env.locallow)),
        ("<winLocalAppData>", Some(&env.local)),
        ("<winAppData>", Some(&env.roaming)),
        ("<winDocuments>", Some(&env.docs)),
        ("<winPublic>", Some(&env.public)),
        ("<winProgramData>", Some(&env.programdata)),
        ("<winDir>", Some(&env.windir)),
    ] {
        if let Some(rest) = s.strip_prefix(t) {
            let Some(r) = r else { return };
            start = r.clone();
            s = rest.to_string();
            break;
        }
    }
    if start.as_os_str().is_empty() || s.contains('<') || s.split('/').any(|p| p == "..") {
        return;
    }
    let parts: Vec<&str> = s.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    walk(start, &parts, out);
}

fn walk(at: PathBuf, parts: &[&str], out: &mut Vec<SaveRoot>) {
    let Some((p, rest)) = parts.split_first() else {
        out.push(SaveRoot { dir: at, pattern: None });
        return;
    };
    if *p == "**" {
        // Everything below: the folder itself covers it.
        if at.is_dir() {
            out.push(SaveRoot { dir: at, pattern: None });
        }
        return;
    }
    if !p.contains(['*', '?']) {
        let next = at.join(p);
        match fs::metadata(&next) {
            Ok(m) if m.is_dir() => walk(next, rest, out),
            Ok(_) if rest.is_empty() => out.push(SaveRoot { dir: at, pattern: Some(p.to_string()) }),
            _ => {}
        }
        return;
    }
    let mut files = false;
    for e in fs::read_dir(&at).into_iter().flatten().flatten() {
        if !wild(p, &e.file_name().to_string_lossy()) {
            continue;
        }
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk(e.path(), rest, out);
        } else {
            files = true;
        }
    }
    if files && rest.is_empty() {
        out.push(SaveRoot { dir: at, pattern: Some(p.to_string()) });
    }
}

const SAVE_WORDS: [&str; 7] = ["save", "saves", "savegame", "savegames", "savedgames", "saveddata", "savedata"];

/// Save folders at or below `p`; `p` itself when none has a telling name.
fn save_dirs_in(p: &Path, depth: u32, out: &mut Vec<SaveRoot>) {
    for (d, n) in dirs(p) {
        if SAVE_WORDS.contains(&norm(&n).as_str()) {
            out.push(SaveRoot { dir: d, pattern: None });
        } else if depth > 0 {
            save_dirs_in(&d, depth - 1, out);
        }
    }
}

/// Unreal and Unity put saves in a folder named by files that ship with the game.
fn engine(g: &Game, env: &Env, out: &mut Vec<SaveRoot>) {
    for (d, n) in dirs(&g.dir) {
        if n != "Engine" && (d.join("Content\\Paks").is_dir() || d.join("Binaries\\Win64").is_dir()) {
            for root in [&env.local, &env.docs.join("My Games"), &env.saved] {
                let s = root.join(&n).join("Saved\\SaveGames");
                if s.is_dir() {
                    out.push(SaveRoot { dir: s, pattern: None });
                }
            }
        }
        if n.ends_with("_Data") {
            if let Ok(t) = fs::read_to_string(d.join("app.info")) {
                let mut l = t.lines().map(str::trim);
                if let (Some(c), Some(p)) = (l.next(), l.next()) {
                    let s = env.locallow.join(c).join(p);
                    if !c.is_empty() && !p.is_empty() && s.is_dir() {
                        out.push(SaveRoot { dir: s, pattern: None });
                    }
                }
            }
        }
    }
}

/// Last resort: a folder named like the game in the places games use.
fn by_name(g: &Game, env: &Env, out: &mut Vec<SaveRoot>) {
    let want = norm(&g.name);
    if want.len() < 4 {
        return;
    }
    let mut hits = vec![];
    for root in [&env.local, &env.roaming, &env.docs, &env.docs.join("My Games"), &env.saved] {
        hits.extend(dirs(root).into_iter().filter(|(_, n)| norm(n) == want).map(|d| d.0));
    }
    for (company, _) in dirs(&env.locallow) {
        hits.extend(dirs(&company).into_iter().filter(|(_, n)| norm(n) == want).map(|d| d.0));
    }
    for h in hits {
        let n = out.len();
        save_dirs_in(&h, 3, out);
        // AppData folders can be mostly cache, so there only a telling name counts.
        if out.len() == n && strip(&h, &env.local).is_none() {
            out.push(SaveRoot { dir: h, pattern: None });
        }
    }
    save_dirs_in(&g.dir, 1, out);
}

/// Steam replacements for standalone copies keep saves by Steam id.
fn by_steam_id(g: &Game, env: &Env, ids: &[&str], out: &mut Vec<SaveRoot>) {
    let mut roots = vec![env.roaming.join("GSE Saves"), env.roaming.join("Goldberg SteamEmu Saves")];
    roots.extend(dirs(&env.public.join("Documents\\Steam")).into_iter().map(|d| d.0));
    roots.push(g.dir.join("steam_settings\\saves"));
    roots.extend(dirs(&env.local.join("Steam\\userdata")).into_iter().map(|d| d.0));
    for r in roots.iter().filter(|r| r.is_dir()) {
        for d in ids.iter().map(|i| r.join(i)).filter(|d| d.is_dir()) {
            out.push(SaveRoot { dir: d, pattern: None });
        }
    }
}

pub fn detect(g: &Game, entry: Option<Entry>, env: &Env) -> (Vec<SaveRoot>, Vec<String>) {
    let mut out = vec![];
    let mut reg = vec![];
    if let Some(e) = entry {
        Entry::list(e.saves).for_each(|p| resolve(p, g, env, &mut out));
        reg = Entry::list(e.reg).filter(|k| reg_exists(k)).map(|k| k.replace('/', "\\")).collect();
    }
    if !["Steam", "Epic", "GOG"].contains(&g.store.as_str()) {
        // A game can have several ids (editions, demos): saves may be under any of them.
        let mut ids: Vec<&str> = entry.map_or(vec![], |e| Entry::list(e.steam).collect());
        ids.extend(g.steam_id.as_deref().filter(|i| !ids.contains(i)));
        by_steam_id(g, env, &ids, &mut out);
    }
    engine(g, env, &mut out);
    let mut out = tidy(out, g, env);
    if out.is_empty() && reg.is_empty() {
        by_name(g, env, &mut out);
        out = tidy(out, g, env);
    }
    (out, reg)
}

/// Drops unsafe roots (a shared folder, the whole game), empty ones, repeats, and roots inside others.
pub fn tidy(v: Vec<SaveRoot>, g: &Game, env: &Env) -> Vec<SaveRoot> {
    let mut keep: Vec<SaveRoot> = vec![];
    for r in v {
        let unsafe_dir = env.is_shared(&r.dir) || same(&r.dir, &g.dir) || strip(&g.dir, &r.dir).is_some();
        // Whole folders must be a game's own; single files may sit anywhere.
        if r.pattern.as_deref().map_or(unsafe_dir, |p| unsafe_dir && p.trim_matches(['*', '.']).is_empty()) {
            continue;
        }
        if fs::read_dir(&r.dir).map_or(true, |mut d| d.next().is_none()) {
            continue;
        }
        let covers = |a: &SaveRoot, b: &SaveRoot| {
            (a.pattern.is_none() && strip(&b.dir, &a.dir).is_some())
                || (same(&a.dir, &b.dir) && a.pattern.as_deref().map(str::to_lowercase) == b.pattern.as_deref().map(str::to_lowercase))
        };
        if keep.iter().any(|k| covers(k, &r)) {
            continue;
        }
        keep.retain(|k| !covers(&r, k));
        keep.push(r);
    }
    keep.sort_by(|a, b| (&a.dir, &a.pattern).cmp(&(&b.dir, &b.pattern)));
    keep
}

fn reg_exists(k: &str) -> bool {
    use winreg::{enums::*, RegKey};
    let k = k.replace('/', "\\");
    let Some((hive, sub)) = k.split_once('\\') else { return false };
    // Machine-wide keys need admin rights to restore, so only the user's own count.
    hive == "HKEY_CURRENT_USER" && sub.contains('\\') && !sub.contains('<') && RegKey::predef(HKEY_CURRENT_USER).open_subkey(sub).is_ok()
}
