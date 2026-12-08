use fm_studio_engine::{Height, Session};

pub const TRACK_H: f32 = 76.0;
pub const BUS_H: f32 = 56.0;
pub const MASTER_H: f32 = 48.0;
pub const MIN_H: f32 = 30.0;
pub const MAX_H: f32 = 480.0;
pub const DETAIL_H: f32 = 48.0;
pub const ZOOM_STEP: f32 = 1.25;
pub const HAIRLINE: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Track(usize),
    Bus(usize),
    Master,
}

impl Row {
    pub fn default_h(self) -> f32 {
        match self {
            Row::Track(_) => TRACK_H,
            Row::Bus(_) => BUS_H,
            Row::Master => MASTER_H,
        }
    }

    pub fn height(self, session: &Session) -> Option<Height> {
        match self {
            Row::Track(t) => session.tracks.get(t).map(|x| x.height),
            Row::Bus(b) => session.buses.get(b).map(|x| x.height),
            Row::Master => Some(session.master_height),
        }
    }

    pub fn height_mut(self, session: &mut Session) -> Option<&mut Height> {
        match self {
            Row::Track(t) => session.tracks.get_mut(t).map(|x| &mut x.height),
            Row::Bus(b) => session.buses.get_mut(b).map(|x| &mut x.height),
            Row::Master => Some(&mut session.master_height),
        }
    }
}

pub fn expanded(height: Height, default: f32) -> f32 {
    height.px.unwrap_or(default).clamp(MIN_H, MAX_H)
}

pub fn resolve(height: Height, default: f32) -> f32 {
    if height.collapsed { MIN_H } else { expanded(height, default) }
}

pub fn is_strip(lane_h: f32) -> bool {
    lane_h < DETAIL_H
}

pub fn track_heights(session: &Session) -> Vec<f32> {
    session.tracks.iter().map(|t| resolve(t.height, TRACK_H)).collect()
}

fn stacked(session: &mut Session) -> impl Iterator<Item = (&mut Height, f32)> {
    let tracks = session.tracks.iter_mut().map(|t| (&mut t.height, TRACK_H));
    tracks.chain(session.buses.iter_mut().map(|b| (&mut b.height, BUS_H)))
}

pub fn zoom(session: &mut Session, factor: f32) {
    for (h, default) in stacked(session).filter(|(h, _)| !h.collapsed) {
        h.px = Some((expanded(*h, default) * factor).round().clamp(MIN_H, MAX_H));
    }
}

pub fn fit(session: &mut Session, available: f32) {
    let rows = session.tracks.len() + session.buses.len();
    let collapsed = stacked(session).filter(|(h, _)| h.collapsed).count();
    let open = rows - collapsed;
    if open == 0 {
        return;
    }
    let free = available - rows as f32 * HAIRLINE - collapsed as f32 * MIN_H;
    let px = (free / open as f32).floor().clamp(MIN_H, MAX_H);
    for (h, _) in stacked(session).filter(|(h, _)| !h.collapsed) {
        h.px = Some(px);
    }
}

pub fn same(a: &Session, b: &Session) -> bool {
    a.master_height == b.master_height
        && a.tracks.iter().map(|t| t.height).eq(b.tracks.iter().map(|t| t.height))
        && a.buses.iter().map(|x| x.height).eq(b.buses.iter().map(|x| x.height))
}

pub fn carry(from: &Session, onto: &mut Session) {
    for (to, t) in onto.tracks.iter_mut().zip(&from.tracks) {
        to.height = t.height;
    }
    for (to, b) in onto.buses.iter_mut().zip(&from.buses) {
        to.height = b.height;
    }
    onto.master_height = from.master_height;
}
