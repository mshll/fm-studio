use rune::{Color, LineCap, Shape};

pub const SIZE: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Play,
    Stop,
    Record,
    ToStart,
    Loop,
    ZoomIn,
    ZoomOut,
    Fit,
    Spectral,
    Power,
    Save,
    Delete,
    Chevron,
    TimeSelection,
    Marquee,
    Heal,
}

// Adapted from Howl (MIT, Copyright (c) 2026 Ryan Vogel): apps/howl/src/wave.rs
pub fn glyph(kind: Glyph, color: Color) -> Shape {
    let s = Shape::new();
    let stroke = |s: Shape, d: &str| s.stroke_svg(d, 1.5, LineCap::Round, color);
    let bar = |s: Shape, y: f32, w: f32| s.rounded_rect([2.5, y, w, 2.0], 1.0, color);
    match kind {
        Glyph::Play => s.fill(vec![[4.5, 2.5], [13.5, 8.0], [4.5, 13.5]], color),
        Glyph::Stop => s.rounded_rect([3.5, 3.5, 9.0, 9.0], 1.5, color),
        Glyph::Record => s.rounded_rect([3.0, 3.0, 10.0, 10.0], 5.0, color),
        Glyph::ToStart => s.rounded_rect([3.0, 3.0, 2.0, 10.0], 0.5, color).fill(vec![[13.0, 3.0], [6.0, 8.0], [13.0, 13.0]], color),
        Glyph::Loop => stroke(
            s,
            "M3.5 7 V6 A2.5 2.5 0 0 1 6 3.5 H12 M10 1.5 L12 3.5 L10 5.5 M12.5 9 V10 A2.5 2.5 0 0 1 10 12.5 H4 M6 10.5 L4 12.5 L6 14.5",
        ),
        Glyph::ZoomIn => stroke(s, "M3.5 8 H12.5 M8 3.5 V12.5"),
        Glyph::ZoomOut => stroke(s, "M3.5 8 H12.5"),
        Glyph::Fit => stroke(s, "M2.5 3.5 V12.5 M13.5 3.5 V12.5 M5.5 8 H10.5 M7 6.5 L5.5 8 L7 9.5 M9 6.5 L10.5 8 L9 9.5"),
        Glyph::Spectral => bar(bar(bar(bar(s, 2.5, 4.0), 5.5, 6.5), 8.5, 9.0), 11.5, 11.0),
        Glyph::Power => stroke(s, "M8 2 V7.5 M4.8 4.2 A5 5 0 1 0 11.2 4.2"),
        Glyph::Save => stroke(s, "M8 2.5 V9.5 M5 6.5 L8 9.5 L11 6.5 M3 11 V13.5 H13 V11"),
        Glyph::Delete => stroke(s, "M3 4.5 H13 M6.5 4.5 V2.5 H9.5 V4.5 M4.5 4.5 L5.2 13.5 H10.8 L11.5 4.5 M7 7 V11 M9 7 V11"),
        Glyph::Chevron => stroke(s, "M4.5 6.5 L8 10 L11.5 6.5"),
        Glyph::TimeSelection => stroke(s, "M5.5 2.5 H10.5 M8 2.5 V13.5 M5.5 13.5 H10.5"),
        Glyph::Marquee => {
            stroke(s, "M2.5 5 V2.5 H5 M7 2.5 H9 M11 2.5 H13.5 V5 M13.5 7 V9 M13.5 11 V13.5 H11 M9 13.5 H7 M5 13.5 H2.5 V11 M2.5 9 V7")
        }
        Glyph::Heal => stroke(s, "M2.9 10 L10 2.9 A2.2 2.2 0 0 1 13.1 6 L6 13.1 A2.2 2.2 0 0 1 2.9 10 Z M6.6 8 L8 6.6 L9.4 8 L8 9.4 Z"),
    }
    .view_box(SIZE, SIZE)
}

#[cfg(test)]
#[path = "icons_tests.rs"]
mod tests;
