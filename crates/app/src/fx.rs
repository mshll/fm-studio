use fm_studio_engine::{Band, Clip, Clipboard, NoisePrint, Session, Span, spectral_delete, spectral_extract, spectral_restrict};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

pub const PREVIEW_SECONDS: u64 = 10;

pub enum Outcome {
    Edit(Session, Span),
    Copy(Clipboard),
    Cut(Session, Span, Clipboard),
    Print(NoisePrint),
    Preview(Session),
}

pub type Work = Box<dyn FnOnce(&Session, Span) -> io::Result<Outcome> + Send>;

pub struct Done {
    pub generation: u64,
    pub doc: u64,
    pub base: Arc<Session>,
    pub span: Span,
    pub result: Result<Outcome, String>,
}

pub struct Job {
    pub generation: u64,
    pub doc: u64,
    pub base: Arc<Session>,
    pub span: Span,
    pub name: String,
    pub work: Work,
}

impl Job {
    pub fn run(self) -> Done {
        let Job { generation, doc, base, span, name, work } = self;
        let result = match catch_unwind(AssertUnwindSafe(|| work(&base, span))) {
            Ok(Ok(outcome)) => Ok(outcome),
            Ok(Err(e)) => Err(format!("{name} failed: {e}")),
            Err(_) => Err(format!("{name} failed")),
        };
        Done { generation, doc, base, span, result }
    }
}

#[derive(Default)]
pub struct Fx {
    pub running: Option<String>,
    pub previewing: bool,
    pub rendering_preview: bool,
    pub generation: u64,
}

impl Fx {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn next(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }
}

pub fn edit(f: impl FnOnce(&Session, Span) -> io::Result<(Session, Span)> + Send + 'static) -> Work {
    Box::new(move |session, span| f(session, span).map(|(next, span)| Outcome::Edit(next, span)))
}

pub fn copy_band(band: Band) -> Work {
    Box::new(move |session, span| Ok(Outcome::Copy(spectral_extract(session, span, band)?.copy(span))))
}

pub fn cut_band(band: Band) -> Work {
    Box::new(move |session, span| {
        let clipboard = spectral_extract(session, span, band)?.copy(span);
        let (next, span) = spectral_delete(session, span, band)?;
        Ok(Outcome::Cut(next, span, clipboard))
    })
}

pub fn within(work: Work, band: Band) -> Work {
    Box::new(move |session, span| match work(session, span)? {
        Outcome::Edit(next, span) => spectral_restrict(session, &next, span, band).map(|(next, span)| Outcome::Edit(next, span)),
        Outcome::Preview(heard) => preview_within(session, span, &heard, band).map(Outcome::Preview),
        print => Ok(print),
    })
}

fn preview_within(session: &Session, span: Span, heard: &Session, band: Band) -> io::Result<Session> {
    let Some(clip) = heard.tracks.first().and_then(|t| t.clips.first()) else { return Ok(heard.clone()) };
    let heard_span = Span::between(span.start, span.start + heard.frames());
    let mut placed = session.clone();
    for track in 0..placed.tracks.len() {
        placed.place(track, Clip { at: span.start, ..clip.clone() });
    }
    let (mut excerpt, _) = spectral_restrict(session, &placed, heard_span, band)?;
    excerpt.delete(Span::between(heard_span.end, excerpt.frames()));
    excerpt.delete(Span::between(0, heard_span.start));
    Ok(excerpt)
}
