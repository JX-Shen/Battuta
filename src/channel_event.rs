//! A Tick's channel events in the order each track states them (#118).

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
    /// Whether a setting and a note on this track form a causal pair.
    #[serde(skip)]
    pub setting_ranks_with_note: bool,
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
    /// A statement or reset that belongs to the channel reading.
    pub fn is_setting(&self) -> bool {
        !matches!(self, Self::Strike { .. } | Self::Release { .. })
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
        let mut found = Vec::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let mut at = 0;
            let mut opening = Vec::new();
            for event in events {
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
            let setting_ranks_with_note = opening
                .iter()
                .filter(|(event, _)| event.event.is_setting())
                .any(|(_, setting)| {
                    opening
                        .iter()
                        .filter(|(event, _)| !event.event.is_setting())
                        .any(|(_, note)| crate::rank::midi_rank_pair(setting, note).is_some())
                });
            found.push(TrackChannelEvents {
                track,
                track_names: crate::take::track_names(events),
                tick,
                events: opening.into_iter().map(|(event, _)| event).collect(),
                setting_ranks_with_note,
            });
        }
        Ok(found)
    }
}
