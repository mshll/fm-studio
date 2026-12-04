#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

impl Span {
    pub fn between(a: u64, b: u64) -> Span {
        Span { start: a.min(b), end: a.max(b) }
    }

    pub fn at(frame: u64) -> Span {
        Span { start: frame, end: frame }
    }

    pub fn len(&self) -> u64 {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}
