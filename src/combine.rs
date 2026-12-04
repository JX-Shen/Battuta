//! Combine: one new Take from two Alternatives and their common Take (#51, #56).
//!
//! Each Alternative arrives with the Edit Set that made it, and that account is
//! replayed on the common Take before anything is read from it. What each side
//! actually changed becomes a demand on a note of the common Take; where the two
//! demand different things of one note the whole combination refuses, all the
//! conflicts together. Otherwise one coordinated Edit Set is run through the same
//! `apply` path every Take goes through, and the events sharing a Tick are put in
//! the order the sides established (ADR-0008, as amended under #51).
//!
//! The subset is existing notes' velocity, duration and deletion. Nothing here
//! adds an event, so every event of the combined Take is an event of the common
//! Take, and each is followed by the index it arrived at.

use crate::edit::{
    apply_checked, apply_traced, same_file, shared_release_conflicts, Edit, EditSet, Origins,
};
use crate::error::{Error, Result};
use crate::note::{Note, NoteId};
use crate::rank::{KeyHistory, RankedPairKind};
use crate::take::Take;
use crate::track::with_delta_times;
use midly::{Format, MidiMessage, Smf, TrackEvent, TrackEventKind};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// The combined Take, and what the library states about how it was made.
///
/// No `Display`, here or on anything below: `mid` decides the wording
/// (ADR-0005).
#[derive(Debug, Clone)]
pub struct Combined {
    /// The combined Take, not yet written anywhere.
    pub take: Take,
    /// Requests that asked a note for the value it already had in the common
    /// Take. Each contributes no demand.
    pub no_effect: Vec<NoEffect>,
    /// Sites where the two sides wrote a pair the rule does not rank in
    /// opposite orders, and the convention decided (ADR-0004).
    pub disclosed_sites: Vec<DisclosedSite>,
    /// Every End-of-Track the combined Take holds somewhere other than the
    /// common Take did, read from the combined Take itself.
    pub track_ends: Vec<TrackEnd>,
    /// Whether the combined Take is event-equal to the common Take (ADR-0003).
    pub unchanged: bool,
}

/// Which field of a note a request or a demand is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive] // #107
pub enum Field {
    Velocity,
    Duration,
}

/// A request whose field already held the value it asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoEffect {
    pub side: usize,
    pub id: NoteId,
    pub field: Field,
}

/// A (track, Tick, channel) where the convention ordered a pair the two sides
/// wrote in opposite orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct DisclosedSite {
    pub track: usize,
    pub tick: u32,
    pub channel: u8,
}

/// An End-of-Track the construction moved: where it was, and where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TrackEnd {
    pub track: usize,
    pub before: u32,
    pub after: u32,
}

/// What two sides demand of one note that cannot both be done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[non_exhaustive] // #107
pub enum Conflict {
    /// Two different values for one field.
    Field {
        id: NoteId,
        field: Field,
        demands: Vec<Demand>,
    },
    /// One side deletes the note and the other changes it.
    DeleteAgainstChange {
        id: NoteId,
        #[serde(rename = "delete")]
        deleted_by: Vec<usize>,
        changes: Vec<FieldChange>,
    },
}

/// One side's value for the field a `Conflict::Field` is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Demand {
    pub side: usize,
    pub value: i64,
}

/// One side's change to a note the other side deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FieldChange {
    pub side: usize,
    pub field: Field,
    pub value: i64,
}

/// A pair the rule ranks, which the two sides wrote in opposite orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct OrderContradiction {
    pub track: usize,
    pub tick: u32,
    pub channel: u8,
    pub pair: RankedPairKind,
}

/// An event of the common Take: its track, and its index in that track.
type At = (usize, usize);

/// A constructed event and the input slot it came from.
type PlacedEvent<'a> = (u32, TrackEventKind<'a>, Option<usize>);

/// What one side's verified Edit Set asks of the notes of the common Take,
/// by each note's index in `Take::notes`. Terminal values only: a request
/// overwritten later in the same Edit Set is not a demand (#51).
#[derive(Default)]
struct Account {
    deleted: BTreeSet<usize>,
    velocity: BTreeMap<usize, i64>,
    /// The duration the note ends up with.
    duration: BTreeMap<usize, i64>,
    /// Every note a `resize_note` with a non-zero `delta_ticks` named, net zero
    /// or not: relocation is read from the account, not from the field (#51,
    /// confirmed 2026-09-30; #56, Decision of 2026-10-01).
    relocated: BTreeSet<usize>,
}

/// Combine two Alternatives of `common` into one new Take.
///
/// `sides` is each Alternative with the Edit Set that made it from `common`.
/// The sides are verified in the order given, and each completely before the
/// next is looked at; a refusal names the first that fails.
pub fn combine(common: &Take, sides: &[(Take, EditSet)]) -> Result<Combined> {
    combine_reporting(common, sides, |_, _| {})
}

fn combine_reporting(
    common: &Take,
    sides: &[(Take, EditSet)],
    mut checked: impl FnMut(usize, bool),
) -> Result<Combined> {
    if sides.len() != 2 {
        return Err(Error::CombineNeedsTwoSides(sides.len()));
    }
    common.require_complete()?;
    let notes = common.notes()?;
    let common_smf = common.smf()?;

    // Verify every side before reading a demand from any of them.
    let mut traces = Vec::with_capacity(sides.len());
    for (side, (take, edit_set)) in sides.iter().enumerate() {
        let verification = (|| {
            take.require_complete()?;
            let (replayed, origins) = apply_traced(common, edit_set, &[]).map_err(|source| {
                Error::SourceReplayFailed {
                    side,
                    take: take.described_path(),
                    source: Box::new(source),
                }
            })?;
            let stated = take.smf()?;
            if replayed.smf()? != stated {
                return Err(Error::SourceEvidenceMismatch {
                    side,
                    take: take.described_path(),
                });
            }
            Ok((stated, origins))
        })();
        checked(side, verification.is_ok());
        let (stated, origins) = verification?;
        traces.push(trace(&common_smf, &stated, &origins));
    }

    let index_of: HashMap<&NoteId, usize> = notes
        .iter()
        .enumerate()
        .map(|(index, note)| (&note.id, index))
        .collect();
    let mut accounts = Vec::with_capacity(sides.len());
    for (side, (take, edit_set)) in sides.iter().enumerate() {
        accounts.push(account(side, take, edit_set, &notes, &index_of)?);
    }

    // Actual changes only; agreement counted once; nothing settled by
    // arithmetic or by picking a side.
    let mut no_effect = Vec::new();
    let mut conflicts = Vec::new();
    let mut coordinated = Vec::new();
    for (index, note) in notes.iter().enumerate() {
        let deleted_by: Vec<usize> = (0..accounts.len())
            .filter(|&side| accounts[side].deleted.contains(&index))
            .collect();
        let mut demanded: BTreeMap<Field, Vec<Demand>> = BTreeMap::new();
        for (side, account) in accounts.iter().enumerate() {
            for (field, asked, had) in [
                (
                    Field::Velocity,
                    account.velocity.get(&index),
                    i64::from(note.velocity),
                ),
                (
                    Field::Duration,
                    account.duration.get(&index),
                    i64::from(note.duration),
                ),
            ] {
                let Some(&value) = asked else { continue };
                if value == had {
                    no_effect.push(NoEffect {
                        side,
                        id: note.id.clone(),
                        field,
                    });
                } else {
                    demanded
                        .entry(field)
                        .or_default()
                        .push(Demand { side, value });
                }
            }
        }

        if !deleted_by.is_empty() {
            if demanded.is_empty() {
                coordinated.push(Edit::DeleteNote {
                    id: note.id.clone(),
                });
            } else {
                conflicts.push(Conflict::DeleteAgainstChange {
                    id: note.id.clone(),
                    deleted_by,
                    changes: demanded
                        .iter()
                        .flat_map(|(&field, demands)| {
                            demands.iter().map(move |demand| FieldChange {
                                side: demand.side,
                                field,
                                value: demand.value,
                            })
                        })
                        .collect(),
                });
            }
            continue;
        }
        for (field, demands) in demanded {
            let value = demands[0].value;
            if demands.iter().any(|demand| demand.value != value) {
                conflicts.push(Conflict::Field {
                    id: note.id.clone(),
                    field,
                    demands,
                });
                continue;
            }
            coordinated.push(match field {
                Field::Velocity => Edit::SetVelocity {
                    id: note.id.clone(),
                    velocity: value,
                },
                Field::Duration => Edit::ResizeNote {
                    id: note.id.clone(),
                    delta_ticks: value - i64::from(note.duration),
                },
            });
        }
    }
    no_effect.sort_by_key(|entry| (index_of[&entry.id], entry.field, entry.side));
    if !conflicts.is_empty() {
        return Err(Error::Conflicts(conflicts));
    }

    // Replay checked the common Take and both Alternatives above. The
    // coordinated pass constructs the events before their final order is
    // known. Read back their release messages after that order is set (#133).
    let (built, origins) = apply_checked(
        common,
        &EditSet { edits: coordinated },
        &[],
        &mut |error| match error {
            Error::NoteReleaseMessageChanged { .. } => Ok(()),
            error => Err(error),
        },
    )
    .map_err(core_invalid)?;

    let release_of: HashMap<usize, At> = notes
        .iter()
        .enumerate()
        .map(|(index, note)| (index, (note.track, note.off_event)))
        .collect();
    let note_of_strike: HashMap<At, &Note> = notes
        .iter()
        .map(|note| ((note.track, note.on_event), note))
        .collect();
    let rules = Rules {
        common: &common_smf,
        relocated: accounts
            .iter()
            .map(|account| {
                account
                    .relocated
                    .iter()
                    .filter(|index| !account.deleted.contains(index))
                    .map(|index| release_of[index])
                    .collect()
            })
            .collect(),
        sides: traces,
        note_of_release: notes
            .iter()
            .map(|note| ((note.track, note.off_event), note))
            .collect(),
    };

    let built_smf = built.smf()?;
    let mut disclosed = BTreeSet::new();
    let mut contradictions = Vec::new();
    let mut tracks = Vec::with_capacity(built_smf.tracks.len());
    for (track, (events, origin)) in built_smf.tracks.iter().zip(&origins).enumerate() {
        let mut placed: Vec<PlacedEvent<'_>> = Vec::new();
        let mut tick = 0u32;
        for (event, &came_from) in events.iter().zip(origin) {
            tick += event.delta.as_int();
            placed.push((tick, event.kind, came_from));
        }
        // End-of-Track stays where `apply` put it, last.
        let end = placed.pop();

        let mut ordered = Vec::with_capacity(placed.len());
        for group in placed.chunk_by(|a, b| a.0 == b.0) {
            let members: Option<Vec<usize>> = group.iter().map(|event| event.2).collect();
            let Some(members) = members.filter(|members| members.len() > 1) else {
                ordered.extend_from_slice(group);
                continue;
            };
            let tick = group[0].0;
            let at = rules.order(track, tick, group, &members)?;
            disclosed.extend(at.disclosed);
            contradictions.extend(at.contradictions);
            let by_origin: HashMap<usize, _> = group
                .iter()
                .map(|event| (event.2.unwrap(), *event))
                .collect();
            ordered.extend(at.order.iter().map(|index| by_origin[index]));
        }
        ordered.extend(end);
        tracks.push(with_delta_times(
            ordered.into_iter().map(|(tick, kind, _)| (tick, kind)),
        )?);
    }
    if !contradictions.is_empty() {
        return Err(Error::OrderContradiction(contradictions));
    }

    let take = Take::from_smf(&Smf {
        header: built_smf.header,
        tracks,
    })?;
    let built_notes = built.notes()?;
    let kept: Vec<_> = built_notes
        .iter()
        .map(|note| {
            let strike = origins[note.track][note.on_event].expect("combine adds no strikes");
            (note, note_of_strike[&(note.track, strike)])
        })
        .collect();
    keeps_its_notes(&take, &common_smf, &kept)?;
    if common_smf.header.format == Format::Parallel {
        shared_release_conflicts(
            kept.iter()
                .map(|&(built, original)| (built, Some(original))),
            &mut |error| Err(core_invalid(error)),
        )?;
    }

    let combined_smf = take.smf()?;
    let track_ends = common_smf
        .tracks
        .iter()
        .zip(&combined_smf.tracks)
        .enumerate()
        .filter_map(|(track, (before, after))| {
            let (before, after) = (end_of(before), end_of(after));
            (before != after).then_some(TrackEnd {
                track,
                before,
                after,
            })
        })
        .collect();
    let unchanged = combined_smf == common_smf;
    drop(combined_smf);

    Ok(Combined {
        take,
        no_effect,
        disclosed_sites: disclosed.into_iter().collect(),
        track_ends,
        unchanged,
    })
}

/// The whole of `mid combine`: read the common Take and both sides, combine
/// them, and write the result somewhere none of the inputs is.
///
/// Nothing is written unless the combination succeeds, and the output is
/// refused before anything is read if it names any input — the same check, and
/// the same structure behind it, as `apply_to_new_take`.
pub fn combine_to_new_take(
    common: &Path,
    sides: &[(PathBuf, PathBuf)],
    output: &Path,
) -> Result<Combined> {
    combine_to_new_take_reporting(common, sides, output, |_, _| {})
}

/// Combine files and report each Alternative's verification as it finishes.
/// The callback receives the zero-based side index and whether the replay
/// matched. It is never called for a side whose check did not run (#102).
pub fn combine_to_new_take_reporting(
    common: &Path,
    sides: &[(PathBuf, PathBuf)],
    output: &Path,
    checked: impl FnMut(usize, bool),
) -> Result<Combined> {
    let inputs = std::iter::once(common).chain(
        sides
            .iter()
            .flat_map(|(take, edits)| [take.as_path(), edits]),
    );
    for input in inputs {
        if same_file(input, output) {
            return Err(Error::CombineOverInput(output.to_path_buf()));
        }
    }
    // Incomplete files are reported at the read boundary (#102).
    let read_take = |path: &Path| {
        let take = Take::read(path)?;
        take.require_complete()?;
        Ok::<_, Error>(take)
    };
    let common = read_take(common)?;
    let sides = sides
        .iter()
        .map(|(take, edits)| Ok((read_take(take)?, EditSet::read(edits)?)))
        .collect::<Result<Vec<_>>>()?;
    let combined = combine_reporting(&common, &sides, checked)?;
    combined.take.write(output)?;
    Ok(combined)
}

/// What one verified Edit Set asks of the common Take's notes.
fn account(
    side: usize,
    take: &Take,
    edit_set: &EditSet,
    notes: &[Note],
    index_of: &HashMap<&NoteId, usize>,
) -> Result<Account> {
    let mut account = Account::default();
    for (edit, asked) in edit_set.edits.iter().enumerate() {
        // The Edit Set has just replayed, so every identity in it resolves.
        let note = |id: &NoteId| index_of[id];
        match asked {
            Edit::SetVelocity { id, velocity } => {
                account.velocity.insert(note(id), *velocity);
            }
            Edit::ResizeNote { id, delta_ticks } => {
                // A step that moves nothing leaves the event stream as it was:
                // no relocation, and so no order claim (#56, Decision of
                // 2026-10-01). Its duration request reports no effect below.
                if *delta_ticks != 0 {
                    account.relocated.insert(note(id));
                }
                let had = i64::from(notes[note(id)].duration);
                *account.duration.entry(note(id)).or_insert(had) += delta_ticks;
            }
            Edit::DeleteNote { id } => {
                account.deleted.insert(note(id));
            }
            rejected => {
                let take = take.described_path();
                let kind = match rejected {
                    Edit::SetTempo { .. } => "set_tempo",
                    Edit::DeleteTempo { .. } => "delete_tempo",
                    _ => return Err(Error::EditOutsideCombination { side, take, edit }),
                };
                return Err(Error::TempoEditOutsideCombination {
                    side,
                    take,
                    edit,
                    kind,
                });
            }
        }
    }
    // A deleted note's earlier requests are steps, not where it ends up.
    for deleted in &account.deleted {
        account.velocity.remove(deleted);
        account.duration.remove(deleted);
    }
    Ok(account)
}

/// A replay's event positions, and the Ticks where it gives no new order (#114).
struct Trace<'a> {
    positions: HashMap<At, (u32, usize)>,
    unchanged: HashSet<(usize, u32)>,
    order: BTreeMap<(usize, u32), Vec<TrackEventKind<'a>>>,
    keys: KeyHistory,
}

impl Trace<'_> {
    fn position(&self, track: usize, tick: u32, index: usize) -> Option<usize> {
        let &(at, position) = self.positions.get(&(track, index))?;
        (at == tick).then_some(position)
    }
}

fn trace<'a>(common: &Smf, replayed: &Smf<'a>, origins: &Origins) -> Trace<'a> {
    let mut positions = HashMap::new();
    let mut unchanged = HashSet::new();
    let mut order = BTreeMap::new();
    for (track, (events, origin)) in replayed.tracks.iter().zip(origins).enumerate() {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for ((tick, kind), (position, came_from)) in
            absolute_events(events).zip(origin.iter().enumerate())
        {
            groups.entry(tick).or_default().push(kind);
            if let Some(index) = came_from {
                positions.insert((track, *index), (tick, position));
            }
        }

        let mut common_groups = BTreeMap::<_, Vec<_>>::new();
        for (tick, kind) in absolute_events(&common.tracks[track]) {
            common_groups.entry(tick).or_default().push(kind);
        }
        for (tick, kinds) in common_groups {
            if groups.get(&tick) == Some(&kinds) {
                unchanged.insert((track, tick));
            }
        }
        for (tick, mut kinds) in groups {
            kinds.retain(|kind| {
                !matches!(kind, TrackEventKind::Meta(midly::MetaMessage::EndOfTrack))
            });
            if kinds.len() > 1 {
                order.insert((track, tick), kinds);
            }
        }
    }
    Trace {
        positions,
        unchanged,
        order,
        keys: KeyHistory::read(replayed),
    }
}

fn absolute_events<'a, 'b: 'a>(
    events: &'a [TrackEvent<'b>],
) -> impl Iterator<Item = (u32, TrackEventKind<'b>)> + 'a {
    events.iter().scan(0, |tick, event| {
        *tick += event.delta.as_int();
        Some((*tick, event.kind))
    })
}

/// The Tick a track ends at: its End-of-Track, or its last event where it
/// states none.
fn end_of(track: &[midly::TrackEvent]) -> u32 {
    track.iter().map(|event| event.delta.as_int()).sum()
}

/// What decides the order of the events sharing one Tick of the combined Take.
struct Rules<'a, 'b, 'c> {
    common: &'a Smf<'b>,
    /// Per side, the releases its account relocated, as events of the common
    /// Take.
    relocated: Vec<HashSet<At>>,
    /// Per side, where each event of the common Take sits in it.
    sides: Vec<Trace<'c>>,
    /// The note each release ends in the common Take.
    note_of_release: HashMap<At, &'a Note>,
}

/// The order found for one Tick, and what was found getting there.
struct Ordered {
    order: Vec<usize>,
    disclosed: Vec<DisclosedSite>,
    contradictions: Vec<OrderContradiction>,
}

impl Rules<'_, '_, '_> {
    /// Order the events at one (track, Tick), given as indices into the
    /// common Take's track.
    ///
    /// A side that relocated one event of a pair and holds both at this Tick
    /// establishes their order; where no side relocated either, the common
    /// Take's order stands; where nobody establishes it, the convention does —
    /// ascending position in the common Take of the strike that owns each
    /// event. Release messages must still read back on their notes (#114).
    /// Two sides establishing opposite orders refuse only
    /// where the history of either side ranks the pair; otherwise the
    /// convention decides and the site is disclosed. #51.
    fn order(
        &self,
        track: usize,
        tick: u32,
        group: &[PlacedEvent<'_>],
        members: &[usize],
    ) -> Result<Ordered> {
        let mut disclosed = Vec::new();
        let mut contradictions = Vec::new();
        if let Some(order) = self.agreed_messages(track, tick, group) {
            return Ok(Ordered {
                order,
                disclosed,
                contradictions,
            });
        }
        let mut before = Edges::new();
        for (i, &x) in members.iter().enumerate() {
            for &y in &members[i + 1..] {
                let touched: Vec<usize> = (0..self.sides.len())
                    .filter(|&side| {
                        !self.sides[side].unchanged.contains(&(track, tick))
                            && (self.relocated[side].contains(&(track, x))
                                || self.relocated[side].contains(&(track, y)))
                    })
                    .collect();
                if touched.is_empty() {
                    let (first, second) = if x < y { (x, y) } else { (y, x) };
                    before.entry(first).or_default().insert(second);
                    continue;
                }
                let established: BTreeSet<(usize, usize)> = touched
                    .iter()
                    .filter_map(|&side| {
                        let side = &self.sides[side];
                        let px = side.position(track, tick, x)?;
                        let py = side.position(track, tick, y)?;
                        Some(if px < py { (x, y) } else { (y, x) })
                    })
                    .collect();
                match established.len() {
                    0 => {}
                    1 => {
                        let (first, second) = *established.first().expect("one order");
                        before.entry(first).or_default().insert(second);
                    }
                    _ => {
                        let (x_event, y_event) = (self.event(track, x), self.event(track, y));
                        let ranked = touched.iter().find_map(|&side| {
                            let side = &self.sides[side];
                            let px = side.position(track, tick, x)?;
                            let py = side.position(track, tick, y)?;
                            let events = &self.common.tracks[track];
                            side.keys.rank_pair_at(
                                tick,
                                (track, px, events[x].kind),
                                (track, py, events[y].kind),
                            )
                        });
                        match ranked {
                            Some(pair) => contradictions.push(OrderContradiction {
                                track,
                                tick,
                                channel: x_event.map_or(0, |(channel, _)| channel),
                                pair,
                            }),
                            None => {
                                for (channel, _) in [x_event, y_event].into_iter().flatten() {
                                    disclosed.push(DisclosedSite {
                                        track,
                                        tick,
                                        channel,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        let convention = |index| {
            (
                self.note_of_release
                    .get(&(track, index))
                    .map_or(index, |note| note.on_event),
                index,
            )
        };
        let mut order = ordered_members(members, &before, convention);
        if order.len() != members.len() {
            disclosed.extend(self.relax_release_cycles(track, tick, &mut before));
            order = ordered_members(members, &before, convention);
            if order.len() != members.len() {
                return Err(Error::CombinedRanksCircular { track, tick });
            }
        }
        if contradictions.is_empty() {
            order = self.keep_release_order(track, tick, members, order, before, convention)?;
        }
        Ok(Ordered {
            order,
            disclosed,
            contradictions,
        })
    }

    /// If both sides state the product's messages in the same order, keep
    /// that order even if identical releases came from different notes (#133).
    fn agreed_messages(
        &self,
        track: usize,
        tick: u32,
        group: &[PlacedEvent<'_>],
    ) -> Option<Vec<usize>> {
        let [left, right] = self.sides.as_slice() else {
            unreachable!("combine requires two sides");
        };
        let left = left.order.get(&(track, tick))?;
        let right = right.order.get(&(track, tick))?;
        if left != right || left.len() != group.len() {
            return None;
        }
        let mut by_message = HashMap::<_, VecDeque<_>>::new();
        for &(_, message, origin) in group {
            by_message.entry(message).or_default().push_back(origin?);
        }
        left.iter()
            .map(|message| by_message.get_mut(message)?.pop_front())
            .collect()
    }

    /// Release-only cycles can take the convention between distinct pitches
    /// while keeping the edges that constrain same-key pairing (#133).
    fn relax_release_cycles(
        &self,
        track: usize,
        tick: u32,
        before: &mut Edges,
    ) -> Vec<DisclosedSite> {
        let releases = |event| self.note_of_release.get(&(track, event));
        let release_edges: Edges = before
            .iter()
            .filter(|&(&first, _)| releases(first).is_some())
            .map(|(&first, seconds)| {
                (
                    first,
                    seconds
                        .iter()
                        .copied()
                        .filter(|&second| releases(second).is_some())
                        .collect(),
                )
            })
            .collect();

        let mut disclosed = Vec::new();
        for (&first, seconds) in &release_edges {
            let a = releases(first).expect("a release in the cycle");
            for &second in seconds {
                let b = releases(second).expect("a release in the cycle");
                if a.pitch != b.pitch && path_between(&release_edges, second, first).is_some() {
                    before
                        .get_mut(&first)
                        .expect("edge came from before")
                        .remove(&second);
                    disclosed.extend([a.channel, b.channel].map(|channel| DisclosedSite {
                        track,
                        tick,
                        channel,
                    }));
                }
            }
        }
        disclosed
    }

    fn keep_release_order(
        &self,
        track: usize,
        tick: u32,
        members: &[usize],
        order: Vec<usize>,
        before: Edges,
        convention: impl Fn(usize) -> (usize, usize),
    ) -> Result<Vec<usize>> {
        let mut grouped = BTreeMap::<_, Vec<_>>::new();
        for &event in &order {
            if let Some(note) = self.note_of_release.get(&(track, event)) {
                grouped
                    .entry((note.channel, note.pitch))
                    .or_default()
                    .push(event);
            }
        }
        let mut needs_pairing = false;
        let kind = |event: usize| self.common.tracks[track][event].kind;
        for releases in grouped.values_mut() {
            let found: Vec<_> = releases.iter().map(|&event| kind(event)).collect();
            releases.sort_by_key(|&event| convention(event));
            needs_pairing |= found
                .into_iter()
                .ne(releases.iter().map(|&event| kind(event)));
        }
        if !needs_pairing {
            return Ok(order);
        }

        // Match whole messages in strike order. Identical messages can
        // occupy each other's positions when the two sides leave room. #114.
        let mut grouped: Vec<_> = grouped.into_values().collect();
        let same_message = |first, second| kind(first) == kind(second);
        let (paired, required) = with_release_pairing(&before, &grouped, same_message);
        let repaired = ordered_members(members, &paired, &convention);
        if repaired.len() == members.len() {
            return Ok(repaired);
        }

        let mut alternatives = interchangeable_releases(&grouped, same_message);
        while alternatives
            .iter_mut()
            .rev()
            .any(|choice| choice.advance(&mut grouped[choice.group]))
        {
            let (paired, _) = with_release_pairing(&before, &grouped, same_message);
            let repaired = ordered_members(members, &paired, &convention);
            if repaired.len() == members.len() {
                return Ok(repaired);
            }
        }

        for (first, second) in required {
            if let Some(path) = path_between(&before, second, first)
                .or_else(|| path_between(&paired, second, first))
            {
                let via = path[1..path.len() - 1]
                    .iter()
                    .filter_map(|&index| {
                        self.note_of_release
                            .get(&(track, index))
                            .map(|note| note.id.clone())
                    })
                    .collect();
                return Err(core_invalid(Error::CombinedReleaseOrder {
                    tick,
                    first: self.note_of_release[&(track, first)].id.clone(),
                    second: self.note_of_release[&(track, second)].id.clone(),
                    via,
                }));
            }
        }
        unreachable!("each new cycle uses a required edge")
    }

    /// An event's channel and message, where it has them.
    fn event(&self, track: usize, index: usize) -> Option<(u8, &MidiMessage)> {
        match &self.common.tracks[track][index].kind {
            TrackEventKind::Midi { channel, message } => Some((channel.as_int(), message)),
            _ => None,
        }
    }
}

type Edges = BTreeMap<usize, BTreeSet<usize>>;

fn with_release_pairing(
    before: &Edges,
    grouped: &[Vec<usize>],
    same_message: impl Fn(usize, usize) -> bool,
) -> (Edges, Vec<(usize, usize)>) {
    let mut paired = before.clone();
    let mut required = Vec::new();
    for releases in grouped {
        for (index, &first) in releases.iter().enumerate() {
            for &second in &releases[index + 1..] {
                if !same_message(first, second) && paired.entry(first).or_default().insert(second) {
                    required.push((first, second));
                }
            }
        }
    }
    (paired, required)
}

/// One repeated release message occupying distinct runs within a pitch's
/// expected message sequence. Assignments within a run have identical edges.
struct InterchangeableReleases {
    group: usize,
    slots: Vec<usize>,
    events: Vec<usize>,
    runs: Vec<usize>,
}

impl InterchangeableReleases {
    /// Advance the assignment, resetting it to its first value at the end.
    fn advance(&mut self, releases: &mut [usize]) -> bool {
        let advanced = advance_permutation(&mut self.runs);
        let mut by_run: Vec<_> = self.events.iter().zip(&self.runs).collect();
        by_run.sort_by_key(|&(_, run)| run);
        for (&slot, (&event, _)) in self.slots.iter().zip(by_run) {
            releases[slot] = event;
        }
        advanced
    }
}

fn interchangeable_releases(
    grouped: &[Vec<usize>],
    same_message: impl Fn(usize, usize) -> bool,
) -> Vec<InterchangeableReleases> {
    let mut choices = Vec::new();
    for (group, releases) in grouped.iter().enumerate() {
        for (first_slot, &first) in releases.iter().enumerate() {
            if releases[..first_slot]
                .iter()
                .any(|&event| same_message(event, first))
            {
                continue;
            }
            let slots: Vec<_> = (first_slot..releases.len())
                .filter(|&slot| same_message(first, releases[slot]))
                .collect();
            if slots.windows(2).any(|pair| pair[0] + 1 != pair[1]) {
                let events = slots.iter().map(|&slot| releases[slot]).collect();
                let runs = slots
                    .iter()
                    .enumerate()
                    .map(|(index, slot)| slot - index)
                    .collect();
                choices.push(InterchangeableReleases {
                    group,
                    slots,
                    events,
                    runs,
                });
            }
        }
    }
    choices
}

/// Lexicographic successor, including when several members are equal.
fn advance_permutation(order: &mut [usize]) -> bool {
    let Some(pivot) = order.windows(2).rposition(|pair| pair[0] < pair[1]) else {
        order.reverse();
        return false;
    };
    let successor = (pivot + 1..order.len())
        .rfind(|&index| order[index] > order[pivot])
        .expect("the pivot has a successor");
    order.swap(pivot, successor);
    order[pivot + 1..].reverse();
    true
}

/// Kahn's algorithm, with the convention choosing among the events nothing
/// still holds back.
fn ordered_members(
    members: &[usize],
    before: &Edges,
    convention: impl Fn(usize) -> (usize, usize),
) -> Vec<usize> {
    let mut waiting: HashMap<usize, usize> = members.iter().map(|&m| (m, 0)).collect();
    for followers in before.values() {
        for follower in followers {
            *waiting.get_mut(follower).expect("a member") += 1;
        }
    }
    let mut free: BTreeSet<(usize, usize)> = members
        .iter()
        .filter(|member| waiting[member] == 0)
        .map(|&member| convention(member))
        .collect();
    let mut order = Vec::with_capacity(members.len());
    while let Some((_, next)) = free.pop_first() {
        order.push(next);
        for follower in before.get(&next).into_iter().flatten() {
            let count = waiting.get_mut(follower).expect("a member");
            *count -= 1;
            if *count == 0 {
                free.insert(convention(*follower));
            }
        }
    }
    order
}

fn path_between(before: &Edges, start: usize, end: usize) -> Option<Vec<usize>> {
    let mut queue = VecDeque::from([start]);
    let mut predecessor = HashMap::from([(start, start)]);
    while let Some(next) = queue.pop_front() {
        if next == end {
            let mut path = vec![end];
            while *path.last().expect("the path ends at end") != start {
                path.push(predecessor[path.last().expect("path is nonempty")]);
            }
            path.reverse();
            return Some(path);
        }
        for &follower in before.get(&next).into_iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(entry) = predecessor.entry(follower) {
                entry.insert(next);
                queue.push_back(follower);
            }
        }
    }
    None
}

fn core_invalid(source: Error) -> Error {
    Error::CoreInvalid(Box::new(source))
}

/// Read back each kept note's complete release message from the finished
/// Take, alongside identity, duration and strike velocity. #114.
fn keeps_its_notes(take: &Take, common: &Smf, coordinated: &[(&Note, &Note)]) -> Result<()> {
    let smf = take.smf()?;
    let found = take.notes()?;
    let mut found: HashMap<_, _> = found
        .into_iter()
        .map(|note| (note.id.clone(), note))
        .collect();
    for (wanted, original) in coordinated {
        let lost = || Error::NoteEventsLost(wanted.id.to_string());
        let actual = found.remove(&wanted.id).ok_or_else(lost)?;
        if (actual.duration, actual.velocity) != (wanted.duration, wanted.velocity) {
            return Err(lost());
        }
        let expected = common.tracks[original.track][original.off_event].kind;
        if smf.tracks[actual.track][actual.off_event].kind != expected {
            return Err(core_invalid(Error::CombinedReleaseChanged(
                original.id.clone(),
            )));
        }
    }
    if let Some(id) = found.keys().min() {
        return Err(Error::NoteEventsLost(id.to_string()));
    }
    Ok(())
}
