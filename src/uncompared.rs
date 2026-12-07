//! What `diff` does not compare, and whether two Takes differ in it — #62,
//! under ADR-0009.
//!
//! `uncompared` classifies each event for content comparison. Its match names
//! every variant and has no wildcard, so an event kind `midly` adds is a compile
//! error here. The order and context disclosures below also use the original
//! event stream.

use crate::controller::FIRST_CHANNEL_MODE;
use crate::note::{Note, NoteId};
use crate::track::{PrematureTrackEnd, TrackEnding};
use midly::{num::u4, MetaMessage, MidiMessage, TrackEventKind};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::sync::Arc;

/// A kind of Piece content `diff` does not compare.
///
/// Declared in the order a diff lists them: what governs the whole Take, then
/// what a channel carries, then what is written beside the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive] // #107
pub enum Uncompared {
    TimeSignature,
    KeySignature,
    ChannelPressure,
    PolyphonicKeyPressure,
    /// Control changes 120 to 127, which are not Controllers (#13). A Reset All
    /// Controllers is one too: what it does to a Controller the Take had set is
    /// compared, as that Controller's reading, and the event is not (#63).
    ChannelMode,
    /// A damper lift that ends sustain before the pedal is pressed again at the same Tick (#134).
    DamperLift,
    /// A sostenuto lift that ends a latched note before the pedal is pressed again at the same Tick (#163).
    SostenutoLift,
    /// The velocity a note-off carries. The release itself is compared, as the
    /// end of its note; this byte of it is not.
    ReleaseVelocity,
    /// A NoteOff or zero-velocity NoteOn with no pending same-track strike (#116).
    UnpairedRelease,
    /// A written release/strike order on a key that was already held (#134).
    HeldKeyOrder,
    #[serde(rename = "sysex")]
    SysEx,
    Lyric,
    /// Every text meta event that is not a lyric or a track name.
    Text,
    TrackName,
    /// Changed absolute track ends with space after the last event on at least one side (#134).
    EndOfTrack,
    /// Tracks with events after their first End-of-Track (#134).
    PrematureEndOfTrack,
    /// Every other meta event, and escaped bytes.
    Other,
    /// Shared-timeline readings omitted when either Take has independent sequences (#138).
    IndependentSequences,
    /// Changed placement of messages whose context is not yet compared (#123).
    MessageContext,
}

/// Content `diff` did not compare, with its count and any known differences (#62, #138).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct NotCompared {
    pub kind: Uncompared,
    #[serde(flatten)]
    pub count: Counted,
    /// Where a disclosure identifies individual locations (#116).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<NotComparedLocation>,
}

/// A location or scope of a comparison left out of `diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum NotComparedLocation {
    UnpairedRelease {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
        channel: u8,
        message: ReleaseMessage,
        before: usize,
        after: usize,
    },
    SysExOrder {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
    },
    WrittenOrder {
        kind: Uncompared,
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        channel: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pitch: Option<u8>,
    },
    DamperLift {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
        channel: u8,
        before_notes: Vec<NoteId>,
        after_notes: Vec<NoteId>,
    },
    SostenutoLift {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
        channel: u8,
        before_notes: Vec<NoteId>,
        after_notes: Vec<NoteId>,
    },
    EndOfTrack {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        before_tick: Option<u32>,
        after_tick: Option<u32>,
    },
    PrematureEndOfTrack {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        before: Option<PrematureTrackEnd>,
        after: Option<PrematureTrackEnd>,
    },
    /// Format, track count and local sequence endpoints. The reported track numbers
    /// have different written Time Signature, Tempo or channel-state statements.
    IndependentSequences {
        before_format: u8,
        after_format: u8,
        before_tracks: usize,
        after_tracks: usize,
        before_sequences: Option<Vec<crate::take::IndependentSequence>>,
        after_sequences: Option<Vec<crate::take::IndependentSequence>>,
        state_statements_differ_on: Vec<usize>,
    },
    MessageContext {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
    },
    ParameterData {
        track: usize,
        before_track_names: Arc<[String]>,
        after_track_names: Arc<[String]>,
        tick: u32,
        unranked_parameter_data: bool,
    },
}

impl NotComparedLocation {
    pub(crate) fn changes_sequence_structure(&self) -> bool {
        let Self::IndependentSequences {
            before_format,
            after_format,
            before_tracks,
            after_tracks,
            before_sequences,
            after_sequences,
            ..
        } = self
        else {
            return false;
        };
        before_format != after_format
            || before_tracks != after_tracks
            || before_sequences
                .iter()
                .flatten()
                .zip(after_sequences.iter().flatten())
                .any(|(before, after)| {
                    before
                        .end_tick
                        .zip(after.end_tick)
                        .is_some_and(|(before, after)| before != after)
                })
    }
}

/// The written MIDI form of an unpaired release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReleaseMessage {
    NoteOff { pitch: u8, velocity: u8 },
    NoteOn { pitch: u8, velocity: u8 },
}

/// What a `NotCompared` counts, in its own unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Counted {
    /// How many events of the kind each Take holds. For `HeldKeyOrder` and
    /// `DamperLift` and `SostenutoLift`, count written sites. For `EndOfTrack`, counts valid ends
    /// after their track's last event. For `PrematureEndOfTrack`, counts tracks.
    Events { before: usize, after: usize },
    /// How many matched notes differ in it: `ReleaseVelocity`, which is read
    /// through the notes rather than as events.
    Notes { notes_differing: usize },
}

/// Which kind of content `diff` does not compare an event is, or `None` where
/// `diff` compares it.
pub(crate) fn uncompared(kind: &TrackEventKind) -> Option<Uncompared> {
    match kind {
        TrackEventKind::Midi { message, .. } => match message {
            // Notes. A release's velocity is the one part of it that is not
            // compared, and it is read from the notes, below.
            MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. } => None,
            MidiMessage::Controller { controller, .. } => {
                (controller.as_int() >= FIRST_CHANNEL_MODE).then_some(Uncompared::ChannelMode)
            }
            MidiMessage::ProgramChange { .. } | MidiMessage::PitchBend { .. } => None,
            MidiMessage::Aftertouch { .. } => Some(Uncompared::PolyphonicKeyPressure),
            MidiMessage::ChannelAftertouch { .. } => Some(Uncompared::ChannelPressure),
        },
        TrackEventKind::SysEx(_) => Some(Uncompared::SysEx),
        TrackEventKind::Escape(_) => Some(Uncompared::Other),
        TrackEventKind::Meta(meta) => match meta {
            MetaMessage::Tempo(_) => None,
            MetaMessage::TimeSignature(..) => Some(Uncompared::TimeSignature),
            MetaMessage::KeySignature(..) => Some(Uncompared::KeySignature),
            MetaMessage::Lyric(_) => Some(Uncompared::Lyric),
            MetaMessage::TrackName(_) => Some(Uncompared::TrackName),
            MetaMessage::Text(_)
            | MetaMessage::Copyright(_)
            | MetaMessage::InstrumentName(_)
            | MetaMessage::Marker(_)
            | MetaMessage::CuePoint(_)
            | MetaMessage::ProgramName(_)
            | MetaMessage::DeviceName(_) => Some(Uncompared::Text),
            MetaMessage::EndOfTrack => Some(Uncompared::EndOfTrack),
            MetaMessage::TrackNumber(_)
            | MetaMessage::MidiChannel(_)
            | MetaMessage::MidiPort(_)
            | MetaMessage::SmpteOffset(_)
            | MetaMessage::SequencerSpecific(_)
            | MetaMessage::Unknown(..) => Some(Uncompared::Other),
        },
    }
}

/// Disclose a missing shared reading and the local facts available without one (#138).
pub(crate) fn independent_sequences(
    before: &midly::Smf<'_>,
    after: &midly::Smf<'_>,
) -> Option<NotCompared> {
    let sides = [before, after];
    let [before_sequences, after_sequences] = sides.map(|smf| {
        (smf.header.format == midly::Format::Sequential)
            .then(|| crate::take::sequence_ends(smf, None))
    });
    if before_sequences.is_none() && after_sequences.is_none() {
        return None;
    }

    let [before_count, after_count] = sides.map(|smf| {
        smf.tracks
            .iter()
            .map(|track| written_state(track).count())
            .sum()
    });
    let state_statements_differ_on = (0..before.tracks.len().max(after.tracks.len()))
        .filter(|&track| {
            let [first, second] =
                sides.map(|smf| smf.tracks.get(track).map_or(&[][..], Vec::as_slice));
            !written_state(first).eq(written_state(second))
        })
        .collect();

    Some(NotCompared {
        kind: Uncompared::IndependentSequences,
        count: Counted::Events {
            before: before_count,
            after: after_count,
        },
        locations: vec![NotComparedLocation::IndependentSequences {
            before_format: crate::take::format_number(before.header.format),
            after_format: crate::take::format_number(after.header.format),
            before_tracks: before.tracks.len(),
            after_tracks: after.tracks.len(),
            before_sequences,
            after_sequences,
            state_statements_differ_on,
        }],
    })
}

fn written_state<'a>(
    events: &'a [midly::TrackEvent<'a>],
) -> impl Iterator<Item = (u32, TrackEventKind<'a>)> + 'a {
    events
        .iter()
        .scan(0, |tick, event| {
            *tick += event.delta.as_int();
            Some((*tick, event.kind))
        })
        .filter(|(_, kind)| {
            matches!(
                kind,
                TrackEventKind::Meta(MetaMessage::Tempo(_) | MetaMessage::TimeSignature(..))
                    | TrackEventKind::Midi {
                        message: MidiMessage::ProgramChange { .. }
                            | MidiMessage::Controller { .. }
                            | MidiMessage::PitchBend { .. }
                            | MidiMessage::ChannelAftertouch { .. },
                        ..
                    }
            )
        })
}

/// The kinds `diff` does not compare in which the two Takes differ.
///
/// Two Takes differ in a kind where its events differ at the event level —
/// track, Tick and content. A meaningful change in the order of unchanged
/// SysEx messages at one track and Tick is also disclosed (#126). A
/// release velocity is read through the note it ends instead, because the
/// release's track and Tick are the note's and are already compared: two
/// notes `diff` matched differ in it where their releases carry different
/// velocities, and a note added or removed is reported as that.
///
/// `matched_to` is `diff`'s matching, each before note's partner by position
/// among the after notes.
pub(crate) fn not_compared(
    [before_smf, after_smf]: [&midly::Smf; 2],
    before_notes: &[Note],
    after_notes: &[Note],
    matched_to: &[Option<usize>],
    held_key_orders: BTreeSet<(usize, u32, u8, u8)>,
    parameters: Option<[&crate::parameter::Analysis; 2]>,
    bank_compared: impl Fn(usize, u32, u8, u8) -> bool,
) -> Vec<NotCompared> {
    let before_events = events(before_smf, before_notes);
    let after_events = events(after_smf, after_notes);
    let mut names_by_track = HashMap::new();
    let mut names_at = |track: usize| {
        names_by_track
            .entry(track)
            .or_insert_with(|| {
                [before_smf, after_smf].map(|smf| {
                    smf.tracks
                        .get(track)
                        .map(|events| crate::take::track_names(events))
                        .unwrap_or_default()
                })
            })
            .clone()
    };

    let mut found = BTreeMap::new();
    let events_of = |before, after| Counted::Events { before, after };
    for (&kind, mine) in &before_events {
        let theirs = after_events.get(&kind);
        if Some(mine) != theirs {
            found.insert(kind, events_of(count(mine), theirs.map_or(0, count)));
        }
    }
    for (&kind, theirs) in &after_events {
        if !before_events.contains_key(&kind) {
            found.insert(kind, events_of(0, count(theirs)));
        }
    }

    let system_orders = system_order_changes(before_smf, after_smf);
    let written_orders = written_order_changes(before_smf, after_smf);
    let mut sysex_locations = Vec::new();
    let same_tick = sysex_order_locations(before_smf, after_smf);
    for (track, tick) in same_tick
        .into_iter()
        .chain(split_sysex_changes(before_smf, after_smf))
        .chain(written_orders.iter().filter_map(|(track, site)| {
            (site.kind == Uncompared::SysEx).then_some((*track, site.tick))
        }))
        .chain(system_orders.iter().filter_map(|&(track, tick, pair)| {
            (pair == SystemOrder::ResetAndStatement).then_some((track, tick))
        }))
        .collect::<std::collections::BTreeSet<_>>()
    {
        let [before_names, after_names] = names_at(track);
        sysex_locations.push(NotComparedLocation::SysExOrder {
            track,
            before_track_names: before_names,
            after_track_names: after_names,
            tick,
        });
    }
    if !sysex_locations.is_empty() {
        found.entry(Uncompared::SysEx).or_insert_with(|| {
            events_of(
                before_events.get(&Uncompared::SysEx).map_or(0, count),
                after_events.get(&Uncompared::SysEx).map_or(0, count),
            )
        });
    }

    let mut written_locations = BTreeMap::<_, Vec<_>>::new();
    for NotCompared {
        kind,
        count,
        locations,
    } in track_end_disclosures(before_smf, after_smf, &mut names_at)
    {
        found.insert(kind, count);
        written_locations.insert(kind, locations);
    }
    if let Some(NotCompared {
        kind,
        count,
        locations,
    }) = message_context(
        before_smf,
        after_smf,
        parameters,
        &mut names_at,
        &bank_compared,
    ) {
        found.insert(kind, count);
        written_locations.insert(kind, locations);
    }
    for (kind, count, locations) in pedal_lift_locations(
        before_smf,
        after_smf,
        before_notes,
        after_notes,
        &mut names_at,
    ) {
        found.insert(kind, count);
        written_locations.insert(kind, locations);
    }
    if !held_key_orders.is_empty() {
        let sites = held_key_orders.len();
        found.insert(Uncompared::HeldKeyOrder, events_of(sites, sites));
    }
    let held_key_locations = held_key_orders
        .into_iter()
        .map(|(track, tick, channel, pitch)| {
            (
                track,
                WrittenOrderSite {
                    tick,
                    kind: Uncompared::HeldKeyOrder,
                    channel: Some(channel),
                    pitch: Some(pitch),
                },
            )
        });
    let escape_locations = system_orders.into_iter().filter_map(|(track, tick, pair)| {
        (pair == SystemOrder::EscapeAndChannel).then_some((
            track,
            WrittenOrderSite {
                tick,
                kind: Uncompared::Other,
                channel: None,
                pitch: None,
            },
        ))
    });
    for (track, site) in written_orders
        .into_iter()
        .filter(|(_, site)| site.kind != Uncompared::SysEx)
        .chain(escape_locations)
        .chain(held_key_locations)
    {
        let [before_names, after_names] = names_at(track);
        written_locations
            .entry(site.kind)
            .or_default()
            .push(NotComparedLocation::WrittenOrder {
                kind: site.kind,
                track,
                before_track_names: before_names,
                after_track_names: after_names,
                tick: site.tick,
                channel: site.channel,
                pitch: site.pitch,
            });
        found.entry(site.kind).or_insert_with(|| {
            events_of(
                before_events.get(&site.kind).map_or(0, count),
                after_events.get(&site.kind).map_or(0, count),
            )
        });
    }

    let notes_differing = before_notes
        .iter()
        .zip(matched_to)
        .filter_map(|(note, partner)| partner.map(|partner| (note, &after_notes[partner])))
        .filter(|(mine, theirs)| mine.release_velocity != theirs.release_velocity)
        .count();
    if notes_differing > 0 {
        found.insert(
            Uncompared::ReleaseVelocity,
            Counted::Notes { notes_differing },
        );
    }

    found
        .into_iter()
        .map(|(kind, count)| NotCompared {
            kind,
            count,
            locations: match kind {
                Uncompared::UnpairedRelease => unpaired_release_locations(
                    before_events.get(&kind),
                    after_events.get(&kind),
                    &mut names_at,
                ),
                Uncompared::SysEx => std::mem::take(&mut sysex_locations),
                _ => written_locations.remove(&kind).unwrap_or_default(),
            },
        })
        .collect()
}

fn track_end_disclosures(
    before_smf: &midly::Smf<'_>,
    after_smf: &midly::Smf<'_>,
    names_at: &mut impl FnMut(usize) -> [Arc<[String]>; 2],
) -> impl Iterator<Item = NotCompared> {
    let mut moved_ends = Vec::new();
    let mut premature_ends = Vec::new();
    let mut trailing_counts = [0, 0];
    let mut premature_counts = [0, 0];
    for track in 0..before_smf.tracks.len().max(after_smf.tracks.len()) {
        let endings = [before_smf, after_smf].map(|smf| {
            smf.tracks
                .get(track)
                .map(|events| TrackEnding::read(events))
        });
        let trailing = endings.map(|ending| {
            matches!(ending, Some(TrackEnding::Final { tick, last_event_tick }) if tick > last_event_tick)
        });
        for (count, trailing) in trailing_counts.iter_mut().zip(trailing) {
            *count += usize::from(trailing);
        }
        let premature = endings.map(|ending| match ending {
            Some(TrackEnding::Premature(fault)) => Some(fault),
            _ => None,
        });
        if premature.iter().any(Option::is_some) {
            for (count, fault) in premature_counts.iter_mut().zip(premature) {
                *count += usize::from(fault.is_some());
            }
            let [before, after] = premature;
            let [before_track_names, after_track_names] = names_at(track);
            premature_ends.push(NotComparedLocation::PrematureEndOfTrack {
                track,
                before_track_names,
                after_track_names,
                before,
                after,
            });
            continue;
        }
        let [before_tick, after_tick] =
            endings.map(|ending| ending.and_then(TrackEnding::final_tick));
        // Compare valid ends by absolute Tick (#134), including a missing end.
        if trailing.contains(&true) && before_tick != after_tick {
            let [before_track_names, after_track_names] = names_at(track);
            moved_ends.push(NotComparedLocation::EndOfTrack {
                track,
                before_track_names,
                after_track_names,
                before_tick,
                after_tick,
            });
        }
    }
    [
        (Uncompared::EndOfTrack, trailing_counts, moved_ends),
        (
            Uncompared::PrematureEndOfTrack,
            premature_counts,
            premature_ends,
        ),
    ]
    .into_iter()
    .filter(|(_, _, locations)| !locations.is_empty())
    .map(|(kind, [before, after], locations)| NotCompared {
        kind,
        count: Counted::Events { before, after },
        locations,
    })
}

/// Disclose the context of individual messages left outside the comparison (#123).
fn message_context(
    before_smf: &midly::Smf<'_>,
    after_smf: &midly::Smf<'_>,
    parameters: Option<[&crate::parameter::Analysis; 2]>,
    names_at: &mut impl FnMut(usize) -> [Arc<[String]>; 2],
    bank_compared: &impl Fn(usize, u32, u8, u8) -> bool,
) -> Option<NotCompared> {
    if before_smf.tracks == after_smf.tracks
        && parameters.is_none_or(|sides| sides.iter().all(|side| side.unranked().is_empty()))
    {
        return None;
    }
    let [before_parameters, after_parameters] =
        parameters.map_or([None, None], |sides| sides.map(Some));
    let before = message_context_sites(before_smf, before_parameters, bank_compared);
    let after = message_context_sites(after_smf, after_parameters, bank_compared);
    let sites: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
    let locations: Vec<_> = sites
        .into_iter()
        .filter_map(|site @ (track, tick)| {
            let [before, after] = [&before, &after].map(|sites| sites.get(&site));
            let unranked = [before, after]
                .into_iter()
                .flatten()
                .any(|site| site.unranked);
            let writes_differ = before.zip(after).is_some_and(|(before, after)| {
                before.residual.messages.iter().any(|(position, message)| {
                    after.residual.messages.get(position).is_some_and(|other| {
                        message.channel == other.channel
                            && message.controller == other.controller
                            && message != other
                    })
                })
            });
            if !unranked && !message_placement_differs(before, after) {
                return None;
            }
            let [before_track_names, after_track_names] = names_at(track);
            if unranked || writes_differ {
                Some(NotComparedLocation::ParameterData {
                    track,
                    before_track_names,
                    after_track_names,
                    tick,
                    unranked_parameter_data: unranked,
                })
            } else {
                Some(NotComparedLocation::MessageContext {
                    track,
                    before_track_names,
                    after_track_names,
                    tick,
                })
            }
        })
        .collect();
    if locations.is_empty() {
        return None;
    }
    let [before, after] = [before, after].map(|sites| {
        sites
            .values()
            .map(|site| site.residual.messages.len())
            .sum()
    });
    Some(NotCompared {
        kind: Uncompared::MessageContext,
        count: Counted::Events { before, after },
        locations,
    })
}

#[derive(Default)]
struct ContextAt<'data> {
    residual: ContextOrder<'data>,
    parameter_orders: BTreeMap<u8, ContextOrder<'data>>,
    unranked: bool,
}

#[derive(Default)]
struct ContextOrder<'data> {
    events: Vec<TrackEventKind<'data>>,
    messages: BTreeMap<usize, ContextMessage>,
}

impl<'data> ContextOrder<'data> {
    fn push(&mut self, event: TrackEventKind<'data>, message: Option<ContextMessage>) {
        if let Some(message) = message {
            self.messages.insert(self.events.len(), message);
        }
        self.events.push(event);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ContextMessage {
    channel: u8,
    controller: u8,
    parameter_byte: Option<u8>,
    parameter_target: Option<crate::ParameterTarget>,
}

fn message_context_sites<'data>(
    smf: &midly::Smf<'data>,
    parameters: Option<&crate::parameter::Analysis>,
    bank_compared: &impl Fn(usize, u32, u8, u8) -> bool,
) -> BTreeMap<(usize, u32), ContextAt<'data>> {
    let mut sites = BTreeMap::new();
    for (track, events) in smf.tracks.iter().enumerate() {
        let mut tick = 0;
        let mut index = 0;
        for at_tick in events.chunk_by(|_, next| next.delta.as_int() == 0) {
            tick += at_tick[0].delta.as_int();
            let mut site = ContextAt::default();
            for (offset, event) in at_tick.iter().enumerate() {
                let mut message = context_message(&event.kind, parameters.is_some());
                if message.as_ref().is_some_and(|message| {
                    bank_compared(track, tick, message.channel, message.controller)
                }) {
                    continue;
                }
                let mut covered = false;
                if let (Some(read), Some(message)) = (parameters, &mut message) {
                    let source_index = index + offset;
                    covered = read.covered(track, source_index);
                    message.parameter_target = read.target(track, source_index);
                    site.unranked |= read.unranked().contains(&(track, source_index));
                    // An unresolved parameter message still sees the written
                    // order of that channel's parameter messages (#148).
                    if crate::parameter::is_parameter_controller(message.controller) {
                        site.parameter_orders
                            .entry(message.channel)
                            .or_default()
                            .push(event.kind, (!covered).then_some(*message));
                    }
                }
                if !covered {
                    site.residual.push(event.kind, message);
                }
            }
            if !site.residual.messages.is_empty() {
                site.parameter_orders
                    .retain(|_, order| !order.messages.is_empty());
                sites.insert((track, tick), site);
            }
            index += at_tick.len();
        }
    }
    sites
}

fn message_placement_differs(
    before: Option<&ContextAt<'_>>,
    after: Option<&ContextAt<'_>>,
) -> bool {
    let (Some(before), Some(after)) = (before, after) else {
        return before.is_some() || after.is_some();
    };
    context_order_differs(&before.residual, &after.residual)
        || before.parameter_orders.iter().any(|(channel, order)| {
            after
                .parameter_orders
                .get(channel)
                .is_some_and(|other| context_order_differs(order, other))
        })
}

fn context_order_differs(before: &ContextOrder<'_>, after: &ContextOrder<'_>) -> bool {
    if before.messages != after.messages {
        return true;
    }
    let indices: Vec<_> = (0..before.events.len()).collect();
    let involves_context = |first: &usize, second: &usize| {
        before.messages.contains_key(first) || before.messages.contains_key(second)
    };
    let [before, after] = [before, after].map(|site| site.events.as_slice());
    if before == after {
        return false;
    }
    if matched_order_reversed(
        &indices,
        exact_order_matches(before, after),
        involves_context,
    ) {
        return true;
    }

    // Events can move across a contextual message while their values change.
    // Match MIDI addresses after checking the order of unchanged payloads.
    let [before, after] = [before, after].map(|events| {
        events
            .iter()
            .copied()
            .map(|event| match event {
                TrackEventKind::Midi { channel, message } => TrackEventKind::Midi {
                    channel,
                    message: crate::rank::participant_address(message),
                },
                other => other,
            })
            .collect::<Vec<_>>()
    });
    matched_order_reversed(
        &indices,
        exact_order_matches(&before, &after),
        involves_context,
    )
}

fn context_message(event: &TrackEventKind<'_>, parameter_readings: bool) -> Option<ContextMessage> {
    let TrackEventKind::Midi {
        channel,
        message: MidiMessage::Controller { controller, value },
    } = event
    else {
        return None;
    };
    let number = controller.as_int();
    let unresolved_data_value =
        (parameter_readings && matches!(number, 6 | 38 | 98..=101)).then(|| value.as_int());
    matches!(number, 0 | 32 | 6 | 38 | 96..=101 | 84 | 88 | FIRST_CHANNEL_MODE..=127).then_some(
        ContextMessage {
            channel: channel.as_int(),
            controller: number,
            parameter_byte: unresolved_data_value,
            parameter_target: None,
        },
    )
}

fn pedal_lift_locations(
    before_smf: &midly::Smf<'_>,
    after_smf: &midly::Smf<'_>,
    before_notes: &[Note],
    after_notes: &[Note],
    names_at: &mut impl FnMut(usize) -> [Arc<[String]>; 2],
) -> Vec<(Uncompared, Counted, Vec<NotComparedLocation>)> {
    use crate::passage::pedal_tail::LiftedPedal;
    if before_smf.header.format == after_smf.header.format && before_smf.tracks == after_smf.tracks
    {
        return Vec::new();
    }
    let [mut before, mut after] = [(before_smf, before_notes), (after_smf, after_notes)]
        .map(|(smf, notes)| crate::passage::pedal_tail::damper_lifts(smf, notes));
    if before == after {
        return Vec::new();
    }
    let mut found = Vec::new();
    for pedal in [LiftedPedal::Damper, LiftedPedal::Sostenuto] {
        let [mut before, mut after] = [&mut before, &mut after].map(|lifts| {
            let mut mine = BTreeMap::new();
            for ((lifted, track, tick, channel), notes) in std::mem::take(lifts) {
                if lifted == pedal {
                    mine.insert((track, tick, channel), notes);
                } else {
                    lifts.insert((lifted, track, tick, channel), notes);
                }
            }
            mine
        });
        if before == after {
            continue;
        }
        let count = Counted::Events {
            before: before.len(),
            after: after.len(),
        };
        let sites: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
        let locations = sites
            .into_iter()
            .filter_map(|site @ (track, tick, channel)| {
                let before_notes = before.remove(&site).unwrap_or_default();
                let after_notes = after.remove(&site).unwrap_or_default();
                if before_notes == after_notes {
                    return None;
                }
                let [before_track_names, after_track_names] = names_at(track);
                Some(match pedal {
                    LiftedPedal::Damper => NotComparedLocation::DamperLift {
                        track,
                        before_track_names,
                        after_track_names,
                        tick,
                        channel,
                        before_notes,
                        after_notes,
                    },
                    LiftedPedal::Sostenuto => NotComparedLocation::SostenutoLift {
                        track,
                        before_track_names,
                        after_track_names,
                        tick,
                        channel,
                        before_notes,
                        after_notes,
                    },
                })
            })
            .collect();
        let kind = match pedal {
            LiftedPedal::Damper => Uncompared::DamperLift,
            LiftedPedal::Sostenuto => Uncompared::SostenutoLift,
        };
        found.push((kind, count, locations));
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WrittenOrderSite {
    pub(crate) tick: u32,
    pub(crate) kind: Uncompared,
    channel: Option<u8>,
    pitch: Option<u8>,
}

/// Same-site order and instrument-name scope that the replay must preserve (#134).
pub(crate) fn written_order_changes(
    before: &midly::Smf<'_>,
    after: &midly::Smf<'_>,
) -> Vec<(usize, WrittenOrderSite)> {
    let mut changes = Vec::new();
    for (track, (before, after)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        if before == after {
            continue;
        }
        let before = written_sequences(before);
        let after = written_sequences(after);
        for (site, first) in before {
            let Some(second) = after.get(&site) else {
                continue;
            };
            if first == *second || first.len() != second.len() {
                continue;
            }
            let mut content = HashMap::<_, (usize, usize)>::new();
            for (event, _) in first {
                content.entry(event).or_default().0 += 1;
            }
            for (event, _) in second {
                content.entry(*event).or_default().1 += 1;
            }
            if content.values().all(|(before, after)| before == after) {
                changes.push((track, site));
            }
        }
    }
    changes.extend(tuning_order_changes(before, after));
    changes
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum TuningOrderEvent<'a> {
    Write(&'a [u8]),
    Strike(u8, MidiMessage),
}

fn tuning_order_changes(
    before: &midly::Smf<'_>,
    after: &midly::Smf<'_>,
) -> Vec<(usize, WrittenOrderSite)> {
    if before.tracks == after.tracks {
        return Vec::new();
    }
    let [mine, theirs] = [before, after].map(crate::rank::TuningHistory::read);
    if !mine.has_non_realtime_writes() || !theirs.has_non_realtime_writes() {
        return Vec::new();
    }
    let mut changes = Vec::new();
    for (track, (before, after)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        let [a, b] = [(before, &mine), (after, &theirs)]
            .map(|(events, tuning)| tuning_sequences(events, tuning, track));
        for (tick, events) in a {
            let Some(other) = b.get(&tick) else {
                continue;
            };
            let [mine_addresses, other_addresses] = [events.as_slice(), other.as_slice()]
                .map(|events| events.iter().map(|&(_, event)| event).collect::<Vec<_>>());
            if mine_addresses == other_addresses {
                continue;
            }
            let matches = exact_order_matches(&mine_addresses, &other_addresses);
            let indices: Vec<_> = (0..events.len()).collect();
            let reversed = matched_order_reversed(&indices, matches.clone(), |&first, &second| {
                let (write, strike, channel, message) = match (events[first].1, events[second].1) {
                    (TuningOrderEvent::Write(_), TuningOrderEvent::Strike(channel, message)) => {
                        (first, second, channel, message)
                    }
                    (TuningOrderEvent::Strike(channel, message), TuningOrderEvent::Write(_)) => {
                        (second, first, channel, message)
                    }
                    _ => return false,
                };
                let position = |order| (tick, track, order);
                let matched_position =
                    |index: usize| position(other[matches[index].expect("matched event")].0);
                mine.prepares(
                    position(events[write].0),
                    position(events[strike].0),
                    channel,
                    message,
                ) || theirs.prepares(
                    matched_position(write),
                    matched_position(strike),
                    channel,
                    message,
                )
            });
            if reversed {
                changes.push((
                    track,
                    WrittenOrderSite {
                        tick,
                        kind: Uncompared::SysEx,
                        channel: None,
                        pitch: None,
                    },
                ));
            }
        }
    }
    changes
}

type TuningSequences<'a> = BTreeMap<u32, Vec<(usize, TuningOrderEvent<'a>)>>;

fn tuning_sequences<'a>(
    events: &[midly::TrackEvent<'_>],
    tuning: &'a crate::rank::TuningHistory<'_>,
    track: usize,
) -> TuningSequences<'a> {
    let mut sequences = BTreeMap::new();
    let mut tick = 0;
    for (index, event) in events.iter().enumerate() {
        tick += event.delta.as_int();
        let TrackEventKind::Midi { channel, message } = event.kind else {
            continue;
        };
        if crate::rank::is_strike(&message) {
            sequences.entry(tick).or_insert_with(Vec::new).push((
                index,
                TuningOrderEvent::Strike(
                    channel.as_int(),
                    crate::rank::participant_address(message),
                ),
            ));
        }
    }
    sequences
        .into_iter()
        .filter_map(|(tick, mut events)| {
            let strikes = events.len();
            events.extend(
                tuning
                    .tunings_at(tick)
                    .filter_map(|((_, writer, index), payload)| {
                        (writer == track).then_some((index, TuningOrderEvent::Write(payload)))
                    }),
            );
            if events.len() == strikes {
                return None;
            }
            events.sort_unstable_by_key(|&(index, _)| index);
            Some((tick, events))
        })
        .collect()
}

type WrittenSequences<'a> = BTreeMap<WrittenOrderSite, Vec<(TrackEventKind<'a>, Option<u8>)>>;

fn written_sequences<'a>(events: &[midly::TrackEvent<'a>]) -> WrittenSequences<'a> {
    let mut sequences = WrittenSequences::new();
    let mut tick = 0;
    let mut prefix = None;
    for event in events {
        tick += event.delta.as_int();
        let (kind, channel, pitch, scope) = match event.kind {
            TrackEventKind::Meta(MetaMessage::MidiChannel(channel)) => {
                prefix = Some(channel.as_int());
                continue;
            }
            TrackEventKind::Meta(MetaMessage::TrackName(_)) => {
                (Uncompared::TrackName, None, None, None)
            }
            TrackEventKind::Meta(MetaMessage::InstrumentName(_)) => {
                (Uncompared::Text, None, None, prefix)
            }
            TrackEventKind::Midi { channel, message } => {
                prefix = None;
                match message {
                    MidiMessage::ChannelAftertouch { .. } => (
                        Uncompared::ChannelPressure,
                        Some(channel.as_int()),
                        None,
                        None,
                    ),
                    MidiMessage::Aftertouch { key, .. } => (
                        Uncompared::PolyphonicKeyPressure,
                        Some(channel.as_int()),
                        Some(key.as_int()),
                        None,
                    ),
                    _ => continue,
                }
            }
            _ => continue,
        };
        sequences
            .entry(WrittenOrderSite {
                tick,
                kind,
                channel,
                pitch,
            })
            .or_default()
            .push((event.kind, scope));
    }
    sequences
}

/// How many of each event, by track and Tick, of each kind not compared.
type Events<'a> = HashMap<(usize, u32, TrackEventKind<'a>), usize>;

/// Events of a kind `diff` does not compare, counted by track, Tick and content.
/// Track ends are read separately (#134).
fn events<'a>(smf: &midly::Smf<'a>, notes: &[Note]) -> HashMap<Uncompared, Events<'a>> {
    let paired_releases: HashSet<_> = notes
        .iter()
        .map(|note| (note.track, note.off_event))
        .collect();
    let mut found: HashMap<Uncompared, Events<'a>> = HashMap::new();
    for (track, events) in smf.tracks.iter().enumerate() {
        let mut tick = 0u32;
        for (index, event) in events.iter().enumerate() {
            tick += event.delta.as_int();
            let release = matches!(
                event.kind,
                TrackEventKind::Midi { message, .. } if release_message(message).is_some()
            );
            let kind = if release && !paired_releases.contains(&(track, index)) {
                Some(Uncompared::UnpairedRelease)
            } else {
                uncompared(&event.kind)
            };
            if let Some(kind) = kind {
                if kind == Uncompared::EndOfTrack {
                    continue;
                }
                *found
                    .entry(kind)
                    .or_default()
                    .entry((track, tick, event.kind))
                    .or_insert(0) += 1;
            }
        }
    }
    found
}

fn unpaired_release_locations<'a>(
    before: Option<&Events<'a>>,
    after: Option<&Events<'a>>,
    names_at: &mut impl FnMut(usize) -> [Arc<[String]>; 2],
) -> Vec<NotComparedLocation> {
    let mut locations = BTreeMap::new();
    for (side, events) in [before, after].into_iter().enumerate() {
        for (&(track, tick, event), &count) in events.into_iter().flatten() {
            let TrackEventKind::Midi { channel, message } = event else {
                unreachable!("an unpaired release is a MIDI message");
            };
            let message = release_message(message).expect("an unpaired release message");
            locations
                .entry((track, tick, channel.as_int(), message))
                .or_insert([0, 0])[side] = count;
        }
    }
    locations
        .into_iter()
        .filter(|(_, [before, after])| before != after)
        .map(|((track, tick, channel, message), [before, after])| {
            let [before_names, after_names] = names_at(track);
            NotComparedLocation::UnpairedRelease {
                track,
                before_track_names: before_names,
                after_track_names: after_names,
                tick,
                channel,
                message,
                before,
                after,
            }
        })
        .collect()
}

fn release_message(message: MidiMessage) -> Option<ReleaseMessage> {
    match message {
        MidiMessage::NoteOff { key, vel } => Some(ReleaseMessage::NoteOff {
            pitch: key.as_int(),
            velocity: vel.as_int(),
        }),
        MidiMessage::NoteOn { key, vel } if vel.as_int() == 0 => Some(ReleaseMessage::NoteOn {
            pitch: key.as_int(),
            velocity: 0,
        }),
        _ => None,
    }
}

fn count(events: &Events) -> usize {
    events.values().sum()
}

fn sysex_order_locations(before: &midly::Smf<'_>, after: &midly::Smf<'_>) -> Vec<(usize, u32)> {
    fn by_site<'a>(smf: &midly::Smf<'a>) -> BTreeMap<(usize, u32), Vec<Cow<'a, [u8]>>> {
        let mut packets = BTreeMap::<_, Vec<_>>::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let mut tick = 0;
            for event in events {
                tick += event.delta.as_int();
                if matches!(
                    event.kind,
                    TrackEventKind::SysEx(_) | TrackEventKind::Escape(_)
                ) {
                    packets.entry((track, tick)).or_default().push(event.kind);
                }
            }
        }
        packets
            .into_iter()
            .filter_map(|(site, events)| {
                let messages = complete_sysex_at_tick(events);
                (messages.len() > 1).then_some((site, messages))
            })
            .collect()
    }

    let after = by_site(after);
    by_site(before)
        .into_iter()
        .filter_map(|((track, tick), before)| {
            let after = after.get(&(track, tick))?;
            sysex_order_changed(&before, after).then_some((track, tick))
        })
        .collect()
}

/// Whether complete messages at one track and Tick reversed a causal pair.
pub(crate) fn sysex_order_changed_at_tick(
    before: &[TrackEventKind<'_>],
    after: &[TrackEventKind<'_>],
) -> bool {
    sysex_order_changed(
        &complete_sysex_at_tick(before.iter().copied()),
        &complete_sysex_at_tick(after.iter().copied()),
    )
}

/// Read complete messages within a site. Stand-alone escapes and packets
/// completing a message at a different Tick are outside this check (#126).
fn complete_sysex_at_tick<'a>(
    events: impl IntoIterator<Item = TrackEventKind<'a>>,
) -> Vec<Cow<'a, [u8]>> {
    complete_sysex(events.into_iter().map(|event| (0, event)))
        .into_iter()
        .map(|(_, _, payload)| payload)
        .collect()
}

/// End Ticks where a message continued across Ticks assembles to a different payload.
pub(crate) fn split_sysex_changes(
    before: &midly::Smf<'_>,
    after: &midly::Smf<'_>,
) -> Vec<(usize, u32)> {
    type SplitPayloads<'a> = BTreeMap<(u32, u32), BTreeMap<Cow<'a, [u8]>, usize>>;

    fn split_payloads<'a>(track: &[midly::TrackEvent<'a>]) -> SplitPayloads<'a> {
        let completed = complete_sysex(track.iter().scan(0, |tick, event| {
            *tick += event.delta.as_int();
            Some((*tick, event.kind))
        }));
        let mut split = BTreeMap::<_, BTreeMap<_, _>>::new();
        for (start, end, payload) in completed {
            if start != end {
                *split
                    .entry((start, end))
                    .or_default()
                    .entry(payload)
                    .or_default() += 1;
            }
        }
        split
    }

    let mut changes = Vec::new();
    for (track, (before, after)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        if before == after {
            continue;
        }
        let after = split_payloads(after);
        for (span, payloads) in split_payloads(before) {
            if after.get(&span).is_some_and(|other| *other != payloads) {
                changes.push((track, span.1));
            }
        }
    }
    changes
}

pub(crate) fn complete_sysex<'a, Place: Copy>(
    events: impl IntoIterator<Item = (Place, TrackEventKind<'a>)>,
) -> Vec<(Place, Place, Cow<'a, [u8]>)> {
    let mut complete = Vec::new();
    let mut pending: Option<(Place, Vec<u8>)> = None;
    for (tick, event) in events {
        match event {
            TrackEventKind::SysEx(payload) if payload.ends_with(&[0xf7]) => {
                pending = None;
                complete.push((tick, tick, Cow::Borrowed(payload)));
            }
            TrackEventKind::SysEx(payload) => pending = Some((tick, payload.to_vec())),
            TrackEventKind::Escape(part) => {
                if let Some((start, mut payload)) = pending.take() {
                    payload.extend_from_slice(part);
                    if part.ends_with(&[0xf7]) {
                        complete.push((start, tick, Cow::Owned(payload)));
                    } else {
                        pending = Some((start, payload));
                    }
                }
            }
            _ => {}
        }
    }
    complete
}

/// GM System On at the completing event. A split message has to be broadcast
/// and contained within one Tick (#134, #143).
pub(crate) fn gm_system_on_completions<'a>(
    events: impl IntoIterator<Item = (u32, TrackEventKind<'a>)>,
) -> Vec<(usize, Cow<'a, [u8]>)> {
    complete_gm_system_on(events)
        .filter_map(|((start, first), (end, index), payload)| {
            (start == end && (first == index || payload[1] == 0x7f)).then_some((index, payload))
        })
        .collect()
}

/// Broadcast GM System On ends channel settings at the completing event (#147, #148).
pub(crate) fn broadcast_gm_system_on<'a, Events>(
    events: Events,
) -> impl Iterator<Item = usize> + use<'a, Events>
where
    Events: IntoIterator<Item = (u32, TrackEventKind<'a>)>,
{
    complete_gm_system_on(events)
        .filter_map(|(_, (_, index), payload)| (payload[1] == 0x7f).then_some(index))
}

type PositionedEvent<Place> = (Place, usize);

pub(crate) fn complete_gm_system_on<'a, Place: Copy>(
    events: impl IntoIterator<Item = (Place, TrackEventKind<'a>)>,
) -> impl Iterator<
    Item = (
        PositionedEvent<Place>,
        PositionedEvent<Place>,
        Cow<'a, [u8]>,
    ),
> {
    let positioned = events
        .into_iter()
        .enumerate()
        .map(|(index, (place, event))| ((place, index), event));
    complete_sysex(positioned)
        .into_iter()
        .filter(|(_, _, payload)| crate::rank::gm_system_on(payload))
}

/// The written output is known only if every packet names the same port (#155).
pub(crate) struct RoutedGmSystemOn<'a> {
    pub(crate) tick: u32,
    pub(crate) event: usize,
    pub(crate) single_packet: bool,
    pub(crate) port: Option<midly::num::u7>,
    pub(crate) payload: Cow<'a, [u8]>,
}

impl RoutedGmSystemOn<'_> {
    pub(crate) fn is_broadcast(&self) -> bool {
        self.payload[1] == 0x7f
    }
}

/// Absolute Ticks and the port in force at each written event.
pub(crate) fn timed_track<'a, 'track>(
    track: &'track [midly::TrackEvent<'a>],
) -> impl Iterator<Item = (u32, TrackEventKind<'a>, Option<midly::num::u7>)> + Clone + 'track
where
    'a: 'track,
{
    track.iter().scan((0, None), |(tick, port), event| {
        *tick += event.delta.as_int();
        if let TrackEventKind::Meta(MetaMessage::MidiPort(written)) = event.kind {
            *port = Some(written);
        }
        Some((*tick, event.kind, *port))
    })
}

/// Whether a broadcast reaches a candidate in the last written setting.
/// Statements are in Tick, track and event order. At the last Tick only each
/// track's final statement can contribute to the continuing reading.
pub(crate) fn broadcast_reaches_setting<T>(
    port: Option<midly::num::u7>,
    tick: u32,
    statements: &[T],
    position: impl Fn(&T) -> (u32, usize, Option<midly::num::u7>),
) -> bool {
    let end = statements.partition_point(|statement| position(statement).0 <= tick);
    let Some(last) = statements[..end].last() else {
        return false;
    };
    let latest = position(last).0;
    let mut last_track = None;
    statements[..end]
        .iter()
        .rev()
        .map(position)
        .take_while(|&(at, _, _)| at == latest)
        .filter(|&(_, track, _)| last_track.replace(track) != Some(track))
        .any(|(_, _, written)| ports_may_share(port, written))
}

pub(crate) fn routed_gm_system_on<'a>(
    events: impl IntoIterator<Item = (u32, TrackEventKind<'a>)>,
) -> impl Iterator<Item = RoutedGmSystemOn<'a>> {
    routed_sysex(events)
        .filter(|(_, _, _, _, payload)| crate::rank::gm_system_on(payload))
        .map(|(first, tick, event, port, payload)| RoutedGmSystemOn {
            tick,
            event,
            single_packet: first == event,
            port,
            payload,
        })
}

type RoutedSysEx<'a> = (usize, u32, usize, Option<midly::num::u7>, Cow<'a, [u8]>);

pub(crate) fn routed_sysex<'a>(
    events: impl IntoIterator<Item = (u32, TrackEventKind<'a>)>,
) -> impl Iterator<Item = RoutedSysEx<'a>> {
    let mut written_port = None;
    let mut packet_port = None;
    let timed = events
        .into_iter()
        .enumerate()
        .map(move |(index, (tick, kind))| {
            match kind {
                TrackEventKind::Meta(MetaMessage::MidiPort(port)) => written_port = Some(port),
                TrackEventKind::SysEx(_) | TrackEventKind::Escape(_)
                    if packet_port.map(|(_, port)| port) != written_port =>
                {
                    // Consecutive packets on one port share its first packet's index.
                    packet_port = written_port.map(|port| (index, port));
                }
                _ => {}
            }
            ((tick, index, packet_port), kind)
        });
    complete_sysex(timed).into_iter().map(
        |((_, first, opening_port), (tick, event, closing_port), payload)| {
            let port = opening_port
                .filter(|&opening| Some(opening) == closing_port)
                .map(|(_, written)| written);
            (first, tick, event, port, payload)
        },
    )
}

pub(crate) fn ports_may_share(
    first: Option<midly::num::u7>,
    second: Option<midly::num::u7>,
) -> bool {
    match (first, second) {
        (Some(first), Some(second)) => first == second,
        _ => true,
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum SystemOrder {
    ResetAndStatement,
    EscapeAndChannel,
}

pub(crate) fn system_order_changes(
    before: &midly::Smf<'_>,
    after: &midly::Smf<'_>,
) -> Vec<(usize, u32, SystemOrder)> {
    let mut changes = Vec::new();
    for (track, (before, after)) in before.tracks.iter().zip(&after.tracks).enumerate() {
        if before == after {
            continue;
        }
        let after = system_sequences(after);
        for (tick, before) in system_sequences(before) {
            let Some(after) = after.get(&tick) else {
                continue;
            };
            if reset_order_reversed(&before, after) {
                changes.push((track, tick, SystemOrder::ResetAndStatement));
            }
            if order_reversed(&before, after, |a, b| {
                matches!(
                    (a, b),
                    (SystemEvent::Escape(_), SystemEvent::Midi(..))
                        | (SystemEvent::Midi(..), SystemEvent::Escape(_))
                )
            }) {
                changes.push((track, tick, SystemOrder::EscapeAndChannel));
            }
        }
    }
    changes
}

#[derive(Eq, PartialEq, Hash)]
enum SystemEvent<'a> {
    Reset(Cow<'a, [u8]>, Option<midly::num::u7>),
    Escape(&'a [u8]),
    Midi(u4, MidiMessage, Option<midly::num::u7>),
}

fn reset_order_reversed(before: &[SystemEvent<'_>], after: &[SystemEvent<'_>]) -> bool {
    if before == after {
        return false;
    }
    let mut positions = exact_order_matches(before, after);
    let mut matched_after = vec![false; after.len()];
    let mut remaining = HashMap::<_, [Vec<_>; 2]>::new();
    let mut record = |side: usize, index, event: &SystemEvent<'_>| {
        if let SystemEvent::Midi(channel, message, _) = *event {
            let address = (channel, crate::rank::participant_address(message));
            remaining.entry(address).or_default()[side].push(index);
        }
    };
    for (index, position) in positions.iter().enumerate() {
        match position {
            Some(position) => matched_after[*position] = true,
            None => record(0, index, &before[index]),
        }
    }
    for (index, (event, matched)) in after.iter().zip(matched_after).enumerate() {
        if !matched {
            record(1, index, event);
        }
    }

    // A single changed statement can be paired at each address after identical
    // occurrences have been matched (#134).
    for [before, after] in remaining.values() {
        if let ([before], [after]) = (before.as_slice(), after.as_slice()) {
            positions[*before] = Some(*after);
        }
    }
    matched_order_reversed(before, positions, |first, second| match (first, second) {
        (SystemEvent::Reset(payload, reset_port), SystemEvent::Midi(_, message, port))
        | (SystemEvent::Midi(_, message, port), SystemEvent::Reset(payload, reset_port)) => {
            crate::rank::gm_system_on_resets(payload, *message)
                && (payload[1] != 0x7f || ports_may_share(*reset_port, *port))
        }
        _ => false,
    })
}

fn system_sequences<'a>(events: &[midly::TrackEvent<'a>]) -> BTreeMap<u32, Vec<SystemEvent<'a>>> {
    let by_tick = events.iter().scan(0, |tick, event| {
        *tick += event.delta.as_int();
        Some((*tick, event.kind))
    });
    let mut resets = routed_gm_system_on(by_tick.clone())
        .filter(|reset| reset.single_packet || reset.is_broadcast())
        .peekable();
    let mut port = None;
    let mut sites = BTreeMap::new();
    let mut at = Vec::new();
    let mut tick = 0;
    let mut continuing = false;
    let finish = |sites: &mut BTreeMap<_, _>, tick, at: &mut Vec<_>| {
        if at.iter().any(|kind| !matches!(kind, SystemEvent::Midi(..))) {
            sites.insert(tick, std::mem::take(at));
        } else {
            at.clear();
        }
    };
    for (index, (event_tick, kind)) in by_tick.enumerate() {
        if event_tick != tick {
            finish(&mut sites, tick, &mut at);
            tick = event_tick;
        }
        if let Some(reset) = resets.next_if(|reset| reset.event == index) {
            at.push(SystemEvent::Reset(reset.payload, reset.port));
        }
        match kind {
            TrackEventKind::SysEx(payload) => continuing = !payload.ends_with(&[0xf7]),
            TrackEventKind::Escape(bytes) if continuing => continuing = !bytes.ends_with(&[0xf7]),
            TrackEventKind::Escape(bytes) => at.push(SystemEvent::Escape(bytes)),
            TrackEventKind::Meta(MetaMessage::MidiPort(written)) => port = Some(written),
            TrackEventKind::Midi { channel, message } => {
                at.push(SystemEvent::Midi(channel, message, port))
            }
            _ => {}
        }
    }
    finish(&mut sites, tick, &mut at);
    sites
}

/// Whether the same payload occurrences at a site reversed a causal pair.
fn sysex_order_changed(before: &[Cow<'_, [u8]>], after: &[Cow<'_, [u8]>]) -> bool {
    order_reversed(before, after, |first, second| {
        crate::rank::sysex_tunings_conflict(first, second)
    })
}

fn order_reversed<T: Eq + Hash>(before: &[T], after: &[T], pair: impl Fn(&T, &T) -> bool) -> bool {
    before != after && matched_order_reversed(before, exact_order_matches(before, after), pair)
}

fn exact_order_matches<T: Eq + Hash>(before: &[T], after: &[T]) -> Vec<Option<usize>> {
    let mut after_positions = HashMap::<_, VecDeque<_>>::new();
    for (index, event) in after.iter().enumerate() {
        after_positions.entry(event).or_default().push_back(index);
    }
    before
        .iter()
        .map(|event| after_positions.get_mut(event)?.pop_front())
        .collect()
}

fn matched_order_reversed<T>(
    before: &[T],
    positions: Vec<Option<usize>>,
    pair: impl Fn(&T, &T) -> bool,
) -> bool {
    let matched: Vec<_> = positions
        .into_iter()
        .zip(before)
        .filter_map(|(position, event)| Some((position?, event)))
        .collect();
    matched
        .iter()
        .enumerate()
        .any(|(index, (first_position, first))| {
            matched[index + 1..]
                .iter()
                .any(|(second_position, second)| {
                    first_position > second_position && pair(first, second)
                })
        })
}
