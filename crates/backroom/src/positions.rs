//! Positions of ordered rows: where a row goes so a list reads in the order asked for, writing as
//! few rows as possible. Pure functions; the kernel reads the rows and writes the answers.

/// One entry of an order: a stored row (its key and stored position, `None` for a null) or a new
/// row (its index among the new rows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Slot<K> {
    /// A stored row and its position.
    Kept(K, Option<i64>),
    /// A row that doesn't exist yet.
    New(usize),
}

/// The positions to write so `desired` reads in that order, as `(index in desired, position)`,
/// leaving out every stored row whose position stays: the longest run of stored rows already in
/// order keeps its positions, the other rows fit into the gaps around them (appended at the
/// largest stored position plus `step`), and only when a gap is too small, or a position would
/// leave `range`, is the whole order renumbered `step, 2·step, …`. `None` when even that leaves
/// `range`.
pub(crate) fn plan<K>(desired: &[Slot<K>], step: i64, range: (i64, i64)) -> Option<Vec<(usize, i64)>> {
    let step = step.max(1);
    let stored: Vec<Option<i64>> = desired
        .iter()
        .map(|slot| match slot {
            Slot::Kept(_, position) => *position,
            Slot::New(_) => None,
        })
        .collect();
    let anchors = longest_increasing(&stored);
    let mut assigned: Vec<Option<i64>> = stored.clone();
    for &index in &anchors {
        assigned[index] = stored[index];
    }
    let fits = fill_gaps(&stored, &anchors, &mut assigned, step, range);
    let positions: Vec<i64> = if fits {
        assigned
            .into_iter()
            .map(|position| position.unwrap_or_default())
            .collect()
    } else {
        let mut positions = Vec::with_capacity(desired.len());
        for index in 0..desired.len() {
            let position = i64::try_from(index + 1).ok()?.checked_mul(step)?;
            if position < range.0 || position > range.1 {
                return None;
            }
            positions.push(position);
        }
        positions
    };
    Some(
        positions
            .into_iter()
            .enumerate()
            .filter(|(index, position)| stored[*index] != Some(*position) || matches!(desired[*index], Slot::New(_)))
            .collect(),
    )
}

/// The indexes of the longest strictly increasing run of known positions (one of them, the
/// earliest on ties), in order.
fn longest_increasing(positions: &[Option<i64>]) -> Vec<usize> {
    let n = positions.len();
    let mut length = vec![0_usize; n];
    let mut previous = vec![usize::MAX; n];
    let mut best: Option<usize> = None;
    for i in 0..n {
        let Some(here) = positions[i] else { continue };
        length[i] = 1;
        for j in 0..i {
            if let Some(there) = positions[j]
                && there < here
                && length[j] + 1 > length[i]
            {
                length[i] = length[j] + 1;
                previous[i] = j;
            }
        }
        if best.is_none_or(|best| length[i] > length[best]) {
            best = Some(i);
        }
    }
    let mut run = Vec::new();
    let mut at = best;
    while let Some(i) = at {
        run.push(i);
        at = (previous[i] != usize::MAX).then_some(previous[i]);
    }
    run.reverse();
    run
}

/// Gives every row between the anchors a position strictly between its neighbouring anchors;
/// `false` when a run doesn't fit.
fn fill_gaps(
    stored: &[Option<i64>],
    anchors: &[usize],
    assigned: &mut [Option<i64>],
    step: i64,
    range: (i64, i64),
) -> bool {
    let largest = stored.iter().flatten().copied().max();
    let mut start = 0;
    let mut previous: Option<usize> = None;
    for &anchor in anchors.iter().chain(std::iter::once(&stored.len())) {
        if anchor > start {
            let (low, high) = (start, anchor);
            let prev = previous.and_then(|index| stored[index]);
            let next = (anchor < stored.len()).then(|| stored[anchor]).flatten();
            let count = high - low;
            let Some(run) = run_positions(prev, next, count, step, range, largest) else {
                return false;
            };
            for (offset, position) in run.into_iter().enumerate() {
                assigned[low + offset] = Some(position);
            }
        }
        previous = Some(anchor);
        start = anchor + 1;
    }
    true
}

/// `count` positions strictly between `prev` and `next`, in order, inside `range`: counting up
/// from the largest stored position after the last anchor, down from the first anchor before it,
/// evenly spaced between two anchors, and `step, 2·step, …` when there is no anchor at all.
fn run_positions(
    prev: Option<i64>,
    next: Option<i64>,
    count: usize,
    step: i64,
    range: (i64, i64),
    largest: Option<i64>,
) -> Option<Vec<i64>> {
    let inside = |position: i128| -> Option<i64> {
        let position = i64::try_from(position).ok()?;
        (position >= range.0 && position <= range.1).then_some(position)
    };
    let count_i = i128::try_from(count).ok()?;
    let step = i128::from(step);
    match (prev, next) {
        (Some(low), Some(high)) => {
            let (low, high) = (i128::from(low), i128::from(high));
            if high - low <= count_i {
                return None;
            }
            (1..=count_i)
                .map(|j| inside(low + (high - low) * j / (count_i + 1)))
                .collect()
        }
        (prev, None) => {
            let base = match (prev, largest) {
                (Some(prev), Some(largest)) => i128::from(prev.max(largest)),
                (Some(prev), None) => i128::from(prev),
                (None, _) => 0,
            };
            (1..=count_i).map(|j| inside(base + step * j)).collect()
        }
        (None, Some(high)) => {
            let high = i128::from(high);
            (1..=count_i).map(|j| inside(high - step * (count_i + 1 - j))).collect()
        }
    }
}

/// A position strictly between `prev` and `next` (either may be open) and inside `range` (the
/// column's inclusive bounds): `p + step` after the last row, `n - step` before the first,
/// `step` in an empty list, the midpoint `p + (n - p) / 2` when there is room. `None` when there
/// isn't, or when the answer would leave `range`.
pub(crate) fn between(prev: Option<i64>, next: Option<i64>, step: i64, range: (i64, i64)) -> Option<i64> {
    let step = i128::from(step.max(1));
    let answer = match (prev, next) {
        (None, None) => step,
        (Some(prev), None) => i128::from(prev) + step,
        (None, Some(next)) => i128::from(next) - step,
        (Some(prev), Some(next)) => {
            let (prev, next) = (i128::from(prev), i128::from(next));
            if next - prev < 2 {
                return None;
            }
            prev + (next - prev) / 2
        }
    };
    let answer = i64::try_from(answer).ok()?;
    (answer >= range.0 && answer <= range.1).then_some(answer)
}

/// `rows` (in order) with `id` moved right after `after` (`None`: to the top). `None` when `id`
/// or `after` isn't in `rows`, or `id` is `after`.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "a list's reorder finds its target by index; the tests pin this order"
    )
)]
pub(crate) fn moved<K: PartialEq + Clone>(rows: &[K], id: &K, after: Option<&K>) -> Option<Vec<K>> {
    if after == Some(id) || !rows.contains(id) || after.is_some_and(|after| !rows.contains(after)) {
        return None;
    }
    let mut order: Vec<K> = rows.iter().filter(|row| *row != id).cloned().collect();
    let at = match after {
        None => 0,
        Some(after) => order.iter().position(|row| row == after)? + 1,
    };
    order.insert(at, id.clone());
    Some(order)
}

/// Room for one row inserted at `at` into `rows` (an order without it: each row's key, stored
/// position, and whether it may be written), when `between` found none: the smallest window of
/// writable rows around `at` whose neighbours (or the open ends) leave room, respaced evenly with
/// the inserted row inside. The answer is every position that changes, the inserted row's under
/// `None`. `None` when no window fits: a row that may not be written, or `range`, walls it in.
pub(crate) fn spread<K: Clone>(
    rows: &[(K, i64, bool)],
    at: usize,
    step: i64,
    range: (i64, i64),
) -> Option<Vec<(Option<K>, i64)>> {
    let at = at.min(rows.len());
    let step = i128::from(step.max(1));
    let (mut low, mut high) = (at, at);
    let mut right = true;
    loop {
        if let Some(positions) = fit(rows, low, high, step, range) {
            let mut changes = Vec::new();
            // The window in order: rows `low..at`, the inserted row, rows `at..high`.
            let mut window: Vec<Option<usize>> = (low..at).map(Some).collect();
            window.push(None);
            window.extend((at..high).map(Some));
            for (slot, position) in window.into_iter().zip(positions) {
                match slot {
                    None => changes.push((None, position)),
                    Some(row) if rows[row].1 != position => changes.push((Some(rows[row].0.clone()), position)),
                    Some(_) => {}
                }
            }
            return Some(changes);
        }
        let can_right = high < rows.len() && rows[high].2;
        let can_left = low > 0 && rows[low - 1].2;
        match (right && can_right, can_left, can_right) {
            (true, _, _) | (false, false, true) => high += 1,
            (false, true, _) => low -= 1,
            (false, false, false) => return None,
        }
        right = !right;
    }
}

/// Evenly spaced positions for the window `rows[low..high]` plus one inserted row, strictly between
/// its neighbours (or counting from an open end by `step`) and inside `range`.
fn fit<K>(rows: &[(K, i64, bool)], low: usize, high: usize, step: i128, range: (i64, i64)) -> Option<Vec<i64>> {
    let count = i128::try_from(high - low + 1).ok()?;
    let prev = (low > 0).then(|| i128::from(rows[low - 1].1));
    let next = (high < rows.len()).then(|| i128::from(rows[high].1));
    let inside = |position: i128| -> Option<i64> {
        let position = i64::try_from(position).ok()?;
        (position >= range.0 && position <= range.1).then_some(position)
    };
    match (prev, next) {
        (Some(prev), Some(next)) => {
            let room = next - prev;
            if room <= count {
                return None;
            }
            (1..=count).map(|j| inside(prev + room * j / (count + 1))).collect()
        }
        (prev, None) => {
            let base = prev.unwrap_or(0);
            (1..=count).map(|j| inside(base + step * j)).collect()
        }
        (None, Some(next)) => (1..=count).map(|j| inside(next - step * (count + 1 - j))).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: (i64, i64) = (i32::MIN as i64, i32::MAX as i64);

    /// Applies a plan to the stored positions and returns the final positions in desired order.
    fn applied(desired: &[Slot<u32>], plan: &[(usize, i64)]) -> Vec<i64> {
        desired
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                plan.iter()
                    .find(|(at, _)| *at == index)
                    .map(|(_, position)| *position)
                    .or(match slot {
                        Slot::Kept(_, position) => *position,
                        Slot::New(_) => None,
                    })
                    .expect("every row has a position")
            })
            .collect()
    }

    fn kept(rows: &[(u32, Option<i64>)]) -> Vec<Slot<u32>> {
        rows.iter().map(|(key, position)| Slot::Kept(*key, *position)).collect()
    }

    fn strictly_increasing(positions: &[i64]) -> bool {
        positions.windows(2).all(|pair| pair[0] < pair[1])
    }

    fn permutations(n: usize) -> Vec<Vec<usize>> {
        if n == 0 {
            return vec![vec![]];
        }
        let mut all = Vec::new();
        for rest in permutations(n - 1) {
            for at in 0..=rest.len() {
                let mut next = rest.clone();
                next.insert(at, n - 1);
                all.push(next);
            }
        }
        all
    }

    #[test]
    fn every_order_of_up_to_five_rows_reads_in_order_with_new_rows_anywhere() {
        for n in 0..=5 {
            for order in permutations(n) {
                for step in [1, 1024] {
                    let stored: Vec<(u32, Option<i64>)> =
                        (0..n).map(|i| (i as u32, Some((i as i64 + 1) * step))).collect();
                    let mut desired: Vec<Slot<u32>> =
                        order.iter().map(|&i| Slot::Kept(stored[i].0, stored[i].1)).collect();
                    let plain = plan(&desired, step, RANGE).expect("fits");
                    assert!(strictly_increasing(&applied(&desired, &plain)), "{order:?}");
                    for at in 0..=desired.len() {
                        desired.insert(at, Slot::New(0));
                        let with_new = plan(&desired, step, RANGE).expect("fits");
                        assert!(
                            strictly_increasing(&applied(&desired, &with_new)),
                            "{order:?} new at {at}"
                        );
                        assert!(with_new.iter().any(|(index, _)| *index == at), "the new row is written");
                        desired.remove(at);
                    }
                }
            }
        }
    }

    #[test]
    fn the_identity_order_writes_nothing() {
        let desired = kept(&[(1, Some(1)), (2, Some(2)), (3, Some(5))]);
        assert_eq!(plan(&desired, 1, RANGE), Some(vec![]));
    }

    #[test]
    fn deleting_a_middle_row_writes_nothing() {
        let desired = kept(&[(1, Some(1)), (3, Some(3)), (4, Some(4))]);
        assert_eq!(plan(&desired, 1, RANGE), Some(vec![]));
    }

    #[test]
    fn nulls_and_an_append_write_only_those_rows() {
        let mut desired = kept(&[(1, Some(1)), (2, None), (3, Some(3)), (4, None)]);
        desired.push(Slot::New(0));
        let plan = plan(&desired, 1, RANGE).expect("fits");
        let written: Vec<usize> = plan.iter().map(|(index, _)| *index).collect();
        assert_eq!(written, vec![1, 3, 4]);
        assert!(strictly_increasing(&applied(&desired, &plan)));
    }

    #[test]
    fn an_append_takes_the_largest_position_plus_step() {
        let mut desired = kept(&[(1, Some(10)), (2, Some(20))]);
        desired.push(Slot::New(0));
        assert_eq!(plan(&desired, 1, RANGE), Some(vec![(2, 21)]));
        assert_eq!(plan(&desired, 1024, RANGE), Some(vec![(2, 20 + 1024)]));
    }

    #[test]
    fn a_move_into_a_gap_writes_one_row_and_without_one_renumbers() {
        // 4 moves between 1 and 2 (gap 1024..2048).
        let gapped = kept(&[(1, Some(1024)), (4, Some(4096)), (2, Some(2048)), (3, Some(3072))]);
        let one = plan(&gapped, 1024, RANGE).expect("fits");
        assert_eq!(one.len(), 1);
        assert!(strictly_increasing(&applied(&gapped, &one)));
        // Dense: 3 moves between 1 and 2, with no room.
        let dense = kept(&[(1, Some(1)), (3, Some(3)), (2, Some(2))]);
        let renumbered = plan(&dense, 1, RANGE).expect("fits");
        assert!(strictly_increasing(&applied(&dense, &renumbered)));
        // The last row moved to the top fits before the first anchor.
        let top = kept(&[(3, Some(3)), (1, Some(1)), (2, Some(2))]);
        assert_eq!(plan(&top, 1, RANGE), Some(vec![(0, 0)]));
    }

    #[test]
    fn a_plan_never_leaves_the_range_and_renumbers_instead() {
        let range = (i64::from(i16::MIN), i64::from(i16::MAX));
        let mut desired = kept(&[(1, Some(i64::from(i16::MAX)))]);
        desired.push(Slot::New(0));
        let plan = plan(&desired, 1, range).expect("renumbered");
        assert_eq!(plan, vec![(0, 1), (1, 2)]);
        let too_many: Vec<Slot<u32>> = (0..3).map(Slot::New).collect();
        assert_eq!(super::plan(&too_many, i64::from(i16::MAX), range), None);
    }

    #[test]
    fn between_handles_every_end_and_never_overflows() {
        assert_eq!(between(None, None, 1024, RANGE), Some(1024));
        assert_eq!(between(Some(10), None, 1024, RANGE), Some(1034));
        assert_eq!(between(None, Some(10), 1024, RANGE), Some(10 - 1024));
        assert_eq!(between(Some(10), Some(20), 1024, RANGE), Some(15));
        assert_eq!(between(Some(10), Some(11), 1024, RANGE), None);
        assert_eq!(between(Some(i64::from(i32::MAX) - 10), None, 1024, RANGE), None);
        assert_eq!(between(None, Some(i64::from(i32::MIN) + 10), 1024, RANGE), None);
        let wide = (i64::MIN, i64::MAX);
        assert_eq!(between(Some(i64::MAX - 2), Some(i64::MAX), 1, wide), Some(i64::MAX - 1));
        assert_eq!(between(Some(i64::MIN), Some(i64::MAX), 1, wide), Some(-1));
    }

    #[test]
    fn moved_refuses_unknown_and_self() {
        let rows = [1, 2, 3];
        assert_eq!(moved(&rows, &3, None), Some(vec![3, 1, 2]));
        assert_eq!(moved(&rows, &1, Some(&3)), Some(vec![2, 3, 1]));
        assert_eq!(moved(&rows, &4, None), None);
        assert_eq!(moved(&rows, &1, Some(&4)), None);
        assert_eq!(moved(&rows, &2, Some(&2)), None);
    }

    /// The order after `spread`: every row's final position, the inserted row as key `0`.
    fn spread_order(rows: &[(u32, i64, bool)], at: usize, changes: &[(Option<u32>, i64)]) -> Vec<(u32, i64)> {
        let mut order: Vec<(u32, i64)> = rows.iter().map(|(key, position, _)| (*key, *position)).collect();
        order.insert(at, (0, i64::MIN));
        for (key, position) in changes {
            let key = key.unwrap_or(0);
            order
                .iter_mut()
                .find(|(at_key, _)| *at_key == key)
                .expect("a known row")
                .1 = *position;
        }
        order
    }

    #[test]
    fn spread_fits_every_insertion_point_with_fixed_rows_anywhere() {
        for n in 0..=6_u32 {
            for fixed_mask in 0..(1_u32 << n) {
                for dense in [true, false] {
                    let rows: Vec<(u32, i64, bool)> = (0..n)
                        .map(|i| {
                            let position = if dense {
                                i64::from(i) + 1
                            } else {
                                (i64::from(i) + 1) * 1024
                            };
                            (i + 1, position, fixed_mask & (1 << i) == 0)
                        })
                        .collect();
                    for at in 0..=rows.len() {
                        let Some(changes) = spread(&rows, at, 1024, RANGE) else {
                            // Only a window walled in by fixed rows has no room: dense rows on both
                            // sides of `at` that may not be written.
                            assert!(dense, "gapped rows always have room ({n}, {fixed_mask:b}, {at})");
                            continue;
                        };
                        let order = spread_order(&rows, at, &changes);
                        let positions: Vec<i64> = order.iter().map(|(_, position)| *position).collect();
                        assert!(strictly_increasing(&positions), "{positions:?}");
                        for (key, _) in changes
                            .iter()
                            .filter_map(|(key, position)| key.map(|key| (key, position)))
                        {
                            assert!(rows[key as usize - 1].2, "a fixed row was written");
                        }
                        assert!(changes.iter().any(|(key, _)| key.is_none()));
                    }
                }
            }
        }
    }

    #[test]
    fn spread_writes_only_changed_rows_and_respaces_up_to_an_open_end() {
        // Dense rows 1, 2, 3 and an insertion before the last: the window grows to the open end.
        let rows = vec![(1_u32, 1_i64, true), (2, 2, true), (3, 3, true)];
        let changes = spread(&rows, 2, 1024, RANGE).expect("room at the end");
        let order = spread_order(&rows, 2, &changes);
        assert!(strictly_increasing(&order.iter().map(|(_, p)| *p).collect::<Vec<_>>()));
        assert!(!changes.iter().any(|(key, _)| *key == Some(1)), "row 1 keeps its place");
        // Negative positions and an open start.
        let rows = vec![(1_u32, -5_i64, true), (2, -4, true)];
        let changes = spread(&rows, 0, 1024, RANGE).expect("room at the start");
        assert_eq!(changes, vec![(None, -5 - 1024)]);
    }

    #[test]
    fn spread_walled_in_by_fixed_rows_has_no_room() {
        let rows = vec![(1_u32, 1_i64, false), (2, 2, false)];
        assert_eq!(spread(&rows, 1, 1024, RANGE), None);
    }

    #[test]
    fn spread_respects_the_range_at_both_ends() {
        let max = i64::from(i32::MAX);
        // An append past the range respaces back inside it.
        let rows = vec![(1_u32, max - 10, true), (2, max, true)];
        let changes = spread(&rows, 2, 1024, RANGE).expect("respaced inside the range");
        let order = spread_order(&rows, 2, &changes);
        assert!(order.iter().all(|(_, p)| *p <= max && *p >= RANGE.0));
        assert!(strictly_increasing(&order.iter().map(|(_, p)| *p).collect::<Vec<_>>()));
        // At the bottom of the range with a fixed row above: no room.
        let rows = vec![(1_u32, RANGE.0, true), (2, RANGE.0 + 1, false)];
        assert_eq!(spread(&rows, 0, 1024, RANGE), None);
    }
}
