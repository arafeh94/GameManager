//! The one palette and the few drawing helpers every screen uses.
use eframe::egui::{self, *};

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x11, 0x15);
pub const PANEL: Color32 = Color32::from_rgb(0x18, 0x1B, 0x21);
pub const RAISE: Color32 = Color32::from_rgb(0x1F, 0x23, 0x2B);
pub const LINE: Color32 = Color32::from_rgb(0x2C, 0x32, 0x3C);
pub const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF4, 0xF7);
pub const SOFT: Color32 = Color32::from_rgb(0xD5, 0xDA, 0xE2);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xAD, 0xB9);
pub const ACCENT: Color32 = Color32::from_rgb(0x2F, 0x6F, 0xED);
pub const ACCENT_HOT: Color32 = Color32::from_rgb(0x46, 0x80, 0xF2);
pub const GOOD: Color32 = Color32::from_rgb(0x7A, 0xD3, 0xA2);
pub const BAD: Color32 = Color32::from_rgb(0xFF, 0x8F, 0x8F);
/// Animation time in seconds.
pub const FADE: f32 = 0.1;

pub fn white(a: f32) -> Color32 {
    let v = (a * 255.0) as u8;
    Color32::from_rgba_premultiplied(v, v, v, v)
}
pub fn dark(a: f32) -> Color32 {
    // Premultiplied, so it blends the way design tools do.
    let c = |v: f32| (v * a) as u8;
    Color32::from_rgba_premultiplied(c(15.0), c(17.0), c(21.0), c(255.0))
}

#[derive(Clone, Copy)]
pub enum W {
    Reg,
    Semi,
    Bold,
}
pub fn font(size: f32, w: W) -> FontId {
    let f = match w {
        W::Reg => FontFamily::Proportional,
        W::Semi => FontFamily::Name("semi".into()),
        W::Bold => FontFamily::Name("bold".into()),
    };
    FontId::new(size, f)
}

pub fn setup(ctx: &Context) {
    let mut f = FontDefinitions::empty();
    let mut add = |n: &str, d: FontData| {
        f.font_data.insert(n.into(), d.into());
    };
    add("reg", FontData::from_static(include_bytes!("../../assets/fonts/Inter-Regular.ttf")));
    add("semi", FontData::from_static(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf")));
    add("bold", FontData::from_static(include_bytes!("../../assets/fonts/Inter-Bold.ttf")));
    for (fam, n) in [
        (FontFamily::Proportional, "reg"),
        (FontFamily::Monospace, "reg"),
        (FontFamily::Name("semi".into()), "semi"),
        (FontFamily::Name("bold".into()), "bold"),
    ] {
        f.families.insert(fam, vec![n.into()]);
    }
    ctx.set_fonts(f);
    ctx.set_theme(Theme::Dark);
    ctx.style_mut(|s| {
        s.visuals.panel_fill = BG;
        s.visuals.extreme_bg_color = PANEL;
        s.visuals.window_fill = RAISE;
        s.visuals.window_stroke = Stroke::new(1.0_f32, LINE);
        s.visuals.menu_corner_radius = CornerRadius::same(10);
        s.visuals.widgets.hovered.weak_bg_fill = LINE;
        s.visuals.selection.bg_fill = ACCENT;
        s.visuals.selection.stroke = Stroke::new(1.0_f32, TEXT);
        s.visuals.override_text_color = Some(TEXT);
        s.animation_time = FADE;
        s.interaction.selectable_labels = false;
        s.spacing.scroll = egui::style::ScrollStyle::floating();
    });
}

/// Draws one line of text, cut with "…" at `max` width. Returns where it went.
pub fn text(p: &Painter, at: Pos2, s: &str, size: f32, c: Color32, w: W, max: f32) -> Rect {
    let mut j = text::LayoutJob::simple_singleline(s.into(), font(size, w), c);
    j.wrap = text::TextWrapping::truncate_at_width(max);
    let g = p.layout_job(j);
    let r = Rect::from_min_size(at, g.size());
    p.galley(at, g, c);
    r
}

pub fn gradient(p: &Painter, r: Rect, a: Color32, b: Color32, across: bool) {
    let mut m = Mesh::default();
    let (tr, bl) = if across { (b, a) } else { (a, b) };
    m.colored_vertex(r.left_top(), a);
    m.colored_vertex(r.right_top(), tr);
    m.colored_vertex(r.right_bottom(), b);
    m.colored_vertex(r.left_bottom(), bl);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(m);
}

/// Fills `r` with the picture, cropping what does not fit.
pub fn picture(p: &Painter, r: Rect, t: &TextureHandle, round: u8) {
    picture_part(p, r, r, t, round, Color32::WHITE);
}

/// The part of a picture filling `whole` that shows through `r`.
pub fn picture_part(p: &Painter, r: Rect, whole: Rect, t: &TextureHandle, round: u8, tint: Color32) {
    let s = t.size_vec2();
    let k = (whole.width() / s.x).max(whole.height() / s.y) * s;
    let at = |q: Pos2| pos2(0.5, 0.5) + (q - whole.center()) / k;
    let uv = Rect::from_min_max(at(r.min), at(r.max));
    p.add(epaint::RectShape::filled(r, round, tint).with_texture(t.id(), uv));
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Main,
    Plain,
    /// Play, for a game that starts with Karo: violet, with a bolt.
    Boost,
}

/// The violet fill of Look::Boost, with round corners.
pub fn boost(p: &Painter, r: Rect, round: u8, alpha: f32) {
    let id = Id::new("boost");
    let t = p.ctx().data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
        let (a, b) = (Color32::from_rgb(0x7C, 0x3A, 0xED), Color32::from_rgb(0xD9, 0x33, 0x8A));
        let pixels = (0..32 * 32).map(|i| a.lerp_to_gamma(b, (i % 32 + i / 32) as f32 / 62.0)).collect();
        let t = p.ctx().load_texture("boost", ColorImage { size: [32, 32], pixels }, TextureOptions::LINEAR);
        p.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.add(epaint::RectShape::filled(r, round, Color32::WHITE.gamma_multiply(alpha)).with_texture(t.id(), uv));
}

pub fn bolt(p: &Painter, c: Pos2, z: f32, col: Color32) {
    let v = |x: f32, y: f32| c + vec2(x, y) * z;
    // Two halves, as only convex shapes can be filled, and a line over the seam.
    p.add(Shape::convex_polygon(vec![v(1.5, -9.0), v(-6.0, 1.5), v(-0.8, 1.5), v(0.8, -2.0)], col, Stroke::NONE));
    p.add(Shape::convex_polygon(vec![v(-1.8, 9.0), v(6.0, -2.0), v(0.8, -2.0), v(-0.8, 1.5)], col, Stroke::NONE));
    p.line_segment([v(-0.7, 1.2), v(0.7, -1.7)], Stroke::new(z, col));
}

pub fn button_width(ui: &Ui, label: &str, big: bool) -> f32 {
    let (size, pad) = if big { (15.0, 26.0) } else { (13.0, 14.0) };
    ui.painter().layout_no_wrap(label.into(), font(size, W::Semi), TEXT).size().x.ceil() + pad * 2.0
}

pub fn button(ui: &Ui, at: Pos2, label: &str, look: Look, big: bool, on: bool) -> (bool, Rect) {
    let h = if big { 44.0 } else { 32.0 };
    // The bolt and its gap.
    let more = if look == Look::Boost { 20.0 } else { 0.0 };
    let r = Rect::from_min_size(at, vec2(button_width(ui, label, big) + more, h));
    let resp = hit(ui, r, (label, at.x as i32, at.y as i32), on);
    let t = ui.ctx().animate_bool_with_time(resp.id, on && (resp.hovered() || resp.has_focus()), FADE);
    let fill = match look {
        Look::Main => ACCENT.lerp_to_gamma(ACCENT_HOT, t),
        Look::Plain => white(0.12 + 0.07 * t),
        Look::Boost => white(0.12 * t),
    };
    let c = if on { Color32::WHITE } else { white(0.7) };
    if look == Look::Boost {
        let color = Color32::from_rgb(0x9B, 0x35, 0xC4).gamma_multiply(0.55 + 0.25 * t);
        ui.painter().add(epaint::Shadow { offset: [0, 3], blur: 22, spread: 1, color }.as_shape(r, 8));
        boost(ui.painter(), r, 8, if on { 1.0 } else { 0.6 });
        bolt(ui.painter(), pos2(r.left() + 30.0, r.center().y), 0.95, c);
    }
    ui.painter().rect_filled(r, 8, fill);
    ui.painter().text(r.center() + vec2(more / 2.0, 0.0), Align2::CENTER_CENTER, label, font(if big { 15.0 } else { 13.0 }, W::Semi), c);
    (resp.clicked(), r)
}

pub fn switch(ui: &Ui, r: Rect, id: impl std::hash::Hash, on: bool, can: bool) -> bool {
    let resp = hit(ui, r, id, can);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, FADE);
    let dim = if can { 1.0 } else { 0.45 };
    let p = ui.painter();
    p.rect_filled(r, 12, Color32::from_rgb(0x3A, 0x41, 0x4D).lerp_to_gamma(ACCENT, t).gamma_multiply(dim));
    p.circle_filled(pos2(r.left() + 12.0 + 16.0 * t, r.center().y), 9.0, Color32::WHITE.gamma_multiply(dim));
    resp.clicked()
}

/// A slider in steps of 0.05. The first value is what to show now, the second is set once the user settled on it.
pub fn slider(ui: &Ui, r: Rect, id: impl std::hash::Hash, value: f32, lo: f32, hi: f32) -> (f32, Option<f32>) {
    let id = ui.id().with(id);
    let resp = ui.interact(r, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
    let held = id.with("held");
    // From 1 to 100, the low speeds get as much room as the high ones.
    let wide = hi / lo > 10.0;
    let by = |v: f32| if !wide { 0.05 } else if v < 9.95 { 0.1 } else { 1.0 };
    let step = |v: f32| ((v / by(v)).round() * by(v)).clamp(lo, hi);
    let place = |v: f32| if wide { (v / lo).ln() / (hi / lo).ln() } else { (v - lo) / (hi - lo) };
    let value_at = |t: f32| if wide { lo * (hi / lo).powf(t.clamp(0.0, 1.0)) } else { lo + t * (hi - lo) };
    let (a, b) = (r.left() + 9.0, r.right() - 9.0);
    let mut v = ui.data(|d| d.get_temp::<f32>(held)).unwrap_or(value);
    let mut set = None;
    if let Some(p) = resp.interact_pointer_pos() {
        v = step(value_at((p.x - a) / (b - a)));
        ui.data_mut(|d| d.insert_temp(held, v));
    }
    if resp.drag_stopped() || resp.clicked() {
        ui.data_mut(|d| d.remove::<f32>(held));
        resp.request_focus();
        set = Some(v);
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, ..Default::default() }));
        let to = ui.input(|i| i.key_pressed(Key::ArrowRight) as i32 - i.key_pressed(Key::ArrowLeft) as i32) as f32;
        if to != 0.0 {
            // Down from 10 goes to 9.9, not to 9.
            v = step(v + to * by(if to < 0.0 { v - 0.1 } else { v }));
            set = Some(v);
        }
    }
    let t = ui.ctx().animate_bool_with_time(id, resp.hovered() || resp.dragged() || resp.has_focus(), FADE);
    let (p, y) = (ui.painter(), r.center().y);
    let x = a + (b - a) * place(v);
    let bar = |from: f32, to: f32| Rect::from_min_max(pos2(from, y - 2.0), pos2(to, y + 2.0));
    p.rect_filled(bar(r.left() + 1.0, r.right() - 1.0), 2, Color32::from_rgb(0x3A, 0x41, 0x4D));
    p.rect_filled(bar(r.left() + 1.0, x), 2, ACCENT);
    p.circle_filled(pos2(x, y), 12.0, white(0.12 * t));
    p.circle_filled(pos2(x, y), 8.0, Color32::WHITE);
    (v, set)
}

/// A clickable area with the hand cursor.
pub fn hit(ui: &Ui, r: Rect, id: impl std::hash::Hash, on: bool) -> Response {
    let resp = ui.interact(r, ui.id().with(id), if on { Sense::click() } else { Sense::hover() });
    if on { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    BackUp,
    Restore,
    Folder,
}

/// A line icon drawn on a 24 grid, `z` wide.
pub fn glyph(p: &Painter, c: Pos2, z: f32, g: Glyph, col: Color32) {
    let k = z / 24.0;
    let at = |x: f32, y: f32| c + vec2(x - 12.0, y - 12.0) * k;
    let st = Stroke::new(1.6_f32, col);
    let line = |v: &[(f32, f32)]| {
        p.add(Shape::line(v.iter().map(|q| at(q.0, q.1)).collect(), st));
    };
    match g {
        Glyph::BackUp => {
            line(&[(12.0, 15.5), (12.0, 4.0)]);
            line(&[(7.5, 8.5), (12.0, 4.0), (16.5, 8.5)]);
            line(&[(4.0, 15.0), (4.0, 20.0), (20.0, 20.0), (20.0, 15.0)]);
        }
        Glyph::Restore => {
            let arc: Vec<(f32, f32)> = (0..=28)
                .map(|i| (180.0 - 312.0 * i as f32 / 28.0).to_radians())
                .map(|a| (12.0 + 8.0 * a.cos(), 12.0 + 8.0 * a.sin()))
                .collect();
            line(&arc);
            line(&[(3.6, 3.4), (4.6, 8.2), (9.4, 7.4)]);
            line(&[(12.0, 7.8), (12.0, 12.4), (15.2, 14.2)]);
        }
        Glyph::Folder => line(&[(3.0, 19.5), (3.0, 5.0), (9.5, 5.0), (11.8, 8.0), (21.0, 8.0), (21.0, 19.5), (3.0, 19.5), (3.0, 18.0)]),
    }
}

#[derive(Clone, Copy, Hash)]
pub enum Icon {
    Search,
    Add,
    Settings,
    Folder,
    Back,
}

pub fn icon(ui: &Ui, at: Pos2, z: f32, i: Icon) -> bool {
    let r = Rect::from_min_size(at, Vec2::splat(z));
    let resp = hit(ui, r, i, true);
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), FADE);
    ui.painter().rect_filled(r, 8, white(0.12 + 0.07 * t));
    draw_icon(ui.painter(), r.center(), i);
    resp.clicked()
}

/// An icon on glass: only the one under the mouse gets a light circle.
pub fn glass_icon(ui: &Ui, r: Rect, i: Icon) -> bool {
    let resp = hit(ui, r, ("glass", i), true);
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), FADE);
    ui.painter().circle_filled(r.center(), 16.0, white(0.18 * t));
    draw_icon(ui.painter(), r.center(), i);
    resp.clicked()
}

fn draw_icon(p: &Painter, c: Pos2, i: Icon) {
    let o = c - vec2(16.0, 16.0);
    let st = Stroke::new(1.6_f32, Color32::WHITE);
    let line = |v: &[(f32, f32)]| {
        p.add(Shape::line(v.iter().map(|(x, y)| o + vec2(*x, *y)).collect(), st));
    };
    match i {
        Icon::Search => {
            p.circle_stroke(o + vec2(14.5, 14.5), 5.2, st);
            line(&[(18.4, 18.4), (23.0, 23.0)]);
        }
        Icon::Add => {
            line(&[(16.0, 9.5), (16.0, 22.5)]);
            line(&[(9.5, 16.0), (22.5, 16.0)]);
        }
        Icon::Settings => {
            line(&[(9.0, 12.0), (23.0, 12.0)]);
            line(&[(9.0, 20.0), (23.0, 20.0)]);
            line(&[(13.0, 9.0), (13.0, 15.0)]);
            line(&[(19.0, 17.0), (19.0, 23.0)]);
        }
        Icon::Folder => {
            let v = [(9.0, 22.0), (9.0, 10.0), (14.0, 10.0), (16.0, 12.5), (23.0, 12.5), (23.0, 22.0)];
            p.add(Shape::closed_line(v.iter().map(|(x, y)| o + vec2(*x, *y)).collect(), st));
        }
        Icon::Back => line(&[(18.0, 10.0), (12.0, 16.0), (18.0, 22.0)]),
    }
}
