use super::Note;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// Two groups of simultaneous strikes admit another correspondence at the
/// same total pitch distance (#121).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct AmbiguousNoteMatch {
    pub track: usize,
    pub channel: u8,
    pub before_tick: u32,
    pub after_tick: u32,
}

pub(crate) struct NoteMatching {
    /// The after index for each before note.
    pub partners: Vec<Option<usize>>,
    pub taken: Vec<bool>,
}

impl NoteMatching {
    pub fn ambiguous(&self, before: &[Note], after: &[Note]) -> Vec<AmbiguousNoteMatch> {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (note, partner) in before.iter().zip(&self.partners) {
            let Some(other) = partner.map(|index| &after[index]) else {
                continue;
            };
            groups
                .entry(AmbiguousNoteMatch {
                    track: note.track,
                    channel: note.channel,
                    before_tick: note.start,
                    after_tick: other.start,
                })
                .or_default()
                .push((note.pitch, other.pitch));
        }
        let unmatched_before = unmatched_pitches(
            before
                .iter()
                .zip(&self.partners)
                .filter_map(|(note, partner)| partner.is_none().then_some(note)),
        );
        let unmatched_after = unmatched_pitches(
            after
                .iter()
                .zip(&self.taken)
                .filter_map(|(note, taken)| (!taken).then_some(note)),
        );
        groups
            .into_iter()
            .filter_map(|(site, pitches)| {
                let before = unmatched_before.get(&(site.track, site.channel, site.before_tick));
                let after = unmatched_after.get(&(site.track, site.channel, site.after_tick));
                tied_pitch_assignment(
                    &pitches,
                    before.map_or(&[], Vec::as_slice),
                    after.map_or(&[], Vec::as_slice),
                )
                .then_some(site)
            })
            .collect()
    }
}

type PitchSite = (usize, u8, u32);

fn unmatched_pitches<'a>(notes: impl Iterator<Item = &'a Note>) -> BTreeMap<PitchSite, Vec<u8>> {
    let mut unmatched = BTreeMap::<_, Vec<_>>::new();
    for note in notes {
        unmatched
            .entry((note.track, note.channel, note.start))
            .or_default()
            .push(note.pitch);
    }
    unmatched
}

fn tied_pitch_assignment(
    pitches: &[(u8, u8)],
    unmatched_before: &[u8],
    unmatched_after: &[u8],
) -> bool {
    if pitches.iter().all(|&(a, b)| a == b) {
        return false;
    }
    if unmatched_before.is_empty() && unmatched_after.is_empty() {
        // With the same notes paired, minimum assignments on a line tie if
        // two pairs of distinct pitches can exchange partners at equal cost.
        let distinct: BTreeSet<_> = pitches.iter().copied().collect();
        return distinct.iter().enumerate().any(|(index, &(a, b))| {
            distinct.iter().skip(index + 1).any(|&(c, d)| {
                a != c
                    && b != d
                    && pitch_distance(a, b) + pitch_distance(c, d)
                        == pitch_distance(a, d) + pitch_distance(c, b)
            })
        });
    }

    let before: Vec<_> = pitches
        .iter()
        .map(|pair| pair.0)
        .chain(unmatched_before.iter().copied())
        .collect();
    let after: Vec<_> = pitches
        .iter()
        .map(|pair| pair.1)
        .chain(unmatched_after.iter().copied())
        .collect();
    // A single pitch on each side leaves just one pitch correspondence.
    if before.iter().all(|pitch| pitch == &before[0])
        && after.iter().all(|pitch| pitch == &after[0])
    {
        return false;
    }
    let distance: i128 = pitches.iter().map(|&(a, b)| pitch_distance(a, b)).sum();
    let mut pairs = BTreeMap::<_, i128>::new();
    for &pair in pitches {
        *pairs.entry(pair).or_default() += 1;
    }
    // Any alternative pitch assignment uses fewer copies of some chosen pitch
    // pair. Compare pitch distance first, then minimise the uses of that pair.
    pairs.into_iter().any(|(pair, uses)| {
        let mut graph = Assignment::new(before.len(), after.len());
        for (i, &a) in before.iter().enumerate() {
            for (j, &b) in after.iter().enumerate() {
                graph.candidate(
                    i,
                    j,
                    [pitch_distance(a, b), i128::from((a, b) == pair), 0, 0, 0, 0],
                );
            }
        }
        let solution = graph.solution();
        solution.pairs.len() == pitches.len()
            && solution.cost[0] == distance
            && solution.cost[1] < uses
    })
}

fn pitch_distance(a: u8, b: u8) -> i128 {
    i128::from(a.abs_diff(b))
}

/// Maximum-cardinality matching within the stated Tick bound, ranked by
/// total Tick distance, pitch distance, differing release messages, differing
/// editable attributes and order (#121).
/// An absent bound pairs the same Tick and pitch, including within a stack.
pub(crate) fn match_notes(before: &[Note], after: &[Note], tolerance: Option<u32>) -> NoteMatching {
    let mut groups = BTreeMap::<_, (Vec<_>, Vec<_>)>::new();
    for (index, note) in before.iter().enumerate() {
        groups
            .entry((
                note.track,
                note.channel,
                tolerance.is_none().then_some(note.pitch),
            ))
            .or_default()
            .0
            .push((index, note));
    }
    for (index, note) in after.iter().enumerate() {
        groups
            .entry((
                note.track,
                note.channel,
                tolerance.is_none().then_some(note.pitch),
            ))
            .or_default()
            .1
            .push((index, note));
    }

    let mut partners = vec![None; before.len()];
    let mut taken = vec![false; after.len()];
    for (mut before, mut after) in groups.into_values() {
        // Distinct pitches struck at a Tick commute. Occurrence still gives the
        // written order within one pitch.
        let order = |&(_, note): &IndexedNote<'_>| (note.start, note.pitch, note.occurrence);
        before.sort_unstable_by_key(order);
        after.sort_unstable_by_key(order);
        pair_windows(&before, &after, tolerance.unwrap_or(0), |source, target| {
            partners[source] = Some(target);
            taken[target] = true;
        });
    }
    NoteMatching { partners, taken }
}

type IndexedNote<'a> = (usize, &'a Note);

/// A gap wider than the bound separates independent assignments.
fn pair_windows(
    mut before: &[IndexedNote<'_>],
    mut after: &[IndexedNote<'_>],
    bound: u32,
    mut pair: impl FnMut(usize, usize),
) {
    while let (Some(&(_, first)), Some(&(_, second))) = (before.first(), after.first()) {
        let mut until = first.start.min(second.start);
        let (mut left, mut right) = (0, 0);
        loop {
            let limit = until.saturating_add(bound);
            let previous = (left, right);
            left += before[left..].partition_point(|&(_, note)| note.start <= limit);
            right += after[right..].partition_point(|&(_, note)| note.start <= limit);
            if (left, right) == previous {
                break;
            }
            until = until
                .max(left.checked_sub(1).map_or(0, |i| before[i].1.start))
                .max(right.checked_sub(1).map_or(0, |i| after[i].1.start));
        }

        let (window_before, rest_before) = before.split_at(left);
        let (window_after, rest_after) = after.split_at(right);
        if !window_before.is_empty() && !window_after.is_empty() {
            pair_window(window_before, window_after, bound, &mut pair);
        }
        (before, after) = (rest_before, rest_after);
    }
}

fn pair_window(
    mut before: &[IndexedNote<'_>],
    mut after: &[IndexedNote<'_>],
    bound: u32,
    pair: &mut impl FnMut(usize, usize),
) {
    if before.len() != after.len() && pair_exact_subset(before, after, pair) {
        return;
    }
    let start = |&(_, note): &IndexedNote<'_>| note.start;
    // When every note can match at zero Tick distance, no optimal pair
    // crosses Ticks. A dense unchanged passage need never build a graph.
    if before.iter().map(start).eq(after.iter().map(start)) {
        while let Some(&(_, first)) = before.first() {
            let left = before.partition_point(|&(_, note)| note.start == first.start);
            let right = after.partition_point(|&(_, note)| note.start == first.start);
            let pitch = |&(_, note): &IndexedNote<'_>| note.pitch;
            if before[..left]
                .iter()
                .map(pitch)
                .eq(after[..right].iter().map(pitch))
            {
                // The same argument applies to pitches once the Tick is fixed.
                let mut offset = 0;
                while offset < left {
                    let pitch = before[offset].1.pitch;
                    let end = offset
                        + before[offset..left].partition_point(|&(_, note)| note.pitch == pitch);
                    assign(&before[offset..end], &after[offset..end], 0, pair);
                    offset = end;
                }
            } else {
                assign(&before[..left], &after[..right], 0, pair);
            }
            before = &before[left..];
            after = &after[right..];
        }
    } else {
        assign(before, after, bound, pair);
    }
}

/// With unique addresses and a full subset, the least Tick and pitch
/// distances are both zero and only one matching achieves them (#135).
fn pair_exact_subset(
    before: &[IndexedNote<'_>],
    after: &[IndexedNote<'_>],
    pair: &mut impl FnMut(usize, usize),
) -> bool {
    let address = |note: &Note| (note.start, note.pitch);
    let unique = |notes: &[IndexedNote<'_>]| {
        notes
            .windows(2)
            .all(|window| address(window[0].1) != address(window[1].1))
    };
    if !unique(before) || !unique(after) {
        return false;
    }

    let swapped = before.len() > after.len();
    let (smaller, larger) = if swapped {
        (after, before)
    } else {
        (before, after)
    };
    let mut available = larger.iter().copied();
    let mut pairs = Vec::with_capacity(smaller.len());
    for &(from, note) in smaller {
        let wanted = address(note);
        let Some((to, found)) = available.find(|&(_, next)| address(next) >= wanted) else {
            return false;
        };
        if address(found) != wanted {
            return false;
        }
        pairs.push(if swapped { (to, from) } else { (from, to) });
    }
    for (from, to) in pairs {
        pair(from, to);
    }
    true
}

fn assign(
    before: &[IndexedNote<'_>],
    after: &[IndexedNote<'_>],
    bound: u32,
    pair: &mut impl FnMut(usize, usize),
) {
    if let ([(before_index, before)], [(after_index, after)]) = (before, after) {
        if before.start.abs_diff(after.start) <= bound {
            pair(*before_index, *after_index);
        }
        return;
    }
    let address = |&(_, note): &IndexedNote<'_>| (note.start, note.pitch);
    let first = address(&before[0]);
    if [before.last(), after.first(), after.last()]
        .into_iter()
        .all(|note| note.map(address) == Some(first))
    {
        return pair_stack(before, after, pair);
    }
    let key = |&(_, note): &IndexedNote<'_>| {
        (
            note.start,
            note.pitch,
            note.occurrence,
            note.duration,
            note.velocity,
            note.release_velocity,
        )
    };
    // The graph is built in the same direction for both calls, so residual
    // path ties cannot pick a different correspondence when the Takes swap.
    let swapped = before.iter().map(key).gt(after.iter().map(key));
    let (left, right) = if swapped {
        (after, before)
    } else {
        (before, after)
    };
    let mut candidates = Vec::new();
    for (i, &(_, note)) in left.iter().enumerate() {
        let low = note.start.saturating_sub(bound);
        let high = note.start.saturating_add(bound);
        let from = right.partition_point(|&(_, other)| other.start < low);
        let until = right.partition_point(|&(_, other)| other.start <= high);
        for (j, &(_, other)) in right.iter().enumerate().take(until).skip(from) {
            let [release, editable] = attribute_differences(note, other);
            candidates.push(Candidate {
                left: i,
                right: j,
                cost: [
                    i128::from(note.start.abs_diff(other.start)),
                    pitch_distance(note.pitch, other.pitch),
                    release as i128,
                    editable as i128,
                    i.abs_diff(j) as i128,
                    i as i128 + j as i128,
                ],
            });
        }
    }
    let mut pair_in_direction = |a, b| {
        if swapped {
            pair(b, a);
        } else {
            pair(a, b);
        }
    };

    for (i, j) in ordered_assignment(left, right, candidates) {
        pair_in_direction(left[i].0, right[j].0);
    }
}

fn ordered_assignment(
    left: &[IndexedNote<'_>],
    right: &[IndexedNote<'_>],
    mut candidates: Vec<Candidate>,
) -> Vec<Pair> {
    let address = |&(_, note): &IndexedNote<'_>| (note.start, note.pitch);
    let len = (left.len(), right.len());
    let solve = |candidates: &[Candidate], excluded: &BTreeSet<Pair>, testing_site| {
        let mut graph = Assignment::new(len.0, len.1);
        for candidate in candidates {
            if !excluded.contains(&(candidate.left, candidate.right)) {
                let mut cost = candidate.cost;
                if let Some(site) = testing_site {
                    let a = address(&left[candidate.left]);
                    let b = address(&right[candidate.right]);
                    // Among optimal distances, prefer as few exact pairs at
                    // this site as possible.
                    cost[2..].fill(0);
                    cost[2] = i128::from(a == site && b == site);
                }
                graph.candidate(candidate.left, candidate.right, cost);
            }
        }
        graph.solution()
    };
    let crossing = |pairs: &[Pair]| {
        let mut previous = BTreeMap::new();
        for &(i, j) in pairs {
            let site = address(&left[i]);
            if site == address(&right[j]) {
                if let Some((last_i, last_j)) = previous.insert(site, (i, j)) {
                    if last_j > j {
                        return Some([(last_i, last_j), (i, j)]);
                    }
                }
            }
        }
        None
    };

    let none_excluded = BTreeSet::new();
    let initial = solve(&candidates, &none_excluded, None);
    if crossing(&initial.pairs).is_none() {
        return initial.pairs;
    }

    // Edges that individually exceed either distance total do not occur in
    // any solution with those totals. An equal-count stack left without
    // external candidates can then be fixed in occurrence order.
    let mut external = BTreeSet::new();
    candidates.retain(|candidate| {
        if candidate.cost[0] > initial.cost[0] || candidate.cost[1] > initial.cost[1] {
            return false;
        }
        let a = address(&left[candidate.left]);
        let b = address(&right[candidate.right]);
        if a != b {
            external.extend([a, b]);
        }
        true
    });
    let mut counts = BTreeMap::<_, (usize, usize)>::new();
    for note in left {
        counts.entry(address(note)).or_default().0 += 1;
    }
    for note in right {
        counts.entry(address(note)).or_default().1 += 1;
    }
    let mut exact = BTreeMap::<_, (usize, bool)>::new();
    for &(i, j) in &initial.pairs {
        let site = address(&left[i]);
        if site == address(&right[j]) {
            let (count, crossed) = exact.entry(site).or_default();
            *count += 1;
            *crossed |= left[i].1.occurrence != right[j].1.occurrence;
        }
    }
    let fixed: BTreeSet<_> = exact
        .into_iter()
        .filter_map(|(site, (count, crossed))| {
            if counts[&site] != (count, count) {
                return None;
            }
            // Pin only a group for which every distance-optimal result
            // matches the whole stack at this address. Then its only ordered
            // assignment pairs corresponding occurrences.
            let forced = !external.contains(&site)
                || (crossed
                    && solve(&candidates, &none_excluded, Some(site)).cost[2] == count as i128);
            forced.then_some(site)
        })
        .collect();
    candidates.retain(|candidate| {
        let a = &left[candidate.left];
        let b = &right[candidate.right];
        let from = address(a);
        let to = address(b);
        (!fixed.contains(&from) && !fixed.contains(&to))
            || (from == to && a.1.occurrence == b.1.occurrence)
    });

    // The cheapest unrestricted assignment bounds each branch. An ordered
    // assignment cannot contain both edges of a crossing, so one of these
    // branches contains every possible ordered solution.
    let root = solve(&candidates, &none_excluded, None);
    let mut queue = BinaryHeap::from([Reverse((root, none_excluded))]);
    let mut visited = BTreeSet::new();
    while let Some(Reverse((solution, excluded))) = queue.pop() {
        let Some([a, b]) = crossing(&solution.pairs) else {
            return solution.pairs;
        };
        for pair in [a, b] {
            let mut excluded = excluded.clone();
            excluded.insert(pair);
            if visited.insert(excluded.clone()) {
                let solution = solve(&candidates, &excluded, None);
                queue.push(Reverse((solution, excluded)));
            }
        }
    }
    unreachable!("the empty assignment has no crossings")
}

type Pair = (usize, usize);
type Cost = [i128; 6];
const ZERO: Cost = [0; 6];

struct Candidate {
    left: usize,
    right: usize,
    cost: Cost,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Solution {
    count: Reverse<usize>,
    cost: Cost,
    pairs: Vec<Pair>,
}

fn attribute_differences(before: &Note, after: &Note) -> [usize; 2] {
    [
        usize::from(before.release() != after.release()),
        usize::from(before.duration != after.duration)
            + usize::from(before.velocity != after.velocity),
    ]
}

/// A stack keeps its occurrence order. Where counts differ, minimise the
/// attribute differences over the possible surviving subsequences (#121).
fn pair_stack(
    before: &[IndexedNote<'_>],
    after: &[IndexedNote<'_>],
    pair: &mut impl FnMut(usize, usize),
) {
    if before.len() == after.len() {
        for (&(source, _), &(target, _)) in before.iter().zip(after) {
            pair(source, target);
        }
        return;
    }

    let swapped = before.len() > after.len();
    let (shorter, longer) = if swapped {
        (after, before)
    } else {
        (before, after)
    };
    let slack = longer.len() - shorter.len();
    let states = slack + 1;
    let mut choose = vec![false; shorter.len() * states];
    let mut next = vec![[0; 2]; states];
    let mut current = vec![[0; 2]; states];
    for (i, &(_, note)) in shorter.iter().enumerate().rev() {
        for skipped in (0..states).rev() {
            let differences = attribute_differences(note, longer[i + skipped].1);
            let keep = std::array::from_fn(|tier| differences[tier] + next[skipped][tier]);
            let skip = current.get(skipped + 1).copied().unwrap_or([usize::MAX; 2]);
            choose[i * states + skipped] = keep <= skip;
            current[skipped] = keep.min(skip);
        }
        std::mem::swap(&mut current, &mut next);
    }

    let mut skipped = 0;
    for (index, &(a, _)) in shorter.iter().enumerate() {
        while !choose[index * states + skipped] {
            skipped += 1;
        }
        let b = longer[index + skipped].0;
        if swapped {
            pair(b, a);
        } else {
            pair(a, b);
        }
    }
}

struct Link {
    to: usize,
    reverse: usize,
    available: bool,
    cost: Cost,
}

struct Assignment {
    links: Vec<Vec<Link>>,
    right_start: usize,
    sink: usize,
}

impl Assignment {
    fn new(left: usize, right: usize) -> Self {
        let right_start = left + 1;
        let sink = right_start + right;
        let mut graph = Self {
            links: (0..=sink).map(|_| Vec::new()).collect(),
            right_start,
            sink,
        };
        for node in 1..right_start {
            graph.link(0, node, ZERO);
        }
        for node in right_start..sink {
            graph.link(node, sink, ZERO);
        }
        graph
    }

    fn candidate(&mut self, left: usize, right: usize, cost: Cost) {
        self.link(left + 1, self.right_start + right, cost);
    }

    fn link(&mut self, from: usize, to: usize, cost: Cost) {
        let (forward, reverse) = (self.links[from].len(), self.links[to].len());
        self.links[from].push(Link {
            to,
            reverse,
            available: true,
            cost,
        });
        self.links[to].push(Link {
            to: from,
            reverse: forward,
            available: false,
            cost: cost.map(|value| -value),
        });
    }

    /// Each shortest augmenting path makes the cheapest assignment of the next
    /// size. Potentials keep reduced costs nonnegative for Dijkstra even when
    /// a path undoes earlier pairs along reverse links.
    fn solution(mut self) -> Solution {
        let mut potential = vec![ZERO; self.links.len()];
        while self.augment(&mut potential) {}
        let right = self.right_start..self.sink;
        let mut cost = ZERO;
        let mut pairs = Vec::new();
        for (node, links) in self.links.iter().enumerate().take(self.right_start).skip(1) {
            for link in links {
                if !link.available && right.contains(&link.to) {
                    pairs.push((node - 1, link.to - right.start));
                    for (total, edge) in cost.iter_mut().zip(link.cost) {
                        *total += edge;
                    }
                }
            }
        }
        Solution {
            count: Reverse(pairs.len()),
            cost,
            pairs,
        }
    }

    fn augment(&mut self, potential: &mut [Cost]) -> bool {
        let mut distance = vec![None; self.links.len()];
        let mut parent = vec![None; self.links.len()];
        let mut queue = BinaryHeap::from([Reverse((ZERO, 0))]);
        distance[0] = Some(ZERO);
        while let Some(Reverse((cost, from))) = queue.pop() {
            if distance[from] != Some(cost) {
                continue;
            }
            for (index, link) in self.links[from].iter().enumerate() {
                if !link.available {
                    continue;
                }
                let to = link.to;
                let next = std::array::from_fn(|i| {
                    cost[i] + link.cost[i] + potential[from][i] - potential[to][i]
                });
                if distance[to].is_none_or(|previous| next < previous) {
                    parent[to] = Some((from, index));
                    distance[to] = Some(next);
                    queue.push(Reverse((next, to)));
                }
            }
        }
        if parent[self.sink].is_none() {
            return false;
        }
        for (potential, distance) in potential.iter_mut().zip(distance) {
            if let Some(distance) = distance {
                for (potential, distance) in potential.iter_mut().zip(distance) {
                    *potential += distance;
                }
            }
        }
        let mut to = self.sink;
        while let Some((from, index)) = parent[to] {
            let link = &mut self.links[from][index];
            link.available = false;
            let reverse = link.reverse;
            self.links[to][reverse].available = true;
            to = from;
        }
        true
    }
}
