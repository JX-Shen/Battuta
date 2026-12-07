//! Cutting a passage out of a Take: the Bars a `--bars` range names, and the
//! state the Take had already set by the time they began.
//!
//! `crate::bars` decides which Ticks a Bar range covers. This is the surgery
//! that turns that span into a Take of its own, which `mid play --bars` needs
//! because FluidSynth plays a file from its beginning and has no range
//! playback. See #4 and #100 for which events travel.

use crate::bars::{BarRange, BarSpan};
use crate::error::{Error, Result, SysExOrderAgainst};
use crate::note::{Note, NoteId};
use crate::rank;
use crate::take::Take;
use crate::track::with_delta_times;
use midly::{MetaMessage, MidiMessage, Smf, TrackEvent, TrackEventKind};
use serde::Serialize;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};

pub(crate) mod pedal_tail;

/// The event of an omitted note that overlaps a kept note's written extent (#136).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OmittedNoteEvent {
    Strike,
    Release,
}

/// An overlap on the same channel and pitch. What it does to sound depends on the receiver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PassageNoteOverlap {
    pub kept_note: NoteId,
    pub omitted_note: NoteId,
    pub event: OmittedNoteEvent,
    /// Where the omitted event was written in the source Take.
    pub tick: u32,
}

pub(crate) struct PreparedPassage {
    pub(crate) take: Take,
    pub(crate) note_overlaps: Vec<PassageNoteOverlap>,
    /// The end of the selected Bars, in passage Ticks. Any tail starts here.
    pub(crate) selection_end: u32,
}

impl Take {
    /// The Take restricted to a Bar range: that passage, and nothing else.
    ///
    /// The passage begins at Tick 0. One left at the Ticks it was found at
    /// would open with as many Bars of silence as precede it, which is the
    /// whole of what asking for a passage is trying to avoid.
    ///
    /// It carries the notes that start inside the range, whole, and the state
    /// the Take had already set by the time the range began (#4). Non-note
    /// events travel inside the range and through the last kept release,
    /// including notes held by the damper or sostenuto (#100, #124). If the
    /// range ends at the Take's final Tick, those closing events travel too (#113).
    /// Written releases that can cut a kept note travel independently (#136).
    pub fn passage(&self, bars: BarRange) -> Result<Take> {
        self.passage_with_note_overlaps(bars).map(|(take, _)| take)
    }

    /// Prepare the passage and disclose its omitted restrikes (#136).
    pub fn passage_with_note_overlaps(
        &self,
        bars: BarRange,
    ) -> Result<(Take, Vec<PassageNoteOverlap>)> {
        self.prepare_passage(bars)
            .map(|passage| (passage.take, passage.note_overlaps))
    }

    pub(crate) fn prepare_passage(&self, bars: BarRange) -> Result<PreparedPassage> {
        self.require_complete()?;
        let (span, take_end) = self.bar_span_and_length(bars)?;
        let selection_end =
            u32::try_from(span.end - u64::from(span.start)).map_err(|_| Error::PassageTooLong {
                start: span.start,
                end: span.end,
            })?;
        let source = self.smf()?;

        let mut notes = vec![NoteSelection::default(); source.tracks.len()];
        let mut kept = Vec::new();
        let mut earlier_releases = HashSet::new();
        let all_notes = self.notes()?;
        for note in &all_notes {
            if span.contains(note.start) {
                notes[note.track].kept.insert(note.on_event);
                notes[note.track].kept.insert(note.off_event);
                kept.push(note);
            } else {
                notes[note.track].omitted_releases.insert(note.off_event);
                if note.start < span.start && note.start + note.duration >= span.start {
                    earlier_releases.insert((note.track, note.off_event));
                }
            }
        }
        // A written release that can cut a kept note travels independently (#113, #136).
        for (track, index) in
            pedal_tail::releases_to_carry(&source.tracks, &kept, &notes, &earlier_releases)
        {
            notes[track].omitted_releases.remove(&index);
        }

        let (closing, still_sounding) = if span.end == u64::from(take_end) {
            (Some(take_end), None)
        } else {
            pedal_tail::sounding_end(&source.tracks, &kept, &notes, span.start, take_end)
        };
        if span.end > u64::from(take_end) {
            if let Some(note) = still_sounding {
                let end_track = source
                    .tracks
                    .iter()
                    .position(|track| {
                        track.iter().map(|event| event.delta.as_int()).sum::<u32>() == take_end
                    })
                    .expect("a track reaches the Take's end");
                return Err(Error::PassagePaddingWouldExtendVoice {
                    note_track: note.track,
                    strike: note.start,
                    channel: note.channel,
                    pitch: note.pitch,
                    end_track,
                    end_tick: take_end,
                });
            }
        }
        let length =
            still_sounding.map_or(selection_end, |_| selection_end.max(take_end - span.start));
        let window = PassageWindow {
            span,
            // Keep the Take's own closing events as well (#113).
            closing: if u64::from(take_end) <= span.end {
                Some(take_end)
            } else {
                closing
            },
            length,
        };

        // What each track puts at the passage's first Tick, gathered across all
        // of them, because the question it answers is a cross-track one.
        let mut landings = Vec::new();
        let mut sysex_landings = Vec::new();
        let mut tracks = source
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| {
                restricted(
                    track,
                    window,
                    &notes[index],
                    index,
                    &mut landings,
                    &mut sysex_landings,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        // The combined track length carries the silence. Extending a shorter
        // track as well may create a delta it cannot write (#119, #136).
        if tracks.iter().all(|track| track.end < length) {
            if let Some(track) = tracks.iter_mut().max_by_key(|track| track.last_event()) {
                track.end = length;
            }
        }
        let smf = Smf {
            header: source.header,
            tracks: tracks
                .into_iter()
                .map(PassageTrack::finish)
                .collect::<Result<_>>()?,
        };
        keeps_the_sysex_orders(&source, &sysex_landings, &landings)?;
        keeps_the_orders_the_take_stated(&landings, &source, &smf)?;
        let take = Take::from_smf(&smf)?;
        Ok(PreparedPassage {
            take,
            note_overlaps: omitted_strikes(
                &all_notes,
                pedal_tail::voice_ends(&source.tracks, &kept, &notes, span.start),
                window,
            ),
            selection_end,
        })
    }
}

fn omitted_strikes(
    all_notes: &[Note],
    kept: Vec<(&Note, Option<u32>)>,
    window: PassageWindow,
) -> Vec<PassageNoteOverlap> {
    let mut by_pitch: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (note, sounds_until) in kept {
        by_pitch
            .entry((note.channel, note.pitch))
            .or_default()
            .push((note, sounds_until));
    }
    let mut overlaps = Vec::new();
    for omitted in all_notes
        .iter()
        .filter(|note| u64::from(note.start) >= window.span.end && window.carries(note.start))
    {
        let tick = omitted.start;
        let Some(notes) = by_pitch.get(&(omitted.channel, omitted.pitch)) else {
            continue;
        };
        for &(kept, sounds_until) in notes {
            let written = kept.start + kept.duration;
            // A pedal that sustains the key past its written release is a held key too (#162).
            let overlaps_kept = match sounds_until {
                None => kept.start <= tick,
                Some(end) if end > written => kept.start <= tick && tick < end,
                _ if kept.track == omitted.track => {
                    let strike = (tick, omitted.on_event);
                    (kept.start, kept.on_event) < strike && strike < (written, kept.off_event)
                }
                _ => kept.start <= tick && tick <= written,
            };
            if overlaps_kept {
                overlaps.push(PassageNoteOverlap {
                    kept_note: kept.id.clone(),
                    omitted_note: omitted.id.clone(),
                    event: OmittedNoteEvent::Strike,
                    tick,
                });
            }
        }
    }
    overlaps
}

#[derive(Clone, Default)]
struct NoteSelection {
    kept: HashSet<usize>,
    omitted_releases: HashSet<usize>,
}

impl NoteSelection {
    fn is_unpaired_release(&self, index: usize) -> bool {
        !self.kept.contains(&index) && !self.omitted_releases.contains(&index)
    }
}

/// One event the passage puts at its first Tick, and the Tick it held before.
///
/// Carries both the MIDI message and the state address/value. Passage
/// safety also checks relations outside the pairs compared by diff. See #34.
struct Landing {
    track: usize,
    channel: Option<u8>,
    message: Option<MidiMessage>,
    state: Option<(LandingState, i32)>,
    /// The Tick this event held in the Take the passage was cut from.
    from: u32,
    source_order: usize,
    passage_order: usize,
    reset: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LandingState {
    Program,
    Controller(u8),
    Bend,
    Pressure,
    Tempo,
}

impl LandingState {
    fn name(self) -> &'static str {
        match self {
            Self::Program => "program change",
            Self::Controller(_) => "controller",
            Self::Bend => "bend",
            Self::Pressure => "channel pressure",
            Self::Tempo => "tempo",
        }
    }
}

struct SysExLanding<'a> {
    track: usize,
    from: u32,
    port: Option<u8>,
    completion: (u32, usize),
    payload: Cow<'a, [u8]>,
}

fn keeps_the_sysex_orders(
    source: &Smf<'_>,
    sysex: &[SysExLanding<'_>],
    landings: &[Landing],
) -> Result<()> {
    let tuning = std::cell::LazyCell::new(|| rank::TuningHistory::read(source));
    for (index, message) in sysex.iter().enumerate() {
        let loses_order_with = |track, from| track != message.track && from != message.from;
        let refusal = |other_track, other_tick, against| Error::PassageWouldLoseSysExOrder {
            sysex_track: message.track,
            sysex_tick: message.from,
            other_track,
            other_tick,
            against,
        };
        for other in sysex[index + 1..]
            .iter()
            .filter(|other| loses_order_with(other.track, other.from))
        {
            let (first, second) = (&message.payload, &other.payload);
            let distinct_ports = matches!((message.port, other.port), (Some(a), Some(b)) if a != b);
            let against = if rank::sysex_tunings_conflict(first, second)
                || rank::mixed_default_tunings_conflict(first, second)
            {
                SysExOrderAgainst::Tuning
            } else if !distinct_ports && rank::broadcast_master_volumes_conflict(first, second) {
                SysExOrderAgainst::MasterVolume
            } else {
                continue;
            };
            return Err(refusal(other.track, other.from, against));
        }

        // General MIDI System On resets channel state (#113, #136).
        if rank::gm_system_on(&message.payload) {
            if let Some(other) = landings
                .iter()
                .find(|other| loses_order_with(other.track, other.from) && other.message.is_some())
            {
                return Err(refusal(
                    other.track,
                    other.from,
                    SysExOrderAgainst::ChannelMessage,
                ));
            }
        }
        if let Some(other) = landings.iter().find(|other| {
            let (Some(channel), Some(strike)) = (other.channel, other.message) else {
                return false;
            };
            let (tick, index) = message.completion;
            rank::is_strike(&strike)
                && loses_order_with(other.track, other.from)
                && tuning.prepares(
                    (tick, message.track, index),
                    (other.from, other.track, other.source_order),
                    channel,
                    strike,
                )
        }) {
            return Err(refusal(other.track, other.from, SysExOrderAgainst::Strike));
        }
    }
    Ok(())
}

/// Refuse a passage that would state no order where the Take stated one.
///
/// Inheriting is a collapse: everything the Take had already set arrives at the
/// passage's first Tick, from however many Ticks away. Within one track that
/// costs nothing — a Rank still orders them, and it orders them as they were.
/// Across two tracks it costs the order itself. A Program stated on one track at
/// Tick 0 and a chord struck on another at Tick 960 are ordered by *time* in the
/// Take, unambiguously and without any rule being needed; put both at the
/// passage's first Tick and a Rank is the only thing that could order them, and
/// a Rank does not run between tracks (ADR-0008). The passage would sound one
/// way or the other depending on the player.
///
/// So this is not the reading `Take::unranked` does. That one reports a site the
/// *author* left open, which is theirs to leave (ADR-0003) and is reported
/// rather than refused. This is a site `mid` would be creating, out of one that
/// was closed, while preparing an audition nobody asked to be approximate — and
/// `CHARTER.md` refuses rather than answering plausibly.
///
/// A pair that already shared a Tick keeps its written relation unless cutting
/// earlier notes changes what the key history determines there (#136).
fn keeps_the_orders_the_take_stated(
    landings: &[Landing],
    source: &Smf<'_>,
    passage: &Smf<'_>,
) -> Result<()> {
    let source_keys = OnceCell::new();
    let passage_keys = OnceCell::new();
    let program_readers: HashSet<_> = landings
        .iter()
        .filter(|landing| {
            landing.message.is_some_and(|message| {
                rank::is_strike(&message)
                    || matches!(message, MidiMessage::Controller { controller, .. }
                        if matches!(controller.as_int(), 0 | 32))
            })
        })
        .map(|landing| landing.channel)
        .collect();
    // All statements still travel. Only the last at each address on each track
    // can leave a value in force, except Programs with a Bank Select or strike (#113, #136).
    let final_statements = crate::reading::last_statements(landings.iter().filter_map(|landing| {
        let (state, _) = landing.state?;
        Some(((landing.channel, state), landing.track, landing))
    }));
    let can_leave_value = |landing: &Landing, state| {
        (state == LandingState::Program && program_readers.contains(&landing.channel))
            || std::ptr::eq(
                final_statements[&(landing.channel, state)][&landing.track],
                landing,
            )
    };
    let compared = landings.iter().filter(|landing| {
        landing.state.is_some()
            || landing.reset
            || landing.message.as_ref().is_some_and(rank::participates)
    });
    let mut by_channel: BTreeMap<Option<u8>, BTreeMap<usize, Vec<&Landing>>> = BTreeMap::new();
    for landing in compared.clone() {
        by_channel
            .entry(landing.channel)
            .or_default()
            .entry(landing.track)
            .or_default()
            .push(landing);
    }
    for state in compared {
        let others = by_channel[&state.channel]
            .iter()
            .filter(|(track, _)| **track != state.track)
            .flat_map(|(_, events)| events);
        for other in others {
            if state.from == other.from {
                if let Some((release, strike)) = state.message.zip(other.message) {
                    if let Some(pitch) = rank::release_strike_key(release, strike)
                        .filter(|_| rank::is_strike(&strike))
                    {
                        let channel = state
                            .channel
                            .expect("a release and strike from one channel");
                        let previously = source_keys
                            .get_or_init(|| rank::KeyHistory::read(source))
                            .rank_at(
                                state.from,
                                channel,
                                (state.track, state.source_order, release),
                                (other.track, other.source_order, strike),
                            );
                        let after_cut = passage_keys
                            .get_or_init(|| rank::KeyHistory::read(passage))
                            .rank_at(
                                0,
                                channel,
                                (state.track, state.passage_order, release),
                                (other.track, other.passage_order, strike),
                            );
                        if previously.is_none() && after_cut.is_some() {
                            return Err(Error::PassageWouldUnrankReleaseAndStrike {
                                release_track: state.track,
                                strike_track: other.track,
                                tick: state.from,
                                channel,
                                pitch,
                            });
                        }
                    }
                }
                continue;
            }
            if let Some(pair) = state
                .message
                .zip(other.message)
                .and_then(|(left, right)| rank::governs(&left, &right))
            {
                return Err(Error::PassageWouldLoseAnOrder {
                    stating: state.track,
                    sounding: other.track,
                    from: state.from,
                    at: other.from,
                    channel: state.channel.expect("a ranked channel event"),
                    state: pair.governing_named(),
                    against: pair.governed_named(),
                });
            }
            if let Some((LandingState::Controller(controller), _)) = state.state {
                if other.reset && rank::resets_controller(controller) {
                    return Err(Error::PassageWouldLoseControllerResetOrder {
                        controller,
                        channel: state.channel.expect("a Controller channel"),
                        stated_track: state.track,
                        stated_tick: state.from,
                        reset_track: other.track,
                        reset_tick: other.from,
                    });
                }
            }
            let Some((kind, value)) = state.state else {
                continue;
            };
            let name = kind.name();
            if let Some((other_kind, other_value)) = other.state {
                if kind == other_kind
                    && value != other_value
                    && can_leave_value(state, kind)
                    && can_leave_value(other, kind)
                {
                    let mut address = name.to_string();
                    if let LandingState::Controller(controller) = kind {
                        address.push_str(&format!(" CC{controller}"));
                    }
                    if let Some(channel) = state.channel {
                        address.push_str(&format!(" on channel {channel}"));
                    }
                    return Err(Error::PassageWouldLoseStateOrder {
                        state: address,
                        first_track: state.track,
                        first_tick: state.from,
                        first_value: value,
                        second_track: other.track,
                        second_tick: other.from,
                        second_value: other_value,
                    });
                }
            }
            if other.message.as_ref().is_some_and(rank::is_strike) {
                return Err(Error::PassageWouldLoseAnOrder {
                    stating: state.track,
                    sounding: other.track,
                    from: state.from,
                    at: other.from,
                    channel: state.channel.expect("a state of the struck channel"),
                    state: name,
                    against: "strikes",
                });
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PassageWindow {
    span: BarSpan,
    closing: Option<u32>,
    length: u32,
}

impl PassageWindow {
    fn carries(self, tick: u32) -> bool {
        self.span.contains(tick)
            || self
                .closing
                .is_some_and(|closing| self.span.start <= tick && tick <= closing)
    }
}

struct PassageTrack<'a> {
    events: Vec<(u32, TrackEventKind<'a>)>,
    end: u32,
}

impl<'a> PassageTrack<'a> {
    fn last_event(&self) -> u32 {
        self.events.last().map_or(0, |&(tick, _)| tick)
    }

    fn finish(mut self) -> Result<Vec<TrackEvent<'a>>> {
        self.events
            .push((self.end, TrackEventKind::Meta(MetaMessage::EndOfTrack)));
        with_delta_times(self.events)
    }
}

struct PendingSysEx {
    from: u32,
    at: Option<u32>,
    port: Option<u8>,
    landing_payload: Option<Vec<u8>>,
}

/// One track of a Take, restricted to a passage and moved to Tick 0.
///
/// Retain the track's own end inside the selection when it can be written.
fn restricted<'a>(
    track: &[TrackEvent<'a>],
    window: PassageWindow,
    notes: &NoteSelection,
    index_of_track: usize,
    landings: &mut Vec<Landing>,
    sysex_landings: &mut Vec<SysExLanding<'a>>,
) -> Result<PassageTrack<'a>> {
    let span = window.span;
    let mut events: Vec<(u32, TrackEventKind<'a>)> = Vec::new();
    let mut tick = 0u32;
    let mut sysex: Option<PendingSysEx> = None;
    let mut source_prefix = None;
    let mut carried_prefix = None;
    let mut source_port = None;
    let mut sysex_lands = |from, port, completion, payload| {
        sysex_landings.push(SysExLanding {
            track: index_of_track,
            from,
            port,
            completion,
            payload,
        });
    };
    let cannot_carry = |tick| Error::PassageCannotCarrySysEx {
        track: index_of_track,
        tick,
    };

    // Everything the passage puts at its own first Tick, whether it was carried
    // there by inheritance or was already at the Tick the passage begins on.
    let mut lands = |at: u32, kind: &TrackEventKind<'a>, from: u32, source_order, passage_order| {
        if at != 0 {
            return;
        }
        let (channel, message, state) = match kind {
            TrackEventKind::Meta(MetaMessage::Tempo(value)) => (
                None,
                None,
                Some((LandingState::Tempo, value.as_int() as i32)),
            ),
            TrackEventKind::Midi { channel, message } => {
                let state = match message {
                    MidiMessage::ProgramChange { program } => {
                        Some((LandingState::Program, i32::from(program.as_int())))
                    }
                    MidiMessage::Controller { controller, value } if controller.as_int() < 120 => {
                        Some((
                            LandingState::Controller(controller.as_int()),
                            i32::from(value.as_int()),
                        ))
                    }
                    MidiMessage::PitchBend { bend } => {
                        Some((LandingState::Bend, i32::from(bend.as_int())))
                    }
                    MidiMessage::ChannelAftertouch { vel } => {
                        Some((LandingState::Pressure, i32::from(vel.as_int())))
                    }
                    _ => None,
                };
                (Some(channel.as_int()), Some(*message), state)
            }
            _ => return,
        };
        let reset = matches!(kind, TrackEventKind::Midi {
            message: MidiMessage::Controller { controller, .. }, ..
        } if controller.as_int() == crate::controller::RESET_ALL_CONTROLLERS);
        landings.push(Landing {
            track: index_of_track,
            channel,
            message,
            state,
            from,
            source_order,
            passage_order,
            reset,
        });
    };

    for (index, event) in track.iter().enumerate() {
        tick += event.delta.as_int();
        match event.kind {
            TrackEventKind::Midi { .. } => source_prefix = None,
            TrackEventKind::Meta(MetaMessage::MidiChannel(channel)) => {
                source_prefix = Some((channel.as_int(), tick));
            }
            TrackEventKind::Meta(MetaMessage::MidiPort(port)) => source_port = Some(port.as_int()),
            _ => {}
        }
        if let TrackEventKind::Midi {
            message: message @ (MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. }),
            ..
        } = event.kind
        {
            // Whether this note is in the passage was settled by where it
            // starts. One that runs past the last Bar line keeps its note-off
            // wherever that falls: it was struck in this passage, and
            // shortening it here would make `play` disagree with the duration
            // `inspect` reports for the same note.
            // An unpaired release is a message in its own right (#113).
            let unpaired_release = !rank::is_strike(&message)
                && notes.is_unpaired_release(index)
                && window.carries(tick);
            if notes.kept.contains(&index) || unpaired_release {
                let at = tick.saturating_sub(span.start);
                lands(at, &event.kind, tick, index, events.len());
                events.push((at, event.kind));
                carried_prefix = None;
            }
            continue;
        }
        if matches!(event.kind, TrackEventKind::Meta(MetaMessage::EndOfTrack)) {
            continue;
        }

        let mut at = if tick < span.start {
            outlives_its_moment(&event.kind).then_some(0)
        } else {
            window.carries(tick).then_some(tick - span.start)
        };

        // A continuation belongs to the preceding F0 on this track, up to the
        // F7 terminator. Carry the packets with their offsets intact (#113).
        match event.kind {
            TrackEventKind::SysEx(bytes) => {
                if let Some(pending) = sysex.take() {
                    if pending.at.is_some() {
                        return Err(cannot_carry(pending.from));
                    }
                }
                if bytes.ends_with(&[0xf7]) {
                    if at == Some(0) {
                        sysex_lands(tick, source_port, (tick, index), Cow::Borrowed(bytes));
                    }
                } else {
                    sysex = Some(PendingSysEx {
                        from: tick,
                        at,
                        port: source_port,
                        landing_payload: (at == Some(0)).then(|| bytes.to_vec()),
                    });
                }
            }
            TrackEventKind::Escape(bytes) => {
                if let Some(pending) = sysex.as_mut() {
                    // A complete message has a written port only when all its
                    // packets have that port (#156).
                    if pending.port != source_port {
                        pending.port = None;
                    }
                    if tick < span.start {
                        at = Some(0);
                    }
                    if let Some(first_at) = pending.at {
                        if at != first_at.checked_add(tick - pending.from) {
                            return Err(cannot_carry(tick));
                        }
                    }
                    if at != Some(0) {
                        pending.landing_payload = None;
                    }
                    if let Some(payload) = &mut pending.landing_payload {
                        payload.extend_from_slice(bytes);
                    }
                    if bytes.ends_with(&[0xf7]) {
                        if let Some(payload) = pending.landing_payload.take() {
                            sysex_lands(
                                pending.from,
                                pending.port,
                                (tick, index),
                                Cow::Owned(payload),
                            );
                        }
                        sysex = None;
                    }
                }
            }
            _ => {}
        }

        if let Some(at) = at {
            match event.kind {
                TrackEventKind::Midi { .. } => carried_prefix = None,
                TrackEventKind::Meta(MetaMessage::MidiChannel(_)) => carried_prefix = source_prefix,
                TrackEventKind::Meta(MetaMessage::InstrumentName(_)) if source_prefix.is_none() => {
                    if let Some((channel, prefix_tick)) = carried_prefix {
                        return Err(Error::PassageWouldReactivateChannelPrefix {
                            track: index_of_track,
                            tick,
                            prefix_tick,
                            channel,
                        });
                    }
                }
                _ => {}
            }
            lands(at, &event.kind, tick, index, events.len());
            events.push((at, event.kind));
        }
    }
    if let Some(pending) = sysex {
        if pending.at.is_some() {
            return Err(cannot_carry(pending.from));
        }
    }

    let mut track = PassageTrack { events, end: 0 };
    let last_event = track.last_event();
    let written_end = tick
        .saturating_sub(span.start)
        .min(window.length)
        .max(last_event);
    track.end = if midly::num::u28::try_from(written_end - last_event).is_some() {
        written_end
    } else {
        last_event
    };
    Ok(track)
}

/// Whether an event sets something that is still true after it — the state a
/// passage starting part way through the Take has to inherit to sound like
/// itself.
///
/// Tempo and time signature are what the passage is measured in. The rest
/// follow from the same rule and the boundary in `CHARTER.md`: a program
/// change, a controller, a pitch bend and a SysEx setup message are all in the
/// file, so they are the Piece, and a passage heard without them is heard as
/// something the Take does not say.
///
/// Left behind is everything belonging to a moment the passage does not
/// contain: notes, a note's aftertouch, an SMPTE offset for a start the passage
/// is not, sequencer-specific data no device ever hears, and the text events
/// that name a place — a marker reading "Chorus" is about the Bar it sits in,
/// not about every Bar after it. A stand-alone `Escape` is raw bytes outside
/// the format's own framing. An `Escape` continuing a SysEx travels as part of
/// that message (#113).
fn outlives_its_moment(kind: &TrackEventKind) -> bool {
    match kind {
        TrackEventKind::Midi {
            message: MidiMessage::Controller { controller, .. },
            ..
        } => !matches!(controller.as_int(), 120 | 123),
        TrackEventKind::Midi { message, .. } => matches!(
            message,
            MidiMessage::ProgramChange { .. }
                | MidiMessage::PitchBend { .. }
                | MidiMessage::ChannelAftertouch { .. }
        ),
        TrackEventKind::SysEx(_) => true,
        TrackEventKind::Escape(_) => false,
        TrackEventKind::Meta(meta) => matches!(
            meta,
            MetaMessage::Tempo(_)
                | MetaMessage::TimeSignature(..)
                | MetaMessage::KeySignature(..)
                // What the track calls itself, which it goes on being called.
                | MetaMessage::TrackNumber(_)
                | MetaMessage::TrackName(_)
                | MetaMessage::InstrumentName(_)
                | MetaMessage::ProgramName(_)
                | MetaMessage::DeviceName(_)
                | MetaMessage::MidiChannel(_)
                | MetaMessage::MidiPort(_)
        ),
    }
}
