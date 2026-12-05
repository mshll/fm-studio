use crate::app::State;
use crate::{multi, theme};
use rune::{El, Tx, el, row};
use std::path::PathBuf;

pub fn body(_s: &State) -> El {
    el().key("multitrack")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme::LANE)
        .on_layout(|s: &mut State, rect: [f32; 4]| s.multi.viewport.width = rect[2])
        .on_drop_files(|s: &mut State, paths: &[PathBuf], _: &mut Tx| multi::add_files(s, paths.to_vec()))
}

pub fn toolbar(_s: &State) -> El {
    row().gap(4.0).items_center()
}
