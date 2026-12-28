use gm::backup::{self, Kind, Outcome};
use gm::{cheat, config, launch, config::Config, db::Db, env::Env, play, scan, Game, Res};
use std::time::{Duration, Instant};

const HELP: &str = r#"gm list | scan                     the games (scan looks for them again)
gm saves <game>                    its program and save folders
gm backup <game> | --all           back up saves
gm backups <game>                  list backups, newest first
gm restore <game> [number]         put a backup back (1 = newest)
gm play <game> [option]            start it, and back up when it closes

Launch options: named ways to start a game, such as with a mod loader. "normal" is the game's own launch.
gm launch <game>                   show them
gm launch <game> set <option> [flags] -- <program> [arguments]
    --default          Play uses this option from now on
    --dir <folder>     working folder (default: the program's folder)
    --env NAME=VALUE   environment variable, may repeat
    --before "<cmd>"   run and wait before the game, may repeat; a failure stops the launch
    --after "<cmd>"    run after the game closed, may repeat
    --watch <folder>   programs in this folder also count as the game running
gm launch <game> default <option | normal>
gm launch <game> remove <option>
gm launch <game> cheats <on | off> [table.CT]   Play also opens Cheat Engine attached to the game
gm launch <game> cheat <name> <on | off> [amount]   one of the built-in cheats, listed by gm cheats
gm cheats                          the built-in cheats, which work in every game

<program> is a full path, a path from the game's folder, a program on PATH, or a link (steam://...).
Example: gm launch "Skyrim" set Modded --default -- skse64_loader.exe -forcesteamloader"#;

fn launch(g: &Game, a: &[String]) -> Res<()> {
    let mut o = launch::options(&g.id)?;
    let known = |o: &launch::Options, n: &str| o.pick(Some(n)).map(|l| l.map(|l| l.name.clone()));
    match a.first().map(String::as_str) {
        None => {}
        Some("default") => o.default = known(&o, a.get(1).ok_or("Which option?")?)?,
        Some("remove") => {
            let n = known(&o, a.get(1).ok_or("Which option?")?)?.ok_or("The normal launch cannot be removed")?;
            o.list.retain(|l| l.name != n);
            o.default = o.default.filter(|d| *d != n);
        }
        Some("cheats") => {
            o.cheats = match a.get(1).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("Say on or off".into()),
            };
            if let Some(t) = a.get(2) {
                let t = std::path::absolute(t).map_err(|e| e.to_string())?;
                if !t.is_file() {
                    return Err(format!("{} was not found", t.display()));
                }
                o.table = Some(t);
            }
        }
        Some("cheat") => {
            let n = a.get(1).ok_or("Which cheat? See gm cheats")?;
            let c = cheat::list().into_iter().find(|c| c.id.eq_ignore_ascii_case(n)).ok_or(format!("No cheat called \"{n}\". See gm cheats"))?;
            let on = match a.get(2).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("Say on or off".into()),
            };
            if let Some(n) = a.get(3) {
                let [lo, hi, _] = c.range.ok_or("This cheat has no amount")?;
                let n = n.parse::<f32>().ok().filter(|n| (lo..=hi).contains(n)).ok_or(format!("The amount goes from {lo} to {hi}"))?;
                o.amounts.insert(c.id.clone(), n);
            }
            o.set_script(&c.id, on);
            o.cheats |= on;
        }
        Some("set") => {
            let name = a.get(1).filter(|n| !n.starts_with('-')).ok_or("Give the option a name")?;
            if name.eq_ignore_ascii_case("normal") {
                return Err("\"normal\" is the game's own launch. Pick another name".into());
            }
            let cut = a.iter().position(|x| x == "--").ok_or("Put -- before the program")?;
            let mut run = a[cut + 1..].iter().cloned();
            let mut l = launch::Launch { name: name.clone(), program: run.next().ok_or("No program after --")?, args: run.collect(), ..Default::default() };
            let mut flags = a[2..cut].iter();
            let mut default = false;
            while let Some(f) = flags.next() {
                if f == "--default" {
                    default = true;
                    continue;
                }
                let v = flags.next().ok_or(format!("{f} needs a value"))?.clone();
                match f.as_str() {
                    "--dir" => l.dir = Some(v.into()),
                    "--watch" => l.watch = Some(v.into()),
                    "--before" => l.before.push(v),
                    "--after" => l.after.push(v),
                    "--env" => {
                        let (k, v) = v.split_once('=').ok_or("--env needs NAME=VALUE")?;
                        l.env.insert(k.into(), v.into());
                    }
                    _ => return Err(format!("Unknown flag {f}")),
                }
            }
            if !l.program.contains("://") {
                launch::resolve(&l, &g.dir)?;
            }
            for d in l.dir.iter().chain(&l.watch) {
                if !g.dir.join(d).is_dir() {
                    return Err(format!("{} is not a folder", d.display()));
                }
            }
            l.watch = l.watch.map(|w| g.dir.join(w));
            o.list.retain(|x| !x.name.eq_ignore_ascii_case(name));
            if default {
                o.default = Some(name.clone());
            }
            o.list.push(l);
        }
        Some(x) => return Err(format!("Unknown: {x}\n\n{HELP}")),
    }
    if !a.is_empty() {
        launch::store(&g.id, o.clone())?;
        cheat::sync(&g.id)?;
    }
    println!("{}: Play uses {}", g.name, o.default.as_deref().unwrap_or("the normal launch"));
    if o.cheats {
        println!("Cheat Engine: on, table: {}", o.table.as_ref().map_or("none".into(), |t| t.display().to_string()));
        println!("Built-in cheats on: {}", if o.scripts.is_empty() { "none".into() } else { o.scripts.join(", ") });
    }
    println!("{}", serde_json::to_string_pretty(&o.list).map_err(|e| e.to_string())?);
    Ok(())
}

fn pick<'a>(games: &'a [Game], name: &str) -> Res<&'a Game> {
    let want = gm::norm(name);
    if let Some(g) = games.iter().find(|g| gm::norm(&g.name) == want || g.id == name) {
        return Ok(g);
    }
    let v: Vec<_> = games.iter().filter(|g| !want.is_empty() && gm::norm(&g.name).contains(&want)).collect();
    match v[..] {
        [g] => Ok(g),
        [] => Err(format!("No game matches \"{name}\"")),
        _ => Err(format!("Several match: {}", v.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn save(cfg: &Config, env: &Env, g: &Game, k: Kind) -> Res<()> {
    let t = Instant::now();
    match backup::create(&cfg.backup_dir, g, env, k, cfg.keep_auto)? {
        Outcome::Saved(b) => println!("{}: saved {:.1} MB in {:?}", g.name, b.size as f64 / 1e6, t.elapsed()),
        Outcome::Unchanged => println!("{}: no changes ({:?})", g.name, t.elapsed()),
    }
    Ok(())
}

fn run() -> Res<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cmd = a.first().map_or("", |s| s.as_str());
    let arg = a.get(1).map_or("", |s| s.as_str());
    if cmd == "build-db" {
        let y = std::fs::read_to_string(arg).map_err(|e| e.to_string())?;
        return std::fs::write(&a[2], gm::dbtool::build(&y)?).map_err(|e| e.to_string());
    }
    let cfg = Config::load()?;
    let env = Env::load();
    let games = match config::cached_library().filter(|_| cmd != "scan") {
        Some(g) => g,
        None => {
            let t = Instant::now();
            let g = scan::scan(&cfg, &env, &Db::load());
            eprintln!("Scanned in {:?}", t.elapsed());
            config::store_library(&g)?;
            g
        }
    };
    match cmd {
        "list" | "scan" => {
            for g in &games {
                let n = backup::list(&cfg.backup_dir, g).len();
                println!("{:<9} {:<38} saves:{} backups:{n}  {}", g.store, g.name, g.saves.len() + g.reg.len(), g.dir.display());
            }
        }
        "saves" => {
            let g = pick(&games, arg)?;
            println!("exe: {:?}\nuri: {:?}", g.exe, g.uri);
            g.saves.iter().for_each(|s| println!("{}  {}", s.dir.display(), s.pattern.as_deref().unwrap_or("")));
            g.reg.iter().for_each(|r| println!("{r}"));
        }
        "backup" if arg == "--all" => {
            for g in games.iter().filter(|g| !g.saves.is_empty() || !g.reg.is_empty()) {
                if let Err(e) = save(&cfg, &env, g, Kind::Auto) {
                    println!("{}: {e}", g.name);
                }
            }
        }
        "backup" => save(&cfg, &env, pick(&games, arg)?, Kind::Manual)?,
        "backups" => {
            for (i, b) in backup::list(&cfg.backup_dir, pick(&games, arg)?).iter().enumerate() {
                println!("{:>3}  {}  {:?}  {:.1} MB", i + 1, b.time, b.kind, b.size as f64 / 1e6);
            }
        }
        "restore" => {
            let g = pick(&games, arg)?;
            let n: usize = a.get(2).map_or(Ok(1), |s| s.parse()).map_err(|_| "The backup number must be a number")?;
            let l = backup::list(&cfg.backup_dir, g);
            let b = n.checked_sub(1).and_then(|n| l.get(n)).ok_or("No such backup")?;
            backup::restore(&cfg.backup_dir, g, &env, &b.path)?;
            println!("{}: restored {}", g.name, b.time);
        }
        "cheats" => cheat::list().iter().for_each(|c| {
            let range = c.range.map_or(String::new(), |[lo, hi, usual]| format!(" (amount {lo} to {hi}, usually {usual})"));
            println!("{:<24} {}{range}", c.id, c.name)
        }),
        "launch" => launch(pick(&games, arg)?, a.get(2..).unwrap_or(&[]))?,
        "play" => {
            let g = pick(&games, arg)?;
            let option = a.get(2).map(String::as_str);
            let after = launch::options(&g.id)?.pick(option)?.map(|l| (l.after.clone(), l.env.clone()));
            let has = !g.saves.is_empty() || !g.reg.is_empty();
            if has {
                save(&cfg, &env, g, Kind::Auto)?;
            }
            play::launch(g, option)?;
            let o = launch::options(&g.id)?;
            let engine = o.cheats.then(|| {
                let g = g.clone();
                std::thread::spawn(move || cheat::attach(&g, o.table.as_deref()).map_err(|e| eprintln!("{e}")))
            });
            config::set_played(&g.id)?;
            if play::wait_closed(g, Duration::from_secs(180)) {
                // It closes Cheat Engine, so it has to finish.
                if let Some(t) = engine {
                    let _ = t.join();
                }
                if let Some((steps, env)) = after {
                    launch::steps(&steps, g, &env)?;
                }
                // Saves can appear for the first time while playing.
                let fresh = scan::scan(&cfg, &env, &Db::load());
                config::store_library(&fresh)?;
                let g = fresh.iter().find(|x| x.id == g.id).unwrap_or(g);
                if !g.saves.is_empty() || !g.reg.is_empty() {
                    save(&cfg, &env, g, Kind::Auto)?;
                }
            }
        }
        _ => println!("{HELP}"),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
