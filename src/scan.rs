//! Finds installed games: every store, then games that no store knows about.
use crate::config::Config;
use crate::db::{Db, Entry, Want};
use crate::env::{drives, same, strip, Env};
use crate::{norm, saves, Game};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use winreg::{enums::*, RegKey};

fn game(store: &str, key: &str, name: &str, dir: PathBuf) -> Game {
    Game {
        id: format!("{}:{}", store.to_lowercase(), key.to_lowercase()),
        name: name.replace(['™', '®', '©'], "").split_whitespace().collect::<Vec<_>>().join(" "),
        store: store.into(),
        dir,
        exe: None,
        uri: None,
        steam_id: None,
        gog_id: None,
        saves: vec![],
        reg: vec![],
        art_id: None,
        last_played: 0,
    }
}

/// `"key"  "value"` pairs of a Valve file, in order.
fn vdf(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('"').collect();
            (p.len() >= 5).then(|| (p[1].to_lowercase(), p[3].replace("\\\\", "\\")))
        })
        .collect()
}

fn steam(env: &Env, out: &mut Vec<Game>) {
    let Some(root) = &env.steam else { return };
    let mut libs = vec![root.clone()];
    if let Ok(t) = fs::read_to_string(root.join("steamapps\\libraryfolders.vdf")) {
        for (k, v) in vdf(&t) {
            let p = PathBuf::from(v);
            if k == "path" && !libs.iter().any(|l| same(l, &p)) {
                libs.push(p);
            }
        }
    }
    for lib in libs {
        for f in fs::read_dir(lib.join("steamapps")).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if !n.starts_with("appmanifest_") || !n.ends_with(".acf") {
                continue;
            }
            let kv = vdf(&fs::read_to_string(f.path()).unwrap_or_default());
            let get = |k: &str| kv.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();
            let (id, name) = (get("appid"), get("name"));
            let dir = lib.join("steamapps\\common").join(get("installdir"));
            let tool = id == "228980" || name.starts_with("Proton ") || name.starts_with("Steam Linux Runtime");
            if id.is_empty() || get("installdir").is_empty() || tool || !dir.is_dir() {
                continue;
            }
            let mut g = game("Steam", &id, &name, dir);
            g.last_played = get("lastplayed").parse().unwrap_or(0);
            g.uri = Some(format!("steam://rungameid/{id}"));
            g.steam_id = Some(id);
            out.push(g);
        }
    }
}

fn epic(env: &Env, out: &mut Vec<Game>) {
    let dir = env.programdata.join("Epic\\EpicGamesLauncher\\Data\\Manifests");
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.path().extension().is_none_or(|e| e != "item") {
            continue;
        }
        let Ok(j) = serde_json::from_slice::<serde_json::Value>(&fs::read(f.path()).unwrap_or_default()) else { continue };
        let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
        let is_game = j["AppCategories"].as_array().is_some_and(|a| a.iter().any(|c| c == "games"));
        let (app, main) = (s("AppName"), s("MainGameAppName"));
        let d = PathBuf::from(s("InstallLocation"));
        if !is_game || (!main.is_empty() && main != app) || !d.is_dir() {
            continue;
        }
        let mut g = game("Epic", &app, &s("DisplayName"), d.clone());
        g.exe = Some(d.join(s("LaunchExecutable").replace('/', "\\"))).filter(|e| e.is_file());
        g.uri = Some(format!(
            "com.epicgames.launcher://apps/{}%3A{}%3A{}?action=launch&silent=true",
            s("CatalogNamespace"),
            s("CatalogItemId"),
            app
        ));
        out.push(g);
    }
}

/// Runs `f` for every sub-key of a machine key, in both the 32 and 64 bit views.
fn subkeys(path: &str, mut f: impl FnMut(&str, &RegKey)) {
    for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
        if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(path, KEY_READ | view) {
            for n in k.enum_keys().flatten() {
                if let Ok(s) = k.open_subkey_with_flags(&n, KEY_READ | view) {
                    f(&n, &s);
                }
            }
        }
    }
}

fn val(k: &RegKey, n: &str) -> String {
    k.get_value::<String, _>(n).unwrap_or_default().trim().trim_matches('"').to_string()
}

fn registry_stores(out: &mut Vec<Game>) {
    subkeys("SOFTWARE\\GOG.com\\Games", |id, k| {
        let dir = PathBuf::from(val(k, "path"));
        if !val(k, "dependsOn").is_empty() || !dir.is_dir() {
            return;
        }
        let mut g = game("GOG", id, &val(k, "gameName"), dir);
        g.exe = Some(PathBuf::from(val(k, "exe"))).filter(|e| e.is_file());
        g.gog_id = Some(id.into());
        out.push(g);
    });
    subkeys("SOFTWARE\\Ubisoft\\Launcher\\Installs", |id, k| {
        let dir = PathBuf::from(val(k, "InstallDir").replace('/', "\\"));
        if dir.is_dir() {
            let mut g = game("Ubisoft", id, &file_name(&dir), dir);
            g.uri = Some(format!("uplay://launch/{id}/0"));
            out.push(g);
        }
    });
    for key in ["SOFTWARE\\EA Games", "SOFTWARE\\Electronic Arts", "SOFTWARE\\Origin Games"] {
        subkeys(key, |n, k| {
            let dir = PathBuf::from(val(k, "Install Dir"));
            if dir.is_dir() {
                let name = Some(val(k, "DisplayName")).filter(|s| !s.is_empty()).unwrap_or_else(|| n.into());
                out.push(game("EA", n, &name, dir));
            }
        });
    }
    subkeys("SOFTWARE\\Rockstar Games", |n, k| {
        let dir = PathBuf::from(val(k, "InstallFolder"));
        if dir.is_dir() && !n.contains("Launcher") && !n.contains("Social Club") {
            out.push(game("Rockstar", n, n, dir));
        }
    });
}

pub fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// "Some.Game.v1.2 [Tag]" -> "Some Game"
fn clean_name(s: &str) -> String {
    let mut t = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => t.push(if c == '_' || (c == '.' && !s.contains(' ')) { ' ' } else { c }),
            _ => {}
        }
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let version = |w: &str| w.len() > 1 && w.to_lowercase().starts_with('v') && w[1..].starts_with(|c: char| c.is_ascii_digit());
    let end = words.iter().skip(1).position(|w| version(w)).map_or(words.len(), |i| i + 1);
    let out = words[..end].join(" ");
    if out.is_empty() { s.into() } else { out }
}

const SKIP: [&str; 21] = [
    "windows", "program files", "program files (x86)", "programdata", "users", "recovery", "perflogs", "steamapps",
    "steamlibrary", "windowsapps", "node_modules", "$recycle.bin", "system volume information", "windows.old", "xboxgames",
    "_commonredist", "engine", "vulkansdk", "inetpub", "intel", "target",
];
const MARKS: [&str; 10] = [
    "steam_api.dll", "steam_api64.dll", "unityplayer.dll", "galaxy.dll", "galaxy64.dll", "steam_appid.txt", "goggame.dll",
    "bink2w64.dll", "data.win", "start_protected_game.exe",
];

/// Does this folder itself look like a game's top folder?
fn looks_like_game(names: &[(String, bool)], dir: &Path) -> bool {
    let has = |n: &str, d: bool| names.iter().any(|x| x.1 == d && x.0 == n);
    let exe = names.iter().any(|x| !x.1 && x.0.ends_with(".exe"));
    if exe && names.iter().any(|x| !x.1 && (MARKS.contains(&x.0.as_str()) || (x.0.starts_with("goggame-") && x.0.ends_with(".info")))) {
        return true;
    }
    // Packaged Unreal: Engine\ next to <Project>\Content\Paks. An editor or source tree has no Paks.
    has("engine", true) && names.iter().any(|x| x.1 && x.0 != "engine" && dir.join(&x.0).join("Content\\Paks").is_dir())
}

fn is_games_root(name: &str) -> bool {
    matches!(norm(name).as_str(), "games" | "game" | "mygames" | "pcgames" | "goggames" | "eagames" | "epicgames" | "xboxgames")
}

/// Walks a drive a few levels deep. Every folder in a games folder is a candidate; elsewhere it must look like a game.
fn walk(dir: &Path, depth: u32, in_games: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let names: Vec<(String, bool)> = rd
        .flatten()
        .filter_map(|e| Some((e.file_name().to_string_lossy().to_lowercase(), e.file_type().ok()?.is_dir())))
        .collect();
    if dir.parent().is_some() && looks_like_game(&names, dir) {
        out.push(dir.into());
        return;
    }
    if in_games && names.iter().any(|n| !n.1 && n.0.ends_with(".exe")) {
        out.push(dir.into());
        return;
    }
    let before = out.len();
    if depth > 0 {
        for (n, d) in &names {
            if *d && !SKIP.contains(&n.as_str()) && !n.starts_with(['.', '$']) {
                walk(&dir.join(n), depth - 1, is_games_root(&file_name(dir)), out);
            }
        }
    }
    // Launchable files sit deeper than the walk (Game\bin\x64\game.exe): still one game.
    if in_games && out.len() == before && best_exe(dir, &file_name(dir)).is_some() {
        out.push(dir.into());
    }
}

/// The folder a found path should be shown as: the child of a games folder that holds it.
fn lift(p: &Path) -> PathBuf {
    p.ancestors()
        .find(|a| a.parent().is_some_and(|q| is_games_root(&file_name(q)) && q.parent().is_some()))
        .unwrap_or(p)
        .to_path_buf()
}

fn true_case(p: &Path) -> PathBuf {
    fs::canonicalize(p).ok().and_then(|c| c.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map(PathBuf::from)).unwrap_or(p.into())
}

fn exes(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, u64)>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            let skip = ["_commonredist", "engine", "redist", "redistributables", "directx", "easyanticheat", "battleye", "support", "mods"];
            if depth > 0 && !skip.contains(&n.as_str()) {
                exes(&e.path(), depth - 1, out);
            }
        } else if n.ends_with(".exe") {
            out.push((e.path(), e.metadata().map_or(0, |m| m.len())));
        }
    }
}

/// The exe that most likely starts the game: named like it, big, and not a helper.
pub fn best_exe(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut all = vec![];
    exes(dir, 4, &mut all);
    let want = norm(name);
    let score = |p: &Path, size: u64| {
        let n = norm(&p.file_stem().unwrap_or_default().to_string_lossy());
        let mut s = (size as f64 / 1e6).min(200.0) / 4.0;
        if n == want {
            s += 60.0;
        } else if n.len() > 2 && (want.starts_with(&n) || n.starts_with(&want)) {
            s += 40.0;
        }
        if n.contains("shipping") {
            s += 30.0;
        }
        const BAD: [&str; 18] = [
            "unins", "setup", "install", "redist", "crash", "report", "helper", "config", "update", "patch", "server", "prereq",
            "benchmark", "editor", "protected", "tool", "webhelper", "dxwebsetup",
        ];
        if BAD.iter().any(|b| n.contains(b)) {
            s -= 120.0;
        }
        s - p.components().count() as f64
    };
    all.into_iter()
        .map(|(p, z)| (score(&p, z), p))
        .filter(|x| x.0 > -60.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

/// Programs listed in Windows' "Installed apps": (name, folder).
fn installed_apps() -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let path = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut add = |_: &str, k: &RegKey| {
        let dir = PathBuf::from(val(k, "InstallLocation"));
        if !dir.as_os_str().is_empty() && dir.is_dir() {
            out.push((val(k, "DisplayName"), dir));
        }
    };
    subkeys(path, &mut add);
    if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(path) {
        for n in k.enum_keys().flatten() {
            if let Ok(s) = k.open_subkey(&n) {
                add(&n, &s);
            }
        }
    }
    out
}

pub fn scan(cfg: &Config, env: &Env, db: &Db) -> Vec<Game> {
    let mut games = vec![];
    steam(env, &mut games);
    epic(env, &mut games);
    registry_stores(&mut games);

    // Standalone games: one thread per drive.
    let drives = drives();
    let mut found: Vec<PathBuf> = std::thread::scope(|s| {
        let mut jobs = vec![];
        for d in &drives {
            jobs.push(s.spawn(move || {
                let mut v = vec![];
                walk(d, 3, false, &mut v);
                v
            }));
        }
        for d in ["Desktop", "Downloads"] {
            let d = env.home.join(d);
            jobs.push(s.spawn(move || {
                let mut v = vec![];
                walk(&d, 3, false, &mut v);
                v
            }));
        }
        for d in &cfg.game_folders {
            jobs.push(s.spawn(move || {
                let mut v = vec![];
                for e in fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
                    walk(&e.path(), 2, true, &mut v);
                }
                v
            }));
        }
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
    });
    for d in &drives {
        for e in fs::read_dir(d.join("XboxGames")).into_iter().flatten().flatten() {
            if e.path().join("Content").is_dir() {
                let mut g = game("Xbox", &file_name(&e.path()), &file_name(&e.path()), e.path());
                g.exe = Some(e.path().join("Content\\gamelaunchhelper.exe")).filter(|p| p.is_file());
                games.push(g);
            }
        }
    }
    found = found.iter().map(|p| true_case(&lift(p))).collect();

    // Installed programs count only when their name is exactly a known game's.
    let mut apps = installed_apps();
    apps.retain(|(_, d)| !["Windows", "Microsoft"].iter().any(|w| d.to_string_lossy().contains(w)));
    let wants: Vec<Want> = apps.iter().map(|(n, _)| Want { names: vec![norm(n)], ..Default::default() }).collect();
    let known = db.find(&wants);
    for ((name, dir), hit) in apps.iter().zip(known) {
        let exact = hit.is_some_and(|e| norm(e.name) == norm(name) && !(e.saves.is_empty() && e.launch.is_empty()));
        if exact && !found.iter().any(|f| same(f, dir)) {
            found.push(dir.clone());
        }
    }

    let mut manual: Vec<Game> = vec![];
    for a in &cfg.added {
        let (dir, exe) = if a.is_file() { (a.parent().unwrap_or(a).to_path_buf(), Some(a.clone())) } else { (a.clone(), None) };
        if dir.is_dir() {
            let name = if exe.is_some() { a.file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { file_name(&dir) };
            let mut g = game("PC", &a.display().to_string(), &clean_name(&name), dir);
            g.exe = exe;
            manual.push(g);
        }
    }
    for f in found {
        let own = f.join("GameManager.exe").is_file();
        let taken = games.iter().chain(&manual).any(|g| strip(&f, &g.dir).is_some() || strip(&g.dir, &f).is_some());
        if !own && !taken {
            // "Game" or "bin" says nothing, so the program's own name is used.
            let mut name = clean_name(&file_name(&f));
            if GENERIC.contains(&norm(&name).as_str()) {
                if let Some(e) = best_exe(&f, &name) {
                    name = e.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                }
            }
            games.push(game("PC", &f.display().to_string(), &name, f));
        }
    }
    games.extend(manual);
    let mut seen = HashSet::new();
    games.retain(|g| !cfg.hidden.contains(&g.id) && seen.insert(g.id.clone()));

    let wants: Vec<Want> = games
        .iter()
        .map(|g| Want {
            // A shipped steam_appid.txt names the game exactly, even with an odd folder name.
            steam: g.steam_id.clone().or_else(|| appid_file(&g.dir)),
            gog: g.gog_id.clone(),
            names: [norm(&g.name), norm(&file_name(&g.dir))].into_iter().filter(|n| !GENERIC.contains(&n.as_str())).collect(),
        })
        .collect();
    let mut entries = db.find(&wants);
    // A folder in a games folder may be anything. Unknown ones must look like a game or hold a program named like them.
    let picked = |g: &Game| cfg.game_folders.iter().any(|f| strip(&g.dir, f).is_some()) || cfg.added.iter().any(|a| strip(a, &g.dir).is_some());
    let keep: Vec<bool> = games.iter().zip(&entries).map(|(g, e)| g.store != "PC" || e.is_some() || picked(g) || convincing(g)).collect();
    let mut k = keep.iter();
    games.retain(|_| *k.next().unwrap());
    let mut k = keep.iter();
    entries.retain(|_| *k.next().unwrap());
    let mut k = keep.iter();
    let wants: Vec<Want> = wants.into_iter().filter(|_| *k.next().unwrap()).collect();
    std::thread::scope(|s| {
        for ((g, e), w) in games.iter_mut().zip(entries).zip(&wants) {
            s.spawn(move || finish(g, e, w, cfg, env));
        }
    });
    games.sort_by_key(|g| g.name.to_lowercase());
    games
}

const GENERIC: [&str; 9] = ["game", "games", "bin", "app", "client", "build", "windows", "win64", "x64"];

fn convincing(g: &Game) -> bool {
    let n = norm(&g.name);
    if n.contains("installer") || n.contains("setup") {
        return false;
    }
    let names: Vec<(String, bool)> = fs::read_dir(&g.dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_string_lossy().to_lowercase(), e.file_type().ok()?.is_dir())))
        .collect();
    looks_like_game(&names, &g.dir)
        || best_exe(&g.dir, &g.name).is_some_and(|e| {
            let x = norm(&e.file_stem().unwrap_or_default().to_string_lossy());
            x.len() > 2 && (n.starts_with(&x) || x.starts_with(&n))
        })
}

fn appid_file(dir: &Path) -> Option<String> {
    let t = fs::read_to_string(dir.join("steam_appid.txt")).ok()?;
    let t = t.trim();
    // 480 is Valve's sample app, used as a stand-in.
    (!t.is_empty() && t != "480" && t.chars().all(|c| c.is_ascii_digit())).then(|| t.to_string())
}

fn finish(g: &mut Game, e: Option<Entry>, w: &Want, cfg: &Config, env: &Env) {
    if g.store == "PC" {
        g.steam_id = w.steam.clone();
        if let Some(e) = e {
            g.name = e.name.to_string();
        }
    }
    g.art_id = g.steam_id.clone().or_else(|| e.and_then(|e| Entry::list(e.steam).next()).map(str::to_string));
    if g.exe.is_none() && g.uri.is_none() {
        let listed = e.and_then(|e| {
            Entry::list(e.launch)
                .filter_map(|l| l.strip_prefix("<base>/"))
                .map(|l| g.dir.join(l.replace('/', "\\")))
                .find(|p| p.is_file())
        });
        g.exe = listed.or_else(|| best_exe(&g.dir, &g.name));
    }
    if let Some(x) = cfg.exes.get(&g.id) {
        g.exe = Some(x.clone());
        g.uri = None;
    }
    if cfg.no_saves.iter().any(|n| norm(n) == norm(&g.name)) {
        return;
    }
    if let Some(d) = cfg.save_dirs.get(&g.id) {
        let v = d.iter().map(|d| crate::SaveRoot { dir: d.clone(), pattern: None }).collect();
        g.saves = saves::tidy(v, g, env);
    } else {
        (g.saves, g.reg) = saves::detect(g, e, env);
    }
    // The newest save tells when a game was last played, whoever started it.
    g.last_played = g.last_played.max(crate::backup::usage(g).1);
}
