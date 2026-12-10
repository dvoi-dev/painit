// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The graph timelapse, `graph:animate` ("Start graph timelapse animation"):
//! the graph empties and its nodes come back a step at a time.
//!
//! Observed behavior: files come back in creation-time order, one per step,
//! whatever their names or modification times. Gaps between creation times do
//! not show, so the clock is the order alone. An unresolved node came in
//! together with the node after its linker, and edges are drawn between nodes
//! already shown.
//!
//! Obsidian's steps are irregular (0.2 to 0.6 s) and repeat run to run, and
//! nothing observed explains them. This port uses one fixed step, [`STEP`],
//! the mean of the observed intervals.

use std::time::Duration;

/// The fixed step between reveals: 0.39 s, the mean interval of the two
/// observed runs (seven intervals in 2.83 s, twelve in 4.63 s).
pub const STEP: Duration = Duration::from_millis(390);

/// Returns the step each node comes back at, and how many steps there are.
///
/// `ctimes[i]` is node `i`'s file creation time, `None` for a node that is
/// not a file (an unresolved link or a tag); `ids` break a tie between equal
/// times, so a run is the same each time. `edges` are `(from, to)`, where
/// `from` is the file whose link makes the edge.
///
/// Files take one step each in creation order. A node that is not a file
/// comes in one step after the first of its linkers to be shown, on that
/// later file's step, or on a step of its own past the last file's when the
/// linker is the last. One no file links to comes in on the last step.
#[must_use]
pub fn schedule(
    ctimes: &[Option<u64>],
    ids: &[&str],
    edges: &[(usize, usize)],
) -> (Vec<usize>, usize) {
    let mut files: Vec<usize> = (0..ctimes.len())
        .filter(|index| ctimes.get(*index).is_some_and(Option::is_some))
        .collect();
    files.sort_by(|&a, &b| {
        ctimes
            .get(a)
            .copied()
            .flatten()
            .cmp(&ctimes.get(b).copied().flatten())
            .then_with(|| ids.get(a).copied().cmp(&ids.get(b).copied()))
    });
    let mut steps = vec![usize::MAX; ctimes.len()];
    for (step, &index) in files.iter().enumerate() {
        if let Some(slot) = steps.get_mut(index) {
            *slot = step;
        }
    }
    let mut total = files.len();
    let mut linked = vec![usize::MAX; ctimes.len()];
    for &(from, to) in edges {
        for (node, other) in [(to, from), (from, to)] {
            let node_is_file = ctimes.get(node).is_some_and(Option::is_some);
            let other_is_file = ctimes.get(other).is_some_and(Option::is_some);
            if !node_is_file && other_is_file {
                let step = steps.get(other).copied().unwrap_or(usize::MAX);
                if let Some(slot) = linked.get_mut(node) {
                    *slot = (*slot).min(step);
                }
            }
        }
    }
    let mut orphans = Vec::new();
    for index in 0..ctimes.len() {
        if ctimes.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let linked_step = linked.get(index).copied().unwrap_or(usize::MAX);
        if linked_step == usize::MAX {
            orphans.push(index);
        } else if let Some(slot) = steps.get_mut(index) {
            *slot = linked_step.saturating_add(1);
            total = total.max(slot.saturating_add(1));
        }
    }
    for index in orphans {
        if let Some(slot) = steps.get_mut(index) {
            *slot = total.saturating_sub(1);
        }
        total = total.max(1);
    }
    (steps, total)
}

/// Returns how many steps are on screen `elapsed` into a run: the first at
/// once, then one more each [`STEP`].
#[must_use]
pub fn shown_at(elapsed: Duration) -> usize {
    let steps = elapsed.as_millis() / STEP.as_millis();
    usize::try_from(steps)
        .unwrap_or(usize::MAX)
        .saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::{STEP, schedule, shown_at};
    use std::time::Duration;

    /// The probe's fixture: eight notes made a second apart in the order
    /// Mango, Apple, Zebra, Kiwi, Banana, Orphan, Cherry, Lemon, and Kiwi's
    /// link to the unresolved Missing.
    #[test]
    fn files_come_back_in_creation_order_and_missing_with_the_note_after_its_linker() {
        let ids = [
            "Apple.md",
            "Banana.md",
            "Cherry.md",
            "Kiwi.md",
            "Lemon.md",
            "Mango.md",
            "Orphan.md",
            "Zebra.md",
            "Missing",
        ];
        let made = [
            "Mango.md",
            "Apple.md",
            "Zebra.md",
            "Kiwi.md",
            "Banana.md",
            "Orphan.md",
            "Cherry.md",
            "Lemon.md",
        ];
        let ctimes: Vec<Option<u64>> = ids
            .iter()
            .map(|id| {
                made.iter()
                    .position(|made| made == id)
                    .map(|position| 1000 + position as u64 * 1100)
            })
            .collect();
        let edges = [(3, 8), (5, 0), (0, 1)];
        let (steps, total) = schedule(&ctimes, &ids, &edges);
        assert_eq!(total, 8);
        let order: Vec<&str> = (0..total)
            .filter_map(|step| {
                steps
                    .iter()
                    .position(|&value| value == step)
                    .and_then(|index| ids.get(index).copied())
            })
            .collect();
        assert_eq!(
            order,
            [
                "Mango.md",
                "Apple.md",
                "Zebra.md",
                "Kiwi.md",
                "Banana.md",
                "Orphan.md",
                "Cherry.md",
                "Lemon.md"
            ]
        );
        // Kiwi is step 3; Missing comes in with Banana, step 4.
        assert_eq!(steps.get(8), Some(&4));
        assert_eq!(steps.get(1), Some(&4));
    }

    #[test]
    fn the_gaps_between_creation_times_do_not_show() {
        let ids = ["a", "b", "c"];
        let (steps, total) = schedule(&[Some(0), Some(500), Some(6_500)], &ids, &[]);
        assert_eq!((steps, total), (vec![0, 1, 2], 3));
    }

    #[test]
    fn equal_times_fall_back_to_the_path() {
        let ids = ["b", "a"];
        let (steps, _) = schedule(&[Some(7), Some(7)], &ids, &[]);
        assert_eq!(steps, vec![1, 0]);
    }

    #[test]
    fn a_node_linked_from_the_last_file_takes_a_step_of_its_own() {
        let ids = ["a", "b", "x"];
        let (steps, total) = schedule(&[Some(1), Some(2), None], &ids, &[(1, 2)]);
        assert_eq!(steps, vec![0, 1, 2]);
        assert_eq!(total, 3);
    }

    #[test]
    fn a_node_linked_from_two_files_follows_the_first_shown() {
        let ids = ["a", "b", "c", "x"];
        let (steps, _) = schedule(&[Some(1), Some(2), Some(3), None], &ids, &[(2, 3), (0, 3)]);
        assert_eq!(steps.get(3), Some(&1));
    }

    #[test]
    fn the_first_step_is_there_at_once_and_one_more_comes_each_step() {
        assert_eq!(shown_at(Duration::ZERO), 1);
        assert_eq!(shown_at(STEP.saturating_sub(Duration::from_millis(1))), 1);
        assert_eq!(shown_at(STEP), 2);
        assert_eq!(shown_at(STEP * 7), 8);
    }
}
