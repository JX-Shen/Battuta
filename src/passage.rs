//! Cutting a passage out of a Take: the Bars a `--bars` range names, and the
//! state the Take had already set by the time they began.
//!
//! `crate::bars` decides which Ticks a Bar range covers. This is the surgery
//! that turns that span into a Take of its own, which `mid play --bars` needs
//! because FluidSynth plays a file from its beginning and has no range
//! playback. See #4 and #100 for which events travel.

use crate::bars::{BarRange, TickSpan};
use crate::error::{Error, Result, SysExOrderAgainst};
use crate::rank;
use crate::take::Take;
use crate::track::with_delta_times;
use crate::unranked::State;
use midly::{MetaMessage, MidiMessage, TrackEvent, TrackEventKind};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

pub(crate) mod pedal_tail;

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
    pub fn passage(&self, bars: BarRange) -> Result<Take> {
        self.require_complete()?;
        let (span, take_end) = self.tick_span_and_length(bars)?;
        let mut smf = self.smf()?;

        // Both events of a paired note travel or neither does. An omitted
        // note's release must not look like an unpaired release.
        let mut notes = vec![NoteSelection::default(); smf.tracks.len()];
        let mut kept = Vec::new();
        let all_notes = self.notes()?;
        for note in &all_notes {
            if span.start <= note.start && note.start < span.end {
                notes[note.track].kept.insert(note.on_event);
                notes[note.track].kept.insert(note.off_event);
                kept.push(note);
            } else {
                notes[note.track].omitted_releases.insert(note.off_event);
            }
        }

        let (closing, still_sounding) = if span.end >= take_end {
            // Keep non-note events on the Take's closing Bar line as well (#113).
            (Some(take_end), false)
        } else {
            pedal_tail::sounding_end(&smf.tracks, &kept, &notes, span, take_end)
        };
        let window = PassageWindow {
            span,
            closing,
            take_end: still_sounding.then_some(take_end),
        };

        // What each track puts at the passage's first Tick, gathered across all
        // of them, because the question it answers is a cross-track one.
        let mut landings = Vec::new();
        let mut sysex_landings = Vec::new();
        for (index, track) in smf.tracks.iter_mut().enumerate() {
            *track = restricted(
                track,
                window,
                &notes[index],
                index,
                &mut landings,
                &mut sysex_landings,
            )?;
        }
        keeps_the_sysex_orders(&sysex_landings, &landings)?;
        keeps_the_orders_the_take_stated(&landings)?;
        Take::from_smf(&smf)
    }
}

#[derive(Clone, Default)]
struct NoteSelection {
    kept: HashSet<usize>,
    omitted_releases: HashSet<usize>,
}

impl NoteSelection {
    fn keeps_unpaired_release(&self, index: usize, tick: u32, span: TickSpan) -> bool {
        span.start <= tick
            && tick < span.end
            && !self.kept.contains(&index)
            && !self.omitted_releases.contains(&index)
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
    /// State kind, Controller number where applicable, and value in its own units.
    state: Option<(State, Option<u8>, i32)>,
    /// The Tick this event held in the Take the passage was cut from.
    from: u32,
    reset: bool,
}

struct SysExLanding<'a> {
    track: usize,
    from: u32,
    payload: Cow<'a, [u8]>,
}

fn keeps_the_sysex_orders(sysex: &[SysExLanding<'_>], landings: &[Landing]) -> Result<()> {
    for (index, message) in sysex.iter().enumerate() {
        let loses_order_with = |track, from| track != message.track && from != message.from;
        let refusal = |other_track, other_tick, against| Error::PassageWouldLoseSysExOrder {
            sysex_track: message.track,
            sysex_tick: message.from,
            other_track,
            other_tick,
            against,
        };
        if let Some(other) = sysex[index + 1..].iter().find(|other| {
            loses_order_with(other.track, other.from)
                && rank::sysex_tunings_conflict(&message.payload, &other.payload)
        }) {
            return Err(refusal(other.track, other.from, SysExOrderAgainst::Tuning));
        }

        // General MIDI System On resets channel state (#113).
        if matches!(&*message.payload, [0x7e, device, 0x09, 0x01, 0xf7] if *device <= 0x7f) {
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
    }
    Ok(())
}

fn final_programs(landings: &[Landing]) -> BTreeMap<(Option<u8>, usize), usize> {
    let mut observed = HashSet::new();
    let mut final_programs = BTreeMap::new();
    for (index, landing) in landings.iter().enumerate() {
        let Some(message) = landing.message else {
            continue;
        };
        match message {
            MidiMessage::ProgramChange { .. } => {
                final_programs.insert((landing.channel, landing.track), index);
            }
            MidiMessage::Controller { controller, .. } if matches!(controller.as_int(), 0 | 32) => {
                observed.insert(landing.channel);
            }
            _ if rank::is_strike(&message) => {
                observed.insert(landing.channel);
            }
            _ => {}
        }
    }
    final_programs.retain(|(channel, _), _| !observed.contains(channel));
    final_programs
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
/// A pair that shared a Tick in the Take already is left alone: it arrived
/// unranked and the passage has taken nothing away.
fn keeps_the_orders_the_take_stated(landings: &[Landing]) -> Result<()> {
    // The earlier Programs are still carried. Only the final statements compete
    // when there is no Bank Select or strike at the landing on that channel (#113).
    let final_programs = final_programs(landings);
    let compared = landings
        .iter()
        .enumerate()
        .filter(|(_, landing)| {
            landing.state.is_some()
                || landing.reset
                || landing.message.as_ref().is_some_and(rank::participates)
        })
        .filter_map(|(index, landing)| match landing.message {
            Some(MidiMessage::ProgramChange { .. })
                if final_programs
                    .get(&(landing.channel, landing.track))
                    .is_some_and(|last| *last != index) =>
            {
                None
            }
            _ => Some(landing),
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
            if let Some((State::Controller, Some(controller), _)) = state.state {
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
            let Some((kind, controller, value)) = state.state else {
                continue;
            };
            let name = match kind {
                State::Program => "program change",
                State::Controller => "controller",
                State::Bend => "bend",
                State::Tempo => "tempo",
                State::Release => unreachable!("release is not continuing state"),
            };
            if let Some((other_kind, other_controller, other_value)) = other.state {
                if kind == other_kind && controller == other_controller && value != other_value {
                    let mut address = name.to_string();
                    if let Some(controller) = controller {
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
    span: TickSpan,
    closing: Option<u32>,
    take_end: Option<u32>,
}

struct PendingSysEx {
    from: u32,
    at: Option<u32>,
    landing_payload: Option<Vec<u8>>,
}

/// One track of a Take, restricted to a passage and moved to Tick 0.
///
/// The Take's own end-of-track is replaced with one at the track's last carried
/// event or the end of the selected Bars, whichever comes later.
///
/// Leaving events behind merges the gaps around them, so a passage can need a
/// longer delta time than any the Take it came from held. That is why this
/// refuses rather than returning: the encoding rule is `track`'s
/// `with_delta_times`, and it is the same rule `apply` writes through.
fn restricted<'a>(
    track: &[TrackEvent<'a>],
    window: PassageWindow,
    notes: &NoteSelection,
    index_of_track: usize,
    landings: &mut Vec<Landing>,
    sysex_landings: &mut Vec<SysExLanding<'a>>,
) -> Result<Vec<TrackEvent<'a>>> {
    let PassageWindow {
        span,
        closing,
        take_end,
    } = window;
    let mut events: Vec<(u32, TrackEventKind<'a>)> = Vec::new();
    let mut tick = 0u32;
    let mut sysex: Option<PendingSysEx> = None;
    let mut sysex_lands = |from, payload| {
        sysex_landings.push(SysExLanding {
            track: index_of_track,
            from,
            payload,
        });
    };
    let cannot_carry = |tick| Error::PassageCannotCarrySysEx {
        track: index_of_track,
        tick,
    };

    // Everything the passage puts at its own first Tick, whether it was carried
    // there by inheritance or was already at the Tick the passage begins on.
    let mut lands = |at: u32, kind: &TrackEventKind<'a>, from: u32| {
        if at != 0 {
            return;
        }
        let (channel, message, state) = match kind {
            TrackEventKind::Meta(MetaMessage::Tempo(value)) => (
                None,
                None,
                Some((State::Tempo, None, value.as_int() as i32)),
            ),
            TrackEventKind::Midi { channel, message } => {
                let state = match message {
                    MidiMessage::ProgramChange { program } => {
                        Some((State::Program, None, i32::from(program.as_int())))
                    }
                    MidiMessage::Controller { controller, value } if controller.as_int() < 120 => {
                        Some((
                            State::Controller,
                            Some(controller.as_int()),
                            i32::from(value.as_int()),
                        ))
                    }
                    MidiMessage::PitchBend { bend } => {
                        Some((State::Bend, None, i32::from(bend.as_int())))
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
            reset,
        });
    };

    for (index, event) in track.iter().enumerate() {
        tick += event.delta.as_int();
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
            let unpaired_release =
                !rank::is_strike(&message) && notes.keeps_unpaired_release(index, tick, span);
            if notes.kept.contains(&index) || unpaired_release {
                let at = tick.saturating_sub(span.start);
                lands(at, &event.kind, tick);
                events.push((at, event.kind));
            }
            continue;
        }
        if matches!(event.kind, TrackEventKind::Meta(MetaMessage::EndOfTrack)) {
            continue;
        }

        let mut at = if tick < span.start {
            outlives_its_moment(&event.kind).then_some(0)
        } else {
            (tick < span.end || closing.is_some_and(|closing| tick <= closing))
                .then_some(tick - span.start)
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
                        sysex_lands(tick, Cow::Borrowed(bytes));
                    }
                } else {
                    sysex = Some(PendingSysEx {
                        from: tick,
                        at,
                        landing_payload: (at == Some(0)).then(|| bytes.to_vec()),
                    });
                }
            }
            TrackEventKind::Escape(bytes) => {
                if let Some(pending) = sysex.as_mut() {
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
                            sysex_lands(pending.from, Cow::Owned(payload));
                        }
                        sysex = None;
                    }
                }
            }
            _ => {}
        }

        if let Some(at) = at {
            lands(at, &event.kind, tick);
            events.push((at, event.kind));
        }
    }
    if let Some(pending) = sysex {
        if pending.at.is_some() {
            return Err(cannot_carry(pending.from));
        }
    }

    // The passage is as long as the Bars it names, even when nothing sounds in
    // the last of them: a Bar of silence at the end is part of the passage.
    let end = events
        .iter()
        .map(|&(tick, _)| tick)
        .max()
        .unwrap_or(0)
        .max(span.end - span.start);
    let end = if take_end == Some(tick) {
        end.max(tick - span.start)
    } else {
        end
    };
    events.push((end, TrackEventKind::Meta(MetaMessage::EndOfTrack)));

    with_delta_times(events)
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
        TrackEventKind::Midi { message, .. } => matches!(
            message,
            MidiMessage::ProgramChange { .. }
                | MidiMessage::Controller { .. }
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
