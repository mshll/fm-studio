use crate::{Session, Span};
use std::sync::Arc;

pub struct Document {
    session: Arc<Session>,
    past: Vec<(Arc<Session>, Span)>,
    future: Vec<(Arc<Session>, Span)>,
    saved: Arc<Session>,
}

impl Document {
    pub fn new(session: Session) -> Document {
        let session = Arc::new(session);
        Document { saved: session.clone(), session, past: Vec::new(), future: Vec::new() }
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    pub fn commit(&mut self, selection: Span, next: Session) {
        let previous = std::mem::replace(&mut self.session, Arc::new(next));
        self.past.push((previous, selection));
        self.future.clear();
    }

    pub fn undo(&mut self, selection: Span) -> Option<Span> {
        let (session, span) = self.past.pop()?;
        self.future.push((std::mem::replace(&mut self.session, session), selection));
        Some(span)
    }

    pub fn redo(&mut self, selection: Span) -> Option<Span> {
        let (session, span) = self.future.pop()?;
        self.past.push((std::mem::replace(&mut self.session, session), selection));
        Some(span)
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(&self.session, &self.saved)
    }

    pub fn mark_saved(&mut self, saved: &Arc<Session>) {
        self.saved = saved.clone();
    }
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
