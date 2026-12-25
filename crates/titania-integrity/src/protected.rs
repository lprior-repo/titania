use crate::{Change, Violation};

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    change.after.map_or_else(Vec::new, |_| Vec::new())
}
