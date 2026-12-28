use crate::theme::*;
use crate::work::{Info, Msg, Pick, Work};
use eframe::egui::{self, *};
use gm::art::Kind;
use gm::backup::{self, Backup};
use gm::config::{self, Config, KaroWindow};
use gm::{cheat, launch, Game};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq)]
enum Page {
    Library,
    Game(String),
    Settings,
}

/// None until loaded; Some(None) when the game has no such picture.
type Art = HashMap<(String, Kind), Option<Option<TextureHandle>>>;

pub struct App {
    cfg: Config,
    /// Set when config.json could not be read: then it is never written over.
    broken: Option<String>,
    games: Vec<Game>,
    info: HashMap<String, Info>,
    art: Art,
    glass: HashMap<String, TextureHandle>,
    page: Page,
    search: Option<String>,
    focus_search: bool,
    selected: Option<usize>,
    /// The game on the library banner, the one it replaced, and when.
    shown: Option<String>,
    faded: Option<(String, Instant)>,
    /// The cover being pointed at, and since when.
    pointed: Option<(String, Instant)>,
    /// Where the add menu hangs, while open.
    menu: Option<Pos2>,
    /// The game whose cheats are being chosen, the button they hang from, and the built-in ones.
    cheats: Option<(String, Rect, Vec<cheat::Cheat>)>,
    confirm: Option<(String, Backup)>,
    note: Option<(String, bool, Instant)>,
    busy: HashSet<String>,
    work: Work,
    rx: Receiver<Msg>,
    start: Option<Instant>,
}

const SIDE: f32 = 48.0;

impl App {
    pub fn new(cc: &eframe::CreationContext, start: Instant) -> App {
        setup(&cc.egui_ctx);
        crate::frame::hide_title_bar(cc);
        let (cfg, broken) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e)),
        };
        // Last time's list shows at once; a scan then brings it up to date.
        let games = sorted(config::cached_library().unwrap_or_default());
        let (tx, rx) = std::sync::mpsc::channel();
        let work = Work::new(cc.egui_ctx.clone(), tx, games.clone(), cfg.clone());
        if broken.is_none() {
            work.scan(cfg.clone());
        }
        App {
            note: broken.clone().map(|e| (e, true, Instant::now())),
            cfg, broken, games, info: HashMap::new(), art: HashMap::new(), glass: HashMap::new(), page: Page::Library, search: None, focus_search: false,
            selected: None, shown: None, faded: None, pointed: None, menu: None, cheats: None, confirm: None, busy: HashSet::new(), work, rx, start: Some(start),
        }
    }

    fn tell(&mut self, s: impl Into<String>, bad: bool) {
        self.note = Some((s.into(), bad, Instant::now()));
    }

    fn save_config(&mut self) {
        if let Some(e) = self.broken.clone() {
            return self.tell(e, true);
        }
        if let Err(e) = self.cfg.save() {
            self.tell(e, true);
        }
        self.work.watch(&self.games, &self.cfg);
        self.work.scan(self.cfg.clone());
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Games(g) => {
                    let g = sorted(g);
                    if g != self.games {
                        for x in &g {
                            // Ask again when a game's picture id became known.
                            if self.games.iter().any(|o| o.id == x.id && o.art_id != x.art_id) {
                                self.art.retain(|k, _| k.0 != x.id);
                            }
                        }
                        self.games = g;
                        self.work.watch(&self.games, &self.cfg);
                    }
                }
                Msg::Info(i) => self.info = i,
                Msg::Art(id, k, img) => {
                    let t = img.map(|i| ctx.load_texture(format!("{id}{k:?}"), i, TextureOptions::LINEAR));
                    self.art.insert((id, k), Some(t));
                }
                Msg::Glass(id, i) => {
                    let t = ctx.load_texture(format!("{id}glass"), i, TextureOptions::LINEAR);
                    self.glass.insert(id, t);
                }
                Msg::Done(id, r) => {
                    self.busy.remove(&id);
                    match r {
                        Ok(s) if s.is_empty() => {}
                        Ok(s) => self.tell(s, false),
                        Err(e) => self.tell(e, true),
                    }
                    if id.is_empty() {
                        self.work.scan(self.cfg.clone());
                    }
                }
                Msg::Picked(p, path) => {
                    if let Pick::Table(id) = p {
                        self.set_launch(&id, |o| o.table = Some(path));
                        continue;
                    }
                    if matches!(p, Pick::Karo) && !cheat::is_engine(&path) {
                        self.tell("That program is not Karo".to_string(), true);
                        continue;
                    }
                    match p {
                        Pick::Table(_) => {}
                        Pick::Karo => self.cfg.karo = Some(path),
                        Pick::Program | Pick::GameFolder => self.cfg.added.push(path),
                        Pick::GamesFolder => self.cfg.game_folders.push(path),
                        Pick::BackupFolder => self.cfg.backup_dir = path,
                        Pick::SaveFolder(id) => {
                            self.cfg.save_dirs.insert(id, vec![path]);
                        }
                        Pick::Picture(id) => {
                            self.art.remove(&(id.clone(), Kind::Hero));
                            self.cfg.pictures.insert(id, path);
                        }
                        Pick::Exe(id) => {
                            self.cfg.exes.insert(id, path);
                        }
                    }
                    self.save_config();
                }
            }
        }
    }

    /// The picture if ready; asks for it the first time. The bool is false while it is still loading.
    fn pic(&mut self, g: &Game, k: Kind) -> (Option<TextureHandle>, bool) {
        let key = (g.id.clone(), k);
        match self.art.get(&key) {
            Some(Some(t)) => (t.clone(), true),
            Some(None) => (None, false),
            None => {
                self.art.insert(key, None);
                self.work.picture(g, k);
                (None, false)
            }
        }
    }

    /// Changes a game's play settings, and shows it at once.
    fn set_launch(&mut self, id: &str, f: impl FnOnce(&mut launch::Options)) {
        let r = launch::options(id).and_then(|mut o| {
            f(&mut o);
            launch::store(id, o.clone()).map(|_| o)
        });
        let r = r.and_then(|o| {
            cheat::sync(id)?;
            Ok(o)
        });
        match r {
            Ok(o) => {
                if let Some(i) = self.info.get_mut(id) {
                    i.launch = o;
                }
                self.work.watch(&self.games, &self.cfg);
            }
            Err(e) => self.tell(e, true),
        }
    }

    fn play_look(info: Option<&Info>) -> Look {
        match info {
            Some(i) if i.running => Look::Plain,
            Some(i) if i.launch.cheats && i.engine => Look::Boost,
            _ => Look::Main,
        }
    }

    fn play(&mut self, g: &Game) {
        self.play_with(g, None);
    }

    fn play_with(&mut self, g: &Game, option: Option<String>) {
        if self.busy.insert(g.id.clone()) {
            self.work.play(g, &self.cfg, option);
        }
    }

    /// The top row: back, the tools in a glass pill, and the window's own buttons. It stays while the page scrolls.
    fn top_row(&mut self, ui: &mut Ui) {
        let s = ui.ctx().screen_rect();
        let mid = s.top() + 30.0;
        let full = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let glass = |p: &Painter, r: Rect| {
            p.rect(r, 19, dark(0.62), Stroke::new(1.0_f32, white(0.16)), StrokeKind::Inside);
        };
        let cell = |x: f32| Rect::from_center_size(pos2(x, mid), Vec2::splat(34.0));
        if self.page != Page::Library {
            let r = Rect::from_center_size(pos2(s.left() + SIDE + 19.0, mid), Vec2::splat(38.0));
            glass(ui.painter(), r);
            if glass_icon(ui, r.shrink(2.0), Icon::Back) {
                self.page = Page::Library;
            }
        }
        // Window buttons.
        let right = s.right() - 14.0;
        for (n, what) in ["close", "size", "min"].into_iter().enumerate() {
            let r = cell(right - 17.0 - n as f32 * 38.0);
            let resp = hit(ui, r, what, true);
            let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), FADE);
            let hot = if what == "close" { Color32::from_rgb(0xD3, 0x3A, 0x3A) } else { Color32::from_rgb(0x4A, 0x51, 0x5E) };
            let p = ui.painter();
            p.circle_filled(r.center(), 17.0, dark(0.35).lerp_to_gamma(hot, t));
            let (c, st) = (r.center(), Stroke::new(1.3_f32, white(0.9)));
            match what {
                "close" => {
                    p.line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], st);
                    p.line_segment([c + vec2(4.5, -4.5), c + vec2(-4.5, 4.5)], st);
                }
                "size" if full => {
                    p.rect_stroke(Rect::from_min_size(c + vec2(-5.0, -2.5), Vec2::splat(7.5)), 1, st, StrokeKind::Middle);
                    p.add(Shape::line(vec![c + vec2(-2.0, -5.0), c + vec2(5.0, -5.0), c + vec2(5.0, 2.0)], st));
                }
                "size" => {
                    p.rect_stroke(Rect::from_center_size(c, Vec2::splat(9.0)), 1, st, StrokeKind::Middle);
                }
                _ => {
                    p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], st);
                }
            }
            if resp.clicked() {
                ui.ctx().send_viewport_cmd(match what {
                    "close" => ViewportCommand::Close,
                    "size" => ViewportCommand::Maximized(!full),
                    _ => ViewportCommand::Minimized(true),
                });
            }
        }
        // Tools.
        let searching = self.search.is_some() && self.page == Page::Library;
        let open = ui.ctx().animate_bool_with_time(ui.id().with("search-open"), searching, FADE);
        let end = right - 3.0 * 38.0 - 14.0;
        let pill = Rect::from_min_max(pos2(end - 118.0 - 190.0 * open, mid - 19.0), pos2(end, mid + 19.0));
        glass(ui.painter(), pill);
        if glass_icon(ui, cell(pill.right() - 21.0), Icon::Settings) {
            self.page = Page::Settings;
        }
        let add = cell(pill.right() - 59.0);
        if glass_icon(ui, add, Icon::Add) {
            self.menu = Some(add.center_bottom());
        }
        if glass_icon(ui, cell(pill.left() + 21.0), Icon::Search) {
            self.page = Page::Library;
            self.search = if searching { None } else { Some(String::new()) };
            self.focus_search = !searching;
        }
        if let (true, Some(q)) = (searching, &mut self.search) {
            let f = Rect::from_min_max(pos2(pill.left() + 42.0, pill.top() + 4.0), pos2(pill.right() - 82.0, pill.bottom() - 4.0));
            let e = TextEdit::singleline(q).frame(false).hint_text("Search").font(font(14.0, W::Reg)).vertical_align(Align::Center);
            let resp = ui.put(f, e);
            if std::mem::take(&mut self.focus_search) {
                resp.request_focus();
                // Typing that opened the box continues after its first letter.
                if let Some(mut st) = TextEdit::load_state(ui.ctx(), resp.id) {
                    let end = text::CCursor::new(q.chars().count());
                    st.cursor.set_char_range(Some(text::CCursorRange::one(end)));
                    st.store(ui.ctx(), resp.id);
                }
            }
            if resp.lost_focus() && q.is_empty() {
                self.search = None;
            }
        }
    }

    /// The empty part of the top row moves the window, like a title bar. Drawn first, so buttons win.
    fn grip(ui: &Ui) {
        let s = ui.ctx().screen_rect();
        let resp = ui.interact(s.with_max_y(s.top() + 60.0), ui.id().with("grip"), Sense::click_and_drag());
        if resp.double_clicked() {
            let full = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!full));
        } else if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    /// The banner. Returns the y where the logo ends.
    fn hero(&mut self, ui: &Ui, r: Rect, g: &Game, logo_bottom: f32) {
        let p = ui.painter();
        let fade = self.faded.clone().filter(|_| self.page == Page::Library);
        let mut a = 1.0;
        if let Some((old, at)) = fade {
            a = (at.elapsed().as_secs_f32() / 0.25).min(1.0);
            if let (true, Some(o)) = (a < 1.0, self.games.iter().find(|x| x.id == old).cloned()) {
                self.hero_art(ui, r, &o, 1.0);
                ui.ctx().request_repaint();
            } else {
                self.faded = None;
            }
        }
        self.hero_art(ui, r, g, a);
        gradient(p, r.with_max_x(r.left() + r.width() * 0.64), dark(0.85), dark(0.0), true);
        gradient(p, r.with_min_y(r.bottom() - 250.0).expand2(vec2(0.0, 1.0)), dark(0.0), BG, false);
        let x = r.left() + SIDE;
        let (t, ready) = self.pic(g, Kind::Logo);
        if let Some(t) = t {
            let s = t.size_vec2();
            let k = (340.0 / s.x).min(130.0 / s.y);
            let l = Rect::from_min_size(pos2(x, logo_bottom - s.y * k), s * k);
            picture_part(p, l, l, &t, 0, Color32::WHITE.gamma_multiply(a));
        } else if ready {
            text(p, pos2(x, logo_bottom - 50.0), &g.name, 40.0, TEXT, W::Bold, r.width() - SIDE * 2.0);
        }
    }

    fn hero_art(&mut self, ui: &Ui, r: Rect, g: &Game, alpha: f32) {
        let p = ui.painter();
        let tint = Color32::WHITE.gamma_multiply(alpha);
        match self.pic(g, Kind::Hero) {
            (Some(t), _) => picture_part(p, r, r, &t, 0, tint),
            (None, true) => {
                let (a, b) = colours(&g.name);
                gradient(p, r, a.gamma_multiply(alpha), b.gamma_multiply(alpha), true);
            }
            _ => {
                p.rect_filled(r, 0, PANEL.gamma_multiply(alpha));
            }
        }
    }

    /// Moves the banner to the game pointed at, once the pointer rested on it and its picture is ready.
    fn follow(&mut self, ui: &Ui) {
        let Some((id, since)) = self.pointed.clone() else { return };
        if self.shown.as_ref() == Some(&id) {
            return;
        }
        let Some(g) = self.games.iter().find(|g| g.id == id).cloned() else { return };
        let ready = self.pic(&g, Kind::Hero).1 & self.pic(&g, Kind::Logo).1;
        let rest = Duration::from_millis(180);
        if since.elapsed() < rest {
            ui.ctx().request_repaint_after(rest - since.elapsed());
        } else if ready {
            if let Some(old) = self.shown.replace(id) {
                self.faded = Some((old, Instant::now()));
            }
            ui.ctx().request_repaint();
        }
    }

    fn library(&mut self, ui: &mut Ui) {
        let q = gm::norm(self.search.as_deref().unwrap_or(""));
        let games: Vec<Game> = self.games.iter().filter(|g| gm::norm(&g.name).contains(&q)).cloned().collect();
        let w = ui.available_width();
        let banner = q.is_empty() && !games.is_empty();
        let top = if banner { 392.0 } else { 92.0 };
        let cols = (((w - SIDE * 2.0 + 20.0) / 172.0).floor() as usize).max(1);
        let gap = if cols > 1 { (w - SIDE * 2.0 - cols as f32 * 152.0) / (cols - 1) as f32 } else { 0.0 };
        let rows = games.len().div_ceil(cols);
        let h = (top + rows as f32 * 290.0 + 20.0).max(ui.available_height());
        let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if banner {
            let g = games.iter().find(|g| Some(&g.id) == self.shown.as_ref()).unwrap_or(&games[0]).clone();
            self.shown = Some(g.id.clone());
            let b = Rect::from_min_size(r.min, vec2(w, 413.0));
            self.hero(ui, b, &g, r.top() + 236.0);
            let run = self.info.get(&g.id).is_some_and(|i| i.running);
            if g.last_played > 0 {
                let s = format!("Last played {}", ago(g.last_played));
                text(ui.painter(), r.min + vec2(SIDE, 256.0), &s, 14.0, SOFT, W::Reg, 400.0);
            }
            let on = !run && !self.busy.contains(&g.id);
            let look = Self::play_look(self.info.get(&g.id));
            let (go, b) = button(ui, r.min + vec2(SIDE, 292.0), if run { "Playing" } else { "Play" }, look, true, on);
            if go {
                self.play(&g);
            }
            if button(ui, pos2(b.right() + 12.0, b.top()), "Saves", Look::Plain, true, true).0 {
                self.page = Page::Game(g.id.clone());
            }
        }
        if games.is_empty() {
            let s = if q.is_empty() { "No games found yet. Add one with +" } else { "No games match" };
            text(ui.painter(), r.min + vec2(SIDE, top + 10.0), s, 15.0, MUTED, W::Reg, w);
        }
        self.keys(ui, games.len(), cols);
        let mut over = None;
        for (n, g) in games.iter().enumerate() {
            let at = r.min + vec2(SIDE + (n % cols) as f32 * (152.0 + gap), top + (n / cols) as f32 * 290.0);
            let cell = Rect::from_min_size(at, vec2(152.0, 228.0));
            let sel = self.selected == Some(n);
            if sel && ui.input(|i| i.key_pressed(Key::Enter)) && self.menu.is_none() {
                self.page = Page::Game(g.id.clone());
            }
            if sel && ui.input(|i| [Key::ArrowDown, Key::ArrowUp, Key::ArrowLeft, Key::ArrowRight].iter().any(|k| i.key_pressed(*k))) {
                ui.scroll_to_rect(cell.expand(70.0), None);
            }
            if ui.is_rect_visible(cell.expand(60.0)) {
                if self.cover(ui, cell, g, sel) {
                    over = Some(g.id.clone());
                }
            }
        }
        match (&over, &self.pointed) {
            (Some(o), Some((p, _))) if o == p => {}
            _ => self.pointed = over.map(|o| (o, Instant::now())),
        }
        self.follow(ui);
    }

    fn keys(&mut self, ui: &Ui, n: usize, cols: usize) {
        if n == 0 || self.menu.is_some() {
            self.selected = None;
            return;
        }
        // While typing, left and right belong to the search box.
        let typing = ui.ctx().wants_keyboard_input();
        let step = ui.input(|i| {
            let k = |k| i.key_pressed(k) as isize;
            let side = if typing { 0 } else { k(Key::ArrowRight) - k(Key::ArrowLeft) };
            side + (k(Key::ArrowDown) - k(Key::ArrowUp)) * cols as isize
        });
        if step != 0 {
            let at = self.selected.map_or(0, |s| s as isize + step);
            self.selected = Some(at.clamp(0, n as isize - 1) as usize);
        }
        if ui.input(|i| i.pointer.is_moving()) {
            self.selected = None;
        }
        self.selected = self.selected.filter(|s| *s < n);
    }

    fn cover(&mut self, ui: &Ui, cell: Rect, g: &Game, selected: bool) -> bool {
        let resp = hit(ui, cell, ("cover", &g.id), true);
        let info = self.info.get(&g.id);
        let run = info.is_some_and(|i| i.running);
        let newest = info.and_then(|i| i.backups.first().cloned());
        let boosted = Self::play_look(info) == Look::Boost;
        let has = !g.saves.is_empty() || !g.reg.is_empty();
        let idle = !run && !self.busy.contains(&g.id);
        let on = selected || (self.selected.is_none() && resp.contains_pointer());
        let t = ui.ctx().animate_bool_with_time(resp.id, on, FADE);
        // It grows upwards, so it never covers its own name.
        let big = cell.size() * (1.0 + 0.08 * t);
        let r = Rect::from_min_size(pos2(cell.center().x - big.x / 2.0, cell.bottom() + 4.0 * t - big.y), big);
        let p = ui.painter();
        if t > 0.0 {
            let mut s = epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha((150.0 * t) as u8) };
            s.spread = 0;
            p.add(s.as_shape(r, 8));
        }
        let (tex, ready) = self.pic(g, Kind::Cover);
        match tex {
            Some(x) => picture(p, r, &x, 8),
            None if ready => {
                let x = title_cover(ui.ctx(), &g.name);
                picture(p, r, &x, 8);
                let j = text::LayoutJob::simple(g.name.clone(), font(24.0, W::Bold), Color32::WHITE, r.width() - 28.0);
                let galley = p.layout_job(j);
                p.with_clip_rect(r.intersect(ui.clip_rect())).galley(r.min + vec2(15.0, 15.0), galley, Color32::WHITE);
            }
            None => {
                p.rect_filled(r, 8, PANEL);
            }
        }
        let mut acted = false;
        let mut hint = None;
        if t > 0.0 {
            p.rect_stroke(r, 8, Stroke::new(1.0_f32, white(0.3 * t)), StrokeKind::Inside);
            let mut icons = vec![];
            if has {
                icons.push((Glyph::BackUp, "Back up"));
            }
            if newest.is_some() {
                icons.push((Glyph::Restore, "Restore"));
            }
            icons.push((Glyph::Folder, "Open folder"));
            let step = 34.0;
            let w = 38.0 + icons.len() as f32 * step + 8.0;
            let rise = 6.0 * (1.0 - t);
            let dock = Rect::from_min_size(pos2(r.center().x - w / 2.0, r.bottom() - 48.0 + rise), vec2(w, 38.0));
            let tint = Color32::WHITE.gamma_multiply(t);
            if let Some(g) = self.glass.get(&g.id) {
                picture_part(p, dock, r, g, 19, tint);
            } else {
                p.rect_filled(dock, 19, dark(0.55 * t));
            }
            p.rect(dock, 19, white(0.1 * t), Stroke::new(1.0_f32, white(0.33 * t)), StrokeKind::Inside);

            let c = pos2(dock.left() + 19.0, dock.center().y);
            let play = hit(ui, Rect::from_center_size(c, Vec2::splat(34.0)), ("play", &g.id), on && idle);
            let k = ui.ctx().animate_bool_with_time(play.id, idle && play.hovered(), FADE);
            let dim = if idle { 1.0 } else { 0.5 };
            if boosted {
                boost(p, Rect::from_center_size(c, Vec2::splat(30.0 + 2.0 * k)), 16, t * dim);
                bolt(p, c, 0.9, white(t));
            } else {
                p.circle_filled(c, 15.0 + k, white(t * dim));
                let v = vec![c + vec2(-3.8, -6.0), c + vec2(6.4, 0.0), c + vec2(-3.8, 6.0)];
                p.add(Shape::convex_polygon(v, BG.gamma_multiply(t), Stroke::NONE));
            }
            if idle && play.hovered() {
                hint = Some("Play");
            }
            if play.clicked() {
                self.play(g);
                acted = true;
            }
            for (n, (i, name)) in icons.into_iter().enumerate() {
                let c = pos2(dock.left() + 38.0 + step * (n as f32 + 0.5), dock.center().y);
                let can = i == Glyph::Folder || idle;
                let b = hit(ui, Rect::from_center_size(c, vec2(step, 38.0)), (name, &g.id), on && can);
                let k = ui.ctx().animate_bool_with_time(b.id, can && b.hovered(), FADE);
                p.circle_filled(c, 14.0, white(0.22 * k * t));
                glyph(p, c, 17.0, i, white(t * if can { 0.88 + 0.12 * k } else { 0.4 }));
                if can && b.hovered() {
                    hint = Some(name);
                }
                if !b.clicked() {
                    continue;
                }
                acted = true;
                match i {
                    Glyph::BackUp => {
                        self.busy.insert(g.id.clone());
                        self.work.back_up(g, &self.cfg);
                    }
                    Glyph::Restore => self.confirm = newest.clone().map(|b| (g.id.clone(), b)),
                    Glyph::Folder => open(&g.dir),
                }
            }
        }
        let y = cell.bottom() + 4.0 * t;
        // The name, or what the button under the mouse does.
        let s = hint.unwrap_or(&g.name);
        let mut j = text::LayoutJob::simple(s.into(), font(13.0, W::Semi), TEXT, 152.0);
        j.wrap.max_rows = 2;
        p.galley(pos2(cell.left(), y + 10.0), p.layout_job(j), TEXT);
        if resp.clicked() && !acted {
            self.page = Page::Game(g.id.clone());
        }
        resp.context_menu(|ui| {
            if self.more(ui, g) {
                ui.close_menu();
            }
        });
        on
    }

    /// The right-click menu. True when something was chosen.
    fn more(&mut self, ui: &mut Ui, g: &Game) -> bool {
        ui.set_width(150.0);
        ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.spacing_mut().button_padding = vec2(8.0, 7.0);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let mut row = |l: &str| ui.add(Button::new(RichText::new(l).font(font(13.0, W::Reg))).stroke(Stroke::NONE).min_size(vec2(150.0, 32.0))).clicked();
        let options = self.info.get(&g.id).map(|i| i.launch.clone()).unwrap_or_default();
        if !options.list.is_empty() {
            let names = options.list.iter().map(|l| l.name.clone()).chain(["normal".to_string()]);
            for n in names {
                if row(&format!("Play {n}")) {
                    self.play_with(g, Some(n));
                    return true;
                }
            }
        }
        if row("Open folder") {
            open(&g.dir);
        } else if row("Choose program") {
            self.work.pick(Pick::Exe(g.id.clone()));
        } else if row("Change picture") {
            self.work.pick(Pick::Picture(g.id.clone()));
        } else if row("Hide") {
            self.cfg.hidden.push(g.id.clone());
            self.save_config();
        } else {
            return false;
        }
        true
    }

    fn game(&mut self, ui: &mut Ui, id: &str) {
        let Some(g) = self.games.iter().find(|g| g.id == id).cloned() else {
            self.page = Page::Library;
            return;
        };
        let info = self.info.get(id).cloned().unwrap_or_default();
        let has = !g.saves.is_empty() || !g.reg.is_empty();
        let off = self.cfg.no_saves.iter().any(|n| gm::norm(n) == gm::norm(&g.name));
        let busy = self.busy.contains(id);
        let w = ui.available_width();
        let saves_h = if has { 178.0 } else if off { 76.0 } else { 116.0 };
        let play_h = if !info.engine || info.launch.cheats { 140.0 } else { 96.0 };
        let h = (430.0 + info.backups.len() as f32 * 62.0 + 30.0).max(412.0 + saves_h + 54.0 + play_h + 24.0).max(ui.available_height());
        let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        self.hero(ui, Rect::from_min_size(r.min, vec2(w, 413.0)), &g, r.top() + 222.0);
        let x = r.left() + SIDE;
        let top = r.top();
        text(ui.painter(), pos2(x, top + 242.0), &format!("{}  ·  {}", g.store, g.dir.display()), 13.0, SOFT, W::Reg, w - SIDE * 2.0);
        let y = top + 276.0;
        let look = Self::play_look(Some(&info));
        let (go, mut b) = button(ui, pos2(x, y), if info.running { "Playing" } else { "Play" }, look, true, !info.running && !busy);
        if go {
            self.play(&g);
        }
        if !info.running {
            let (go, n) = button(ui, pos2(b.right() + 12.0, y), "Back up", Look::Plain, true, has && !busy);
            b = n;
            if go {
                self.busy.insert(g.id.clone());
                self.work.back_up(&g, &self.cfg);
            }
        }
        if info.running {
            if !off {
                text(ui.painter(), pos2(b.right() + 20.0, y + 14.0), "Your saves are backed up when you close the game", 14.0, GOOD, W::Reg, w);
            }
        } else {
            if icon(ui, pos2(b.right() + 12.0, y), 44.0, Icon::Folder) {
                open(&g.dir);
            }
            if let Some(e) = &info.error {
                let s = format!("Last game: {e}");
                let left = b.right() + 76.0;
                text(ui.painter(), pos2(left, y + 14.0), &s, 14.0, BAD, W::Reg, r.right() - SIDE - left);
            }
        }

        let inner = w - SIDE * 2.0;
        let sw = 368.0f32.min(inner * 0.34);
        let list_w = inner - sw - 32.0;
        let sx = x + list_w + 32.0;
        text(ui.painter(), pos2(x, top + 372.0), "Backups", 18.0, TEXT, W::Bold, 300.0);
        if info.backups.is_empty() {
            text(ui.painter(), pos2(x, top + 412.0), "None yet", 14.0, MUTED, W::Reg, 300.0);
        }
        for (n, bk) in info.backups.iter().enumerate() {
            let row = Rect::from_min_size(pos2(x, top + 412.0 + n as f32 * 62.0), vec2(list_w, 54.0));
            if !ui.is_rect_visible(row) {
                continue;
            }
            let hov = ui.interact(row, ui.id().with(("row", &bk.path)), Sense::hover());
            let t = ui.ctx().animate_bool_with_time(hov.id, hov.contains_pointer(), FADE);
            let p = ui.painter();
            p.rect_filled(row, 10, PANEL.lerp_to_gamma(RAISE, t));
            let k = match bk.kind {
                backup::Kind::Manual => "Made by you",
                backup::Kind::Auto => "Automatic",
                backup::Kind::Undo => "Before a restore",
            };
            let ty = row.top() + 18.0;
            text(p, pos2(row.left() + 20.0, ty), &when(&bk.time), 14.0, TEXT, W::Semi, list_w * 0.25);
            text(p, pos2(row.left() + list_w * 0.28, ty), k, 14.0, MUTED, W::Reg, list_w * 0.24);
            text(p, pos2(row.left() + list_w * 0.55, ty), &mb(bk.size), 14.0, MUTED, W::Reg, 100.0);
            let bw = button_width(ui, "Restore", false);
            if button(ui, pos2(row.right() - bw - 14.0, row.top() + 11.0), "Restore", Look::Plain, false, !busy && !info.running && !off).0 {
                self.confirm = Some((g.id.clone(), bk.clone()));
            }
        }
        text(ui.painter(), pos2(sx, top + 372.0), "Saves", 18.0, TEXT, W::Bold, 300.0);
        let card = Rect::from_min_size(pos2(sx, top + 412.0), vec2(sw, saves_h));
        let p = ui.painter();
        p.rect_filled(card, 10, PANEL);
        let c = card.min + vec2(20.0, 20.0);
        let tw = sw - 40.0;
        if has {
            let env = gm::env::Env::load();
            let n = g.saves.len() + g.reg.len();
            let first = g.saves.first().map_or_else(
                || "Windows registry".to_string(),
                |s| gm::env::strip(&s.dir, &env.home).unwrap_or_else(|| s.dir.display().to_string()),
            );
            text(p, c, if n > 1 { "Folders" } else { "Folder" }, 12.0, MUTED, W::Reg, tw);
            text(p, c + vec2(0.0, 19.0), &if n > 1 { format!("{first} and {} more", n - 1) } else { first }, 14.0, TEXT, W::Reg, tw);
            text(p, c + vec2(0.0, 54.0), "Size", 12.0, MUTED, W::Reg, tw);
            text(p, c + vec2(0.0, 73.0), &mb(info.size), 14.0, TEXT, W::Reg, tw / 2.0);
            text(p, c + vec2(tw / 2.0, 54.0), "Backups", 12.0, MUTED, W::Reg, tw);
            let used: u64 = info.backups.iter().map(|b| b.size).sum();
            text(p, c + vec2(tw / 2.0, 73.0), &format!("{}, using {}", info.backups.len(), mb(used)), 14.0, TEXT, W::Reg, tw / 2.0);
            let (go, b) = button(ui, c + vec2(0.0, 108.0), "Change", Look::Plain, false, true);
            if go {
                self.work.pick(Pick::SaveFolder(g.id.clone()));
            }
            if let Some(s) = g.saves.first() {
                if button(ui, pos2(b.right() + 8.0, b.top()), "Open", Look::Plain, false, true).0 {
                    open(&s.dir);
                }
            }
        } else if off {
            text(p, c, "Saves are off for this game", 15.0, TEXT, W::Semi, tw);
            text(p, c + vec2(0.0, 24.0), "They are never read or changed.", 14.0, MUTED, W::Reg, tw);
        } else {
            text(p, c, none_found(&g), 15.0, TEXT, W::Semi, tw);
            text(p, c + vec2(0.0, 24.0), if g.last_played > 0 { "Kept online, or in another folder." } else { "Play once and they are found." }, 14.0, MUTED, W::Reg, tw);
            if button(ui, c + vec2(0.0, 52.0), "Choose folder", Look::Plain, false, true).0 {
                self.work.pick(Pick::SaveFolder(g.id.clone()));
            }
        }
        let at = pos2(sx, card.bottom() + 20.0);
        text(ui.painter(), at, "Play", 18.0, TEXT, W::Bold, 300.0);
        self.play_card(ui, Rect::from_min_size(at + vec2(0.0, 34.0), vec2(sw, play_h)), &g, &info);
    }

    /// How Play starts this game.
    fn play_card(&mut self, ui: &Ui, card: Rect, g: &Game, info: &Info) {
        ui.painter().rect_filled(card, 10, PANEL);
        let o = &info.launch;
        let (left, right) = (card.left() + 20.0, card.right() - 20.0);
        let label = |row: f32, s: &str, c: Color32, max: f32| {
            text(ui.painter(), pos2(left, card.top() + 17.0 + 44.0 * row), s, 14.0, c, W::Reg, max);
        };
        let side = |row: f32, s: &str, on: bool| {
            let w = button_width(ui, s, false);
            (button(ui, pos2(right - w, card.top() + 10.0 + 44.0 * row), s, Look::Plain, false, on).0, w)
        };
        // Each click goes to the next option, then back to the normal launch.
        label(0.0, "Launch", TEXT, 120.0);
        if side(0.0, o.default.as_deref().unwrap_or("Normal"), !o.list.is_empty()).0 {
            let now = o.list.iter().position(|l| Some(&l.name) == o.default.as_ref());
            let next = o.list.get(now.map_or(0, |n| n + 1)).map(|l| l.name.clone());
            self.set_launch(&g.id, |o| o.default = next);
        }
        let can = info.engine;
        label(1.0, "Karo", if can { TEXT } else { MUTED }, 200.0);
        let r = Rect::from_min_size(pos2(right - 40.0, card.top() + 58.0), vec2(40.0, 24.0));
        if switch(ui, r, ("cheats", &g.id), o.cheats && can, can) {
            self.set_launch(&g.id, |o| o.cheats = !o.cheats);
        }
        let room = card.width() - 40.0;
        if !info.engine {
            let (go, w) = side(2.0, "Get", true);
            label(2.0, "Karo is not installed", MUTED, room - w - 12.0);
            if go {
                self.get_engine();
            }
        } else if o.cheats {
            let count = match o.scripts.len() {
                0 => None,
                1 => Some("1 cheat on".to_string()),
                n => Some(format!("{n} cheats on")),
            };
            let on: Vec<String> = count.into_iter().chain(table_name(o)).collect();
            let (go, w) = side(2.0, "Choose", true);
            label(2.0, &if on.is_empty() { "No cheats on".into() } else { on.join(", ") }, if on.is_empty() { MUTED } else { TEXT }, room - w - 12.0);
            if go {
                let b = Rect::from_min_size(pos2(right - w, card.top() + 98.0), vec2(w, 32.0));
                self.cheats = Some((g.id.clone(), b, cheat::list()));
            }
        }
    }

    /// Opens Karo in My Apps, or the page My Apps comes from.
    fn get_engine(&mut self) {
        if let Err(e) = cheat::get() {
            self.tell(e, true);
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let size = vec2(ui.available_width(), ui.available_height().max(774.0));
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        text(ui.painter(), r.min + vec2(SIDE, 92.0), "Settings", 28.0, TEXT, W::Bold, 400.0);
        let hidden = match self.cfg.hidden.len() {
            0 => "None".into(),
            n => n.to_string(),
        };
        let folders = match self.cfg.game_folders.len() {
            0 => "Every drive is searched. Add a folder that was missed.".to_string(),
            _ => self.cfg.game_folders.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "),
        };
        let updating = self.busy.contains("");
        let keep = self.cfg.keep_auto;
        let engine = cheat::known(self.cfg.karo.as_deref());
        let found = engine.is_some();
        let engine = engine.map_or("Not found. Get it, or choose where it is.".into(), |p| p.parent().unwrap_or(&p).display().to_string());
        let (how, about) = match self.cfg.karo_window {
            KaroWindow::Tray => ("In tray", "Karo opens as an icon next to the clock. Click it to see the window."),
            KaroWindow::Minimized => ("Minimized", "Karo opens on the taskbar, without a window over the game."),
            KaroWindow::Window => ("Window", "Karo opens its window over the game."),
        };
        let rows = [
            ("Backup folder", self.cfg.backup_dir.display().to_string(), "Change".to_string(), true),
            ("Game folders", folders, "Add".into(), true),
            ("Backups to keep", format!("The newest {keep} per game. The ones you make yourself always stay."), keep.to_string(), true),
            ("Hidden games", hidden, "Show".into(), !self.cfg.hidden.is_empty()),
            ("Save locations", "The list of where games keep their saves.".into(), if updating { "Updating" } else { "Update" }.into(), !updating),
            ("Karo", engine, if found { "Change" } else { "Choose" }.into(), true),
            ("Start Karo", about.into(), how.into(), true),
        ];
        let w = (r.width() - SIDE * 2.0).min(784.0);
        for (n, (t, v, b, on)) in rows.iter().enumerate() {
            let row = Rect::from_min_size(r.min + vec2(SIDE, 150.0 + n as f32 * 84.0), vec2(w, 74.0));
            ui.painter().rect_filled(row, 10, PANEL);
            let bw = button_width(ui, b, false);
            // A second button, left of the first.
            let get = if n == 5 && !found { button_width(ui, "Get", false) + 8.0 } else { 0.0 };
            text(ui.painter(), row.min + vec2(20.0, 17.0), t, 15.0, TEXT, W::Semi, w - bw - get - 60.0);
            text(ui.painter(), row.min + vec2(20.0, 40.0), v, 13.0, MUTED, W::Reg, w - bw - get - 60.0);
            if get > 0.0 && button(ui, pos2(row.right() - bw - get - 16.0, row.top() + 21.0), "Get", Look::Plain, false, true).0 {
                self.get_engine();
            }
            if !button(ui, pos2(row.right() - bw - 16.0, row.top() + 21.0), b, Look::Plain, false, *on).0 {
                continue;
            }
            match n {
                0 => self.work.pick(Pick::BackupFolder),
                1 => self.work.pick(Pick::GamesFolder),
                2 => {
                    self.cfg.keep_auto = match keep {
                        0..=10 => 20,
                        11..=20 => 50,
                        21..=50 => 100,
                        _ => 10,
                    };
                    self.save_config();
                }
                3 => {
                    self.cfg.hidden.clear();
                    self.save_config();
                }
                5 => self.work.pick(Pick::Karo),
                6 => {
                    self.cfg.karo_window = match self.cfg.karo_window {
                        KaroWindow::Tray => KaroWindow::Minimized,
                        KaroWindow::Minimized => KaroWindow::Window,
                        KaroWindow::Window => KaroWindow::Tray,
                    };
                    self.save_config();
                }
                _ => {
                    self.busy.insert(String::new());
                    self.work.update_list();
                }
            }
        }
    }

    /// Covers the window so nothing below reacts. True when clicked.
    fn shade(ctx: &Context, id: &'static str, alpha: u8) -> bool {
        let s = ctx.screen_rect();
        Area::new(id.into()).order(Order::Middle).fixed_pos(s.min).show(ctx, |ui| {
            let r = ui.allocate_rect(s, Sense::click());
            ui.painter().rect_filled(s, 0, Color32::from_black_alpha(alpha));
            r.clicked()
        }).inner
    }

    fn overlays(&mut self, ctx: &Context) {
        let s = ctx.screen_rect();
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if let Some(top) = self.menu {
            let away = Self::shade(ctx, "menu-shade", 0);
            let at = Rect::from_min_size(pos2(top.x - 87.0, top.y + 12.0), vec2(174.0, 128.0));
            let picked = Area::new("menu".into()).order(Order::Foreground).fixed_pos(at.min).show(ctx, |ui| {
                ui.allocate_rect(at, Sense::click());
                panel(ui, at);
                let mut hitn = None;
                for (n, l) in ["Program", "Game folder", "Folder of games"].iter().enumerate() {
                    let r = Rect::from_min_size(at.min + vec2(6.0, 6.0 + n as f32 * 39.0), vec2(162.0, 38.0));
                    let resp = hit(ui, r, l, true);
                    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), FADE);
                    ui.painter().rect_filled(r, 6, white(0.08 * t));
                    ui.painter().text(r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, l, font(14.0, W::Reg), TEXT);
                    if resp.clicked() {
                        hitn = Some(n);
                    }
                }
                hitn
            }).inner;
            if let Some(n) = picked {
                self.work.pick([Pick::Program, Pick::GameFolder, Pick::GamesFolder].into_iter().nth(n).unwrap());
            }
            if away || esc || picked.is_some() {
                self.menu = None;
            }
            return;
        }
        if let Some((id, from, list)) = self.cheats.clone() {
            let away = Self::shade(ctx, "cheats-shade", 0);
            let o = self.info.get(&id).map(|i| i.launch.clone()).unwrap_or_default();
            let table = table_name(&o);
            let (w, row_h) = (380.0f32.min(s.width() - 24.0), 44.0);
            let size = vec2(w, 12.0 + row_h * list.len() as f32 + 9.0 + row_h);
            // A cheat that is on shows its amount in a row of its own.
            let amount = |c: &cheat::Cheat| c.amount(&o).filter(|_| o.scripts.contains(&c.id));
            let most = size.y + 36.0 * list.iter().filter(|c| c.range.is_some()).count() as f32;
            let size = size + vec2(0.0, 36.0 * list.iter().filter(|c| amount(c).is_some()).count() as f32);
            // Under the button, or higher when there is no room. Placed for its full height, so a switch never moves it.
            let y = (from.bottom() + 8.0).min(s.bottom() - 12.0 - most).max(12.0);
            let at = Rect::from_min_size(pos2((from.right() - w).max(12.0), y), size);
            let (mut flip, mut set, mut browse, mut remove) = (None, None, false, false);
            Area::new("cheats".into()).order(Order::Foreground).fixed_pos(at.min).show(ctx, |ui| {
                ui.allocate_rect(at, Sense::click());
                panel(ui, at);
                let (left, right) = (at.left() + 18.0, at.right() - 18.0);
                let mut y = at.top() + 6.0;
                for c in &list {
                    let r = Rect::from_min_size(pos2(at.left() + 6.0, y), vec2(w - 12.0, row_h));
                    y += row_h;
                    let on = o.scripts.contains(&c.id);
                    let resp = hit(ui, r, ("cheat", &c.id), true);
                    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), FADE);
                    ui.painter().rect_filled(r, 6, white(0.08 * t));
                    text(ui.painter(), pos2(left, r.center().y - 9.0), &c.name, 14.0, TEXT, W::Reg, right - left - 56.0);
                    let sw = Rect::from_min_size(pos2(right - 40.0, r.center().y - 12.0), vec2(40.0, 24.0));
                    if switch(ui, sw, ("cheat-switch", &c.id), on, true) || resp.clicked() {
                        flip = Some((c.id.clone(), !on));
                    }
                    if let (Some(v), Some([lo, hi, _])) = (amount(c), c.range) {
                        let bar = Rect::from_min_max(pos2(left - 1.0, y), pos2(right - 56.0, y + 28.0));
                        let (v, new) = slider(ui, bar, ("amount", &c.id), v, lo, hi);
                        ui.painter().text(pos2(right, bar.center().y), Align2::RIGHT_CENTER, if hi <= 1.0 { format!("{v:.2}x") } else if v < 9.95 { format!("{v:.1}x") } else { format!("{v:.0}x") }, font(14.0, W::Semi), TEXT);
                        if let Some(v) = new { set = Some((c.id.clone(), v)); }
                        y += 36.0;
                    }
                }
                let line = at.bottom() - row_h - 10.0;
                if !list.is_empty() {
                    ui.painter().hline(left..=right, line, Stroke::new(1.0_f32, LINE));
                }
                let by = at.bottom() - 6.0 - row_h + 6.0;
                let mut x = right - button_width(ui, "Browse", false);
                browse = button(ui, pos2(x, by), "Browse", Look::Plain, false, true).0;
                if table.is_some() {
                    x -= button_width(ui, "Remove", false) + 8.0;
                    remove = button(ui, pos2(x, by), "Remove", Look::Plain, false, true).0;
                }
                let c = if table.is_some() { TEXT } else { MUTED };
                text(ui.painter(), pos2(left, by + 7.0), table.as_deref().unwrap_or("No cheat table"), 14.0, c, W::Reg, x - left - 12.0);
            });
            if let Some((c, on)) = flip {
                self.set_launch(&id, |o| o.set_script(&c, on));
            }
            if let Some((c, v)) = set {
                self.set_launch(&id, |o| {
                    o.amounts.insert(c, v);
                });
            }
            if remove {
                self.set_launch(&id, |o| o.table = None);
            }
            if browse {
                self.work.pick(Pick::Table(id));
            }
            if away || esc || browse {
                self.cheats = None;
            }
            return;
        }
        if let Some((id, b)) = self.confirm.clone() {
            let mut close = Self::shade(ctx, "dialog-shade", 178) || esc;
            let at = Rect::from_center_size(s.center(), vec2(440.0, 190.0));
            Area::new("dialog".into()).order(Order::Foreground).fixed_pos(at.min).show(ctx, |ui| {
                ui.allocate_rect(at, Sense::click());
                panel(ui, at);
                let c = at.min + vec2(28.0, 28.0);
                let d = when(&b.time);
                let d = if d.starts_with(['T', 'Y']) { d.to_lowercase() } else { d };
                text(ui.painter(), c, &format!("Go back to {d}?"), 19.0, TEXT, W::Bold, 384.0);
                text(ui.painter(), c + vec2(0.0, 34.0), "Your current saves are backed up first,", 14.0, MUTED, W::Reg, 384.0);
                text(ui.painter(), c + vec2(0.0, 55.0), "so you can undo this.", 14.0, MUTED, W::Reg, 384.0);
                let (go, r) = button(ui, c + vec2(0.0, 102.0), "Restore", Look::Main, false, true);
                if go {
                    if let Some(g) = self.games.iter().find(|g| g.id == id) {
                        self.busy.insert(id.clone());
                        self.work.restore(g, &self.cfg, &b);
                    }
                    close = true;
                }
                close |= button(ui, pos2(r.right() + 8.0, r.top()), "Cancel", Look::Plain, false, true).0;
            });
            if close {
                self.confirm = None;
            }
            return;
        }
        if esc {
            if self.search.is_some() && self.page == Page::Library {
                self.search = None;
            } else {
                self.page = Page::Library;
            }
        }
    }

    fn message(&mut self, ctx: &Context) {
        let Some((s, bad, at)) = &self.note else { return };
        let life = Duration::from_secs(if *bad { 9 } else { 2 });
        if at.elapsed() > life {
            self.note = None;
            return;
        }
        ctx.request_repaint_after(life - at.elapsed().min(life) + Duration::from_millis(20));
        let screen = ctx.screen_rect();
        let p = ctx.layer_painter(LayerId::new(Order::Tooltip, "note".into()));
        let g = p.layout(s.clone(), font(14.0, W::Semi), if *bad { BAD } else { TEXT }, 620.0);
        let r = Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 50.0 - g.size().y / 2.0), g.size() + vec2(36.0, 24.0));
        p.rect(r, 10, RAISE, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        p.galley(r.min + vec2(18.0, 12.0), g, TEXT);
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }

    #[cfg(feature = "testing")]
    fn raw_input_hook(&mut self, _: &Context, raw: &mut RawInput) {
        let f = config::data_dir().join("input.txt");
        let Ok(s) = std::fs::read_to_string(&f) else { return };
        let _ = std::fs::remove_file(&f);
        let v: Vec<&str> = s.split_whitespace().collect();
        let n = |i: usize| v[i].parse::<f32>().unwrap();
        raw.focused = true;
        match v[0] {
            "move" => raw.events.push(Event::PointerMoved(pos2(n(1), n(2)))),
            "down" | "up" => raw.events.push(Event::PointerButton {
                pos: pos2(n(1), n(2)),
                button: if v.len() > 3 { PointerButton::Secondary } else { PointerButton::Primary },
                pressed: v[0] == "down",
                modifiers: Default::default(),
            }),
            "key" => raw.events.push(Event::Key {
                key: Key::from_name(v[1]).unwrap(),
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }),
            "text" => raw.events.push(Event::Text(v[1].into())),
            "wheel" => raw.events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, n(1)), modifiers: Default::default() }),
            _ => {}
        }
    }

    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        #[cfg(feature = "testing")]
        ctx.request_repaint_after(Duration::from_millis(16));
        self.receive(ctx);
        let before = self.page.clone();
        // Typing in the library starts a search.
        if self.page == Page::Library && self.search.is_none() && self.menu.is_none() {
            let typed: String = ctx.input(|i| {
                i.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
            });
            if !typed.trim().is_empty() {
                self.search = Some(typed);
                self.focus_search = true;
            }
        }
        CentralPanel::default().frame(Frame::new().fill(BG)).show(ctx, |ui| {
            let id = match &self.page {
                Page::Library => "library".to_string(),
                Page::Game(g) => g.clone(),
                Page::Settings => "settings".into(),
            };
            Self::grip(ui);
            ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match self.page.clone() {
                    Page::Library => self.library(ui),
                    Page::Game(id) => self.game(ui, &id),
                    Page::Settings => self.settings(ui),
                }
            });
            self.top_row(ui);
        });
        self.overlays(ctx);
        self.message(ctx);
        if self.page != before {
            ctx.request_repaint();
        }
        if let Some(t) = self.start.take() {
            if std::env::var_os("GM_TIMING").is_some() {
                let _ = std::fs::write(config::data_dir().join("timing.txt"), format!("first frame {:?}", t.elapsed()));
            }
        }
    }
}

fn table_name(o: &launch::Options) -> Option<String> {
    o.table.as_ref().and_then(|t| t.file_name()).map(|n| n.to_string_lossy().into_owned())
}

fn none_found(g: &Game) -> &'static str {
    if g.last_played > 0 { "No saves found" } else { "No saves yet" }
}

fn panel(ui: &Ui, r: Rect) {
    ui.painter().rect(r, 12, RAISE, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
}

fn open(p: &std::path::Path) {
    let _ = std::process::Command::new("explorer.exe").arg(p).spawn();
}

/// Most recently played first, then by name.
fn sorted(mut g: Vec<Game>) -> Vec<Game> {
    g.sort_by(|a, b| b.last_played.cmp(&a.last_played).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    g
}

fn mb(b: u64) -> String {
    match b {
        0..=999_999 => format!("{} KB", b.div_ceil(1000)),
        1_000_000..=999_999_999 => format!("{:.1} MB", b as f64 / 1e6),
        _ => format!("{:.1} GB", b as f64 / 1e9),
    }
}

fn colours(name: &str) -> (Color32, Color32) {
    const C: [(u32, u32); 6] =
        [(0x5B3A78, 0xC2527A), (0x1F4E79, 0x3AA6A0), (0x7A3B2E, 0xD08A3E), (0x2B5D46, 0x8AA843), (0x3B3F8F, 0x8A5CC9), (0x7A2E45, 0xD0604A)];
    let n = name.bytes().fold(0usize, |a, b| a + b as usize) % C.len();
    let c = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    (c(C[n].0), c(C[n].1))
}

/// A cover for games without artwork: a gradient, made once per name.
fn title_cover(ctx: &Context, name: &str) -> TextureHandle {
    let id = Id::new(("title", name));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let (a, b) = colours(name);
    let (w, h) = (38, 57);
    let px = (0..w * h).map(|i| a.lerp_to_gamma(b, ((i % w) as f32 / w as f32 * 0.4 + (i / w) as f32 / h as f32 * 0.6).min(1.0))).collect();
    let t = ctx.load_texture("title", egui::ColorImage { size: [w, h], pixels: px }, TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Days since 1970 of a date.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn parts(stamp: &str) -> Option<[i64; 6]> {
    let v: Vec<i64> = stamp.split([' ', '-']).filter_map(|p| p.parse().ok()).collect();
    v.get(..6)?.try_into().ok()
}

/// "2026-12-26 07-30-12-345" -> "Today 07:30"
fn when(stamp: &str) -> String {
    let (Some(t), Some(n)) = (parts(stamp), parts(&gm::env::stamp())) else { return stamp.into() };
    let hm = format!("{:02}:{:02}", t[3], t[4]);
    let m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(t[1] - 1).clamp(0, 11) as usize];
    match days(n[0], n[1], n[2]) - days(t[0], t[1], t[2]) {
        0 => format!("Today {hm}"),
        1 => format!("Yesterday {hm}"),
        _ if t[0] == n[0] => format!("{} {m} {hm}", t[2]),
        _ => format!("{} {m} {} {hm}", t[2], t[0]),
    }
}

fn ago(unix: u64) -> String {
    let Some(n) = parts(&gm::env::stamp()) else { return String::new() };
    let local = days(n[0], n[1], n[2]) * 86400 + n[3] * 3600 + n[4] * 60 + n[5];
    let shift = local - config::now() as i64;
    match local.div_euclid(86400) - (unix as i64 + shift).div_euclid(86400) {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        d @ 2..=29 => format!("{d} days ago"),
        d @ 30..=59 => format!("{} weeks ago", d / 7),
        d @ 60..=729 => format!("{} months ago", d / 30),
        d => format!("{} years ago", d / 365),
    }
}
