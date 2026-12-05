//! Where a channel's pitch is bent, and where the Take says so.
//!
//! The shape is `controller`'s, because ADR-0007 is one rule over every channel
//! state: what the channel holds is the answer, and the events that put it there
//! are where it came from. That record names pitch bend as the next state to
//! join on those terms, and this is it joining.
//!
//! A bend is not a Controller. It has no controller number, so nothing
//! sub-addresses it, and its value is fourteen bits rather than seven. What it
//! shares is the thing ADR-0007 cares about: a value that holds until something
//! says otherwise, so that a bend set before a passage is in force at its first
//! note whether or not the passage contains the event that set it.

use crate::bars::BarRange;
use crate::error::Result;
use crate::reading::{Candidate, Reading, Timeline, UnrankedSpan};
use crate::take::Take;
use midly::{MidiMessage, TrackEventKind};
use serde::Serialize;
use std::sync::Arc;

/// A channel's starting reading and the coverage of its interval summary — #42.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct Bend {
    pub channel: u8,
    pub value: Reading<i16>,
    pub extremes: BendExtremes,
    pub unranked: Vec<UnrankedSpan<i16>>,
}

/// A complete interval's extremes, or an explicitly incomplete summary — #42.
/// Incomplete summaries are accompanied by Bend::unranked intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BendExtremes {
    Complete {
        furthest_down: i16,
        furthest_down_at: u32,
        furthest_up: i16,
        furthest_up_at: u32,
    },
    Incomplete,
}

pub(crate) fn timeline(stated: &[StatedBend], channel: u8) -> Timeline<i16> {
    Timeline::read(
        stated
            .iter()
            .filter(|statement| statement.channel == channel)
            .map(|statement| Candidate {
                track: statement.track,
                track_names: statement.track_names.clone(),
                tick: statement.tick,
                value: statement.value,
            }),
    )
}

/// The bends of a passage: how far each of its channels is bent when it begins,
/// and where the passage bends one.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct Bends {
    pub bends: Vec<Bend>,
    pub stated: Vec<StatedBend>,
}

/// One place a Take bends a channel: which track says it, on which channel, at
/// which Tick, and by how much.
///
/// Not `PitchBend`, although that is the MIDI event's own name, for the reason
/// `StatedController` is not `ControlChange`: two types under one name in one
/// crate would read as one type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct StatedBend {
    pub track: usize,
    /// The names that track states, in written order; empty where it states
    /// none. See #61.
    pub track_names: Arc<[String]>,
    pub channel: u8,
    pub tick: u32,

    /// How far the pitch is bent, as MIDI's own signed reading of the event:
    /// nought is no bend, negative is down, positive is up, and the range is
    /// -8192 to 8191.
    ///
    /// Signed rather than the raw fourteen bits, because the centre is not a
    /// fact about this file that a reading could get wrong — MIDI fixes it at
    /// 0x2000 and `midly` is what converts. The raw number would make *no bend*
    /// read as 8192, and every question anybody asks of a bend is a question
    /// about a distance from the centre: which way, and how far.
    ///
    /// The bend event carries no semitone range. A Take can state one through
    /// RPN 0 Controllers; this reading leaves those as Controllers rather than
    /// converting the bend to semitones. An unstated range depends on the Rig.
    /// See #44.
    pub value: i16,
}

impl Take {
    /// Every place the Take bends a channel, earliest Tick first, ties broken by
    /// track order.
    ///
    /// Read from wherever they are rather than from the notes' track, for the
    /// reason `stated_controllers` is: nothing obliges an export to put a
    /// channel's bends on the track whose notes play through it.
    pub fn stated_bends(&self) -> Result<Vec<StatedBend>> {
        self.bend_events(false)
    }

    // CC121 and broadcast GM System On contribute to the effective reading (#110, #158).
    pub(crate) fn effective_bends(&self) -> Result<Vec<StatedBend>> {
        self.bend_events(true)
    }

    fn bend_events(&self, include_resets: bool) -> Result<Vec<StatedBend>> {
        let smf = self.smf()?;
        let mut found = Vec::new();
        let mut broadcasts = Vec::new();
        let mut ports: [_; 16] = std::array::from_fn(|_| Vec::new());

        for (track, events) in smf.tracks.iter().enumerate() {
            let name = crate::take::track_names(events);
            let timed = crate::uncompared::timed_track(events);
            if include_resets {
                broadcasts.extend(
                    crate::uncompared::routed_gm_system_on(
                        timed.clone().map(|(tick, kind, _)| (tick, kind)),
                    )
                    .filter(|reset| reset.is_broadcast())
                    .map(|reset| (reset.tick, track, reset.event, name.clone(), reset.port)),
                );
            }
            for (index, (tick, event, port)) in timed.enumerate() {
                let TrackEventKind::Midi { channel, message } = event else {
                    continue;
                };
                let value = match message {
                    MidiMessage::PitchBend { bend } => bend.as_int(),
                    MidiMessage::Controller { controller, .. }
                        if include_resets
                            && controller.as_int() == crate::controller::RESET_ALL_CONTROLLERS =>
                    {
                        crate::rank::RESET_BEND
                    }
                    _ => continue,
                };
                let channel = channel.as_int();
                ports[usize::from(channel)].push((tick, track, port));
                found.push((
                    index,
                    StatedBend {
                        track,
                        track_names: name.clone(),
                        channel,
                        tick,
                        value,
                    },
                ));
            }
        }

        for channel in &mut ports {
            channel.sort_by_key(|&(tick, track, _)| (tick, track));
        }
        for (tick, track, index, name, port) in broadcasts {
            for channel in 0..16 {
                if crate::uncompared::broadcast_reaches_setting(
                    port,
                    tick,
                    &ports[usize::from(channel)],
                    |position| *position,
                ) {
                    found.push((
                        index,
                        StatedBend {
                            track,
                            track_names: name.clone(),
                            channel,
                            tick,
                            value: crate::rank::RESET_BEND,
                        },
                    ));
                }
            }
        }
        // The event position preserves within-track order at the completion.
        found.sort_by_key(|(index, bend)| (bend.tick, bend.track, *index));
        Ok(found.into_iter().map(|(_, bend)| bend).collect())
    }

    /// How far each channel of a passage is bent when it begins, and where the
    /// passage bends one.
    ///
    /// `controllers_in`'s reading, and it answers ADR-0007's question rather
    /// than listing events: a channel bent in Bar 2 is still bent in Bar 6, so
    /// a passage beginning at Bar 6 reports the bend although not one of the
    /// events that set it is inside it. That clause is the whole of why this is
    /// a state and not a listing.
    ///
    /// A channel is reported only where the Take bends it somewhere — before
    /// the passage or inside it. Sixteen channels reporting *unstated* would be
    /// sixteen ways of saying nothing, and most Takes bend nothing at all.
    /// Requires a shared channel space (#138).
    pub fn bends_in(&self, bars: Option<BarRange>) -> Result<Bends> {
        self.require_shared_timeline()?;
        // Whole-Take queries have no upper endpoint; every Tick is valid. #80.
        let span = bars.map(|bars| self.bar_span(bars)).transpose()?;
        let start = span.map_or(0, |span| span.start);
        let end = span.and_then(|span| span.end_tick());

        let all = self.effective_bends()?;

        let mut channels: Vec<_> = all
            .iter()
            .filter(|stated| end.is_none_or(|end| stated.tick < end))
            .map(|stated| stated.channel)
            .collect();
        channels.sort_unstable();
        channels.dedup();
        let mut held = Vec::new();
        for channel in channels {
            let timeline = timeline(&all, channel);
            let value = timeline.at(start);
            let unranked = timeline.unranked(start, end);
            let extremes = if unranked.is_empty() {
                let mut values = value
                    .determinate()
                    .flatten()
                    .map(|value| (start, value))
                    .into_iter()
                    .chain(
                        all.iter()
                            .filter(|stated| {
                                stated.channel == channel
                                    && start <= stated.tick
                                    && end.is_none_or(|end| stated.tick < end)
                            })
                            .map(|stated| (stated.tick, stated.value)),
                    );
                let (tick, first) = values
                    .next()
                    .expect("a listed channel states a bend before the window ends");
                let (mut low, mut low_at, mut high, mut high_at) = (first, tick, first, tick);
                for (tick, value) in values {
                    if value < low {
                        low = value;
                        low_at = tick;
                    }
                    if value > high {
                        high = value;
                        high_at = tick;
                    }
                }
                BendExtremes::Complete {
                    furthest_down: low,
                    furthest_down_at: low_at,
                    furthest_up: high,
                    furthest_up_at: high_at,
                }
            } else {
                BendExtremes::Incomplete
            };
            held.push(Bend {
                channel,
                value,
                extremes,
                unranked,
            });
        }
        let stated = self
            .stated_bends()?
            .into_iter()
            .filter(|stated| start <= stated.tick && end.is_none_or(|end| stated.tick < end))
            .collect();
        Ok(Bends {
            bends: held,
            stated,
        })
    }
}
