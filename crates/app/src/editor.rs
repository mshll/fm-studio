pub const MIN_FRAMES_PER_POINT: f64 = 1.0 / 32.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Selection {
    pub start: u64,
    pub end: u64,
}

impl Selection {
    pub fn between(a: u64, b: u64) -> Selection {
        Selection { start: a.min(b), end: a.max(b) }
    }

    pub fn len(&self) -> u64 {
        self.end - self.start
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Viewport {
    pub start: f64,
    pub frames_per_point: f64,
    pub width: f32,
}

impl Viewport {
    pub fn new() -> Viewport {
        Viewport { start: 0.0, frames_per_point: 1.0, width: 1.0 }
    }

    pub fn fit(&mut self, frames: u64) {
        self.start = 0.0;
        self.frames_per_point = (frames as f64 / f64::from(self.width.max(1.0))).max(MIN_FRAMES_PER_POINT);
    }

    pub fn frame_at(&self, x: f32) -> f64 {
        self.start + f64::from(x) * self.frames_per_point
    }

    pub fn x_of(&self, frame: f64) -> f32 {
        ((frame - self.start) / self.frames_per_point) as f32
    }

    pub fn visible(&self) -> f64 {
        f64::from(self.width) * self.frames_per_point
    }

    pub fn zoom_at(&mut self, x: f32, factor: f64, frames: u64) {
        let anchor = self.frame_at(x);
        let max = (frames as f64 / f64::from(self.width.max(1.0))).max(MIN_FRAMES_PER_POINT);
        self.frames_per_point = (self.frames_per_point * factor).clamp(MIN_FRAMES_PER_POINT, max);
        self.start = anchor - f64::from(x) * self.frames_per_point;
        self.clamp(frames);
    }

    pub fn scroll_by(&mut self, points: f32, frames: u64) {
        self.start += f64::from(points) * self.frames_per_point;
        self.clamp(frames);
    }

    pub fn reveal(&mut self, frame: u64, frames: u64) {
        let f = frame as f64;
        if f < self.start || f > self.start + self.visible() {
            self.start = f - self.visible() * 0.1;
            self.clamp(frames);
        }
    }

    fn clamp(&mut self, frames: u64) {
        let last = (frames as f64 - self.visible()).max(0.0);
        self.start = self.start.clamp(0.0, last);
    }
}

pub fn timecode(frame: u64, rate: u32) -> String {
    let ms = frame * 1000 / u64::from(rate.max(1));
    let (h, m, s, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    if h > 0 { format!("{h}:{m:02}:{s:02}.{ms:03}") } else { format!("{m}:{s:02}.{ms:03}") }
}

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;
