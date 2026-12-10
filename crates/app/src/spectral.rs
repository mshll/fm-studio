use crate::app::{Doc, Shared, State};
use crate::editor::{Selection, Viewport};
use crate::icons::Glyph;
use crate::view::{icon_button, strip, tip, toggle};
use crate::{theme, wave};
use fm_studio_engine::{Band, Columns, MIN_HZ, SPECTRUM_ROWS, Session, Spectrogram, byte_db, hz_of_row, row_of_hz};
use rune::{Drag, El, LineCap, Phase, Pixels, PopupItem, PopupMenu, Shape, Tx, canvas_with, el, row, text};
use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError, Weak};

const CACHE_BYTES: usize = 64 << 20;
const RANGES: [u8; 3] = [60, 90, 120];
const DEFAULT_RANGE: u8 = 90;
const MAX_SIDE: usize = 8192;
const LABELS: [(f64, &str); 8] =
    [(100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10000.0, "10k"), (20000.0, "20k")];
const LABEL_GAP: f32 = 14.0;
const LABEL_HALF_H: f32 = 7.0;
const LABEL_X: f32 = 4.0;
const MIN_BOX_H: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cover {
    doc: u64,
    start: f64,
    frames_per_px: f64,
    width_px: usize,
    height_px: usize,
}

struct Request {
    session: Arc<Session>,
    cover: Cover,
    range: u8,
}

struct Image {
    cover: Cover,
    rgba: Vec<u8>,
}

struct Worker {
    requests: Sender<Request>,
    done: Arc<Mutex<Option<Image>>>,
    sent: RefCell<Option<(Weak<Session>, Cover, u8)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Time,
    Marquee,
    Heal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marquee {
    pub span: Selection,
    pub band: Band,
}

pub struct Spectral {
    pub shown: bool,
    pub wave_h: f32,
    pub tool: Tool,
    pub marquee: Option<Marquee>,
    anchor: Option<(f32, usize)>,
    shared: Arc<Shared>,
    range: u8,
    size: [f32; 2],
    scale: f32,
    pixels: Pixels,
    cover: Option<Cover>,
    worker: Option<Worker>,
}

impl Spectral {
    pub fn new(shared: Arc<Shared>) -> Spectral {
        Spectral {
            shown: false,
            wave_h: 0.0,
            tool: Tool::Time,
            marquee: None,
            anchor: None,
            shared,
            range: DEFAULT_RANGE,
            size: [0.0, 0.0],
            scale: 1.0,
            pixels: Pixels::new(),
            cover: None,
            worker: None,
        }
    }

    pub fn toggle(&mut self) {
        self.shown = !self.shown;
        if !self.shown {
            self.marquee = None;
        }
        if self.shown && self.worker.is_none() {
            self.worker = Some(spawn(self.shared.clone()));
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(worker) = &self.worker else { return false };
        let Some(image) = worker.done.lock().unwrap_or_else(PoisonError::into_inner).take() else { return false };
        // WARNING: set the pixels here, not on the worker, so the image and its cover reach the same frame.
        self.pixels.set(image.cover.width_px as u32, image.cover.height_px as u32, image.rgba);
        self.cover = Some(image.cover);
        true
    }

    fn image_for(&self, doc: u64) -> Option<Cover> {
        self.cover.filter(|c| c.doc == doc)
    }

    fn request(&self, doc: u64, session: &Arc<Session>, v: &Viewport) {
        let Some(worker) = &self.worker else { return };
        let width_px = ((v.width * self.scale).ceil() as usize).min(MAX_SIDE);
        let height_px = ((self.size[1] * self.scale).round() as usize).min(MAX_SIDE);
        if width_px == 0 || height_px == 0 {
            return;
        }
        let cover = Cover { doc, start: v.start, frames_per_px: v.frames_per_point / f64::from(self.scale), width_px, height_px };
        let same = |(was, c, r): &(Weak<Session>, Cover, u8)| was.ptr_eq(&Arc::downgrade(session)) && *c == cover && *r == self.range;
        if worker.sent.borrow().as_ref().is_some_and(same) {
            return;
        }
        worker.sent.replace(Some((Arc::downgrade(session), cover, self.range)));
        if worker.requests.send(Request { session: session.clone(), cover, range: self.range }).is_err() {
            log::error!("The spectral worker stopped");
        }
    }
}

fn spawn(shared: Arc<Shared>) -> Worker {
    let (requests, inbox) = mpsc::channel();
    let done = Arc::new(Mutex::new(None));
    let out = done.clone();
    std::thread::spawn(move || run(&inbox, &out, &shared));
    Worker { requests, done, sent: RefCell::new(None) }
}

fn run(inbox: &Receiver<Request>, out: &Mutex<Option<Image>>, shared: &Shared) {
    let mut spectrogram = Spectrogram::new(CACHE_BYTES);
    while let Ok(mut request) = inbox.recv() {
        while let Ok(next) = inbox.try_recv() {
            request = next;
        }
        let c = request.cover;
        let columns = spectrogram.columns(&request.session, c.start, c.frames_per_px, c.width_px);
        let rgba = compose(&columns, c.height_px, request.range);
        *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(Image { cover: c, rgba });
        shared.wake();
    }
}

fn heat() -> [[u8; 4]; 256] {
    let last = theme::HEAT.len() - 1;
    std::array::from_fn(|i| {
        let t = i as f32 / 255.0 * last as f32;
        let k = (t as usize).min(last - 1);
        let f = t - k as f32;
        let (a, b) = (theme::HEAT[k], theme::HEAT[k + 1]);
        let mix = |j: usize| (f32::from(a[j]) + (f32::from(b[j]) - f32::from(a[j])) * f).round() as u8;
        [mix(0), mix(1), mix(2), 255]
    })
}

fn palette(range: u8) -> [[u8; 4]; 256] {
    let heat = heat();
    let floor = -f32::from(range);
    std::array::from_fn(|b| {
        let t = ((byte_db(b as u8) - floor) / -floor).clamp(0.0, 1.0);
        heat[(t * 255.0).round() as usize]
    })
}

fn y_of_row(row: f64, lane_h: f64) -> f64 {
    lane_h * (1.0 - (row + 0.5) / SPECTRUM_ROWS as f64)
}

fn rows_of_pixel(y: usize, lane_h: usize) -> (usize, usize) {
    let rows = SPECTRUM_ROWS as f64;
    let low = rows * (lane_h - y - 1) as f64 / lane_h as f64;
    let high = rows * (lane_h - y) as f64 / lane_h as f64;
    let (a, b) = ((low - 0.5).ceil().max(0.0) as usize, ((high - 0.5).ceil().max(0.0) as usize).min(SPECTRUM_ROWS));
    if a < b {
        (a, b)
    } else {
        let nearest = (((low + high) / 2.0) as usize).min(SPECTRUM_ROWS - 1);
        (nearest, nearest + 1)
    }
}

pub fn compose(columns: &Columns, height_px: usize, range: u8) -> Vec<u8> {
    let palette = palette(range);
    let width = columns.n;
    let channels = columns.channels.max(1);
    let mut rgba = vec![0; width * height_px * 4];
    for c in 0..columns.channels {
        let top = c * height_px / channels;
        let lane_h = (c + 1) * height_px / channels - top;
        for y in 0..lane_h {
            let (lo, hi) = rows_of_pixel(y, lane_h);
            let line = &mut rgba[(top + y) * width * 4..(top + y + 1) * width * 4];
            for (i, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let base = (c * width + i) * SPECTRUM_ROWS;
                let level = columns.data[base + lo..base + hi].iter().copied().max().unwrap_or(0);
                *px = palette[usize::from(level)];
            }
        }
    }
    rgba
}

pub fn labels(lane_h: f32, rate: u32) -> Vec<(f32, String)> {
    let nyquist = f64::from(rate) / 2.0;
    let mut out: Vec<(f32, String)> = Vec::new();
    for (hz, label) in LABELS.into_iter().filter(|(hz, _)| *hz < nyquist) {
        let y = y_of_row(row_of_hz(hz, rate), f64::from(lane_h)) as f32;
        let clear = out.last().is_none_or(|(prev, _)| prev - y >= LABEL_GAP);
        if clear && y >= LABEL_HALF_H && y + LABEL_HALF_H <= lane_h {
            out.push((y, if out.is_empty() { format!("{label} Hz") } else { label.to_string() }));
        }
    }
    out
}

pub fn hz_at(y: f32, lane_h: f32, rate: u32) -> f64 {
    let row = (1.0 - f64::from(y) / f64::from(lane_h)) * SPECTRUM_ROWS as f64 - 0.5;
    if row <= 0.0 {
        0.0
    } else if row >= (SPECTRUM_ROWS - 1) as f64 {
        f64::INFINITY
    } else {
        hz_of_row(row, rate)
    }
}

pub fn y_of_hz(hz: f64, lane_h: f32, rate: u32) -> f32 {
    if hz <= MIN_HZ {
        lane_h
    } else if hz >= f64::from(rate) / 2.0 {
        0.0
    } else {
        (y_of_row(row_of_hz(hz, rate), f64::from(lane_h)) as f32).clamp(0.0, lane_h)
    }
}

pub fn active(s: &State) -> Option<Marquee> {
    s.spectral.marquee.filter(|m| s.spectral.shown && Some(m.span) == s.selection)
}

fn overlay(
    selection: Option<Selection>,
    marquee: Option<Marquee>,
    v: &Viewport,
    channels: usize,
    rate: u32,
    [w, h]: [f32; 2],
    scale: f32,
) -> Shape {
    let step = 1.0 / scale;
    let lane_h = h / channels as f32;
    let base = match marquee {
        None => wave::band(selection, v, [w, h], step),
        Some(m) => (0..channels).fold(Shape::new(), |s, c| {
            let a = v.x_of(m.span.start as f64).clamp(0.0, w);
            let b = v.x_of(m.span.end as f64).clamp(0.0, w);
            let top = c as f32 * lane_h + y_of_hz(m.band.high_hz, lane_h, rate);
            let bottom = c as f32 * lane_h + y_of_hz(m.band.low_hz, lane_h, rate);
            let (bw, bh) = ((b - a).max(step), (bottom - top).max(step));
            s.rect([a, top, bw, bh], theme::SELECTION)
                .line([a, top], [a + bw, top], step, LineCap::Butt, theme::SELECTION_EDGE)
                .line([a, top + bh], [a + bw, top + bh], step, LineCap::Butt, theme::SELECTION_EDGE)
                .line([a, top], [a, top + bh], step, LineCap::Butt, theme::SELECTION_EDGE)
                .line([a + bw, top], [a + bw, top + bh], step, LineCap::Butt, theme::SELECTION_EDGE)
        }),
    };
    (1..channels).fold(base, |s, c| {
        let y = c as f32 * lane_h;
        s.line([0.0, y], [w, y], step, LineCap::Butt, theme::HAIRLINE)
    })
}

fn mark(s: &mut State, d: &Drag) {
    let Some((anchor_y, lane)) = s.spectral.anchor else { return };
    let channels = s.doc.as_ref().map_or(1, |doc| doc.session().channels.max(1));
    let rate = s.doc.as_ref().map_or(48_000, |doc| doc.rate());
    let lane_h = d.h / channels as f32;
    let y = (d.y - lane as f32 * lane_h).clamp(0.0, lane_h);
    s.drag_to(d.x);
    if (y - anchor_y).abs() < MIN_BOX_H {
        s.selection = None;
        s.spectral.marquee = None;
        return;
    }
    let (high, low) = (hz_at(y.min(anchor_y), lane_h, rate), hz_at(y.max(anchor_y), lane_h, rate));
    s.spectral.marquee = s.selection.map(|span| Marquee { span, band: Band { low_hz: low, high_hz: high } });
}

pub fn on_drag(s: &mut State, d: &mut Drag) {
    let channels = s.doc.as_ref().map_or(1, |doc| doc.session().channels.max(1));
    let lane_h = d.h / channels as f32;
    match d.phase {
        Phase::Down => {
            let lane = ((d.y / lane_h.max(1.0)) as usize).min(channels - 1);
            s.press_at(d.x, 1, false);
            s.spectral.marquee = None;
            s.spectral.anchor = Some((d.y - lane as f32 * lane_h, lane));
        }
        Phase::Move => mark(s, d),
        Phase::Up => {
            mark(s, d);
            s.release_drag();
            s.spectral.anchor = None;
            if s.spectral.tool == Tool::Heal && !d.cancelled() && active(s).is_some() {
                s.auto_heal();
            }
        }
    }
}

pub fn pane(s: &State, doc: &Doc) -> El {
    let sp = &s.spectral;
    let v = &s.viewport;
    let session = doc.session();
    sp.request(doc.id, session, v);
    let mut pane =
        el().key("spectral").w_full().grow(1.0).min_h(0.0).clip_soft(0.0).on_layout_tx(|s: &mut State, rect: [f32; 4], tx: &mut Tx| {
            s.spectral.size = [rect[2], rect[3]];
            s.spectral.scale = tx.scale();
        });
    if let Some(c) = sp.image_for(doc.id) {
        let w = (c.width_px as f64 * c.frames_per_px / v.frames_per_point) as f32;
        pane = pane.child(el().key("spectral-image").w(w).h(sp.size[1]).absolute(v.x_of(c.start), 0.0).pixels(&sp.pixels));
    }
    let (selection, marquee, viewport, channels, rate) = (s.selection, active(s), v.clone(), session.channels.max(1), session.rate);
    pane = pane.child(
        canvas_with(move |size, scale| overlay(selection, marquee, &viewport, channels, rate, size, scale))
            .w_full()
            .h_full()
            .absolute(0.0, 0.0),
    );
    if sp.tool != Tool::Time {
        pane = pane.on_drag(|s: &mut State, d: &mut Drag, _: &mut Tx| on_drag(s, d));
    }
    let lane_h = sp.size[1] / channels as f32;
    for c in 0..channels {
        for (y, label) in labels(lane_h, session.rate) {
            pane = pane.child(
                text(label)
                    .font(theme::SMALL)
                    .color(theme::INK)
                    .text_shadow(0.0, 1.0, 2.0, theme::LABEL_SHADOW)
                    .absolute(LABEL_X, c as f32 * lane_h + y - LABEL_HALF_H),
            );
        }
    }
    pane.child(
        row()
            .key("spectral-corner")
            .gap(theme::SPACE_M)
            .items_center()
            .pin(None, Some(theme::SPACE_S), Some(theme::SPACE_S), None)
            .child(tools(sp.tool))
            .child(range_control(sp.range)),
    )
}

const TOOLS: [(&str, &str, Glyph, &str, Tool); 3] = [
    ("tool-time", "Time Selection", Glyph::TimeSelection, "t", Tool::Time),
    ("tool-marquee", "Marquee Selection", Glyph::Marquee, "e", Tool::Marquee),
    ("tool-heal", "Spot Healing Brush", Glyph::Heal, "b", Tool::Heal),
];

fn tools(current: Tool) -> El {
    strip(TOOLS.map(|(key, label, glyph, shortcut, tool)| {
        let button = icon_button(key, label, glyph, theme::INK, true, move |s, _| s.spectral.tool = tool).role("radio");
        tip(toggle(button, current == tool, true), label, Some(shortcut))
    }))
    .key("spectral-tools")
}

fn range_control(range: u8) -> El {
    let value = format!("Range {range} dB");
    el().key("spectral-range")
        .role("button")
        .label("Range")
        .a11y_value(format!("{range} dB"))
        .h(16.0)
        .px(4.0)
        .gap(4.0)
        .items_center()
        .radius(theme::RADIUS_SM)
        .hover_fill(theme::CONTROL_HOVER)
        .focusable(true)
        .keyboard_focus_only()
        .child(text(value).font(theme::SMALL).color(theme::INK).text_shadow(0.0, 1.0, 2.0, theme::LABEL_SHADOW))
        .child(text("▾").font(theme::SMALL).color(theme::INK).text_shadow(0.0, 1.0, 2.0, theme::LABEL_SHADOW))
        .on_press_tx(move |_: &mut State, tx: &mut Tx| {
            let items = RANGES.map(|db| PopupItem::new(db.to_string(), format!("{db} dB")).checked(db == range));
            tx.popup_menu(PopupMenu::new().items(items), "spectral-range", |s: &mut State, picked, _| {
                if let Some(db) = picked.and_then(|p| p.parse().ok()) {
                    s.spectral.range = db;
                }
            });
        })
}

#[cfg(test)]
#[path = "spectral_tests.rs"]
mod tests;
