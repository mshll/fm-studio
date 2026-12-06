use super::*;

const ALL: [Glyph; 10] = [
    Glyph::Play,
    Glyph::Stop,
    Glyph::Record,
    Glyph::ToStart,
    Glyph::Loop,
    Glyph::ZoomIn,
    Glyph::ZoomOut,
    Glyph::Fit,
    Glyph::Spectral,
    Glyph::Power,
];

#[test]
fn every_glyph_draws_in_a_size_box() {
    for kind in ALL {
        let g = glyph(kind, Color::WHITE);
        assert!(!g.is_empty(), "{kind:?}");
        assert_eq!(g.view_box, Some([SIZE, SIZE]), "{kind:?}");
    }
}
