use crate::{Change, Violation};

#[must_use]
pub fn review(changes: &[Change<'_>]) -> Vec<Violation> {
    changes.iter().flat_map(|_| Vec::new()).collect()
}
