//! A Tick's channel events in the order each track states them (#118).

use crate::note::NoteRelease;
use crate::rank::KeyHistory;
use crate::reading::{Candidate, Reading, Timeline};
use crate::{Result, Take, FIRST_CHANNEL_MODE};
use midly::{MidiMessage, TrackEventKind};
use serde::Serialize;
use std::sync::Arc;

/// Channel Pressure in force at a requested Tick, including its source (#137).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ChannelPressureAt {
    pub channel: u8,
    pub tick: u32,
    pub stated_from: u32,
    #[serde(flatten)]
    pub reading: Reading<u8>,
}

/// The channel messages one track states at a Tick.
/// Tracks have no Rank between them.
#[derive(Debug, Serialize)]
#[non_exhaustive] // #146
pub struct TrackChannelEvents {
    pub track: usize,
    pub track_names: Arc<[String]>,
    pub tick: u32,
    pub events: Vec<ChannelEvent>,
    /// Whether a note on this track participates in a causal pair (#133).
    pub orders_with_note: bool,
}

/// A channel message at a Tick, including the written form of any release.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ChannelEvent {
    pub channel: u8,
    #[serde(flatten)]
    pub event: ChannelEventKind,
    /// The written release when this message releases a key (#137).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<NoteRelease>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter_target: Option<crate::ParameterTarget>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChannelEventKind {
    Program { program: u8 },
    Controller { controller: u8, value: u8 },
    Bend { value: i16 },
    ResetAllControllers,
    ChannelMode { controller: u8, value: u8 },
    ChannelPressure { value: u8 },
    PolyphonicKeyPressure { pitch: u8, value: u8 },
    Strike { pitch: u8 },
    Release { pitch: u8 },
}

impl ChannelEventKind {
    /// Whether this message strikes or releases a note.
    pub fn is_note(&self) -> bool {
        matches!(self, Self::Strike { .. } | Self::Release { .. })
    }

    fn from_midi(message: MidiMessage) -> Self {
        match message {
            MidiMessage::ProgramChange { program } => Self::Program {
                program: program.as_int(),
            },
            MidiMessage::Controller { controller, value }
                if controller.as_int() < FIRST_CHANNEL_MODE =>
            {
                Self::Controller {
                    controller: controller.as_int(),
                    value: value.as_int(),
                }
            }
            MidiMessage::Controller { controller, .. }
                if controller.as_int() == crate::controller::RESET_ALL_CONTROLLERS =>
            {
                Self::ResetAllControllers
            }
            MidiMessage::Controller { controller, value } => Self::ChannelMode {
                controller: controller.as_int(),
                value: value.as_int(),
            },
            MidiMessage::ChannelAftertouch { vel } => Self::ChannelPressure {
                value: vel.as_int(),
            },
            MidiMessage::Aftertouch { key, vel } => Self::PolyphonicKeyPressure {
                pitch: key.as_int(),
                value: vel.as_int(),
            },
            MidiMessage::PitchBend { bend } => Self::Bend {
                value: bend.as_int(),
            },
            MidiMessage::NoteOn { key, .. } if crate::rank::is_strike(&message) => Self::Strike {
                pitch: key.as_int(),
            },
            MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => Self::Release {
                pitch: key.as_int(),
            },
        }
    }
}

impl Take {
    /// Channel Pressure at the end of a Tick, for channels with a statement
    /// or a Reset All Controllers. Requires a shared channel space (#138).
    pub fn channel_pressure_at(&self, tick: u32) -> Result<Vec<ChannelPressureAt>> {
        self.require_shared_timeline()?;
        let smf = self.smf()?;
        let mut channels: [Vec<Candidate<u8>>; 16] = std::array::from_fn(|_| Vec::new());
        for (track, events) in smf.tracks.iter().enumerate() {
            let names = crate::take::track_names(events);
            let mut at = 0;
            for event in events {
                at += event.delta.as_int();
                if at > tick {
                    break;
                }
                let TrackEventKind::Midi { channel, message } = event.kind else {
                    continue;
                };
                let value = match message {
                    MidiMessage::ChannelAftertouch { vel } => vel.as_int(),
                    MidiMessage::Controller { controller, .. }
                        if controller.as_int() == crate::controller::RESET_ALL_CONTROLLERS =>
                    {
                        crate::rank::RESET_PRESSURE
                    }
                    _ => continue,
                };
                channels[usize::from(channel.as_int())].push(Candidate {
                    track,
                    track_names: names.clone(),
                    tick: at,
                    value,
                });
            }
        }
        Ok(channels
            .into_iter()
            .enumerate()
            .filter_map(|(channel, statements)| {
                let (stated_from, reading) = Timeline::read(statements).moments.pop()?;
                Some(ChannelPressureAt {
                    channel: channel as u8,
                    tick,
                    stated_from,
                    reading,
                })
            })
            .collect())
    }

    /// Channel messages at a Tick, grouped by track in written order.
    /// The sequence retains identical statements and the written encoding of each release.
    pub fn channel_events_at(&self, tick: u32) -> Result<Vec<TrackChannelEvents>> {
        let smf = self.smf()?;
        let keys = KeyHistory::read(&smf);
        let parameters = crate::parameter::Analysis::read(&smf, Some(tick));
        let mut found = Vec::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let mut at = 0;
            let mut opening = Vec::new();
            for (order, event) in events.iter().enumerate() {
                at += event.delta.as_int();
                if at > tick {
                    break;
                }
                if at < tick {
                    continue;
                }
                let TrackEventKind::Midi { channel, message } = event.kind else {
                    continue;
                };
                let release = match message {
                    MidiMessage::NoteOff { vel, .. } => Some(NoteRelease::NoteOff {
                        velocity: vel.as_int(),
                    }),
                    MidiMessage::NoteOn { vel, .. } if vel.as_int() == 0 => {
                        Some(NoteRelease::VelocityZeroNoteOn)
                    }
                    _ => None,
                };
                opening.push((
                    order,
                    ChannelEvent {
                        channel: channel.as_int(),
                        event: ChannelEventKind::from_midi(message),
                        release,
                        parameter_target: parameters.target(track, order),
                    },
                    event.kind,
                ));
            }
            if opening.is_empty() {
                continue;
            }
            let orders_with_note =
                opening
                    .iter()
                    .enumerate()
                    .any(|(index, (order, event, kind))| {
                        opening[index + 1..]
                            .iter()
                            .any(|(other_order, other, other_kind)| {
                                (event.event.is_note() || other.event.is_note())
                                    && keys
                                        .rank_pair_at(
                                            tick,
                                            (track, *order, *kind),
                                            (track, *other_order, *other_kind),
                                        )
                                        .is_some()
                            })
                    });
            let names = crate::take::track_names(events);
            found.push(TrackChannelEvents {
                track,
                track_names: names,
                tick,
                events: opening.into_iter().map(|(_, event, _)| event).collect(),
                orders_with_note,
            });
        }
        Ok(found)
    }
}
