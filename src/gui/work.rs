//! Everything slow, done away from the window: scanning, backups, pictures, watching games.
use eframe::egui::{ColorImage, Context};
use gm::backup::{self, Backup, Outcome};
use gm::{art, cheat, config, config::Config, db::Db, env::Env, launch, play, scan, Game, Res};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub backups: Vec<Backup>,
    pub running: bool,
    pub size: u64,
    pub error: Option<String>,
    pub launch: launch::Options,
    /// Cheat Engine is installed.
    pub engine: bool,
}

pub enum Pick {
    Program,
    GameFolder,
    GamesFolder,
    BackupFolder,
    SaveFolder(String),
    Exe(String),
    Picture(String),
    Table(String),
    CheatEngine,
}

pub enum Msg {
    Games(Vec<Game>),
    Info(HashMap<String, Info>),
    Art(String, art::Kind, Option<ColorImage>),
    /// A cover, blurred and darkened, for the glass bar on it.
    Glass(String, ColorImage),
    /// A job on a game (or "" for the app) ended: what to tell the user.
    Done(String, Res<String>),
    Picked(Pick, PathBuf),
}

type Job = (String, Option<String>, art::Kind);

#[derive(Clone)]
pub struct Work {
    pub ctx: Context,
    pub tx: Sender<Msg>,
    poke: Sender<()>,
    watched: Arc<Mutex<(Vec<Game>, Config)>>,
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
}

impl Work {
    pub fn new(ctx: Context, tx: Sender<Msg>, games: Vec<Game>, cfg: Config) -> Work {
        let (poke, poked) = std::sync::mpsc::channel();
        let w = Work { ctx, tx, poke, watched: Arc::new(Mutex::new((games, cfg))), queue: Default::default() };
        let m = w.clone();
        std::thread::spawn(move || m.monitor(poked));
        for _ in 0..6 {
            let a = w.clone();
            std::thread::spawn(move || a.pictures());
        }
        w
    }

    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.ctx.request_repaint();
    }

    pub fn watch(&self, games: &[Game], cfg: &Config) {
        *self.watched.lock().unwrap() = (games.to_vec(), cfg.clone());
        let _ = self.poke.send(());
    }

    pub fn scan(&self, cfg: Config) {
        let w = self.clone();
        std::thread::spawn(move || w.send(Msg::Games(fresh(&cfg))));
    }

    /// Backups and running games, looked at every few seconds; the window redraws only on a change.
    fn monitor(&self, poked: Receiver<()>) {
        let mut last = String::new();
        let mut was: HashSet<String> = HashSet::new();
        let mut sizes: HashMap<String, u64> = HashMap::new();
        let mut n = 0u32;
        loop {
            let (games, cfg) = self.watched.lock().unwrap().clone();
            let procs = play::process_paths();
            let failed = config::failures();
            if n % 10 == 0 {
                sizes = games.iter().map(|g| (g.id.clone(), backup::usage(g).0)).collect();
            }
            let engine = cheat::engine().is_some();
            let mut all = HashMap::new();
            for g in &games {
                let launch = launch::options(&g.id).unwrap_or_default();
                let more: Vec<PathBuf> = launch.list.iter().filter_map(|l| l.watch.clone()).collect();
                let running = play::running_in(&procs, g, &more);
                if running && was.insert(g.id.clone()) && !cfg.no_saves.contains(&g.name) {
                    let _ = watcher(&g.id, None);
                } else if !running && was.remove(&g.id) {
                    // The watcher backs up once the game stayed closed; new saves may exist by then.
                    let w = self.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(12));
                        let cfg = w.watched.lock().unwrap().1.clone();
                        w.scan(cfg);
                    });
                }
                let info = Info {
                    backups: backup::list(&cfg.backup_dir, g),
                    running,
                    size: sizes.get(&g.id).copied().unwrap_or(0),
                    error: failed.get(&g.id).cloned(),
                    launch,
                    engine,
                };
                all.insert(g.id.clone(), info);
            }
            let mut state: Vec<String> = all.iter().map(|(k, v)| format!("{k}{v:?}")).collect();
            state.sort();
            let state = state.concat();
            if state != last {
                last = state;
                self.send(Msg::Info(all));
            }
            n += 1;
            // Look less often while the user is elsewhere, such as in a game.
            let wait = if self.ctx.input(|i| i.focused) { 2 } else { 6 };
            match poked.recv_timeout(Duration::from_secs(wait)) {
                Ok(()) => {
                    while poked.try_recv().is_ok() {}
                    n = 0;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    pub fn picture(&self, g: &Game, k: art::Kind) {
        let (q, c) = &*self.queue;
        q.lock().unwrap().push_back((g.id.clone(), g.art_id.clone(), k));
        c.notify_one();
    }

    fn pictures(&self) {
        let env = Env::load();
        loop {
            let (id, art_id, k) = {
                let (q, c) = &*self.queue;
                let mut q = q.lock().unwrap();
                loop {
                    match q.pop_front() {
                        Some(j) => break j,
                        None => q = c.wait(q).unwrap(),
                    }
                }
            };
            let own = (k == art::Kind::Hero).then(|| self.watched.lock().unwrap().1.pictures.get(&id).cloned()).flatten();
            let img = own.and_then(|p| decode(&p, k)).or_else(|| art_id.and_then(|a| art::get(&env, &a, k)).and_then(|p| decode(&p, k)));
            if let (art::Kind::Cover, Some(i)) = (k, &img) {
                self.send(Msg::Glass(id.clone(), glass(i)));
            }
            self.send(Msg::Art(id, k, img));
        }
    }

    fn job(&self, id: &str, f: impl FnOnce() -> Res<String> + Send + 'static) {
        let (w, id) = (self.clone(), id.to_string());
        std::thread::spawn(move || {
            let r = f();
            let _ = w.poke.send(());
            w.send(Msg::Done(id, r));
        });
    }

    pub fn play(&self, g: &Game, cfg: &Config, option: Option<String>) {
        let (g, cfg) = (g.clone(), cfg.clone());
        self.job(&g.id.clone(), move || {
            if !g.saves.is_empty() || !g.reg.is_empty() {
                backup::create(&cfg.backup_dir, &g, &Env::load(), backup::Kind::Auto, cfg.keep_auto)
                    .map_err(|e| format!("Not started, because the saves could not be backed up. {e}"))?;
            }
            let chosen = launch::options(&g.id)?.pick(option.as_deref())?.map(|l| l.name.clone());
            play::launch(&g, option.as_deref())?;
            let _ = watcher(&g.id, chosen.as_deref());
            if launch::options(&g.id)?.cheats && cheat::engine().is_some() {
                helper(&["--cheat", &g.id])?;
            }
            config::set_played(&g.id)?;
            Ok(String::new())
        });
    }

    pub fn back_up(&self, g: &Game, cfg: &Config) {
        let (g, cfg) = (g.clone(), cfg.clone());
        self.job(&g.id.clone(), move || {
            backup::create(&cfg.backup_dir, &g, &Env::load(), backup::Kind::Manual, cfg.keep_auto)?;
            config::set_failure(&g.id, None)?;
            Ok("Backed up".into())
        });
    }

    pub fn restore(&self, g: &Game, cfg: &Config, b: &Backup) {
        let (g, cfg, b) = (g.clone(), cfg.clone(), b.path.clone());
        self.job(&g.id.clone(), move || backup::restore(&cfg.backup_dir, &g, &Env::load(), &b).map(|_| "Restored".into()));
    }

    pub fn update_list(&self) {
        self.job("", || gm::dbtool::update().map(|_| "Updated".into()));
    }

    pub fn pick(&self, p: Pick) {
        let w = self.clone();
        std::thread::spawn(move || {
            let d = rfd::FileDialog::new();
            let r = match p {
                Pick::Picture(_) => d.add_filter("Picture", &["jpg", "jpeg", "png"]).pick_file(),
                Pick::Table(_) => d.add_filter("Cheat table", &["ct"]).pick_file(),
                Pick::Program | Pick::Exe(_) | Pick::CheatEngine => d.add_filter("Program", &["exe"]).pick_file(),
                _ => d.pick_folder(),
            };
            if let Some(r) = r {
                w.send(Msg::Picked(p, r));
            }
        });
    }
}

pub fn fresh(cfg: &Config) -> Vec<Game> {
    let mut g = scan::scan(cfg, &Env::load(), &Db::load());
    let played = config::played();
    for x in &mut g {
        x.last_played = x.last_played.max(played.get(&x.id).copied().unwrap_or(0));
    }
    let _ = config::store_library(&g);
    g
}

fn decode(p: &std::path::Path, k: art::Kind) -> Option<ColorImage> {
    let mut i = image::ImageReader::open(p).ok()?.with_guessed_format().ok()?.decode().ok()?;
    match k {
        art::Kind::Cover => {
            if i.height() > 480 {
                i = i.resize(320, 480, image::imageops::FilterType::Triangle);
            }
        }
        art::Kind::Hero => {
            if i.width() > 1920 {
                i = i.resize(1920, 1920, image::imageops::FilterType::Triangle);
            }
        }
        art::Kind::Logo => {
            // Logos come with wide empty edges, which would push them out of line.
            let a = i.to_rgba8();
            let (mut x0, mut y0, mut x1, mut y1) = (a.width(), a.height(), 0, 0);
            for (x, y, c) in a.enumerate_pixels().filter(|p| p.2[3] > 24) {
                let _ = c;
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
            if x1 <= x0 || y1 <= y0 {
                return None;
            }
            i = i.crop_imm(x0, y0, x1 - x0 + 1, y1 - y0 + 1);
        }
    }
    let r = i.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([r.width() as usize, r.height() as usize], r.as_raw()))
}

fn glass(c: &ColorImage) -> ColorImage {
    let raw: Vec<u8> = c.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
    let i = image::RgbImage::from_raw(c.size[0] as u32, c.size[1] as u32, raw).unwrap_or_default();
    let small = image::imageops::resize(&i, 80, 120, image::imageops::FilterType::Triangle);
    let b = image::imageops::blur(&small, 3.4);
    let px: Vec<u8> = b.iter().map(|v| (*v as f32 * 0.58) as u8).collect();
    ColorImage::from_rgb([80, 120], &px)
}

/// Starts a small process that outlives the window and backs up when the game closes.
fn watcher(id: &str, option: Option<&str>) -> Res<()> {
    helper(&["--watch", id].into_iter().chain(option).collect::<Vec<_>>())
}

fn helper_copy(exe: &Path, data: &Path) -> PathBuf {
    let to = data.with_file_name("helper").join("GameManager.exe");
    let when = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
    if when(exe) != when(&to) {
        // One in use can't be replaced: then the older one does the work.
        let _ = std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| std::fs::copy(exe, &to));
    }
    if to.is_file() { to } else { exe.to_path_buf() }
}

fn helper(args: &[&str]) -> Res<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let data = config::data_dir();
    // An installed copy is closed to update it. A helper of its own keeps running, so the saves are still backed up.
    let own = if exe.parent().is_some_and(|d| data.starts_with(d)) || std::env::var_os("GM_DATA").is_some() { exe } else { helper_copy(&exe, &data) };
    std::process::Command::new(own).args(args).env("GM_DATA", &data).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Opens Cheat Engine once the game is up. A process of its own, so closing the window does not stop it.
pub fn run_cheat(id: &str) {
    let Some(games) = config::cached_library() else { return };
    let Some(g) = games.iter().find(|g| g.id == id) else { return };
    let table = launch::options(id).ok().and_then(|o| o.table);
    if let Err(e) = cheat::attach(g, table.as_deref()) {
        let _ = config::set_failure(id, Some(e));
    }
}

pub fn run_watcher(id: &str, option: Option<&str>) {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    let name: Vec<u16> = format!("GameManager-{}", gm::norm(id)).encode_utf16().chain([0]).collect();
    // One watcher per game; Windows frees the name when this process ends.
    let taken = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        GetLastError() == ERROR_ALREADY_EXISTS
    };
    if taken {
        return;
    }
    let (Ok(cfg), Some(games)) = (Config::load(), config::cached_library()) else { return };
    let Some(g) = games.iter().find(|g| g.id == id) else { return };
    if !play::wait_closed(g, Duration::from_secs(180)) {
        return;
    }
    // Steps for after the game, such as putting files back, come before the backup.
    let steps = option.map_or(Ok(()), |n| match launch::options(id)?.pick(Some(n))? {
        Some(l) => launch::steps(&l.after, g, &l.env),
        None => Ok(()),
    });
    let _ = config::set_played(id);
    let games = fresh(&cfg);
    let Some(g) = games.iter().find(|g| g.id == id) else { return };
    if g.saves.is_empty() && g.reg.is_empty() {
        let _ = config::set_failure(id, steps.err());
        return;
    }
    let r = backup::create(&cfg.backup_dir, g, &Env::load(), backup::Kind::Auto, cfg.keep_auto);
    let _ = config::set_failure(
        id,
        match r {
            Ok(Outcome::Saved(_) | Outcome::Unchanged) => steps.err(),
            Err(e) => Some(e),
        },
    );
}
