use crate::{Session, Span};
use std::sync::Arc;

pub struct Document {
    session: Arc<Session>,
    past: Vec<(Arc<Session>, Span)>,
    future: Vec<(Arc<Session>, Span)>,
    saved: Option<Arc<Session>>,
}

impl Document {
    pub fn new(session: Session) -> Document {
        let session = Arc::new(session);
        Document { saved: Some(session.clone()), session, past: Vec::new(), future: Vec::new() }
    }

    pub fn unsaved(session: Session) -> Document {
        Document { saved: None, session: Arc::new(session), past: Vec::new(), future: Vec::new() }
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    pub fn commit(&mut self, selection: Span, next: Session) {
        let previous = std::mem::replace(&mut self.session, Arc::new(next));
        self.past.push((previous, selection));
        self.future.clear();
    }

    pub fn amend(&mut self, next: Session) {
        let clean = !self.is_dirty();
        self.session = Arc::new(next);
        if clean {
            self.saved = Some(self.session.clone());
        }
    }

    pub fn replace(&mut self, next: Session) {
        self.session = Arc::new(next);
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
        self.saved.as_ref().is_none_or(|saved| !Arc::ptr_eq(&self.session, saved))
    }

    pub fn mark_saved(&mut self, saved: &Arc<Session>) {
        self.saved = Some(saved.clone());
    }
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
