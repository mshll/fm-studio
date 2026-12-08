use crate::dialog::Dialog;
use crate::param_control::{DIALOG, control};
use crate::theme;
use rune::{El, col, text};

const GROUPS: [(&str, &[usize]); 2] = [("Characteristics", &[2, 6, 7, 3, 1, 0, 5, 4]), ("Output Level", &[9, 10])];

pub fn body(d: &Dialog) -> El {
    GROUPS.into_iter().fold(col().gap(20.0), |body, (title, params)| body.child(group(d, title, params)))
}

fn group(d: &Dialog, title: &'static str, params: &[usize]) -> El {
    let head = col().role("group").label(title).gap(12.0).child(text(title).font(theme::LABEL).color(theme::INK));
    params.iter().fold(head, |g, &i| match d.params.get(i) {
        Some(p) => g.child(control(DIALOG, i, p, d.typing == Some(i))),
        None => g,
    })
}

#[cfg(test)]
#[path = "reverb_window_tests.rs"]
mod tests;
