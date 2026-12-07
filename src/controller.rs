//! What a channel holds for a Controller, and where the Take says so.
//!
//! The shape is `program`'s, because ADR-0007 is one rule over both: what a
//! channel holds is the answer, and the events that put it there are where it
//! came from. A value set many Bars before a passage is in force at its first
//! note, which is what `play` hands the synthesiser and so what a listener
//! hears.
//!
//! Nothing here segments a stretch of events into a rise or a fall. A curve is
//! how a musician reads controller data and is not a thing the file holds; every
//! number reported is read straight out of it.

use crate::bars::BarRange;
use crate::error::Result;
use crate::reading::{Candidate, Reading, Timeline, UnrankedSpan};
use crate::take::Take;
use midly::{num::u7, MidiMessage, TrackEventKind};
use serde::Serialize;
use std::sync::Arc;

/// A Controller's starting reading, both extremes' coverage and indeterminate
/// intervals — #42.
///
/// The highest and the lowest value in force across the passage, each where it
/// is first reached: #58, under ADR-0009. `lowest` was appended beside `peak`,
/// which keeps its name and meaning.
///
/// `resets` is the Tick of each applicable reset inside the passage that
/// ends a value of this Controller, appended last: the extremes are values, and
/// a passage reset part way through says so beside them — #63.
///
/// A candidate is `Option<u8>`: `None` is a track whose last word at that Tick
/// is a reset — #63, #158.
///
/// `reset_sources` says what sent each reset this Controller's reading or
/// `resets` speak of, and is left out where there are none (#158).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct Controller {
    pub channel: u8,
    pub controller: u8,
    pub value: Reading<u8, Option<u8>>,
    pub peak: ControllerExtreme,
    pub unranked: Vec<UnrankedSpan<Option<u8>>>,
    pub lowest: ControllerExtreme,
    pub resets: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reset_sources: Vec<ResetAt>,
}

/// What sends a reset that ends a Controller's value (#63, #158).
///
/// A fact the file states, so the library says it and a consumer words it
/// (ADR-0005). Where a Tick holds both, a reading names both rather than
/// choosing (ADR-0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetSource {
    /// A Reset All Controllers (CC121) on the Controller's channel.
    ResetAllControllers,
    /// A completed broadcast GM System On.
    GmSystemOn,
}

/// The reset at one Tick, and what sent it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ResetAt {
    pub at: u32,
    /// Distinct, in the order of `ResetSource`; never empty.
    pub sources: Vec<ResetSource>,
}

impl ResetAt {
    /// The sources of the reset at `tick`, among `resets`.
    pub fn sources_at(resets: &[ResetAt], tick: u32) -> &[ResetSource] {
        resets
            .iter()
            .find(|reset| reset.at == tick)
            .map_or(&[], |reset| &reset.sources)
    }
}

/// One extreme of a complete interval, or a summary with unranked intervals —
/// #42. Both extremes are incomplete together.
///
/// `NoValue` where the passage holds no value for the Controller anywhere,
/// which only a reset in force from its start can leave — #63.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControllerExtreme {
    Complete { value: u8, at: u32 },
    Incomplete,
    NoValue,
}

/// One place a Take states a Controller: which track says it, on which channel,
/// at which Tick, which Controller and what value.
///
/// Not `ControlChange`, although that is the MIDI event's own name, for the
/// reason `StatedProgram` is not `ProgramChange`: two types under one name in
/// one crate would read as one type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct StatedController {
    pub track: usize,
    /// The names that track states, in written order; empty where it states
    /// none. See #61.
    pub track_names: Arc<[String]>,
    pub channel: u8,
    pub controller: u8,
    pub tick: u32,
    pub value: u8,
    /// The selection read by this Data Entry, Increment or Decrement (#148).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter_target: Option<crate::ParameterTarget>,
}

/// The Controllers of a passage: what each of its channels holds when it begins,
/// and where the passage states another.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct Controllers {
    pub controllers: Vec<Controller>,
    pub stated: Vec<StatedController>,
    pub parameters: Vec<crate::ParameterAt>,
}

/// The lowest control change number that is not a Controller.
///
/// 120 to 127 are MIDI's channel mode messages — All Sound Off, All Notes Off,
/// Reset All Controllers and their neighbours. They ride on the control change
/// event type and are instructions rather than settings, so none of them is a
/// Controller: no reading is ever of one, and no Edit reaches one.
///
/// The boundary is drawn by what those readings require and lands where MIDI's
/// own table breaks only because the specification's authors made the same
/// distinction. A Take's mode messages are carried untouched (ADR-0003). All but
/// `RESET_ALL_CONTROLLERS` are named by nothing; the hole is deliberate, and
/// `fixtures/expressive.mid` pins it. See ADR-0007, #13 and #63.
pub const FIRST_CHANNEL_MODE: u8 = 120;

/// The channel mode message that ends the values in force for Controllers
/// reset by RP-015 (#63, #108).
pub(crate) const RESET_ALL_CONTROLLERS: u8 = 121;

/// One place a Take states a Controller, and which event of its track says so.
///
/// The event index is what lets a named Controller Edit keep the statement it
/// resolved against for a whole Edit Set. An address cannot: where a Take states
/// one Controller twice at one address, asking the address again after an
/// earlier Edit has run gives back whichever statement is in force *now*, which
/// is the wrong one the moment an Edit has moved or removed the right one. See
/// #18. `Note` carries its two event indices for the same reason.
///
/// Crate-private, and a pairing rather than a field on `StatedController`: an
/// index into one track's event list means something for the length of one
/// `apply` and has no business in what the library hands a consumer.
#[derive(Debug, Clone)]
pub(crate) struct ControllerEvent {
    pub(crate) stated: StatedController,
    /// Counting every event of the track, meta events included — the numbering
    /// `Rewrite` opens a track into, and the one `Note` records a strike and a
    /// release by.
    pub(crate) event: usize,
    port: Option<u7>,
}

/// One reset and the event position where it takes effect.
#[derive(Debug, Clone)]
pub(crate) struct ResetEvent {
    track: usize,
    /// The names that track states, as a candidate carries them — #61.
    track_names: Arc<[String]>,
    // CC121 addresses one channel. Broadcast GM System On resets every channel.
    channel: Option<u8>,
    port: Option<u7>,
    source: ResetSource,
    tick: u32,
    event: usize,
}

/// Everything one address is told, in the order a synthesiser meets it within
/// each track: each statement of it as its value, and each applicable reset of
/// its channel as no value.
///
/// A reset ends only what is in force, so one before the address is first
/// stated is left out: a Controller nothing had set is still unstated after
/// it. One at the Tick of the first statement is kept, and its own track's
/// order, or the other tracks' disagreement, decides what it leaves — #63.
pub(crate) fn said(
    statements: &[ControllerEvent],
    resets: &[ResetEvent],
    channel: u8,
    controller: u8,
) -> Said {
    let statements: Vec<_> = statements
        .iter()
        .filter(|found| found.stated.channel == channel && found.stated.controller == controller)
        .collect();
    let affected_by_reset = crate::rank::resets_controller(controller);
    let ordered = ordered_tagged(
        statements
            .iter()
            .map(|found| {
                let stated = &found.stated;
                (
                    found.event,
                    Candidate {
                        track: stated.track,
                        track_names: stated.track_names.clone(),
                        tick: stated.tick,
                        value: Some(stated.value),
                    },
                    None,
                )
            })
            .chain(
                resets
                    .iter()
                    .filter(|reset| match reset.channel {
                        Some(on) => affected_by_reset && on == channel,
                        None => crate::uncompared::broadcast_reaches_setting(
                            reset.port,
                            reset.tick,
                            &statements,
                            |statement| {
                                (
                                    statement.stated.tick,
                                    statement.stated.track,
                                    statement.port,
                                )
                            },
                        ),
                    })
                    .map(|reset| {
                        (
                            reset.event,
                            Candidate {
                                track: reset.track,
                                track_names: reset.track_names.clone(),
                                tick: reset.tick,
                                value: None,
                            },
                            Some(reset.source),
                        )
                    }),
            )
            .collect::<Vec<_>>(),
    );
    // A Tick every track leaves on a reset is a reading of `Reset`. Each such
    // track names what sent its trailing resets there, all of them, since the
    // file does not say which one the reading answers to (#158, ADR-0009).
    let mut resets: Vec<ResetAt> = Vec::new();
    let mut at = 0;
    while at < ordered.len() {
        let tick = ordered[at].0.tick;
        let end = at
            + ordered[at..]
                .iter()
                .take_while(|(c, _)| c.tick == tick)
                .count();
        let mut sources = Vec::new();
        let mut all_reset = true;
        let mut track_start = at;
        while track_start < end {
            let track = ordered[track_start].0.track;
            let track_end = track_start
                + ordered[track_start..end]
                    .iter()
                    .take_while(|(c, _)| c.track == track)
                    .count();
            let trailing: Vec<_> = ordered[track_start..track_end]
                .iter()
                .rev()
                .map_while(|(_, source)| *source)
                .collect();
            all_reset &= !trailing.is_empty();
            sources.extend(trailing);
            track_start = track_end;
        }
        if all_reset {
            sources.sort_unstable();
            sources.dedup();
            resets.push(ResetAt { at: tick, sources });
        }
        at = end;
    }
    Said {
        candidates: ordered.into_iter().map(|(said, _)| said).collect(),
        resets,
    }
}

/// What `said` reads: the candidates in order, and what sent the reset at each
/// Tick that every track leaves on one (#158).
pub(crate) struct Said {
    pub(crate) candidates: Vec<Candidate<Option<u8>>>,
    pub(crate) resets: Vec<ResetAt>,
}

/// Controller statements and channel resets in final within-track order.
/// Resets before the first statement leave the Controller unstated (#63, #79).
pub(crate) fn ordered_effects(
    said: Vec<(usize, Candidate<Option<u8>>)>,
) -> Vec<Candidate<Option<u8>>> {
    ordered_tagged(said.into_iter().map(|(event, said)| (event, said, None)))
        .into_iter()
        .map(|(said, _)| said)
        .collect()
}

/// `ordered_effects`, each effect carrying what sent it where it is a reset.
fn ordered_tagged(
    said: impl IntoIterator<Item = (usize, Candidate<Option<u8>>, Option<ResetSource>)>,
) -> Vec<(Candidate<Option<u8>>, Option<ResetSource>)> {
    let mut said: Vec<_> = said.into_iter().collect();
    let Some(first) = said
        .iter()
        .filter(|(_, said, _)| said.value.is_some())
        .map(|(_, said, _)| said.tick)
        .min()
    else {
        return Vec::new();
    };
    said.retain(|(_, said, _)| said.tick >= first);
    said.sort_by_key(|(event, said, _)| (said.tick, said.track, *event));
    said.into_iter()
        .map(|(_, said, source)| (said, source))
        .collect()
}

/// What `said` leaves in force after each Tick. A Tick every track leaves on a
/// reset reads as `Reset` there, never as a value — #63.
pub(crate) fn timeline(said: &[Candidate<Option<u8>>]) -> Timeline<Option<u8>> {
    let mut timeline = Timeline::read(said.iter().cloned());
    for (tick, reading) in &mut timeline.moments {
        if *reading == (Reading::Determinate { value: None }) {
            *reading = Reading::Reset { at: *tick };
        }
    }
    timeline
}

/// A Controller reading as `battuta` hands it over: a value, and candidates
/// that may be a reset.
pub(crate) fn handed_over(reading: Reading<Option<u8>>) -> Reading<u8, Option<u8>> {
    match reading {
        Reading::Unstated => Reading::Unstated,
        Reading::Determinate { value: Some(value) } => Reading::Determinate { value },
        // `timeline` has already read every one of these as `Reset`.
        Reading::Determinate { value: None } => unreachable!("a reset read as a value"),
        Reading::Indeterminate { candidates } => Reading::Indeterminate { candidates },
        Reading::Reset { at } => Reading::Reset { at },
    }
}

impl Take {
    /// Every place the Take states a Controller, earliest Tick first, ties
    /// broken by track order.
    ///
    /// Read from wherever they are rather than from the notes' track: nothing
    /// obliges an export to put a channel's control changes on the track whose
    /// notes play through it.
    pub fn stated_controllers(&self) -> Result<Vec<StatedController>> {
        let parameters = crate::parameter::Analysis::read(&self.smf()?, None);
        Ok(self
            .controller_events()?
            .into_iter()
            .map(|mut event| {
                event.stated.parameter_target = parameters.target(event.stated.track, event.event);
                event.stated
            })
            .collect())
    }

    /// Every CC121 or completed broadcast GM reset in the Take (#63, #158).
    pub(crate) fn reset_events(&self) -> Result<Vec<ResetEvent>> {
        let smf = self.smf()?;
        let mut found = Vec::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let names = crate::take::track_names(events);
            let timed = crate::uncompared::timed_track(events);
            found.extend(
                crate::uncompared::routed_gm_system_on(
                    timed.clone().map(|(tick, kind, _)| (tick, kind)),
                )
                .filter(|reset| reset.is_broadcast())
                .map(|reset| ResetEvent {
                    track,
                    track_names: names.clone(),
                    channel: None,
                    port: reset.port,
                    source: ResetSource::GmSystemOn,
                    tick: reset.tick,
                    event: reset.event,
                }),
            );
            for (index, (tick, event, _)) in timed.enumerate() {
                if let TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::Controller { controller, .. },
                } = event
                {
                    if controller.as_int() == RESET_ALL_CONTROLLERS {
                        found.push(ResetEvent {
                            track,
                            track_names: names.clone(),
                            channel: Some(channel.as_int()),
                            port: None,
                            source: ResetSource::ResetAllControllers,
                            tick,
                            event: index,
                        });
                    }
                }
            }
        }
        Ok(found)
    }

    /// The same, each with the event that states it.
    ///
    /// The two readings walk one list the same way, which is why this is the one
    /// that walks it.
    pub(crate) fn controller_events(&self) -> Result<Vec<ControllerEvent>> {
        let smf = self.smf()?;
        let mut found = Vec::new();

        for (track, events) in smf.tracks.iter().enumerate() {
            let name = crate::take::track_names(events);
            for (index, (tick, event, port)) in crate::uncompared::timed_track(events).enumerate() {
                if let TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::Controller { controller, value },
                } = event
                {
                    if controller.as_int() >= FIRST_CHANNEL_MODE {
                        continue;
                    }
                    found.push(ControllerEvent {
                        stated: StatedController {
                            track,
                            track_names: name.clone(),
                            channel: channel.as_int(),
                            controller: controller.as_int(),
                            tick,
                            value: value.as_int(),
                            parameter_target: None,
                        },
                        event: index,
                        port,
                    });
                }
            }
        }

        // Stable listing order preserves within-track order, not cross-track
        // precedence. The continuing reading is resolved by timeline — #42.
        found.sort_by_key(|found| found.stated.tick);
        Ok(found)
    }

    /// The Controllers of a passage: what each channel holds when it begins, and
    /// where the passage states another.
    ///
    /// The starting reading is what the first Tick leaves in force. Statements
    /// at that Tick still belong to the passage and count towards its extremes.
    /// See #118. Requires a shared channel space (#138).
    pub fn controllers_in(&self, bars: Option<BarRange>) -> Result<Controllers> {
        self.require_shared_timeline()?;
        // Whole-Take queries have no upper endpoint; every Tick is valid. #80.
        let span = bars.map(|bars| self.bar_span(bars)).transpose()?;
        let start = span.map_or(0, |span| span.start);
        let end = span.and_then(|span| span.end_tick());

        let events = self.controller_events()?;
        let resets = self.reset_events()?;
        let parameters = crate::parameter::Analysis::read(&self.smf()?, end);
        let all: Vec<_> = events
            .iter()
            .map(|event| {
                let mut stated = event.stated.clone();
                stated.parameter_target = parameters.target(stated.track, event.event);
                stated
            })
            .collect();

        let mut addresses: Vec<_> = all
            .iter()
            .filter(|stated| end.is_none_or(|end| stated.tick < end))
            .map(|stated| (stated.channel, stated.controller))
            .collect();
        addresses.sort_unstable();
        addresses.dedup();
        let controllers = addresses
            .into_iter()
            .map(|(channel, controller)| {
                let said = said(&events, &resets, channel, controller);
                let reading = timeline(&said.candidates);
                let value = handed_over(reading.at(start));
                let unranked = reading.unranked(start, end);
                let resets: Vec<u32> = reading
                    .moments
                    .iter()
                    .filter(|(at, _)| start < *at && end.is_none_or(|end| *at < end))
                    .filter_map(|(_, held)| match held {
                        Reading::Reset { at } => Some(*at),
                        _ => None,
                    })
                    .collect();
                let (peak, lowest) = if unranked.is_empty() {
                    let mut values = value
                        .determinate()
                        .flatten()
                        .map(|value| (start, value))
                        .into_iter()
                        .chain(
                            all.iter()
                                .filter(|stated| {
                                    stated.channel == channel
                                        && stated.controller == controller
                                        && start <= stated.tick
                                        && end.is_none_or(|end| stated.tick < end)
                                })
                                .map(|stated| (stated.tick, stated.value)),
                        );
                    // A reset in force from the passage's start, and nothing
                    // stated inside it, leaves no value to have an extreme.
                    match values.next() {
                        None => (ControllerExtreme::NoValue, ControllerExtreme::NoValue),
                        Some(first) => {
                            let (mut highest, mut lowest) = (first, first);
                            // Strictly beyond, so a value reached twice is
                            // reported at the first of the two.
                            for (tick, next) in values {
                                if next > highest.1 {
                                    highest = (tick, next);
                                }
                                if next < lowest.1 {
                                    lowest = (tick, next);
                                }
                            }
                            let complete = |(at, value)| ControllerExtreme::Complete { value, at };
                            (complete(highest), complete(lowest))
                        }
                    }
                } else {
                    (ControllerExtreme::Incomplete, ControllerExtreme::Incomplete)
                };
                let reset_sources = said
                    .resets
                    .iter()
                    .filter(|reset| {
                        resets.contains(&reset.at)
                            || matches!(value, Reading::Reset { at } if at == reset.at)
                    })
                    .cloned()
                    .collect();
                Controller {
                    channel,
                    controller,
                    value,
                    peak,
                    unranked,
                    lowest,
                    resets,
                    reset_sources,
                }
            })
            .collect();
        let stated = all
            .into_iter()
            .filter(|stated| start <= stated.tick && end.is_none_or(|end| stated.tick < end))
            .collect();
        Ok(Controllers {
            controllers,
            stated,
            parameters: parameters.opening(start, end),
        })
    }
}

/// What MIDI's own table calls a Controller, in lower case and in its own words.
///
/// The quotation, stored whole so that it can be checked a line at a time
/// against the MMA's Control Change list. How much of it is worth a table cell
/// is the consumer's decision, and `mid` trims two kinds of clause it has no use
/// for; the library hands over what the document says (ADR-0005).
///
/// `None` where the specification defines no name: the numbers it leaves
/// undefined, the LSB rows whose own control is undefined, and everything from
/// `FIRST_CHANNEL_MODE` up, which is not a Controller at all. *Undefined* is not
/// a name — it is the table saying nothing — and a caller printing nothing is
/// printing that faithfully. A number a vendor uses for its own purposes is
/// exactly this case, and a reader seeing no name has learned something true:
/// whatever the value means here was decided outside MIDI.
///
/// Quoted rather than improved on. CC64 is *damper pedal on/off (sustain)* in
/// the specification and *sustain pedal* to every pianist, and the friendlier
/// word would stop this being a quotation and start it being this tool's opinion
/// of what the control is for. The same rule keeps `modulation wheel or lever`
/// whole.
///
/// Unlike a GM name this needs no label where it is printed: which control a
/// number means depends on nothing but MIDI, the way pitch 66 is F#4 in every
/// Take, so the `CC` a consumer already writes is the whole of the attribution.
/// What it does *not* say is what the value will sound like, which is the Rig's
/// and is never claimed here.
///
/// A wrong string names the wrong control and would read as a plausible answer,
/// which is `gm_name`'s hazard over a shorter table. Checked against
/// <https://midi.org/midi-1-0-control-change-messages>; check any change the
/// same way, and against the document rather than against another tool.
pub fn spec_name(controller: u8) -> Option<&'static str> {
    const NAMES: [Option<&str>; 120] = [
        Some("bank select"),
        Some("modulation wheel or lever"),
        Some("breath controller"),
        None,
        Some("foot controller"),
        Some("portamento time"),
        Some("data entry msb"),
        Some("channel volume (formerly main volume)"),
        Some("balance"),
        None,
        Some("pan"),
        Some("expression controller"),
        Some("effect control 1"),
        Some("effect control 2"),
        None,
        None,
        Some("general purpose controller 1"),
        Some("general purpose controller 2"),
        Some("general purpose controller 3"),
        Some("general purpose controller 4"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some("lsb for control 0 (bank select)"),
        Some("lsb for control 1 (modulation wheel or lever)"),
        Some("lsb for control 2 (breath controller)"),
        None,
        Some("lsb for control 4 (foot controller)"),
        Some("lsb for control 5 (portamento time)"),
        Some("lsb for control 6 (data entry)"),
        Some("lsb for control 7 (channel volume, formerly main volume)"),
        Some("lsb for control 8 (balance)"),
        None,
        Some("lsb for control 10 (pan)"),
        Some("lsb for control 11 (expression controller)"),
        Some("lsb for control 12 (effect control 1)"),
        Some("lsb for control 13 (effect control 2)"),
        None,
        None,
        Some("lsb for control 16 (general purpose controller 1)"),
        Some("lsb for control 17 (general purpose controller 2)"),
        Some("lsb for control 18 (general purpose controller 3)"),
        Some("lsb for control 19 (general purpose controller 4)"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some("damper pedal on/off (sustain)"),
        Some("portamento on/off"),
        Some("sostenuto on/off"),
        Some("soft pedal on/off"),
        Some("legato footswitch"),
        Some("hold 2"),
        Some("sound controller 1 (default: sound variation)"),
        Some("sound controller 2 (default: timbre/harmonic intens.)"),
        Some("sound controller 3 (default: release time)"),
        Some("sound controller 4 (default: attack time)"),
        Some("sound controller 5 (default: brightness)"),
        Some("sound controller 6 (default: decay time - see mma rp-021)"),
        Some("sound controller 7 (default: vibrato rate - see mma rp-021)"),
        Some("sound controller 8 (default: vibrato depth - see mma rp-021)"),
        Some("sound controller 9 (default: vibrato delay - see mma rp-021)"),
        Some("sound controller 10 (default undefined - see mma rp-021)"),
        Some("general purpose controller 5"),
        Some("general purpose controller 6"),
        Some("general purpose controller 7"),
        Some("general purpose controller 8"),
        Some("portamento control"),
        None,
        None,
        None,
        Some("high resolution velocity prefix"),
        None,
        None,
        Some("effects 1 depth (default: reverb send level - see mma rp-023)"),
        Some("effects 2 depth (formerly tremolo depth)"),
        Some("effects 3 depth (default: chorus send level - see mma rp-023)"),
        Some("effects 4 depth (formerly celeste [detune] depth)"),
        Some("effects 5 depth (formerly phaser depth)"),
        Some("data increment (data entry +1)"),
        Some("data decrement (data entry -1)"),
        Some("non-registered parameter number (nrpn) - lsb"),
        Some("non-registered parameter number (nrpn) - msb"),
        Some("registered parameter number (rpn) - lsb"),
        Some("registered parameter number (rpn) - msb"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    ];
    NAMES.get(usize::from(controller)).copied().flatten()
}
