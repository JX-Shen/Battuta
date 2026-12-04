//! A Tick's channel events in the order each track states them (#118).

use crate::rank::KeyHistory;
use crate::{Result, Take, FIRST_CHANNEL_MODE};
use midly::{MidiMessage, TrackEventKind};
use serde::Serialize;
use std::sync::Arc;

/// The channel messages one track states at a Tick.
/// Tracks have no Rank between them.
#[derive(Debug, Serialize)]
pub struct TrackChannelEvents {
    pub track: usize,
    pub track_names: Arc<[String]>,
    pub tick: u32,
    pub events: Vec<ChannelEvent>,
    /// Whether a note on this track participates in a causal pair (#133).
    pub orders_with_note: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ChannelEvent {
    pub channel: u8,
    #[serde(flatten)]
    pub event: ChannelEventKind,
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
    /// Channel messages at a Tick, grouped by track in written order.
    /// The sequence retains identical statements.
    pub fn channel_events_at(&self, tick: u32) -> Result<Vec<TrackChannelEvents>> {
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
                opening.push((
                    order,
                    ChannelEvent {
                        channel,
                        event: kind,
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
            found.push(TrackChannelEvents {
                track,
                track_names: crate::take::track_names(events),
                tick,
                events: opening.into_iter().map(|(_, event, _)| event).collect(),
                orders_with_note,
            });
        }
        Ok(found)
    }
}
