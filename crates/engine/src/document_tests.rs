use super::*;

fn session(rate: u32) -> Session {
    Session { tracks: Vec::new(), master: 1.0, ..Session::empty(rate, 1) }
}

#[test]
fn a_new_document_is_clean_with_no_history() {
    let doc = Document::new(session(1));

    assert!(!doc.is_dirty());
    assert!(!doc.can_undo());
    assert!(!doc.can_redo());
}

#[test]
fn undo_and_redo_swap_snapshots_and_return_the_stored_selections() {
    let mut doc = Document::new(session(1));
    doc.commit(Span::between(1, 2), session(2));
    doc.commit(Span::between(3, 4), session(3));

    assert_eq!(doc.undo(Span::at(9)), Some(Span::between(3, 4)));
    assert_eq!(doc.session().rate, 2);
    assert_eq!(doc.undo(Span::at(8)), Some(Span::between(1, 2)));
    assert_eq!(doc.session().rate, 1);
    assert_eq!(doc.undo(Span::at(7)), None);
    assert_eq!(doc.redo(Span::at(6)), Some(Span::at(8)));
    assert_eq!(doc.session().rate, 2);
    assert_eq!(doc.redo(Span::at(5)), Some(Span::at(9)));
    assert_eq!(doc.session().rate, 3);
    assert_eq!(doc.redo(Span::at(4)), None);
}

#[test]
fn a_new_commit_clears_redo() {
    let mut doc = Document::new(session(1));
    doc.commit(Span::at(0), session(2));
    doc.undo(Span::at(0));
    assert!(doc.can_redo());

    doc.commit(Span::at(0), session(3));

    assert!(!doc.can_redo());
    assert_eq!(doc.redo(Span::at(0)), None);
    assert_eq!(doc.session().rate, 3);
}

#[test]
fn dirty_follows_the_saved_snapshot_through_undo_and_redo() {
    let mut doc = Document::new(session(1));
    doc.commit(Span::at(0), session(2));
    assert!(doc.is_dirty());
    doc.undo(Span::at(0));
    assert!(!doc.is_dirty());

    doc.redo(Span::at(0));
    let snapshot = doc.session().clone();
    doc.mark_saved(&snapshot);
    assert!(!doc.is_dirty());
    doc.commit(Span::at(0), session(3));
    assert!(doc.is_dirty());
    doc.undo(Span::at(0));
    assert!(!doc.is_dirty());
    doc.undo(Span::at(0));
    assert!(doc.is_dirty());
    doc.redo(Span::at(0));
    assert!(!doc.is_dirty());
}

#[test]
fn an_unsaved_document_stays_dirty_until_marked_saved() {
    let mut doc = Document::unsaved(session(1));
    assert!(doc.is_dirty());
    assert!(!doc.can_undo());

    doc.commit(Span::at(0), session(2));
    doc.undo(Span::at(0));
    assert!(doc.is_dirty());

    let snapshot = doc.session().clone();
    doc.mark_saved(&snapshot);
    assert!(!doc.is_dirty());
}

#[test]
fn amending_keeps_the_history_and_a_clean_document_clean() {
    let mut doc = Document::new(session(1));
    doc.commit(Span::at(0), session(2));
    let snapshot = doc.session().clone();
    doc.mark_saved(&snapshot);

    doc.amend(session(3));

    assert_eq!(doc.session().rate, 3);
    assert!(!doc.is_dirty());
    assert!(doc.can_undo());
    assert_eq!(doc.undo(Span::at(0)).map(|_| doc.session().rate), Some(1));
}

#[test]
fn amending_a_dirty_document_leaves_it_dirty() {
    let mut doc = Document::new(session(1));
    doc.commit(Span::at(0), session(2));

    doc.amend(session(3));

    assert!(doc.is_dirty());
    assert!(doc.can_undo());
}
