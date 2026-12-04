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
pub struct TrackChannelEvents {
    pub track: usize,
    pub track_names: Arc<[String]>,
    pub tick: u32,
    pub events: Vec<ChannelEvent>,
    /// Whether a note on this track participates in a causal pair (#133).
    #[serde(skip)]
    pub orders_with_note: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ChannelEvent {
    pub channel: u8,
    #[serde(flatten)]
    pub event: ChannelEventKind,
}

/// A track's written channel messages and their opening disclosures (#137).
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct TrackChannelEventsReport {
    pub track: usize,
    pub track_names: Arc<[String]>,
    pub tick: u32,
    pub events: Vec<ChannelEventReading>,
    pub orders_with_note: bool,
}

/// A channel message and the written form of a release, if it is one (#137).
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct ChannelEventReading {
    #[serde(flatten)]
    pub message: ChannelEvent,
    /// The written release when this message releases a key (#137).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<NoteRelease>,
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
    /// or a Reset All Controllers. Format 2 has no shared reading.
    pub fn channel_pressure_at(&self, tick: u32) -> Result<Vec<ChannelPressureAt>> {
        let smf = self.smf()?;
        if smf.header.format == midly::Format::Sequential {
            return Ok(Vec::new());
        }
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
    /// The sequence retains identical statements.
    pub fn channel_events_at(&self, tick: u32) -> Result<Vec<TrackChannelEvents>> {
        Ok(self
            .channel_events_report_at(tick)?
            .into_iter()
            .map(|track| TrackChannelEvents {
                track: track.track,
                track_names: track.track_names,
                tick: track.tick,
                events: track
                    .events
                    .into_iter()
                    .map(|event| event.message)
                    .collect(),
                orders_with_note: track.orders_with_note,
            })
            .collect())
    }

    /// Channel messages at a Tick with the written encoding of each release.
    pub fn channel_events_report_at(&self, tick: u32) -> Result<Vec<TrackChannelEventsReport>> {
        let smf = self.smf()?;
        let keys = KeyHistory::read(&smf);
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
                let kind = ChannelEventKind::from_midi(message);
                let channel = channel.as_int();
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
                    ChannelEventReading {
                        message: ChannelEvent {
                            channel,
                            event: kind,
                        },
                        release,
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
                                (event.message.event.is_note() || other.message.event.is_note())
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
            found.push(TrackChannelEventsReport {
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
