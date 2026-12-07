use crate::error::{Error, Result};
use crate::note::{match_notes, AmbiguousNoteMatch, Note, NoteId, NoteMatching, StackedNoteMatch};
use crate::program::{Bank, BankValue, ProgramHistory, ProgramSelection};
use crate::rank::{RankDisagreement, UnrankedSite};
use crate::take::{Take, Tempo};
use serde::Serialize;
use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::Arc;

/// What differs between two Takes, in the Piece's terms.
///
/// A diff never reports Rig differences. Two Takes heard through different
/// soundfonts are the same Take here, which is the point: "the brass sounds
/// wrong" has to stay answerable as either a Piece problem or a Rig problem.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct Diff {
    /// The tolerance this diff was matched with, in Ticks.
    ///
    /// Carried rather than left behind, because it is what decided whether a
    /// note "moved" or was "deleted and re-added" — a diff read next week whose
    /// grouping depended on a number nobody recorded cannot be interrogated,
    /// which is the same reason `play` states its Rig. It is not a difference,
    /// so it has no bearing on `is_empty`.
    pub tolerance_ticks: u32,
    /// True when the default sixteenth admits same-Tick matches only (#119).
    pub same_tick_only: bool,
    pub added: Vec<Note>,
    pub removed: Vec<Note>,
    pub changed: Vec<NoteChange>,

    /// The before and after lengths when they differ, including trailing silence (#116).
    pub length_ticks: Option<LengthDifference>,

    /// Where the two Takes put a channel on different Programs. Never a Rig
    /// difference: which Program is selected is in the file, and what it sounds
    /// like is not compared here at all.
    pub programs: Vec<ProgramDifference>,
    /// Where matched strikes read different Programs within their Tick (#147).
    pub program_strikes: Vec<ProgramStrikeDifference>,

    /// Where the two Takes hold different values for a Controller. Never a Rig
    /// difference either, and never a list of events: what is compared is what
    /// is in force (ADR-0007).
    pub controllers: Vec<ControllerDifference>,

    /// The parameter values set by Data Entry and relative messages (#148).
    pub parameters: Vec<crate::ParameterDifference>,

    /// Where the two Takes place a causally-dependent pair of events at one
    /// Tick in the two possible orders — ADR-0008's amendment. Same events,
    /// same Ticks, and a synthesiser that hears two different things.
    pub rank_disagreements: Vec<RankDisagreement>,

    /// Where a Take writes such a pair across two tracks, so that the file
    /// states no order and this comparison could not be made.
    ///
    /// Not a difference, and `is_empty` does not consult it. It is here for the
    /// reason `tolerance_ticks` is: a reader told two Takes agree about ordering
    /// is owed the sites where the question could not be put.
    pub unranked_sites: Vec<UnrankedSite>,
    /// Where the two Takes are at different tempos. Read the same way, and
    /// added for the same reason: until it existed, a Take whose only change was
    /// its tempo made `is_empty` true, so `mid diff` printed "no differences"
    /// and exited 0 about two Takes nobody would mistake for each other by ear.
    /// See #32.
    pub tempos: Vec<TempoDifference>,

    /// Where the two Takes bend a channel differently. The state ADR-0007's
    /// Consequences name as the next one to join, joining. Same hole as tempo
    /// until it existed.
    pub bends: Vec<BendDifference>,
    /// Bend intervals excluded from value comparison, with each side's sources — #42.
    pub unranked_bends: Vec<UnrankedBend>,
    pub unranked_tempos: Vec<crate::UnrankedComparison<Tempo>>,
    /// Tempo comparisons involving at least one candidate set (#117, #137).
    pub tempo_candidate_differences: Vec<TempoCandidateDifference>,
    pub unranked_programs: Vec<UnrankedProgram>,
    pub unranked_program_banks: Vec<UnrankedProgramBank>,
    pub unranked_program_strikes: Vec<UnrankedProgramStrike>,
    pub unranked_controllers: Vec<UnrankedController>,
    /// Channel-state/strike relations, distinct from continuing value conflicts — #42.
    pub unranked_state_sites: Vec<UnrankedStateSite>,

    /// The kinds of content this comparison does not look at in which the two
    /// Takes differ — #62. It also identifies the readings omitted for an
    /// independent sequence, alongside the format and local endpoints (#138).
    /// Known structural differences count in `is_empty`.
    pub not_compared: Vec<crate::NotCompared>,

    /// Whether the two Takes' Bar lines differ, so that a Tick of the after
    /// Take placed in its own would be placed elsewhere than in the before
    /// Take's, which every position is read against — #64. The comparison uses
    /// Ticks and Beats per Bar for every Take with selectable Bars (#116).
    /// Not a difference either, and `is_empty` does not consult it.
    pub bar_lines_differ: bool,

    /// Whether the two Takes read some Tick at different Elapsed times, so
    /// that a Tick of the after Take read against the before Take's tempos, as
    /// every Elapsed time is, may be heard elsewhere in the after Take — #73.
    /// Not a difference, and `is_empty` does not consult it.
    pub elapsed_times_differ: bool,

    /// Controller comparisons involving at least one candidate set (#137).
    pub controller_candidate_differences: Vec<ControllerCandidateDifference>,
    /// Sites with more than one voice assignment at the same total pitch
    /// distance, even where note attributes resolve the choice (#121).
    pub ambiguous_note_matches: Vec<AmbiguousNoteMatch>,
    pub stacked_note_matches: Vec<StackedNoteMatch>,
}

/// The two Takes' lengths in Ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LengthDifference {
    pub before: u32,
    pub after: u32,
}

/// Two Tempo readings, at least one holding unresolved candidates.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct TempoCandidateDifference {
    pub from: u32,
    pub until: Option<u32>,
    pub before: crate::Reading<Tempo>,
    pub after: crate::Reading<Tempo>,
    /// Whether every possible Tempo differs from every one on the other side.
    pub definite: bool,
}

/// An uncomparable Bend interval. An empty side has no value conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct UnrankedBend {
    pub channel: u8,
    pub from: u32,
    pub until: Option<u32>,
    pub before: Vec<crate::Candidate<i16>>,
    pub after: Vec<crate::Candidate<i16>>,
}

/// Program intervals excluded from value comparison — #42.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct UnrankedProgram {
    pub channel: u8,
    #[serde(flatten)]
    pub interval: crate::UnrankedComparison<u8>,
}

/// A Program's selected Bank is not fully determined throughout this interval (#42, #147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct UnrankedProgramBank {
    pub channel: u8,
    pub from: u32,
    pub until: Option<u32>,
    pub before: Option<Bank>,
    pub after: Option<Bank>,
    /// Whether the readings have a byte with no shared possible value.
    pub definite: bool,
}

/// Controller intervals excluded from value comparison — #42. A candidate of
/// `None` is a track whose last word at that Tick is an applicable reset
/// (#63, #158).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct UnrankedController {
    pub channel: u8,
    pub controller: u8,
    #[serde(flatten)]
    pub interval: crate::UnrankedComparison<Option<u8>>,
}

/// Both Controller readings in an interval that has an unresolved side (#137).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ControllerCandidateDifference {
    pub channel: u8,
    pub controller: u8,
    pub from: u32,
    pub until: Option<u32>,
    pub before: crate::Reading<u8, Option<u8>>,
    pub after: crate::Reading<u8, Option<u8>>,
    /// What sent the reset a side reads as; empty, and left out, where that
    /// side is not a reset (#158).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub before_reset_sources: Vec<crate::ResetSource>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after_reset_sources: Vec<crate::ResetSource>,
    /// Whether the readings have no value or reset in common.
    pub definite: bool,
}

/// A Channel-state/strike site present in either Take; not a value interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct UnrankedStateSite {
    pub site: UnrankedAcross,
    pub in_before: bool,
    pub in_after: bool,
}

/// An unranked site as two Takes read it: `Unranked`'s fields, with each
/// track's names as each Take states them.
///
/// One site, however the two Takes name its tracks. It is the same site by its
/// tracks' numbers, as a ranked statement is, and each Take names those tracks
/// for itself — so the names come in pairs of lists, as a `RankedStatement`'s
/// do, rather than splitting the site in two. See #61.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct UnrankedAcross {
    pub tick: u32,
    pub channel: Option<u8>,
    pub controller: Option<u8>,
    pub track: usize,
    pub before_track_names: Arc<[String]>,
    pub after_track_names: Arc<[String]>,
    pub against_track: usize,
    pub before_against_track_names: Arc<[String]>,
    pub after_against_track_names: Arc<[String]>,
    pub against: crate::Against,
    pub state: crate::State,
}

impl UnrankedAcross {
    /// The site as the before Take reads it.
    pub fn as_before(&self) -> crate::Unranked {
        self.as_named(&self.before_track_names, &self.before_against_track_names)
    }

    /// The site as the after Take reads it.
    pub fn as_after(&self) -> crate::Unranked {
        self.as_named(&self.after_track_names, &self.after_against_track_names)
    }

    fn as_named(
        &self,
        track_names: &Arc<[String]>,
        against_track_names: &Arc<[String]>,
    ) -> crate::Unranked {
        crate::Unranked {
            tick: self.tick,
            channel: self.channel,
            controller: self.controller,
            track: self.track,
            track_names: track_names.clone(),
            against_track: self.against_track,
            against_track_names: against_track_names.clone(),
            against: self.against,
            state: self.state,
        }
    }
}

/// One stretch of the Piece and what tempo each Take is at across it.
///
/// A span rather than a row per statement, for the reason a Controller
/// difference is one: an accelerando is written as a run of tempo statements,
/// and reporting forty of them as forty differences is the failure ADR-0007
/// exists to prevent. `from` and `until` read as a half-open stretch, ending
/// at agreement or an indeterminate reading; `None` means neither occurs — #42.
///
/// No channel, because tempo has none: one tempo governs the whole Take.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct TempoDifference {
    pub from: u32,
    pub until: Option<u32>,
    pub before: TempoSide,
    pub after: TempoSide,
}

/// What one Take is doing with the tempo across a span: at its start, at its
/// end, and the extremes it reaches anywhere in it.
///
/// Both extremes, as every span side carries (ADR-0009): a span whose two sides
/// agree at both ends would otherwise print two identical readings under a row
/// asserting they differ. Named in the music's terms rather than the file's —
/// `fastest` is the *smallest* number of microseconds per quarter note, and a
/// field called `lowest` would be read as the opposite of what it holds.
///
/// Every field is optional together, because a Take may state no tempo at all
/// across the span — the case a Take stating 120 must never be confused with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct TempoSide {
    pub at_start: Option<Tempo>,
    pub at_end: Option<Tempo>,
    pub fastest: Option<Tempo>,
    pub fastest_at: Option<u32>,
    pub slowest: Option<Tempo>,
    pub slowest_at: Option<u32>,
}

/// One channel, one stretch of the Piece, and how far each Take bends it there.
///
/// The Controller span shape, for the state that is not a Controller. See
/// `BendSide` for what each side carries and `StatedBend::value` for what the
/// numbers mean.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct BendDifference {
    pub channel: u8,
    pub from: u32,
    pub until: Option<u32>,
    pub before: BendSide,
    pub after: BendSide,
}

/// How far one Take bends one channel across a span: at its start, at its end,
/// and the furthest each way anywhere in it.
///
/// Both directions, and here it is not a refinement but the only reading that
/// works. A span opens where the two Takes first differ, so `at_start` always
/// differs and always reveals *something*; what the extremes answer for is the
/// rest of the span. A bend is signed about a centre MIDI fixes, so a phrase
/// that dips below the note and returns never rises above where it began: a
/// single *peak* is equal to `at_start` for the whole of it and prints nothing,
/// and a span that opens on a difference of one unit reads as one unit while
/// containing a dive of four thousand. That is the reading this prevents.
///
/// Nought is a real value and is not `None`. A channel bent back to the centre
/// and a channel never bent are two different Pieces, the same distinction
/// `ControllerSide` draws between holding 0 and holding nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct BendSide {
    pub at_start: Option<i16>,
    pub at_end: Option<i16>,
    pub furthest_down: Option<i16>,
    pub furthest_down_at: Option<u32>,
    pub furthest_up: Option<i16>,
    pub furthest_up_at: Option<u32>,
}

/// One Controller, one stretch of the Piece, and what each Take holds for it
/// there.
///
/// A span rather than a row per event, which is the whole of why forty
/// differences become one. `from` is the Tick the two Takes stop agreeing about
/// what is in force and `until` the Tick they agree again or either reading
/// becomes indeterminate. `None` means neither occurs — #42.
///
/// Nothing here claims that a stretch of events in one Take *is* a stretch in
/// the other, moved. That claim would need a parameter under ADR-0004; the two
/// sides are read separately and this only says where they differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ControllerDifference {
    pub channel: u8,
    pub controller: u8,
    pub from: u32,
    pub until: Option<u32>,
    pub before: ControllerSide,
    pub after: ControllerSide,
}

/// What one Take holds for one Controller across a span: at its start, at its
/// end, and the highest and the lowest anywhere in it.
///
/// Both extremes, as a tempo and a bend carry: #58, under ADR-0009. `peak` and
/// `peak_at` keep the names and meanings they shipped with, and `lowest` and
/// `lowest_at` were appended beside them.
///
/// Every field is optional together, because a Take may hold nothing at all for
/// this Controller across the span — the case a Take stating 0 must never be
/// confused with.
///
/// A reset ends a value without stating one, so two fields give its position
/// (#63, #158). `reset_at_start` is the Tick of the reset in force where the span
/// begins, which may be before it, and `at_start` is then null. `resets` is the
/// Tick of every reset inside the span. A side with a reset in either and a
/// null `at_end` ends the span reset, by the last of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ControllerSide {
    pub at_start: Option<u8>,
    pub at_end: Option<u8>,
    pub peak: Option<u8>,
    pub peak_at: Option<u32>,
    pub lowest: Option<u8>,
    pub lowest_at: Option<u32>,
    pub reset_at_start: Option<u32>,
    pub resets: Vec<u32>,
    /// What sent each reset of `reset_at_start` and `resets`; left out where
    /// there are none (#158).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reset_sources: Vec<crate::ResetAt>,
}

/// One channel, one moment, and the two Programs the Takes have it on there.
///
/// A state rather than an event, which is the whole of why this is readable. The
/// events are program change messages, and comparing those would report that a
/// byte moved between tracks or that an export re-stated the same Program at
/// every Bar. What a reader wants to know is that this part is on a horn now and
/// was on a violin before, and that is a question about what is *in force*.
///
/// `at` is the Tick from which the two disagree, and either side may be `None`:
/// a Take that states no Program for a channel and one that states program 0 are
/// two different Pieces, and this is the one place that difference is visible
/// rather than audible-by-accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ProgramDifference {
    pub channel: u8,
    pub at: u32,
    /// Exclusive end of this determinate value pair — #42.
    pub until: Option<u32>,
    pub before: Option<u8>,
    pub after: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_bank: Option<BankValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_bank: Option<BankValue>,
}

/// Different Programs read by a matched strike before its Tick is over (#147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProgramStrikeDifference {
    pub at: u32,
    pub channel: u8,
    pub before_note: NoteId,
    pub after_note: NoteId,
    pub before: Option<ProgramSelection>,
    pub after: Option<ProgramSelection>,
}

/// A matched strike whose own selection leaves part of the comparison open (#42, #147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct UnrankedProgramStrike {
    pub at: u32,
    pub channel: u8,
    pub before_note: NoteId,
    pub after_note: NoteId,
    pub in_before: bool,
    pub in_after: bool,
    pub before: Option<ProgramStrikeReading>,
    pub after: Option<ProgramStrikeReading>,
    /// Whether the selections differ under every available reading.
    pub definite: bool,
}

/// A known Program a strike reads, with the Bank bytes and sources it could read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProgramStrikeReading {
    pub program: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<Bank>,
}

impl ProgramStrikeReading {
    fn stated((program, bank): (u8, &Bank)) -> Self {
        Self {
            program,
            bank: (!bank.is_unstated()).then(|| bank.clone()),
        }
    }
}

/// One note of the before Take and the note of the after Take it was matched
/// with, together with everything about it that differs.
///
/// Both notes are carried whole, and that is the load-bearing part. A note that
/// moved or was transposed has a *different identity on each side* — pitch and
/// start Tick are content an identity is derived from (ADR-0002) — so there is
/// no single name to report it under, and either name alone would leave a reader
/// unable to find the note in one of the two Takes it is being told about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct NoteChange {
    pub before: Note,
    pub after: Note,
    /// Never empty, and always in the fixed order of `Change`.
    pub changes: Vec<Change>,
}

/// One thing about a matched note that differs. Reported as a set rather than
/// as a single verdict: a note that was both moved and softened underwent two
/// changes, and a diff that named only the first would be hiding one of them
/// from the one command whose job is to reveal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive] // #107
pub enum Change {
    Pitch,
    Start,
    Duration,
    Velocity,
}

impl Diff {
    /// Whether any part of the requested comparison could not be made — #42.
    pub fn has_unranked(&self) -> bool {
        !self.unranked_sites.is_empty()
            || !self.unranked_bends.is_empty()
            || !self.unranked_tempos.is_empty()
            || !self.unranked_programs.is_empty()
            || !self.unranked_program_banks.is_empty()
            || !self.unranked_program_strikes.is_empty()
            || !self.unranked_controllers.is_empty()
            || !self.unranked_state_sites.is_empty()
            || self.not_compared.iter().any(|entry| {
                entry.locations.iter().any(|location| {
                    matches!(
                        location,
                        crate::NotComparedLocation::ParameterData {
                            unranked_parameter_data: true,
                            ..
                        }
                    )
                })
            })
    }

    /// Whether the comparison has no determinate differences, including between
    /// Controller readings with disjoint candidate sets (#137).
    /// See [`Self::has_unranked`] for #42.
    ///
    /// The orchestration and the controller data count. A Take whose horn part
    /// was a violin part has
    /// changed, in the file and to the ear, and a diff answering "no differences"
    /// to it would be failing at the one job `CHARTER.md` gives it — being the
    /// surface a human checks the agent on.
    ///
    /// `tolerance_ticks` is still not a difference; it is what the matching was
    /// done with. See its own field.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && self.programs.is_empty()
            && self.program_strikes.is_empty()
            && !self.unranked_program_banks.iter().any(|bank| bank.definite)
            && !self
                .unranked_program_strikes
                .iter()
                .any(|strike| strike.definite)
            && self.controllers.is_empty()
            && self.parameters.is_empty()
            && !self
                .controller_candidate_differences
                .iter()
                .any(|difference| difference.definite)
            && self.rank_disagreements.is_empty()
            && !self.not_compared.iter().any(|entry| {
                entry.locations.iter().any(|location| {
                    matches!(
                        location,
                        crate::NotComparedLocation::SysExOrder { .. }
                            | crate::NotComparedLocation::DamperLift { .. }
                            | crate::NotComparedLocation::SostenutoLift { .. }
                    ) || location.changes_sequence_structure()
                })
            })
            && self.tempos.is_empty()
            && !self
                .tempo_candidate_differences
                .iter()
                .any(|difference| difference.definite)
            && self.bends.is_empty()
            && self.length_ticks.is_none()
    }
}

/// The default tolerance, as the divisor a Take's ticks-per-quarter-note is
/// divided by: a sixteenth note.
///
/// A tolerance in Ticks means nothing on its own — 120 Ticks is a sixteenth note
/// at 480 ticks per quarter and longer than a quarter note at 96 — so the
/// default is a note value and the Take turns it into Ticks. A sixteenth is
/// small enough not to pair two different notes of a dense texture and large
/// enough to cover the nudging a quantise or a humanise does. Anything wider is
/// a judgement about this Piece, and belongs to whoever is looking at it:
/// `--tolerance`.
const DEFAULT_TOLERANCE_DIVISOR: u32 = 4;

/// Compare two Takes with Controller candidates and note matching tie-breaks.
///
/// Notes are matched on the same track and channel within the Tick tolerance.
/// The assignment pairs as many notes as possible, then minimises total Tick
/// distance, pitch distance and differences in note attributes (#121).
/// Unmatched notes are added or removed.
///
/// A missing tolerance defaults to a sixteenth note in the Takes' PPQ. An
/// explicit zero limits matching to the same Tick and pitch, with occurrence
/// chosen within a stack. The two Takes must state the same PPQ.
/// When either Take has independent sequences, `not_compared` describes the
/// local structure and the shared readings that the comparison omits (#138).
pub fn diff(before: &Take, after: &Take, tolerance: Option<u32>) -> Result<Diff> {
    before.require_complete()?;
    after.require_complete()?;
    let before_ppq = before.ppq()?;
    let after_ppq = after.ppq()?;
    if before_ppq != after_ppq {
        return Err(Error::PpqMismatch {
            before: before.described_path(),
            before_ppq,
            after: after.described_path(),
            after_ppq,
        });
    }
    let tolerance_ticks =
        tolerance.unwrap_or_else(|| u32::from(before_ppq) / DEFAULT_TOLERANCE_DIVISOR);

    let before_notes = before.notes()?;
    let after_notes = after.notes()?;

    let same_tick_only = tolerance.is_none() && tolerance_ticks == 0;
    let bound = (same_tick_only || tolerance_ticks > 0).then_some(tolerance_ticks);
    let matching = match_notes(&before_notes, &after_notes, bound);
    let ambiguous_note_matches = matching.ambiguous(&before_notes, &after_notes, bound);
    let stacked_note_matches = matching.stacked(&before_notes, &after_notes);
    let NoteMatching {
        partners: matched_to,
        taken,
    } = matching;

    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (index, note) in before_notes.iter().enumerate() {
        let Some(candidate) = matched_to[index] else {
            removed.push(note.clone());
            continue;
        };
        let other = &after_notes[candidate];
        let changes = changes_between(note, other);
        // A change of occurrence alone is not a change to the note.
        if !changes.is_empty() {
            changed.push(NoteChange {
                before: note.clone(),
                after: other.clone(),
                changes,
            });
        }
    }

    let added = after_notes
        .iter()
        .enumerate()
        .filter(|&(index, _)| !taken[index])
        .map(|(_, note)| note.clone())
        .collect();

    let before_smf = before.smf()?;
    let after_smf = after.smf()?;
    let sequences = crate::uncompared::independent_sequences(&before_smf, &after_smf);
    let shared_timeline = sequences.is_none();
    let contextual_readings =
        shared_timeline.then(|| crate::rank::ContextReadings::read_pair([&before_smf, &after_smf]));
    let parameters = contextual_readings
        .as_ref()
        .map_or_else(Vec::new, |[before, after]| {
            crate::parameter::differences(&before.parameters, &after.parameters)
        });
    let (rank, bend, program, strikes, controller, tempo, unranked_state_sites) =
        if let Some([mine, theirs]) = &contextual_readings {
            (
                crate::rank::rank_differences(
                    before,
                    after,
                    &before_notes,
                    &after_notes,
                    &matched_to,
                    [mine, theirs],
                )?,
                bend_differences(before, after)?,
                program_differences(&mine.programs, &theirs.programs),
                program_strike_differences(
                    &mine.programs,
                    &theirs.programs,
                    &before_notes,
                    &after_notes,
                    &matched_to,
                ),
                controller_differences(before, after)?,
                tempo_differences(before, after)?,
                state_sites(
                    before,
                    after,
                    &before_notes,
                    &after_notes,
                    [&mine.programs, &theirs.programs],
                )?,
            )
        } else {
            Default::default()
        };
    let crate::rank::RankDifferences {
        disagreements: rank_disagreements,
        unranked: unranked_sites,
        held_key_orders,
    } = rank;
    let (bends, unranked_bends) = bend;
    let ProgramDifferences {
        differences: programs,
        unranked: unranked_programs,
        unranked_banks: unranked_program_banks,
    } = program;
    let ProgramStrikeDifferences {
        differences: program_strikes,
        unranked: unranked_program_strikes,
    } = strikes;
    let ControllerDifferences {
        differences: controllers,
        unranked: unranked_controllers,
        candidate_differences: controller_candidate_differences,
    } = controller;
    let TempoDifferences {
        differences: tempos,
        unranked: unranked_tempos,
        candidate_differences: tempo_candidate_differences,
    } = tempo;
    let mut unranked_bank_sources = BTreeSet::new();
    if let Some(readings) = &contextual_readings {
        for reading in readings {
            reading
                .programs
                .unranked_bank_sources(&mut unranked_bank_sources);
        }
    }
    let mut not_compared = crate::uncompared::not_compared(
        [&before_smf, &after_smf],
        &before_notes,
        &after_notes,
        &matched_to,
        held_key_orders,
        contextual_readings
            .as_ref()
            .map(|[before, after]| [&before.parameters, &after.parameters]),
        |track, tick, channel, controller| {
            shared_timeline
                && crate::program::bank_byte(controller).is_some()
                && !unranked_bank_sources.contains(&(track, tick, channel, controller))
        },
    );
    not_compared.extend(sequences);
    let length_ticks = if shared_timeline {
        let before = crate::take::length_ticks(&before_smf);
        let after = crate::take::length_ticks(&after_smf);
        (before != after).then_some(LengthDifference { before, after })
    } else {
        None
    };
    Ok(Diff {
        length_ticks,
        tolerance_ticks,
        same_tick_only,
        added,
        removed,
        changed,
        programs,
        program_strikes,
        unranked_programs,
        unranked_program_banks,
        unranked_program_strikes,
        controllers,
        parameters,
        unranked_controllers,
        rank_disagreements,
        unranked_sites,
        tempos,
        unranked_tempos,
        tempo_candidate_differences,
        bends,
        unranked_bends,
        unranked_state_sites,
        not_compared,
        bar_lines_differ: shared_timeline
            && before.bar_grid(before_ppq).ok() != after.bar_grid(after_ppq).ok(),
        elapsed_times_differ: shared_timeline
            && !before.elapsed_times()?.reads_alike(&after.elapsed_times()?),
        controller_candidate_differences,
        ambiguous_note_matches,
        stacked_note_matches,
    })
}

/// Comparable differences and excluded intervals for one state address — #42.
struct Comparison<T> {
    moments: Vec<u32>,
    differences: Vec<(u32, Option<u32>)>,
    unranked: Vec<crate::UnrankedComparison<T>>,
}

fn compare<T: Copy + Eq>(
    before: &crate::reading::Timeline<T>,
    after: &crate::reading::Timeline<T>,
) -> Comparison<T> {
    let mut moments: Vec<_> = std::iter::once(0)
        .chain(
            before
                .moments
                .iter()
                .chain(&after.moments)
                .map(|(tick, _)| *tick),
        )
        .collect();
    moments.sort_unstable();
    moments.dedup();
    let mut differences = Vec::new();
    let mut unranked: Vec<crate::UnrankedComparison<T>> = Vec::new();
    let mut open = None;
    for (index, &at) in moments.iter().enumerate() {
        let mine = before.at(at);
        let theirs = after.at(at);
        let differs = match (mine.settled(), theirs.settled()) {
            (Some(mine), Some(theirs)) => mine != theirs,
            _ => {
                let until = moments.get(index + 1).copied();
                if let Some(last) = unranked.last_mut().filter(|last| {
                    last.until == Some(at)
                        && last.before == mine.candidates()
                        && last.after == theirs.candidates()
                }) {
                    last.until = until;
                } else {
                    unranked.push(crate::UnrankedComparison {
                        from: at,
                        until,
                        before: mine.candidates().to_vec(),
                        after: theirs.candidates().to_vec(),
                    });
                }
                false
            }
        };
        match (open, differs) {
            (None, true) => open = Some(at),
            (Some(from), false) => {
                differences.push((from, Some(at)));
                open = None;
            }
            _ => {}
        }
    }
    if let Some(from) = open {
        differences.push((from, None));
    }
    Comparison {
        moments,
        differences,
        unranked,
    }
}

/// One Take's reading of one stretch: the value in force at each end, and the
/// extremes it reaches inside, each with the Tick *within the stretch* it is
/// first reached at.
///
/// Within, and that is the part to read twice. Where an extreme is the value
/// already in force when the stretch opens, its Tick is the stretch's own start
/// and not wherever the statement that set it happens to be — which may be many
/// Bars earlier, and is a place this stretch says nothing about. A reader
/// addressing an Edit at the Tick reported here is addressing the stretch being
/// described; a reader expecting the statement's own Tick is reading a field that
/// was never offering one. `ControllerSide::peak_at` has always worked this way,
/// and `lowest_at` beside it does too.
struct Reading {
    at_start: Option<i64>,
    at_end: Option<i64>,
    lowest: Option<(i64, u32)>,
    highest: Option<(i64, u32)>,
}

/// What one reading holds across a stretch.
///
/// The extremes consider the value in force at `from` as well as everything
/// stated inside: that value is in force during the stretch like any other, and
/// a stretch the reading says nothing new in still holds something. Strictly
/// beyond, so a value reached twice is reported at the first of the two — the
/// rule `ControllerSide`'s peak already follows.
///
/// A statement without a value is a reset, and is no value for either end or
/// either extreme — #63.
fn reading(
    stated: &[(u32, Option<i64>)],
    from: u32,
    until: Option<u32>,
    moments: &[u32],
    can_be_extreme: impl Fn(i64) -> bool,
) -> Reading {
    let at_start = scalar_in_force(stated, from);
    let last = moments
        .iter()
        .copied()
        .rfind(|&at| until.map(|until| at < until).unwrap_or(true))
        .unwrap_or(from);

    let mut lowest = at_start
        .filter(|&value| can_be_extreme(value))
        .map(|value| (value, from));
    let mut highest = lowest;
    for (tick, value) in stated
        .iter()
        .filter(|&&(tick, _)| from < tick && until.map(|until| tick < until).unwrap_or(true))
        .filter_map(|&(tick, value)| Some((tick, value?)))
        .filter(|&(_, value)| can_be_extreme(value))
    {
        if lowest.map(|(low, _)| value < low).unwrap_or(true) {
            lowest = Some((value, tick));
        }
        if highest.map(|(high, _)| value > high).unwrap_or(true) {
            highest = Some((value, tick));
        }
    }

    Reading {
        at_start,
        at_end: scalar_in_force(stated, last),
        lowest,
        highest,
    }
}

/// The scalar within an interval already proved determinate by `compare` — #42.
fn scalar_in_force(stated: &[(u32, Option<i64>)], at: u32) -> Option<i64> {
    stated
        .iter()
        .filter(|&&(tick, _)| tick <= at)
        .map(|&(_, value)| value)
        .next_back()
        .flatten()
}

fn scalar_values<T: Copy>(
    timeline: &crate::reading::Timeline<T>,
    scalar: impl Fn(T) -> Option<i64>,
) -> Vec<(u32, Option<i64>)> {
    timeline
        .moments
        .iter()
        .map(|(tick, reading)| (*tick, reading.determinate().flatten().and_then(&scalar)))
        .collect()
}

#[derive(Default)]
struct TempoDifferences {
    differences: Vec<TempoDifference>,
    unranked: Vec<crate::UnrankedComparison<Tempo>>,
    candidate_differences: Vec<TempoCandidateDifference>,
}

/// Compare effective Tempo values and retain unresolved candidates (#42, #117).
fn tempo_differences(before: &Take, after: &Take) -> Result<TempoDifferences> {
    let before_tempos = crate::take::tempo_timeline(&before.stated_tempos()?);
    let after_tempos = crate::take::tempo_timeline(&after.stated_tempos()?);
    let comparison = compare(&before_tempos, &after_tempos);
    let before_values = scalar_values(&before_tempos, |tempo| Some(i64::from(tempo)));
    let after_values = scalar_values(&after_tempos, |tempo| Some(i64::from(tempo)));
    let side = |reading: Reading| TempoSide {
        at_start: reading.at_start.map(as_tempo),
        at_end: reading.at_end.map(as_tempo),
        fastest: reading.lowest.map(|(micros, _)| as_tempo(micros)),
        fastest_at: reading.lowest.map(|(_, tick)| tick),
        slowest: reading.highest.map(|(micros, _)| as_tempo(micros)),
        slowest_at: reading.highest.map(|(_, tick)| tick),
    };
    // An in-force zero needs an opening reading of its own (#137).
    let mut zero_starts = BTreeSet::new();
    for timeline in [&before_tempos, &after_tempos] {
        let mut was_zero = false;
        for (tick, reading) in &timeline.moments {
            let is_zero = reading.settled() == Some(crate::reading::Settled::Value(0));
            if is_zero && !was_zero {
                zero_starts.insert(*tick);
            }
            was_zero = is_zero;
        }
    }
    let mut differences = Vec::new();
    let mut push = |from, until| {
        differences.push(TempoDifference {
            from,
            until,
            before: side(reading(
                &before_values,
                from,
                until,
                &comparison.moments,
                |micros| micros != 0,
            )),
            after: side(reading(
                &after_values,
                from,
                until,
                &comparison.moments,
                |micros| micros != 0,
            )),
        });
    };
    for (mut from, until) in comparison.differences {
        for &zero in zero_starts.range((Excluded(from), until.map_or(Unbounded, Excluded))) {
            push(from, Some(zero));
            from = zero;
        }
        push(from, until);
    }
    Ok(TempoDifferences {
        differences,
        candidate_differences: tempo_candidate_differences(
            &before_tempos,
            &after_tempos,
            &comparison.moments,
        ),
        unranked: comparison
            .unranked
            .into_iter()
            .map(|interval| interval.map(Tempo::from_micros_per_quarter))
            .collect(),
    })
}

fn tempo_candidate_differences(
    before: &crate::reading::Timeline<u32>,
    after: &crate::reading::Timeline<u32>,
    moments: &[u32],
) -> Vec<TempoCandidateDifference> {
    candidate_comparisons(before, after, moments, |held| match held {
        crate::reading::Settled::Value(value) => Some(value),
        _ => None,
    })
    .into_iter()
    .filter(|item| {
        !matches!(item.before, crate::Reading::Unstated)
            && !matches!(item.after, crate::Reading::Unstated)
    })
    .map(|item| TempoCandidateDifference {
        from: item.from,
        until: item.until,
        before: item.before.map(Tempo::from_micros_per_quarter),
        after: item.after.map(Tempo::from_micros_per_quarter),
        definite: item.definite,
    })
    .collect()
}

struct CandidateComparison<T> {
    from: u32,
    until: Option<u32>,
    before: crate::Reading<T>,
    after: crate::Reading<T>,
    definite: bool,
}

fn candidate_comparisons<T: Copy + Eq>(
    before: &crate::reading::Timeline<T>,
    after: &crate::reading::Timeline<T>,
    moments: &[u32],
    comparable_value: impl Fn(crate::reading::Settled<T>) -> Option<T>,
) -> Vec<CandidateComparison<T>> {
    let mut differences: Vec<CandidateComparison<T>> = Vec::new();
    for (index, &from) in moments.iter().enumerate() {
        let mine = before.at(from);
        let theirs = after.at(from);
        let definite = match (mine.settled(), theirs.settled()) {
            (Some(_), Some(_)) => continue,
            (Some(settled), None) => comparable_value(settled).is_some_and(|value| {
                theirs
                    .candidates()
                    .iter()
                    .all(|candidate| candidate.value != value)
            }),
            (None, Some(settled)) => comparable_value(settled).is_some_and(|value| {
                mine.candidates()
                    .iter()
                    .all(|candidate| candidate.value != value)
            }),
            (None, None) => !mine
                .candidates()
                .iter()
                .any(|a| theirs.candidates().iter().any(|b| a.value == b.value)),
        };
        let until = moments.get(index + 1).copied();
        if let Some(last) = differences
            .last_mut()
            .filter(|last| last.until == Some(from) && last.before == mine && last.after == theirs)
        {
            last.until = until;
        } else {
            differences.push(CandidateComparison {
                from,
                until,
                before: mine,
                after: theirs,
                definite,
            });
        }
    }
    differences
}

/// A tempo back from the scalar it was compared as.
///
/// Every number here came out of `stated_tempos`, so it is a microseconds count
/// that fitted a `u32` before it was widened, and fits one again.
fn as_tempo(micros: i64) -> Tempo {
    Tempo::from_micros_per_quarter(micros as u32)
}

/// Where the two Takes bend a channel differently.
///
/// Per channel, because a bend is channel state: bending one channel says
/// nothing about any other. A channel neither Take ever bends cannot differ and
/// is not considered.
fn bend_differences(
    before: &Take,
    after: &Take,
) -> Result<(Vec<BendDifference>, Vec<UnrankedBend>)> {
    let before_stated = before.effective_bends()?;
    let after_stated = after.effective_bends()?;

    let mut channels: Vec<u8> = before_stated
        .iter()
        .chain(after_stated.iter())
        .map(|stated| stated.channel)
        .collect();
    channels.sort_unstable();
    channels.dedup();

    let side = |reading: Reading| BendSide {
        at_start: reading.at_start.map(as_bend),
        at_end: reading.at_end.map(as_bend),
        furthest_down: reading.lowest.map(|(value, _)| as_bend(value)),
        furthest_down_at: reading.lowest.map(|(_, tick)| tick),
        furthest_up: reading.highest.map(|(value, _)| as_bend(value)),
        furthest_up_at: reading.highest.map(|(_, tick)| tick),
    };

    let mut differences = Vec::new();
    let mut unranked = Vec::new();
    for channel in channels {
        let before_timeline = crate::bend::timeline(&before_stated, channel);
        let after_timeline = crate::bend::timeline(&after_stated, channel);
        let comparison = compare(&before_timeline, &after_timeline);
        // Keep raw within-Tick excursions for determinate intervals, as the
        // existing summaries do. These lists never decide comparability — #42.
        let on = |stated: &[crate::StatedBend]| -> Vec<(u32, Option<i64>)> {
            stated
                .iter()
                .filter(|stated| stated.channel == channel)
                .map(|stated| (stated.tick, Some(i64::from(stated.value))))
                .collect()
        };
        let before_values = on(&before_stated);
        let after_values = on(&after_stated);
        for (from, until) in comparison.differences {
            differences.push(BendDifference {
                channel,
                from,
                until,
                before: side(reading(
                    &before_values,
                    from,
                    until,
                    &comparison.moments,
                    |_| true,
                )),
                after: side(reading(
                    &after_values,
                    from,
                    until,
                    &comparison.moments,
                    |_| true,
                )),
            });
        }
        unranked.extend(
            comparison
                .unranked
                .into_iter()
                .map(|interval| UnrankedBend {
                    channel,
                    from: interval.from,
                    until: interval.until,
                    before: interval.before,
                    after: interval.after,
                }),
        );
    }
    Ok((differences, unranked))
}

fn state_sites(
    before: &Take,
    after: &Take,
    before_notes: &[Note],
    after_notes: &[Note],
    histories: [&ProgramHistory; 2],
) -> Result<Vec<UnrankedStateSite>> {
    let sites = |take: &Take,
                 notes: &[Note],
                 programs: &ProgramHistory|
     -> Result<Vec<crate::Unranked>> {
        let mut strikes: std::collections::BTreeMap<(u32, u8), std::collections::BTreeSet<usize>> =
            std::collections::BTreeMap::new();
        for note in notes {
            strikes
                .entry((note.start, note.channel))
                .or_default()
                .insert(note.track);
        }
        let mut found = Vec::new();
        let mut statements = Vec::new();
        for statement in take.stated_bends()? {
            statements.push((
                statement.tick,
                statement.channel,
                statement.track,
                crate::State::Bend,
                None,
            ));
        }
        for statement in &programs.stated {
            statements.push((
                statement.tick,
                statement.channel,
                statement.track,
                crate::State::Program,
                None,
            ));
        }
        for statement in take.stated_controllers()? {
            if crate::program::bank_byte(statement.controller).is_some() {
                continue;
            }
            statements.push((
                statement.tick,
                statement.channel,
                statement.track,
                crate::State::Controller,
                Some(statement.controller),
            ));
        }
        for (tick, channel, source_track, state, controller) in statements {
            if let Some(tracks) = strikes.get(&(tick, channel)) {
                for &track in tracks {
                    if track != source_track {
                        found.push(crate::Unranked {
                            tick,
                            channel: Some(channel),
                            controller,
                            // Named below, once both Takes are read: a site
                            // is matched across them by its tracks' numbers.
                            track: source_track,
                            track_names: Arc::default(),
                            against_track: track,
                            against_track_names: Arc::default(),
                            against: crate::Against::Notes,
                            state,
                        });
                    }
                }
            }
        }
        found.sort_by_key(|site| {
            (
                site.tick,
                site.channel,
                site.state as u8,
                site.controller,
                site.track,
                site.against_track,
            )
        });
        found.dedup();
        Ok(found)
    };
    let before_sites = sites(before, before_notes, histories[0])?;
    let after_sites = sites(after, after_notes, histories[1])?;
    let mut union = before_sites.clone();
    for site in &after_sites {
        if !union.contains(site) {
            union.push(site.clone());
        }
    }
    union.sort_by_key(|site| {
        (
            site.tick,
            site.channel,
            site.state as u8,
            site.controller,
            site.track,
            site.against_track,
        )
    });
    union
        .into_iter()
        .map(|site| {
            let before_names = before.names_of(site.track)?;
            let after_names = after.names_of(site.track)?;
            let before_against = before.names_of(site.against_track)?;
            let after_against = after.names_of(site.against_track)?;
            Ok(UnrankedStateSite {
                in_before: before_sites.contains(&site),
                in_after: after_sites.contains(&site),
                site: UnrankedAcross {
                    tick: site.tick,
                    channel: site.channel,
                    controller: site.controller,
                    track: site.track,
                    before_track_names: before_names,
                    after_track_names: after_names,
                    against_track: site.against_track,
                    before_against_track_names: before_against,
                    after_against_track_names: after_against,
                    against: site.against,
                    state: site.state,
                },
            })
        })
        .collect()
}

/// A bend back from the scalar it was compared as. `stated_bends` is where the
/// number came from, and it is `midly`'s signed reading of fourteen bits.
fn as_bend(value: i64) -> i16 {
    value as i16
}

#[derive(Default)]
struct ProgramDifferences {
    differences: Vec<ProgramDifference>,
    unranked: Vec<UnrankedProgram>,
    unranked_banks: Vec<UnrankedProgramBank>,
}

/// Compare each determinate Program pair, bounded by the next pair or conflict — #42, #147.
fn program_differences(
    before_history: &ProgramHistory,
    after_history: &ProgramHistory,
) -> ProgramDifferences {
    let before_stated = &before_history.stated;
    let after_stated = &after_history.stated;
    let mut channels: Vec<_> = before_stated
        .iter()
        .chain(after_stated)
        .map(|stated| stated.channel)
        .collect();
    channels.sort_unstable();
    channels.dedup();
    let mut found = ProgramDifferences::default();
    for channel in channels {
        let mine = before_history.timeline(channel);
        let theirs = after_history.timeline(channel);
        let comparison = compare(&mine, &theirs);
        for (index, &at) in comparison.moments.iter().enumerate() {
            let (Some(before), Some(after)) =
                (mine.at(at).determinate(), theirs.at(at).determinate())
            else {
                continue;
            };
            let before_reading = before_history.bank_at(channel, at);
            let after_reading = after_history.bank_at(channel, at);
            let before_bank = before_reading.map_or(Some(None), Bank::value);
            let after_bank = after_reading.map_or(Some(None), Bank::value);
            let until = comparison.moments.get(index + 1).copied();
            if before_bank.is_none() || after_bank.is_none() {
                if let Some(last) = found.unranked_banks.last_mut().filter(|last| {
                    last.channel == channel
                        && last.until == Some(at)
                        && last.before.as_ref() == before_reading
                        && last.after.as_ref() == after_reading
                }) {
                    last.until = until;
                } else {
                    found.unranked_banks.push(UnrankedProgramBank {
                        channel,
                        from: at,
                        until,
                        before: before_reading.cloned(),
                        after: after_reading.cloned(),
                        definite: before_reading
                            .unwrap_or(&Bank::UNSTATED)
                            .definitely_differs(after_reading.unwrap_or(&Bank::UNSTATED)),
                    });
                }
            }
            let bank_differs = before_bank.zip(after_bank).is_some_and(|(a, b)| a != b);
            if before == after && !bank_differs {
                continue;
            }
            let before_bank = before_bank.flatten();
            let after_bank = after_bank.flatten();
            if let Some(last) = found.differences.last_mut().filter(|last| {
                last.channel == channel
                    && last.until == Some(at)
                    && last.before == before
                    && last.after == after
                    && last.before_bank == before_bank
                    && last.after_bank == after_bank
            }) {
                last.until = until;
            } else {
                found.differences.push(ProgramDifference {
                    channel,
                    at,
                    until,
                    before,
                    after,
                    before_bank,
                    after_bank,
                });
            }
        }
        found.unranked.extend(
            comparison
                .unranked
                .into_iter()
                .map(|interval| UnrankedProgram { channel, interval }),
        );
    }
    found
}

#[derive(Default)]
struct ProgramStrikeDifferences {
    differences: Vec<ProgramStrikeDifference>,
    unranked: Vec<UnrankedProgramStrike>,
}

fn program_strike_differences(
    before: &ProgramHistory,
    after: &ProgramHistory,
    before_notes: &[Note],
    after_notes: &[Note],
    matched_to: &[Option<usize>],
) -> ProgramStrikeDifferences {
    let mut found = ProgramStrikeDifferences::default();
    for (mine, &partner) in before_notes.iter().zip(matched_to) {
        let Some(partner) = partner else { continue };
        let theirs = &after_notes[partner];
        // The continuing Program line covers only strikes at the same Tick (#160).
        let moved = mine.start != theirs.start;
        let (before_strike, after_strike) = (before.at_strike(mine), after.at_strike(theirs));
        let (before_end, after_end) = (
            before.active_at(mine.channel, mine.start),
            after.active_at(theirs.channel, theirs.start),
        );
        let [before_value, after_value, before_end_value, after_end_value] =
            [before_strike, after_strike, before_end, after_end].map(|reading| reading.selection());
        if let (Some(before), Some(after)) = (before_value, after_value) {
            let continuing =
                !moved && before_value == before_end_value && after_value == after_end_value;
            if before == after || continuing {
                continue;
            }
            found.differences.push(ProgramStrikeDifference {
                at: mine.start,
                channel: mine.channel,
                before_note: mine.id.clone(),
                after_note: theirs.id.clone(),
                before,
                after,
            });
        } else {
            let definite = before_strike.definitely_differs(after_strike);
            let continuing = before_strike == before_end && after_strike == after_end;
            let owed = definite || (before_end_value.is_some() && after_end_value.is_some());
            if !continuing && (!moved || definite) && owed {
                found.unranked.push(UnrankedProgramStrike {
                    at: mine.start,
                    channel: mine.channel,
                    before_note: mine.id.clone(),
                    after_note: theirs.id.clone(),
                    in_before: before_value.is_none(),
                    in_after: after_value.is_none(),
                    before: before_strike.stated().map(ProgramStrikeReading::stated),
                    after: after_strike.stated().map(ProgramStrikeReading::stated),
                    definite,
                });
            }
        }
    }
    found
}

#[derive(Default)]
struct ControllerDifferences {
    differences: Vec<ControllerDifference>,
    unranked: Vec<UnrankedController>,
    candidate_differences: Vec<ControllerCandidateDifference>,
}

/// Compare each Controller address, retaining both readings of unranked intervals.
fn controller_differences(before: &Take, after: &Take) -> Result<ControllerDifferences> {
    let before_stated = before.controller_events()?;
    let after_stated = after.controller_events()?;
    let before_resets = before.reset_events()?;
    let after_resets = after.reset_events()?;
    let mut pairs: Vec<_> = before_stated
        .iter()
        .chain(&after_stated)
        .map(|found| (found.stated.channel, found.stated.controller))
        .filter(|&(_, controller)| {
            !crate::parameter::is_parameter_controller(controller)
                && crate::program::bank_byte(controller).is_none()
        })
        .collect();
    pairs.sort_unstable();
    pairs.dedup();
    let mut differences = Vec::new();
    let mut unranked = Vec::new();
    let mut candidate_differences = Vec::new();
    for (channel, controller) in pairs {
        let before_said =
            crate::controller::said(&before_stated, &before_resets, channel, controller);
        let after_said = crate::controller::said(&after_stated, &after_resets, channel, controller);
        let before_timeline = crate::controller::timeline(&before_said.candidates);
        let after_timeline = crate::controller::timeline(&after_said.candidates);
        let sources_of = |said: &crate::controller::Said,
                          reading: &crate::Reading<u8, Option<u8>>| {
            match reading {
                crate::Reading::Reset { at } => {
                    crate::controller::ResetAt::sources_at(&said.resets, *at).to_vec()
                }
                _ => Vec::new(),
            }
        };
        let comparison = compare(&before_timeline, &after_timeline);
        candidate_differences.extend(
            candidate_comparisons(
                &before_timeline,
                &after_timeline,
                &comparison.moments,
                |held| match held {
                    crate::reading::Settled::Value(value) => Some(value),
                    crate::reading::Settled::Reset => Some(None),
                    crate::reading::Settled::Unstated => None,
                },
            )
            .into_iter()
            .map(|item| {
                let before = crate::controller::handed_over(item.before);
                let after = crate::controller::handed_over(item.after);
                ControllerCandidateDifference {
                    channel,
                    controller,
                    from: item.from,
                    until: item.until,
                    before_reset_sources: sources_of(&before_said, &before),
                    after_reset_sources: sources_of(&after_said, &after),
                    before,
                    after,
                    definite: item.definite,
                }
            }),
        );
        let before_values = scalar_values(&before_timeline, |value| value.map(i64::from));
        let after_values = scalar_values(&after_timeline, |value| value.map(i64::from));
        let side = |scalars: &[(u32, Option<i64>)],
                    said: &crate::controller::Said,
                    timeline: &crate::reading::Timeline<Option<u8>>,
                    from: u32,
                    until: Option<u32>| {
            let reading = reading(scalars, from, until, &comparison.moments, |_| true);
            let reset_at_start = match timeline.at(from) {
                crate::Reading::Reset { at } => Some(at),
                _ => None,
            };
            let resets: Vec<u32> = timeline
                .moments
                .iter()
                .filter(|(at, _)| from < *at && until.is_none_or(|until| *at < until))
                .filter_map(|(_, held)| match held {
                    crate::Reading::Reset { at } => Some(*at),
                    _ => None,
                })
                .collect();
            ControllerSide {
                reset_sources: said
                    .resets
                    .iter()
                    .filter(|reset| reset_at_start == Some(reset.at) || resets.contains(&reset.at))
                    .cloned()
                    .collect(),
                at_start: reading.at_start.map(|value| value as u8),
                at_end: reading.at_end.map(|value| value as u8),
                peak: reading.highest.map(|(value, _)| value as u8),
                peak_at: reading.highest.map(|(_, tick)| tick),
                lowest: reading.lowest.map(|(value, _)| value as u8),
                lowest_at: reading.lowest.map(|(_, tick)| tick),
                reset_at_start,
                resets,
            }
        };
        for (from, until) in comparison.differences.iter().copied() {
            differences.push(ControllerDifference {
                channel,
                controller,
                from,
                until,
                before: side(&before_values, &before_said, &before_timeline, from, until),
                after: side(&after_values, &after_said, &after_timeline, from, until),
            });
        }
        unranked.extend(
            comparison
                .unranked
                .into_iter()
                .map(|interval| UnrankedController {
                    channel,
                    controller,
                    interval,
                }),
        );
    }
    Ok(ControllerDifferences {
        differences,
        unranked,
        candidate_differences,
    })
}

/// Everything that differs between two matched notes, in the fixed order
/// pitch, start, duration, velocity.
///
/// The order is a presentation order over a set, not a priority that stops at
/// the first hit. Stopping would make a note that was moved *and* softened
/// report as moved alone, and the softening would be invisible in the one
/// command a human runs to find out what changed.
fn changes_between(before: &Note, after: &Note) -> Vec<Change> {
    [
        (Change::Pitch, before.pitch != after.pitch),
        (Change::Start, before.start != after.start),
        (Change::Duration, before.duration != after.duration),
        (Change::Velocity, before.velocity != after.velocity),
    ]
    .into_iter()
    .filter(|&(_, differs)| differs)
    .map(|(change, _)| change)
    .collect()
}
