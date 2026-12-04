//! Derive an ordinary Edit Set and check its reach against the Take it makes.
//! See ADR-0010 and #86.

mod ppq;

pub use ppq::{PpqTickRefusal, Rescaling};

use crate::controller::{FIRST_CHANNEL_MODE, RESET_ALL_CONTROLLERS};
use crate::edit::{apply_checked, same_file, Edit, EditSet, Origins};
use crate::error::{Error, Result};
use crate::note::{match_notes, strike_address, Note, StackedNoteMatch};
use crate::rank::{
    departures, ContextReadings, ContextualReader, Departure, RankedEvent, RankedPairKind,
};
use crate::take::{write_atomically, Take};
use crate::track::{invalid_track_ends, stated_by, valued, ChannelState, Rewrite, Statement};
use crate::uncompared::{
    gm_system_on_completions, sysex_order_changed_at_tick, uncompared, Uncompared,
};
use midly::{MetaMessage, MidiMessage, Smf, TrackEvent, TrackEventKind};
use serde::Serialize;
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

/// A difference the Edit Set could not reproduce. Header-level differences
/// have no track or Tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct UnreachableDifference {
    pub kind: UnreachableKind,
    pub track: Option<usize>,
    pub tick: Option<u32>,
}

impl UnreachableDifference {
    pub(crate) fn at(kind: UnreachableKind, track: usize, tick: u32) -> Self {
        Self {
            kind,
            track: Some(track),
            tick: Some(tick),
        }
    }
}

/// The kind of event or coordinate a difference concerns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive] // #107
pub enum UnreachableKind {
    Ppq,
    Header,
    TrackStructure,
    TrackEnd,
    Note,
    Controller,
    Program,
    Tempo,
    Bend,
    EventOrder,
    #[serde(rename = "sysex_order")]
    SysExOrder,
    Unranked,
    #[serde(untagged)]
    Uncompared(Uncompared),
}

/// The verified Edit Set and any coordinate conversion used to derive it.
#[derive(Debug)]
pub struct Derived {
    pub edit_set: EditSet,
    pub rescaling: Option<Rescaling>,
    pub tolerance_ticks: u32,
}

/// The first difference in the verified replay, in track and written event order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReplayDifference {
    pub track: usize,
    pub tick: u32,
}

/// How closely a verified replay reproduces the target at the source PPQ (#122).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReplayPrecision {
    EventForEvent,
    RankEquivalent { first_difference: ReplayDifference },
}

/// The facts disclosed with a verified Edit Set.
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct DerivationReceipt {
    pub replay: ReplayPrecision,
    pub stacked_note_matches: Vec<StackedNoteMatch>,
}

/// Derive a verified Edit Set from the note identities in two Takes. A
/// refusal names the differences the normal form could not reproduce.
pub fn derive(before: &Take, after: &Take, tolerance_ticks: u32) -> Result<Derived> {
    derive_with_receipt(before, after, tolerance_ticks).map(|(derived, _)| derived)
}

/// Derive a verified Edit Set and disclose what the verified replay reproduced.
pub fn derive_with_receipt(
    before: &Take,
    after: &Take,
    tolerance_ticks: u32,
) -> Result<(Derived, DerivationReceipt)> {
    before.require_complete()?;
    after.require_complete()?;
    let input = before.smf()?;
    let mut target = after.smf()?;
    let track_end_problems = |take: &Smf<'_>| {
        invalid_track_ends(take)
            .map(|(track, tick)| UnreachableDifference::at(UnreachableKind::TrackEnd, track, tick))
            .collect::<Vec<_>>()
    };
    let before_ends = track_end_problems(&input);
    let after_ends = track_end_problems(&target);
    if !before_ends.is_empty() || !after_ends.is_empty() {
        let mut differences: Vec<_> = before_ends.iter().chain(&after_ends).copied().collect();
        differences.sort_unstable();
        differences.dedup();
        return Err(Error::DeriveInvalidInputTrackEnds {
            differences,
            before: before_ends,
            after: after_ends,
        });
    }
    let rescaling = ppq::rescale(input.header.timing, &mut target)?;
    let result = if let Some(rescaling) = rescaling {
        Take::from_smf(&target)
            .and_then(|after| {
                derive_at_same_coordinates(before, &after, &input, &target, tolerance_ticks)
            })
            .map_err(|source| Error::DeriveAfterRescaling {
                rescaling,
                source: Box::new(source),
            })
    } else {
        derive_at_same_coordinates(before, after, &input, &target, tolerance_ticks)
    };
    result.map(|(edit_set, receipt)| {
        (
            Derived {
                edit_set,
                rescaling,
                tolerance_ticks,
            },
            receipt,
        )
    })
}

fn derive_at_same_coordinates(
    before: &Take,
    after: &Take,
    input: &Smf<'_>,
    target: &Smf<'_>,
    tolerance_ticks: u32,
) -> Result<(EditSet, DerivationReceipt)> {
    let mut differences = structural_differences(input, target);
    let reordered = reordered_tracks(input, target);
    if !reordered.is_empty() {
        differences.extend(reordered);
        return Err(unreachable(differences));
    }
    let mut edits = Vec::new();
    let before_notes = before.notes()?;
    let mut after_notes = after.notes()?;
    after_notes.retain(|note| note.track < input.tracks.len());
    let tolerance = (tolerance_ticks > 0).then_some(tolerance_ticks);
    let matching = match_notes(&before_notes, &after_notes, tolerance);
    let stacked_note_matches = matching.stacked(&before_notes, &after_notes);
    let blocked = derive_notes(
        &before_notes,
        &after_notes,
        matching.partners,
        matching.taken,
        &mut edits,
    );
    let (corrections, new_orders) = rank_changes(input, target);
    let carried_controllers = derive_channel_state(input, target, &corrections, &mut edits);
    derive_tempos(input, target, &mut edits);

    let verification = Verification {
        before,
        input,
        target,
        before_notes: &before_notes,
        after_notes: &after_notes,
        new_orders: &new_orders,
    };
    let (edit_set, replay) = verification.replay(
        EditSet { edits },
        differences,
        blocked,
        &carried_controllers,
        true,
    )?;
    Ok((
        edit_set,
        DerivationReceipt {
            replay,
            stacked_note_matches,
        },
    ))
}

struct Verification<'a, 'm> {
    before: &'a Take,
    input: &'a Smf<'m>,
    target: &'a Smf<'m>,
    before_notes: &'a [Note],
    after_notes: &'a [Note],
    new_orders: &'a [NewOrder],
}

impl Verification<'_, '_> {
    fn replay(
        &self,
        mut edit_set: EditSet,
        mut differences: Vec<UnreachableDifference>,
        mut blocked: BlockedNotes,
        carried_controllers: &BTreeMap<ChannelAddress, u8>,
        try_resizes: bool,
    ) -> Result<(EditSet, ReplayPrecision)> {
        let Self {
            before,
            input,
            target,
            after_notes,
            new_orders,
            ..
        } = *self;
        let mut conflicts = Vec::new();
        let replay = apply_checked(before, &edit_set, &[], &mut |error| {
            conflicts.push(error);
            Ok(())
        });
        let (replay, origins) = match replay {
            Ok(replay) => replay,
            Err(source) => {
                differences.extend(new_orders.iter().map(NewOrder::location));
                // Without a candidate, compare differences without a planned Edit
                // directly between the input and the target.
                let planned = planned_state_addresses(&edit_set.edits);
                differences.extend(event_differences(
                    input,
                    target,
                    |_, track, _, tick, event| {
                        let address = event_address(event);
                        !matches!(
                            address.0,
                            UnreachableKind::Note
                                | UnreachableKind::TrackEnd
                                | UnreachableKind::Uncompared(Uncompared::ReleaseVelocity)
                        ) && !planned.contains(&(track, tick, address))
                    },
                    |_, _, _| {},
                ));
                differences.extend(blocked.differences);
                return Err(replay_refusal(
                    differences,
                    conflicts.into_iter().chain([source]),
                    after_notes,
                ));
            }
        };

        // A construction refusal can still leave a readable candidate. Compare
        // its events for other differences, and avoid reporting the same failure
        // again as a changed note pairing (#83).
        for error in &conflicts {
            match error {
                Error::NotesIndistinguishable {
                    track,
                    channel,
                    pitch,
                    first,
                    second,
                } => {
                    blocked.strikes.extend([
                        (*track, *channel, *pitch, *first),
                        (*track, *channel, *pitch, *second),
                    ]);
                }
                Error::NoteReleaseChanged { id, .. } | Error::NoteEventsLost(id) => {
                    if let Some(note) = after_notes.iter().find(|note| note.id.to_string() == *id) {
                        blocked.strikes.insert(strike_address(note));
                    }
                }
                _ => {}
            }
        }
        let re_read = replay.smf()?;
        let structural = differences.clone();
        differences.extend(
            new_orders
                .iter()
                .filter(|order| !order.carried(input, &re_read, &origins))
                .map(|order| order.location()),
        );
        let mut controller_order_mismatches = BTreeSet::new();
        let mut replay_differences = event_differences(
            &re_read,
            target,
            |source, track, index, _, _| {
                if source {
                    origins[track][index]
                        .is_none_or(|original| !blocked.source.contains(&(track, original)))
                } else {
                    !blocked.target.contains(&(track, index))
                }
            },
            |track, tick, statement| {
                if !carried_controllers.is_empty() {
                    controller_order_mismatches.insert((track, tick, statement));
                }
            },
        );
        replay_differences.retain(|difference| {
            difference.kind != UnreachableKind::EventOrder || !differences.contains(difference)
        });
        differences.extend(replay_differences);
        note_order_differences(
            &replay,
            &re_read,
            after_notes,
            target,
            &blocked,
            &mut differences,
        )?;
        if !conflicts.is_empty() {
            differences.extend(blocked.differences);
            return Err(replay_refusal(differences, conflicts, after_notes));
        }
        if differences.is_empty() && blocked.differences.is_empty() {
            return Ok((edit_set, replay_precision(&re_read, target)));
        }
        let misplaced_controllers: BTreeSet<_> = controller_order_mismatches
            .iter()
            .copied()
            .filter(|address| carried_controllers.contains_key(address))
            .collect();
        if blocked.differences.is_empty() && !misplaced_controllers.is_empty() {
            let takes = [input, &re_read, target];
            let mut attempted = BTreeSet::new();
            let mut equivalent = None;
            for links in [&misplaced_controllers, &controller_order_mismatches] {
                let placements = related_controller_placements(
                    target,
                    &misplaced_controllers,
                    links,
                    carried_controllers,
                );
                if attempted.contains(&placements) {
                    continue;
                }
                let keeping_positions = std::iter::once_with(|| {
                    controller_placements_at_target_rank(target, &placements)
                });
                for addresses in std::iter::once(placements.clone()).chain(keeping_positions) {
                    if addresses.is_empty() || !attempted.insert(addresses.clone()) {
                        continue;
                    }
                    let candidate = add_controller_round_trips(
                        &edit_set,
                        &addresses,
                        carried_controllers,
                        &takes,
                    );
                    match self.replay(
                        candidate,
                        structural.clone(),
                        blocked.clone(),
                        &BTreeMap::new(),
                        try_resizes,
                    ) {
                        Ok(verified @ (_, ReplayPrecision::EventForEvent)) => return Ok(verified),
                        Ok(verified) => {
                            equivalent.get_or_insert(verified);
                        }
                        Err(_) => {}
                    }
                }
            }
            if let Some(verified) = equivalent {
                return Ok(verified);
            }
        }
        let matching_locks_strikes = edit_set
            .edits
            .iter()
            .all(|edit| matches!(edit, Edit::SetVelocity { .. }))
            && differences
                .iter()
                .any(|difference| exchanges_sostenuto_strikes(input, target, difference));
        if try_resizes && blocked.differences.is_empty() {
            let mut repairs = release_round_trips(
                self.before_notes,
                &replay,
                &re_read,
                target,
                &origins,
                &differences,
            )?;
            if repairs.is_empty() {
                if let Some(replacement) = replace_zero_release(
                    self.before_notes,
                    after_notes,
                    &replay,
                    &origins,
                    &differences,
                )? {
                    repairs.extend(replacement);
                }
            }
            if !repairs.is_empty() {
                edit_set.edits.extend(repairs);
                match self.replay(
                    edit_set,
                    structural,
                    blocked.clone(),
                    &BTreeMap::new(),
                    false,
                ) {
                    Ok(verified) => return Ok(verified),
                    Err(error) => {
                        if let Error::DeriveUnreachable {
                            differences: remaining,
                        }
                        | Error::DeriveVerificationFailed {
                            differences: remaining,
                        } = &error
                        {
                            differences.sort_unstable();
                            let mut original = differences.iter();
                            if remaining.len() < differences.len()
                                && remaining
                                    .iter()
                                    .all(|item| original.any(|prior| prior == item))
                            {
                                return Err(error);
                            }
                        }
                    }
                }
            }
        }
        // A positive-duration note's strike is fully stated by the normal form.
        // Failure to reproduce it after a successful apply is a verification defect.
        if differences
            .iter()
            .any(|difference| difference.kind == UnreachableKind::Note)
        {
            differences.extend(blocked.differences);
            differences.sort_unstable();
            return Err(Error::DeriveVerificationFailed { differences });
        }
        differences.extend(blocked.differences);
        if matching_locks_strikes {
            differences.sort_unstable();
            return Err(Error::DeriveMatchedStrikeOrder { differences });
        }
        Err(unreachable(differences))
    }
}

fn exchanges_sostenuto_strikes(
    input: &Smf<'_>,
    target: &Smf<'_>,
    difference: &UnreachableDifference,
) -> bool {
    let UnreachableDifference {
        kind: UnreachableKind::EventOrder,
        track: Some(track),
        tick: Some(tick),
    } = *difference
    else {
        return false;
    };
    let (_, before) = events_at_site(&input.tracks[track], tick);
    let (_, after) = events_at_site(&target.tracks[track], tick);
    let (_, before) = departures(&before);
    let (_, after) = departures(&after);
    before.difference(&after).any(|(pair, pedal, note)| {
        *pair == RankedPairKind::SostenutoAndStrike
            && after
                .difference(&before)
                .any(|(new_pair, new_pedal, new_note)| {
                    new_pair == pair && new_pedal == pedal && new_note != note
                })
    })
}

fn replay_precision(replay: &Smf<'_>, target: &Smf<'_>) -> ReplayPrecision {
    // Verification has already checked the header and track structure.
    for (track, (replay, target)) in replay.tracks.iter().zip(&target.tracks).enumerate() {
        let mut replay = events_at_ticks(replay).peekable();
        let mut target = events_at_ticks(target).peekable();
        while let (Some(replayed), Some(wanted)) = (replay.peek(), target.peek()) {
            if replayed != wanted {
                break;
            }
            replay.next();
            target.next();
        }
        if let Some(tick) = replay
            .peek()
            .into_iter()
            .chain(target.peek())
            .map(|&(tick, _)| tick)
            .min()
        {
            return ReplayPrecision::RankEquivalent {
                first_difference: ReplayDifference { track, tick },
            };
        }
    }
    ReplayPrecision::EventForEvent
}

fn unreachable(mut differences: Vec<UnreachableDifference>) -> Error {
    differences.sort_unstable();
    Error::DeriveUnreachable { differences }
}

fn structural_differences(before: &Smf<'_>, after: &Smf<'_>) -> Vec<UnreachableDifference> {
    let mut differences = Vec::new();
    if before.header.format != after.header.format {
        differences.push(UnreachableDifference {
            kind: UnreachableKind::Header,
            track: None,
            tick: None,
        });
    }
    if before.header.timing != after.header.timing {
        differences.push(UnreachableDifference {
            kind: UnreachableKind::Ppq,
            track: None,
            tick: None,
        });
    }
    let tracks = before.tracks.len();
    let target = after.tracks.len();
    for track in tracks.min(target)..tracks.max(target) {
        differences.push(UnreachableDifference {
            kind: UnreachableKind::TrackStructure,
            track: Some(track),
            tick: None,
        });
    }
    differences
}

/// A whole-track permutation changes coordinates, even if erasing and
/// rebuilding the note contents at those track numbers would replay it (#83).
fn reordered_tracks(before: &Smf<'_>, after: &Smf<'_>) -> Vec<UnreachableDifference> {
    // The Tempo relocation exception belongs only to a shared timeline (#90, #138).
    let shared_timeline = [before, after]
        .iter()
        .all(|smf| smf.header.format != midly::Format::Sequential);
    let (before, after) = (&before.tracks, &after.tracks);
    if before.len() != after.len() || before == after {
        return Vec::new();
    }
    let source = track_occurrences(before);
    let target = track_occurrences(after);
    let whole_permutation = source.len() == target.len()
        && source.iter().all(|(track, occurrences)| {
            target
                .get(track)
                .is_some_and(|other| other.len() == occurrences.len())
        });
    let without_tempo = |(_, kind): &(u32, TrackEventKind<'_>)| {
        !matches!(kind, TrackEventKind::Meta(MetaMessage::Tempo(_)))
    };
    let allows_tempo_relocation = |track: usize| {
        shared_timeline
            && events_at_ticks(&before[track])
                .filter(without_tempo)
                .eq(events_at_ticks(&after[track]).filter(without_tempo))
    };

    let mut reordered = Vec::new();
    if whole_permutation {
        if (0..before.len()).all(allows_tempo_relocation) {
            // A Tempo may move between otherwise identical tracks (#90).
            return Vec::new();
        }
        reordered.extend(
            before
                .iter()
                .zip(after)
                .enumerate()
                .filter(|(_, (before, after))| before != after)
                .map(|(track, _)| track),
        );
    } else {
        let mut destinations = vec![None; before.len()];
        for (events, origins) in &source {
            if let ([origin], Some([destination])) =
                (origins.as_slice(), target.get(events).map(Vec::as_slice))
            {
                if origin != destination {
                    destinations[*origin] = Some(*destination);
                }
            }
        }
        let mut visited = vec![false; before.len()];
        for start in 0..before.len() {
            let mut here = Some(start);
            let mut path = Vec::new();
            while let Some(track) = here {
                if std::mem::replace(&mut visited[track], true) {
                    break;
                }
                path.push(track);
                here = destinations[track];
            }
            // Exact, unique matches are injective: a path reaching a cycle
            // has to start within it. Edits on other tracks cannot hide it.
            if here == Some(start) && !path.iter().copied().all(allows_tempo_relocation) {
                reordered.extend(path);
            }
        }
    }

    reordered.sort_unstable();
    reordered
        .into_iter()
        .map(|track| UnreachableDifference {
            kind: UnreachableKind::TrackStructure,
            track: Some(track),
            tick: None,
        })
        .collect()
}

fn track_occurrences<'a, 'm>(
    tracks: &'a [Vec<TrackEvent<'m>>],
) -> HashMap<&'a [TrackEvent<'m>], Vec<usize>> {
    let mut occurrences = HashMap::<_, Vec<_>>::new();
    for (index, track) in tracks.iter().enumerate() {
        occurrences.entry(track.as_slice()).or_default().push(index);
    }
    occurrences
}

/// Address the last statement at each track and Tick, as the tempo Edits
/// do (#90). Earlier statements stay in their written order.
fn derive_tempos(before: &Smf<'_>, after: &Smf<'_>, edits: &mut Vec<Edit>) {
    for (track, (before, after)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        let mut sites = BTreeMap::<_, (Vec<_>, Vec<_>)>::new();
        for (tick, value) in tempos_on_track(before) {
            sites.entry(tick).or_default().0.push(value);
        }
        for (tick, value) in tempos_on_track(after) {
            sites.entry(tick).or_default().1.push(value);
        }
        for (tick, (source, target)) in sites {
            let delete = source.len() == target.len() + 1;
            let remaining = &source[..source.len() - usize::from(delete)];
            let replacement = if remaining == target {
                None
            } else {
                let Some((&value, shadowed)) = target.split_last() else {
                    continue;
                };
                let prior = remaining.split_last().map_or(&[][..], |(_, prefix)| prefix);
                if value == 0 || prior != shadowed {
                    continue;
                }
                Some(value)
            };
            if delete {
                edits.push(Edit::DeleteTempo {
                    track: track as i64,
                    tick: i64::from(tick),
                });
            }
            if let Some(value) = replacement {
                edits.push(Edit::SetTempo {
                    track: track as i64,
                    tick: i64::from(tick),
                    micros_per_quarter: i64::from(value),
                });
            }
        }
    }
}

fn tempos_on_track<'a>(events: &'a [TrackEvent<'_>]) -> impl Iterator<Item = (u32, u32)> + 'a {
    events_at_ticks(events).filter_map(|(tick, event)| match event {
        TrackEventKind::Meta(MetaMessage::Tempo(value)) => Some((tick, value.as_int())),
        _ => None,
    })
}

fn replay_refusal(
    mut differences: Vec<UnreachableDifference>,
    conflicts: impl IntoIterator<Item = Error>,
    notes: &[Note],
) -> Error {
    let mut source = None;
    let mut locations = Vec::new();
    let mut channel_conflicts = HashSet::new();
    for error in conflicts {
        // State and strike checks can find the same conflict from both ends
        // (#83). Distinct relations can share the same reported location.
        if channel_conflict(&error).is_some_and(|conflict| !channel_conflicts.insert(conflict)) {
            continue;
        }
        let location = replay_blocker(&error, notes);
        if let Some((difference, channel)) = location {
            locations.push((difference.tick, difference.track, channel, difference));
        }
        if source.is_none()
            && (location.is_none()
                || matches!(
                    error,
                    Error::ReleaseBehindItsStrike { .. }
                        | Error::StateBehindItsStrikes { .. }
                        | Error::PreparationBehindItsReader { .. }
                        | Error::CarriedStrikeOrder { .. }
                        | Error::StatesOutOfOrder { .. }
                        | Error::NoteEventsLost(_)
                        | Error::CombinedSharedChannelReleaseCoincidence { .. }
                ))
        {
            source = Some(Box::new(error));
        }
    }
    differences.sort_unstable();
    locations.sort_unstable();
    differences.extend(
        locations
            .into_iter()
            .map(|(_, _, _, difference)| difference),
    );
    match source {
        Some(source) => Error::DeriveReplayFailed {
            differences,
            source,
        },
        None => Error::DeriveUnreachable { differences },
    }
}

#[derive(Hash, PartialEq, Eq)]
struct ChannelConflict {
    kind: std::mem::Discriminant<Error>,
    stating: usize,
    other_track: usize,
    tick: u32,
    channel: u8,
    state: String,
}

fn channel_conflict(error: &Error) -> Option<ChannelConflict> {
    let (&stating, &other_track, &tick, &channel, state) = match error {
        Error::StateUnrankedAgainstNotes {
            stating,
            sounding: other_track,
            tick,
            channel,
            state,
        }
        | Error::StatesUnrankedAgainstEachOther {
            stating,
            stated: other_track,
            tick,
            channel,
            state,
            ..
        }
        | Error::ControllerUnrankedAgainstReset {
            stating,
            stated: other_track,
            tick,
            channel,
            state,
        } => (stating, other_track, tick, channel, state),
        _ => return None,
    };
    Some(ChannelConflict {
        kind: std::mem::discriminant(error),
        stating,
        other_track,
        tick,
        channel,
        state: state.clone(),
    })
}

fn replay_blocker(error: &Error, notes: &[Note]) -> Option<(UnreachableDifference, Option<u8>)> {
    let (kind, track, tick, channel) = match error {
        Error::NotesIndistinguishable {
            track,
            second,
            channel,
            ..
        } => (UnreachableKind::Note, *track, *second, Some(*channel)),
        Error::ResizeOutOfRange { id, .. } | Error::NoteReleaseChanged { id, .. } => {
            let note = notes.iter().find(|note| note.id.to_string() == *id)?;
            (
                UnreachableKind::Note,
                note.track,
                note.start + note.duration,
                Some(note.channel),
            )
        }
        Error::CombinedSharedChannelReleaseCoincidence { tick, first, .. } => {
            let note = notes.iter().find(|note| note.id == *first)?;
            (
                UnreachableKind::Unranked,
                note.track,
                *tick,
                Some(note.channel),
            )
        }
        Error::StateUnrankedAgainstNotes {
            stating,
            tick,
            channel,
            ..
        }
        | Error::StatesUnrankedAgainstEachOther {
            stating,
            tick,
            channel,
            ..
        }
        | Error::ControllerUnrankedAgainstReset {
            stating,
            tick,
            channel,
            ..
        } => (UnreachableKind::Unranked, *stating, *tick, Some(*channel)),
        Error::CausalPairUnranked {
            stating,
            tick,
            channel,
            ..
        } => (UnreachableKind::Unranked, *stating, *tick, Some(*channel)),
        Error::TemposUnranked { track, tick, .. } => {
            (UnreachableKind::Unranked, *track, *tick, None)
        }
        Error::ReleaseBehindItsStrike {
            track,
            tick,
            channel,
            ..
        }
        | Error::StateBehindItsStrikes {
            track,
            tick,
            channel,
            ..
        }
        | Error::PreparationBehindItsReader {
            track,
            tick,
            channel,
            ..
        }
        | Error::StrikeAtCut {
            track,
            tick,
            channel,
            ..
        }
        | Error::CarriedStrikeOrder {
            track,
            tick,
            channel,
            ..
        }
        | Error::StatesOutOfOrder {
            track,
            tick,
            channel,
            ..
        } => (UnreachableKind::EventOrder, *track, *tick, Some(*channel)),
        Error::NoteEventsLost(id) => {
            let note = notes.iter().find(|note| note.id.to_string() == *id)?;
            (
                UnreachableKind::Note,
                note.track,
                note.start,
                Some(note.channel),
            )
        }
        _ => return None,
    };
    Some((UnreachableDifference::at(kind, track, tick), channel))
}

#[derive(Clone, Default)]
struct BlockedNotes {
    differences: Vec<UnreachableDifference>,
    source: BTreeSet<(usize, usize)>,
    target: BTreeSet<(usize, usize)>,
    strikes: BTreeSet<(usize, u8, u8, u32)>,
}

impl BlockedNotes {
    fn skip_zero_duration(&mut self, source: Option<&Note>, target: &Note) -> bool {
        if target.duration != 0 || source.is_some_and(|note| note.duration == 0) {
            return false;
        }
        self.differences.push(UnreachableDifference::at(
            UnreachableKind::Note,
            target.track,
            target.start,
        ));
        if let Some(note) = source {
            self.source
                .extend([(note.track, note.on_event), (note.track, note.off_event)]);
            self.strikes.insert(strike_address(note));
        }
        self.target.extend([
            (target.track, target.on_event),
            (target.track, target.off_event),
        ]);
        self.strikes.insert(strike_address(target));
        true
    }
}

fn derive_notes(
    before: &[Note],
    after: &[Note],
    matched: Vec<Option<usize>>,
    taken: Vec<bool>,
    edits: &mut Vec<Edit>,
) -> BlockedNotes {
    let mut moved_from = vec![None; after.len()];
    let mut blocked = BlockedNotes::default();
    for (note, target) in before.iter().zip(matched) {
        match target {
            None => edits.push(Edit::DeleteNote {
                id: note.id.clone(),
            }),
            Some(index) if strike_address(&after[index]) == strike_address(note) => {
                let target = &after[index];
                if !blocked.skip_zero_duration(Some(note), target) {
                    change_note(note, target, edits);
                }
            }
            Some(index) => moved_from[index] = Some(note),
        }
    }

    // Moves and additions arrive in target strike order, which decides the
    // occurrence indices of notes that land at the same address (ADR-0002).
    for (index, note) in after.iter().enumerate() {
        if let Some(source) = moved_from[index] {
            if !blocked.skip_zero_duration(Some(source), note) {
                change_note(source, note, edits);
            }
        } else if !taken[index] && !blocked.skip_zero_duration(None, note) {
            edits.push(add_note(note));
        }
    }
    blocked
}

fn add_note(note: &Note) -> Edit {
    Edit::AddNote {
        track: note.track as i64,
        channel: i64::from(note.channel),
        pitch: i64::from(note.pitch),
        start: i64::from(note.start),
        duration: i64::from(note.duration),
        velocity: i64::from(note.velocity),
    }
}

fn change_note(note: &Note, target: &Note, edits: &mut Vec<Edit>) {
    let moved = note.start != target.start;
    let mut resize = (note.duration != target.duration).then(|| Edit::ResizeNote {
        id: note.id.clone(),
        delta_ticks: i64::from(target.duration) - i64::from(note.duration),
    });
    // Resize first when moving the old duration would exceed the Tick range.
    let resize_first = moved && target.start.checked_add(note.duration).is_none();
    if resize_first {
        edits.extend(resize.take());
    }
    if moved {
        edits.push(Edit::MoveNote {
            id: note.id.clone(),
            delta_ticks: i64::from(target.start) - i64::from(note.start),
        });
    }
    if note.pitch != target.pitch {
        edits.push(Edit::TransposeNote {
            id: note.id.clone(),
            semitones: i64::from(target.pitch) - i64::from(note.pitch),
        });
    }
    if target.velocity != note.velocity {
        edits.push(Edit::SetVelocity {
            id: note.id.clone(),
            velocity: i64::from(target.velocity),
        });
    }
    edits.extend(resize);
}

#[derive(Default)]
struct ChannelValues {
    before: Vec<u8>,
    after: Vec<(usize, u8)>,
}

/// The statement in force is last at its address (#87).
fn derive_channel_state(
    before: &Smf<'_>,
    after: &Smf<'_>,
    corrections: &BTreeMap<ChannelAddress, ChannelCorrection>,
    edits: &mut Vec<Edit>,
) -> BTreeMap<ChannelAddress, u8> {
    let mut carried = BTreeMap::new();
    for (track, (before, after)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        let mut addresses = BTreeMap::<_, ChannelValues>::new();
        for (tick, event) in events_at_ticks(before) {
            if let Some((statement, value)) = channel_statement(&event) {
                addresses
                    .entry((tick, statement))
                    .or_default()
                    .before
                    .push(value);
            }
        }
        for (position, (tick, event)) in events_at_ticks(after).enumerate() {
            if let Some((statement, value)) = channel_statement(&event) {
                addresses
                    .entry((tick, statement))
                    .or_default()
                    .after
                    .push((position, value));
            }
        }

        let mut kept = BTreeMap::new();
        for (&(tick, statement), values) in &addresses {
            if let ([before], [(_, after)]) = (values.before.as_slice(), values.after.as_slice()) {
                if before == after && !corrections.contains_key(&(track, tick, statement)) {
                    kept.entry(statement).or_insert(tick);
                }
            }
        }
        let mut sets = Vec::new();
        let mut removed = BTreeMap::<_, VecDeque<_>>::new();
        for ((tick, statement), ChannelValues { before, after }) in addresses {
            if before.len() == 2 && after.is_empty() {
                if let (ChannelState::Controller(controller), Some(&from)) =
                    (statement.state, kept.get(&statement))
                {
                    // Delete the last statement, then replace the revealed
                    // one by moving a kept statement out and back (#135).
                    edits.push(Edit::DeleteController {
                        track: track as i64,
                        tick: i64::from(tick),
                        channel: i64::from(statement.channel),
                        controller: i64::from(controller),
                    });
                    edits.extend(controller_round_trip(
                        track as i64,
                        i64::from(from),
                        i64::from(statement.channel),
                        i64::from(controller),
                        tick,
                    ));
                    continue;
                }
            }

            let delete = match statement.state {
                ChannelState::Controller(number) if before.len() == after.len() + 1 => Some(number),
                _ => None,
            };
            let remaining = &before[..before.len() - usize::from(delete.is_some())];
            let correction = corrections.get(&(track, tick, statement));
            let replacement =
                if let Some((&(position, value), target_shadowed)) = after.split_last() {
                    let shadowed = remaining.split_last().map_or(&[][..], |(_, prefix)| prefix);
                    if !shadowed
                        .iter()
                        .copied()
                        .eq(target_shadowed.iter().map(|&(_, value)| value))
                    {
                        continue;
                    }
                    (remaining.last() != Some(&value) || correction.is_some())
                        .then_some((position, value))
                } else {
                    if !remaining.is_empty() {
                        continue;
                    }
                    None
                };

            // Removing the last Controller can expose a statement to set (#120).
            if let Some(controller) = delete {
                if replacement.is_none() && crate::rank::prepares_controller(controller) {
                    let value = *before.last().expect("the deleted Controller was stated");
                    removed
                        .entry((statement, value))
                        .or_default()
                        .push_back((tick, edits.len()));
                }
                edits.push(Edit::DeleteController {
                    track: track as i64,
                    tick: i64::from(tick),
                    channel: i64::from(statement.channel),
                    controller: i64::from(controller),
                });
            }
            if let Some((position, value)) = replacement {
                let held = if delete.is_none() { remaining.len() } else { 0 };
                sets.push((
                    position,
                    tick,
                    statement,
                    value,
                    held,
                    remaining.last().copied(),
                ));
            }
        }

        // When several statements land at one Tick, apply places them in the
        // order the Edit Set asks for. Read that order from the target.
        sets.sort_unstable_by_key(|&(position, ..)| position);
        let mut moved = BTreeSet::new();
        for (_, tick, statement, value, held, previous) in sets {
            // Setting an occupied Controller keeps its Rank. Moving the
            // removed statement places it before its reader (#120).
            let correction = corrections.get(&(track, tick, statement));
            if let ChannelState::Controller(controller) = statement.state {
                let rpn_selector = matches!(controller, 100 | 101);
                if held > 0 && correction == Some(&ChannelCorrection::Restate) {
                    let sources = removed.entry((statement, value)).or_default();
                    let source = if rpn_selector || sources.len() == 1 {
                        sources.pop_front()
                    } else {
                        None
                    };
                    if let Some((from, deletion)) = source {
                        moved.insert(deletion);
                        edits.push(Edit::MoveController {
                            track: track as i64,
                            tick: i64::from(from),
                            channel: i64::from(statement.channel),
                            controller: i64::from(controller),
                            delta_ticks: i64::from(tick) - i64::from(from),
                        });
                        continue;
                    }
                }
                // The return leg must leave no shadowed statement to replace.
                // Keep the existing order-only damper, RPN and portamento replays (#143).
                let repairs_order = correction == Some(&ChannelCorrection::MoveDamper)
                    || rpn_selector
                    || controller == crate::rank::PORTAMENTO;
                if let (1, Some(previous)) = (held, previous) {
                    if previous != value || repairs_order {
                        carried.insert((track, tick, statement), previous);
                    }
                }
            }
            edits.push(set_channel_state(track, tick, statement, value));
        }
        for index in moved.into_iter().rev() {
            edits.remove(index);
        }
    }
    carried
}

fn channel_statement(event: &TrackEventKind<'_>) -> Option<(Statement, u8)> {
    let statement = stated_by(event)?;
    if matches!(statement.state, ChannelState::Controller(number) if number >= FIRST_CHANNEL_MODE) {
        return None;
    }
    Some((statement, valued(event)?))
}

fn set_channel_state(track: usize, tick: u32, statement: Statement, value: u8) -> Edit {
    let track = track as i64;
    let tick = i64::from(tick);
    let channel = i64::from(statement.channel);
    let value = i64::from(value);
    match statement.state {
        ChannelState::Program => Edit::SetProgram {
            track,
            channel,
            tick,
            program: value,
        },
        ChannelState::Controller(controller) => Edit::SetController {
            track,
            channel,
            controller: i64::from(controller),
            tick,
            value,
        },
    }
}

type ChannelAddress = (usize, u32, Statement);
type EventAddress = (UnreachableKind, u8, u8);

#[derive(PartialEq, Eq)]
enum ChannelCorrection {
    Restate,
    MoveDamper,
}

/// A changed neighbour can need to return along with the mismatched pair (#143).
fn related_controller_placements(
    target: &Smf<'_>,
    misplaced: &BTreeSet<ChannelAddress>,
    links: &BTreeSet<ChannelAddress>,
    carried: &BTreeMap<ChannelAddress, u8>,
) -> BTreeSet<ChannelAddress> {
    let mut placements = misplaced.clone();
    let sites: BTreeSet<_> = misplaced
        .iter()
        .map(|&(track, tick, _)| (track, tick))
        .collect();
    for (track, tick) in sites {
        let (_, target_events) = events_at_site(&target.tracks[track], tick);
        let candidates = target_events.into_iter().filter_map(|event| {
            let (statement, value) = channel_statement(&event)?;
            let address = (track, tick, statement);
            (links.contains(&address) || carried.get(&address).is_some_and(|&old| old != value))
                .then_some((address, event))
        });
        let (mut placed, mut pending): (Vec<_>, Vec<_>) =
            candidates.partition(|(address, _)| placements.contains(address));
        let mut next = 0;
        while let Some(&(_, event)) = placed.get(next) {
            pending.retain(|&(address, other)| {
                if crate::rank::midi_rank_pair(&event, &other).is_some() {
                    // A mismatched reader can link two changed Controllers (#143).
                    if carried.contains_key(&address) {
                        placements.insert(address);
                    }
                    placed.push((address, other));
                    false
                } else {
                    true
                }
            });
            next += 1;
        }
    }
    placements
}

/// Leave a changed statement in place if `apply` would move it away from
/// its target Rank on return, such as a selector written after a data reader.
fn controller_placements_at_target_rank(
    target: &Smf<'_>,
    addresses: &BTreeSet<ChannelAddress>,
) -> BTreeSet<ChannelAddress> {
    let sites: BTreeSet<_> = addresses
        .iter()
        .map(|&(track, tick, _)| (track, tick))
        .collect();
    let mut placeable = BTreeSet::new();
    for (track, tick) in sites {
        let events = &target.tracks[track];
        let (first, at_tick) = events_at_site(events, tick);
        let wanted = Rewrite::of(&events[first..first + at_tick.len()]);
        for (index, kind) in at_tick.iter().enumerate() {
            let Some(statement) = stated_by(kind) else {
                continue;
            };
            let address = (track, tick, statement);
            if addresses.contains(&address)
                && wanted
                    .state_precedes_its_readers(track, index, statement)
                    .is_ok()
            {
                placeable.insert(address);
            }
        }
    }
    placeable
}

/// Move and return a changed statement with its input origin intact (#143).
fn add_controller_round_trips(
    edit_set: &EditSet,
    addresses: &BTreeSet<ChannelAddress>,
    carried: &BTreeMap<ChannelAddress, u8>,
    takes: &[&Smf<'_>],
) -> EditSet {
    let mut edits = Vec::with_capacity(edit_set.edits.len() + 2 * addresses.len());
    let mut vacant_ticks = BTreeMap::new();
    for edit in &edit_set.edits {
        if let Edit::SetController {
            track,
            channel,
            controller,
            tick,
            value,
        } = *edit
        {
            let statement = Statement::controller(channel as u8, controller as u8);
            let address = (track as usize, tick as u32, statement);
            if addresses.contains(&address) {
                let vacant = vacant_ticks.entry((track, statement)).or_insert_with(|| {
                    let occupied = takes
                        .iter()
                        .flat_map(|take| events_at_ticks(&take.tracks[track as usize]))
                        .filter_map(|(tick, event)| {
                            (stated_by(&event) == Some(statement)).then_some(tick)
                        })
                        .collect();
                    vacant_controller_tick(&occupied)
                });
                if let Some(vacant) = *vacant {
                    edits.extend(controller_round_trip(
                        track, tick, channel, controller, vacant,
                    ));
                    if i64::from(carried[&address]) == value {
                        continue;
                    }
                }
            }
        }
        edits.push(edit.clone());
    }
    EditSet { edits }
}

fn vacant_controller_tick(occupied: &BTreeSet<u32>) -> Option<u32> {
    let mut vacant = 0u32;
    for &tick in occupied {
        if tick != vacant {
            break;
        }
        vacant = vacant.checked_add(1)?;
    }
    Some(vacant)
}

fn controller_round_trip(
    track: i64,
    tick: i64,
    channel: i64,
    controller: i64,
    via: u32,
) -> [Edit; 2] {
    let distance = i64::from(via) - tick;
    [distance, -distance].map(|delta_ticks| Edit::MoveController {
        track,
        channel,
        controller,
        tick,
        delta_ticks,
    })
}

fn planned_state_addresses(edits: &[Edit]) -> BTreeSet<(usize, u32, EventAddress)> {
    let mut addresses: BTreeSet<_> = edits
        .iter()
        .filter_map(|edit| {
            let (track, tick, kind, channel, parameter) = match *edit {
                Edit::SetController {
                    track,
                    tick,
                    channel,
                    controller,
                    ..
                }
                | Edit::DeleteController {
                    track,
                    tick,
                    channel,
                    controller,
                } => (
                    track,
                    tick,
                    UnreachableKind::Controller,
                    channel,
                    controller,
                ),
                Edit::SetProgram {
                    track,
                    tick,
                    channel,
                    ..
                } => (track, tick, UnreachableKind::Program, channel, 0),
                Edit::SetTempo { track, tick, .. } | Edit::DeleteTempo { track, tick } => {
                    (track, tick, UnreachableKind::Tempo, 0, 0)
                }
                _ => return None,
            };
            Some((
                track as usize,
                tick as u32,
                (kind, channel as u8, parameter as u8),
            ))
        })
        .collect();
    for edit in edits {
        if let Edit::MoveController {
            track,
            channel,
            controller,
            tick,
            delta_ticks,
        } = *edit
        {
            let address = (UnreachableKind::Controller, channel as u8, controller as u8);
            addresses.extend(
                [tick, tick + delta_ticks].map(|tick| (track as usize, tick as u32, address)),
            );
        }
    }
    addresses
}

/// Read new counter-rule pairs and repairs of existing pairs independently
/// of apply: an authored Edit Set can also land a new counter-rule pair (#91).
fn rank_changes(
    before: &Smf<'_>,
    after: &Smf<'_>,
) -> (BTreeMap<ChannelAddress, ChannelCorrection>, Vec<NewOrder>) {
    let mut corrections = BTreeMap::new();
    let mut refusals = Vec::new();
    let readings = LazyCell::new(|| [before, after].map(ContextReadings::read));
    for (track, (source, target)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        for (tick, [mine, theirs]) in event_sites(source, target, |_, _, _, _| true) {
            let (old_events, new_events) = (mine.events.as_slice(), theirs.events.as_slice());
            if old_events == new_events {
                continue;
            }
            let gm_before = statements_before_gm_reset(old_events);
            let gm_after = statements_before_gm_reset(new_events);
            corrections.extend(
                gm_before
                    .difference(&gm_after)
                    .map(|&statement| ((track, tick, statement), ChannelCorrection::Restate)),
            );
            let reset_before = reset_controllers(old_events);
            let reset_after = reset_controllers(new_events);
            corrections.extend(
                reset_before
                    .difference(&reset_after)
                    .map(|&statement| ((track, tick, statement), ChannelCorrection::Restate)),
            );
            let (source_positions, old) = departures(old_events);
            let (target_positions, new) = departures(new_events);
            let same_payloads = LazyCell::new(|| {
                old_events.len() == new_events.len()
                    && event_counts(old_events, new_events)
                        .values()
                        .all(|(old, new)| old == new)
            });
            let equivalent = |departure: &Departure| {
                departure.0.has_contextual_reader()
                    && *same_payloads
                    && departure_positions(departure, [&source_positions, &target_positions])
                        .is_some_and(|positions| {
                            equivalent_departure(
                                departure.0,
                                (track, tick),
                                [&mine, &theirs],
                                positions,
                                || [&readings[0], &readings[1]],
                            )
                        })
            };
            let pairs: Vec<_> = new
                .difference(&old)
                .filter(|departure| {
                    departure.0.has_placement_convention() && !equivalent(departure)
                })
                .copied()
                .collect();
            if !pairs.is_empty() {
                refusals.push(NewOrder { track, tick, pairs });
            }
            for &(pair, governing, governed) in old
                .difference(&new)
                .filter(|departure| !equivalent(departure))
            {
                let move_damper = pair == RankedPairKind::DamperAfterRelease;
                let can_correct = pair.is_preparation()
                    || pair == RankedPairKind::ProgramBeforeStrike
                    || move_damper;
                if !can_correct
                    || !target_positions.contains_key(&governing)
                    || !target_positions.contains_key(&governed)
                {
                    continue;
                }
                let event = TrackEventKind::Midi {
                    channel: midly::num::u4::new(governing.channel),
                    message: governing.message,
                };
                if let Some((statement, _)) = channel_statement(&event) {
                    // A damper Edit addresses the last one at the Tick.
                    if move_damper
                        && new_events[target_positions[&governing] + 1..]
                            .iter()
                            .any(|event| stated_by(event) == Some(statement))
                    {
                        continue;
                    }
                    let address = (track, tick, statement);
                    if move_damper {
                        corrections
                            .entry(address)
                            .or_insert(ChannelCorrection::MoveDamper);
                    } else {
                        corrections.insert(address, ChannelCorrection::Restate);
                    }
                }
            }
        }
    }
    corrections.extend(
        crate::rank::history_order_changes(before, after)
            .into_iter()
            .filter(|order| {
                order.pair == RankedPairKind::PortamentoAndStrike && order.after_state_first
            })
            .map(|order| {
                let address = (
                    order.track,
                    order.tick,
                    Statement::controller(order.channel, crate::rank::PORTAMENTO),
                );
                (address, ChannelCorrection::Restate)
            }),
    );
    (corrections, refusals)
}

fn statements_before_gm_reset(events: &[TrackEventKind<'_>]) -> BTreeSet<Statement> {
    let mut completions = gm_system_on_completions(events.iter().copied().map(|event| (0, event)))
        .into_iter()
        .rev()
        .peekable();
    let mut overwritten = BTreeSet::new();
    if completions.peek().is_none() {
        return overwritten;
    }
    let mut seen = BTreeSet::new();
    let mut reset = None;
    for (index, event) in events.iter().enumerate().rev() {
        if let Some((_, payload)) = completions.next_if(|(completion, _)| *completion == index) {
            if reset.is_none() || payload[1] == 0x7f {
                reset = Some(payload);
            }
        }
        let TrackEventKind::Midi { message, .. } = *event else {
            continue;
        };
        let Some(statement) = stated_by(event) else {
            continue;
        };
        if seen.insert(statement)
            && reset
                .as_deref()
                .is_some_and(|payload| crate::rank::gm_system_on_resets(payload, message))
        {
            overwritten.insert(statement);
        }
    }
    overwritten
}

struct NewOrder {
    track: usize,
    tick: u32,
    pairs: Vec<Departure>,
}

impl NewOrder {
    fn location(&self) -> UnreachableDifference {
        UnreachableDifference::at(UnreachableKind::EventOrder, self.track, self.tick)
    }

    /// A changed address can still refer to the same carried pair (#120).
    fn carried(&self, input: &Smf<'_>, replay: &Smf<'_>, origins: &Origins) -> bool {
        let (first_input, input_events) = events_at_site(&input.tracks[self.track], self.tick);
        let (first_replay, replay_events) = events_at_site(&replay.tracks[self.track], self.tick);
        let (input_positions, input_pairs) = departures(&input_events);
        let (replay_positions, replay_pairs) = departures(&replay_events);
        let carried: HashSet<_> = input_pairs
            .into_iter()
            .map(|(kind, a, b)| {
                (
                    kind,
                    first_input + input_positions[&a],
                    first_input + input_positions[&b],
                )
            })
            .collect();
        self.pairs.iter().all(|&pair @ (kind, a, b)| {
            if !replay_pairs.contains(&pair) {
                return false;
            }
            let source = |event| origins[self.track][first_replay + replay_positions[&event]];
            match (source(a), source(b)) {
                (Some(a), Some(b)) => carried.contains(&(kind, a, b)),
                _ => false,
            }
        })
    }
}

fn events_at_site<'a>(track: &[TrackEvent<'a>], tick: u32) -> (usize, Vec<TrackEventKind<'a>>) {
    let mut events = events_at_ticks(track)
        .enumerate()
        .skip_while(|&(_, (at, _))| at < tick)
        .take_while(|&(_, (at, _))| at == tick)
        .peekable();
    let first = events.peek().map_or(0, |&(index, _)| index);
    (first, events.map(|(_, (_, event))| event).collect())
}

/// Existing releases can be placed at the front of their Tick in reverse
/// order by taking them away and returning them (#120, #121).
fn release_round_trips(
    before_notes: &[Note],
    replay: &Take,
    replay_smf: &Smf<'_>,
    target: &Smf<'_>,
    origins: &Origins,
    differences: &[UnreachableDifference],
) -> Result<Vec<Edit>> {
    let sites: BTreeSet<_> = differences
        .iter()
        .filter(|difference| {
            matches!(
                difference.kind,
                UnreachableKind::EventOrder
                    | UnreachableKind::Uncompared(Uncompared::ReleaseVelocity)
            )
        })
        .filter_map(|difference| difference.track.zip(difference.tick))
        .collect();
    if sites.is_empty() {
        return Ok(Vec::new());
    }

    let originals: HashMap<_, _> = before_notes
        .iter()
        .map(|note| ((note.track, note.off_event), &note.id))
        .collect();
    let releases: HashMap<_, _> = replay
        .notes()?
        .into_iter()
        .filter_map(|note| {
            let origin = origins[note.track][note.off_event]?;
            let id = originals.get(&(note.track, origin))?;
            let round_trip = if note.start + note.duration < u32::MAX {
                ReleaseRoundTrip::Resize(1)
            } else if note.duration > 1 {
                ReleaseRoundTrip::Resize(-1)
            } else {
                ReleaseRoundTrip::MoveEarlier
            };
            (note.duration > 0).then_some(((note.track, note.off_event), (*id, round_trip)))
        })
        .collect();

    let mut edits = Vec::new();
    for (track, tick) in sites {
        let (first, current) = events_at_site(&replay_smf.tracks[track], tick);
        let (_, wanted) = events_at_site(&target.tracks[track], tick);
        // Placing a release must leave causal pairs without a convention as
        // written (ADR-0008, #98).
        let (_, old_order) = departures(&current);
        let (_, new_order) = departures(&wanted);
        if old_order
            .symmetric_difference(&new_order)
            .any(|(pair, _, _)| !pair.has_placement_convention())
        {
            continue;
        }
        let has_same_rank = |candidate: &[TrackEventKind<'_>]| {
            let mut take = replay_smf.clone();
            for (event, kind) in take.tracks[track][first..][..candidate.len()]
                .iter_mut()
                .zip(candidate)
            {
                event.kind = *kind;
            }
            !crate::rank::history_order_changes(&take, target)
                .iter()
                .any(|order| order.track == track && order.tick == tick)
        };
        let Some(indices) = releases_to_front(
            &current,
            &wanted,
            |index| releases.contains_key(&(track, first + index)),
            has_same_rank,
        ) else {
            continue;
        };
        for index in indices.into_iter().rev() {
            let (id, round_trip) = releases[&(track, first + index)];
            match round_trip {
                ReleaseRoundTrip::Resize(delta) => {
                    edits.extend([delta, -delta].map(|delta_ticks| Edit::ResizeNote {
                        id: id.clone(),
                        delta_ticks,
                    }))
                }
                ReleaseRoundTrip::MoveEarlier => {
                    edits.extend([-1, 1].map(|delta_ticks| Edit::MoveNote {
                        id: id.clone(),
                        delta_ticks,
                    }))
                }
            }
        }
    }
    Ok(edits)
}

#[derive(Clone, Copy)]
enum ReleaseRoundTrip {
    Resize(i64),
    MoveEarlier,
}

fn releases_to_front<'a>(
    current: &[TrackEventKind<'a>],
    wanted: &[TrackEventKind<'a>],
    can_move: impl Fn(usize) -> bool,
    has_same_rank: impl Fn(&[TrackEventKind<'a>]) -> bool,
) -> Option<Vec<usize>> {
    if current.len() != wanted.len() {
        return None;
    }
    let wanted_notes = note_messages_at(wanted);
    let mut remaining: Vec<_> = current.iter().copied().enumerate().collect();
    let mut placed = Vec::new();
    for event in wanted {
        let candidate: Vec<_> = placed
            .iter()
            .map(|&index: &usize| current[index])
            .chain(remaining.iter().map(|&(_, event)| event))
            .collect();
        if candidate == wanted
            || (note_messages_at(&candidate) == wanted_notes
                && differences_at(&candidate, wanted, |_| {}, |_, _| false).is_empty()
                && has_same_rank(&candidate))
        {
            return Some(placed);
        }
        // A written event that cannot move can still commute with a release
        // that will be placed before it by the replay (#135).
        if let Some(position) = remaining
            .iter()
            .position(|&(source, kind)| kind == *event && can_move(source))
        {
            placed.push(remaining.remove(position).0);
        }
    }
    None
}

fn replace_zero_release(
    before: &[Note],
    after: &[Note],
    replay: &Take,
    origins: &Origins,
    differences: &[UnreachableDifference],
) -> Result<Option<[Edit; 2]>> {
    let [UnreachableDifference {
        kind: UnreachableKind::Uncompared(Uncompared::ReleaseVelocity),
        track: Some(track),
        tick: Some(tick),
    }] = differences
    else {
        return Ok(None);
    };
    for note in replay.notes()? {
        if note.track != *track
            || note.start + note.duration != *tick
            || !note.release_velocity.is_some_and(|velocity| velocity != 0)
        {
            continue;
        }
        let Some(target) = after
            .iter()
            .find(|target| target.id == note.id && target.release_velocity == Some(0))
        else {
            continue;
        };
        let Some(release) = origins[note.track][note.off_event] else {
            continue;
        };
        if let Some(original) = before
            .iter()
            .find(|original| original.track == note.track && original.off_event == release)
        {
            return Ok(Some([
                Edit::DeleteNote {
                    id: original.id.clone(),
                },
                add_note(target),
            ]));
        }
    }
    Ok(None)
}

/// Keep the full strike and release messages in order at each note address.
fn note_messages_at<'a>(
    events: &[TrackEventKind<'a>],
) -> BTreeMap<EventAddress, Vec<TrackEventKind<'a>>> {
    let mut notes = BTreeMap::<_, Vec<_>>::new();
    for &event in events {
        let address = event_address(event);
        if matches!(
            address.0,
            UnreachableKind::Note | UnreachableKind::Uncompared(Uncompared::ReleaseVelocity)
        ) {
            notes.entry(address).or_default().push(event);
        }
    }
    notes
}

/// Even with equal event multisets, repeated notes can pair differently.
fn note_order_differences(
    replay: &Take,
    replay_smf: &Smf<'_>,
    target_notes: &[Note],
    target_smf: &Smf<'_>,
    blocked: &BlockedNotes,
    differences: &mut Vec<UnreachableDifference>,
) -> Result<()> {
    let replay_notes = replay.notes()?;
    let replay_by_id: HashMap<_, _> = replay_notes.iter().map(|note| (&note.id, note)).collect();
    for target in target_notes {
        // An omitted strike can change the occurrence indices at its address.
        if blocked.strikes.contains(&strike_address(target)) {
            continue;
        }
        let Some(replayed) = replay_by_id.get(&target.id) else {
            continue;
        };
        let (kind, tick) =
            if (target.velocity, target.duration) != (replayed.velocity, replayed.duration) {
                (UnreachableKind::Note, target.start)
            } else if target_smf.tracks[target.track][target.off_event].kind
                != replay_smf.tracks[replayed.track][replayed.off_event].kind
            {
                (
                    UnreachableKind::Uncompared(Uncompared::ReleaseVelocity),
                    target.start + target.duration,
                )
            } else {
                continue;
            };
        let difference = UnreachableDifference::at(kind, target.track, tick);
        if !differences.contains(&difference) {
            differences.push(difference);
        }
    }
    Ok(())
}

type EventSites<'a> = BTreeMap<u32, [EventsAt<'a>; 2]>;

#[derive(Default)]
struct EventsAt<'a> {
    events: Vec<TrackEventKind<'a>>,
    sources: Vec<usize>,
}

fn departure_positions(
    &(_, first, second): &Departure,
    [before, after]: [&HashMap<RankedEvent, usize>; 2],
) -> Option<[[usize; 2]; 2]> {
    Some([
        [*before.get(&first)?, *before.get(&second)?],
        [*after.get(&first)?, *after.get(&second)?],
    ])
}

fn equivalent_departure<'a>(
    pair: RankedPairKind,
    site: (usize, u32),
    events: [&EventsAt<'_>; 2],
    positions: [[usize; 2]; 2],
    readings: impl FnOnce() -> [&'a ContextReadings; 2],
) -> bool {
    let readers = [0, 1].map(|side| {
        let [first, second] = positions[side];
        ContextualReader::at(
            pair,
            site,
            [events[side].events[first], events[side].events[second]],
            events[side].sources[second],
        )
    });
    crate::rank::equivalent_contextual_read(readers, readings)
}

fn event_sites<'a>(
    before: &[TrackEvent<'a>],
    after: &[TrackEvent<'a>],
    include: impl Fn(bool, usize, u32, TrackEventKind<'_>) -> bool,
) -> EventSites<'a> {
    let mut sites = EventSites::new();
    for (side, track) in [before, after].into_iter().enumerate() {
        for (index, (tick, event)) in events_at_ticks(track).enumerate() {
            if include(side == 0, index, tick, event) {
                let site = &mut sites.entry(tick).or_default()[side];
                site.events.push(event);
                site.sources.push(index);
            }
        }
    }
    sites
}

/// Compare re-read events by absolute Tick: a note Edit changes its
/// neighbours' delta times even when those events themselves stay put.
fn event_differences(
    before: &Smf<'_>,
    after: &Smf<'_>,
    include: impl Fn(bool, usize, usize, u32, TrackEventKind<'_>) -> bool,
    mut controller_out_of_order: impl FnMut(usize, u32, Statement),
) -> Vec<UnreachableDifference> {
    let mut differences = Vec::new();
    let readings = LazyCell::new(|| [before, after].map(ContextReadings::read));
    for (track, (source, target)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        for (tick, [mine, theirs]) in event_sites(source, target, |source, index, tick, event| {
            include(source, track, index, tick, event)
        }) {
            if mine.events == theirs.events {
                continue;
            }
            for kind in differences_at(
                &mine.events,
                &theirs.events,
                |statement| {
                    controller_out_of_order(track, tick, statement);
                },
                |pair, positions| {
                    equivalent_departure(pair.0, (track, tick), [&mine, &theirs], positions, || {
                        [&readings[0], &readings[1]]
                    })
                },
            ) {
                differences.push(UnreachableDifference::at(kind, track, tick));
            }
        }
    }
    differences.extend(
        crate::uncompared::written_order_changes(before, after)
            .into_iter()
            .map(|(track, site)| {
                UnreachableDifference::at(UnreachableKind::Uncompared(site.kind), track, site.tick)
            }),
    );
    differences.extend(
        crate::uncompared::split_sysex_changes(before, after)
            .into_iter()
            .map(|(track, tick)| {
                UnreachableDifference::at(UnreachableKind::SysExOrder, track, tick)
            }),
    );
    differences.extend(
        crate::uncompared::system_order_changes(before, after)
            .into_iter()
            .map(|(track, tick, pair)| {
                let kind = match pair {
                    crate::uncompared::SystemOrder::ResetAndStatement => {
                        UnreachableKind::SysExOrder
                    }
                    crate::uncompared::SystemOrder::EscapeAndChannel => UnreachableKind::EventOrder,
                };
                UnreachableDifference::at(kind, track, tick)
            }),
    );
    for order in crate::rank::history_order_changes(before, after) {
        if order.pair == RankedPairKind::PortamentoAndStrike {
            controller_out_of_order(
                order.track,
                order.tick,
                Statement::controller(order.channel, crate::rank::PORTAMENTO),
            );
        }
        let difference =
            UnreachableDifference::at(UnreachableKind::EventOrder, order.track, order.tick);
        if !differences.contains(&difference) {
            differences.push(difference);
        }
    }
    differences
}

fn events_at_ticks<'a, 'b>(
    track: &'a [TrackEvent<'b>],
) -> impl Iterator<Item = (u32, TrackEventKind<'b>)> + 'a
where
    'b: 'a,
{
    track.iter().scan(0, |tick, event| {
        *tick += event.delta.as_int();
        Some((*tick, event.kind))
    })
}

fn differences_at<'a>(
    before: &[TrackEventKind<'a>],
    after: &[TrackEventKind<'a>],
    mut controller_out_of_order: impl FnMut(Statement),
    equivalent: impl Fn(&Departure, [[usize; 2]; 2]) -> bool,
) -> Vec<UnreachableKind> {
    // Cancel equal events first, including duplicate statements at a site.
    let counts = event_counts(before, after);

    let mut addressed = BTreeMap::<_, (usize, usize)>::new();
    for (&event, &(before, after)) in &counts {
        if before != after {
            let totals = addressed.entry(event_address(event)).or_default();
            totals.0 += before.saturating_sub(after);
            totals.1 += after.saturating_sub(before);
        }
    }
    let same_payloads = addressed.is_empty();
    let mut differences = Vec::new();
    for ((kind, _, _), (removed, added)) in addressed {
        differences.extend(std::iter::repeat_n(kind, removed.max(added)));
    }

    if sysex_order_changed_at_tick(before, after) {
        differences.push(UnreachableKind::SysExOrder);
    }

    // The common events can change order even where another event was added
    // or removed. Compare only the occurrences present on both sides.
    let common: HashMap<_, _> = counts
        .into_iter()
        .map(|(event, (before, after))| (event, before.min(after)))
        .collect();
    let before = common_events(before, common.clone());
    let after = common_events(after, common);
    if before != after {
        let channel_differences = channel_order_differences(&before, &after);
        let controller_order_reported = channel_differences.contains(&UnreachableKind::Controller);
        differences.extend(channel_differences);
        let (before_positions, before_orders) = departures(&before);
        let (after_positions, after_orders) = departures(&after);
        let mut changed = before_orders
            .symmetric_difference(&after_orders)
            .filter(|departure| {
                // The Controller refusal already reports this value difference.
                (departure.0 != RankedPairKind::ControllerResetOrder || !controller_order_reported)
                    && !(same_payloads
                        && departure.0.has_contextual_reader()
                        && departure_positions(departure, [&before_positions, &after_positions])
                            .is_some_and(|positions| equivalent(departure, positions)))
            })
            .peekable();
        if changed.peek().is_some() {
            differences.push(UnreachableKind::EventOrder);
        }
        for &(_, first, second) in changed {
            for event in [first, second] {
                if let MidiMessage::Controller { controller, .. } = event.message {
                    controller_out_of_order(Statement::controller(
                        event.channel,
                        controller.as_int(),
                    ));
                }
            }
        }
    }
    differences
}

fn event_counts<'a>(
    before: &[TrackEventKind<'a>],
    after: &[TrackEventKind<'a>],
) -> HashMap<TrackEventKind<'a>, (usize, usize)> {
    let mut counts = HashMap::<_, (usize, usize)>::new();
    for event in before {
        counts.entry(*event).or_default().0 += 1;
    }
    for event in after {
        counts.entry(*event).or_default().1 += 1;
    }
    counts
}

/// Reordering repeated statements can change their meaning without changing
/// their multiset. The last statement at an address gives the value in force.
fn channel_order_differences<'a>(
    before: &[TrackEventKind<'a>],
    after: &[TrackEventKind<'a>],
) -> Vec<UnreachableKind> {
    fn statements<'a>(
        events: &[TrackEventKind<'a>],
    ) -> BTreeMap<(UnreachableKind, u8, u8), Vec<TrackEventKind<'a>>> {
        let mut addresses = BTreeMap::<_, Vec<_>>::new();
        for &event in events {
            let address = event_address(event);
            if matches!(
                address.0,
                UnreachableKind::Controller
                    | UnreachableKind::Program
                    | UnreachableKind::Tempo
                    | UnreachableKind::Bend
            ) {
                addresses.entry(address).or_default().push(event);
            }
        }
        addresses
    }
    let reset_before = reset_controllers(before);
    let reset_after = reset_controllers(after);
    let before = statements(before);
    let after = statements(after);
    before
        .into_iter()
        .filter(|(address, values)| {
            if after.get(address) != Some(values) {
                return true;
            }
            let (kind, channel, parameter) = *address;
            let statement = Statement::controller(channel, parameter);
            kind == UnreachableKind::Controller
                && reset_before.contains(&statement) != reset_after.contains(&statement)
        })
        .map(|((kind, _, _), _)| kind)
        .collect()
}

/// Controller addresses at this track and Tick whose last statement is
/// followed by an applicable Reset All Controllers (#63, #91, #108).
fn reset_controllers(events: &[TrackEventKind<'_>]) -> BTreeSet<Statement> {
    let mut resets = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut cleared = BTreeSet::new();
    for event in events.iter().rev() {
        let Some(statement) = stated_by(event) else {
            continue;
        };
        match statement.state {
            ChannelState::Controller(RESET_ALL_CONTROLLERS) => {
                resets.insert(statement.channel);
            }
            ChannelState::Controller(number)
                if crate::rank::resets_controller(number)
                    && seen.insert(statement)
                    && resets.contains(&statement.channel) =>
            {
                cleared.insert(statement);
            }
            _ => {}
        }
    }
    cleared
}

fn common_events<'a>(
    events: &[TrackEventKind<'a>],
    mut wanted: HashMap<TrackEventKind<'a>, usize>,
) -> Vec<TrackEventKind<'a>> {
    events
        .iter()
        .copied()
        .filter(|event| {
            let n = wanted.get_mut(event).expect("counts cover every event");
            let found = *n > 0;
            *n = n.saturating_sub(1);
            found
        })
        .collect()
}

/// Group a removed and an added value at the same address as one difference.
fn event_address(event: TrackEventKind<'_>) -> EventAddress {
    if let Some(kind) = uncompared(&event) {
        let kind = match kind {
            Uncompared::EndOfTrack => UnreachableKind::TrackEnd,
            kind => UnreachableKind::Uncompared(kind),
        };
        return (kind, 0, 0);
    }
    match event {
        TrackEventKind::Midi { channel, message } => {
            let (kind, parameter) = match message {
                MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                    (UnreachableKind::Note, key.as_int())
                }
                MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => (
                    UnreachableKind::Uncompared(Uncompared::ReleaseVelocity),
                    key.as_int(),
                ),
                MidiMessage::Controller { controller, .. } => {
                    (UnreachableKind::Controller, controller.as_int())
                }
                MidiMessage::ProgramChange { .. } => (UnreachableKind::Program, 0),
                MidiMessage::PitchBend { .. } => (UnreachableKind::Bend, 0),
                MidiMessage::Aftertouch { .. } | MidiMessage::ChannelAftertouch { .. } => {
                    unreachable!("uncompared classifies aftertouch")
                }
            };
            (kind, channel.as_int(), parameter)
        }
        TrackEventKind::Meta(MetaMessage::Tempo(_)) => (UnreachableKind::Tempo, 0, 0),
        _ => unreachable!("uncompared classifies non-tempo meta and system events"),
    }
}

/// The file derivation's outcome and the coordinate settings it reports.
#[derive(Debug)]
pub struct DerivationReport {
    pub tolerance_ticks: u32,
    pub rescaling: Option<Rescaling>,
    pub result: Result<()>,
}

/// Open both Takes read-only and write the verified account to a different file.
pub fn derive_to_edit_set(
    before: &Path,
    after: &Path,
    output: &Path,
    tolerance_ticks: u32,
) -> DerivationReport {
    derive_to_edit_set_with_receipt(before, after, output, tolerance_ticks).0
}

/// Write the verified Edit Set and return its receipt once the write succeeds.
pub fn derive_to_edit_set_with_receipt(
    before: &Path,
    after: &Path,
    output: &Path,
    tolerance_ticks: u32,
) -> (DerivationReport, Option<DerivationReceipt>) {
    let mut rescaling = None;
    let mut tolerance_used = tolerance_ticks;
    let mut receipt = None;
    let result = (|| {
        if same_file(before, output) || same_file(after, output) {
            return Err(Error::DeriveWriteInPlace(output.to_path_buf()));
        }
        let (derived, verified) =
            match derive_with_receipt(&Take::read(before)?, &Take::read(after)?, tolerance_ticks) {
                Err(Error::DeriveAfterRescaling {
                    rescaling: applied,
                    source,
                }) => {
                    rescaling = Some(applied);
                    return Err(*source);
                }
                result => result?,
            };
        rescaling = derived.rescaling;
        tolerance_used = derived.tolerance_ticks;
        let mut bytes = serde_json::to_vec_pretty(&derived.edit_set).expect("Edit Sets serialise");
        bytes.push(b'\n');
        write_atomically(output, &bytes)?;
        receipt = Some(verified);
        Ok(())
    })();
    (
        DerivationReport {
            tolerance_ticks: tolerance_used,
            rescaling,
            result,
        },
        receipt,
    )
}
