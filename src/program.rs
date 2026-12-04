//! Which Program a channel is on, and where the Take says so.
//!
//! Two shapes, because a passage has two different things to be told about its
//! orchestration. What each channel is on when the passage *begins* is a state:
//! it is what `play` puts the synthesiser in before the first note sounds, and
//! the Take may have set it many Bars earlier. Where the passage itself states
//! another is an event: it happens at a Position, and it is audible as a change.
//! Reporting only the first would hide a switch a listener hears; reporting only
//! the second would describe a passage as having no instrument at all.
//!
//! A Program is held by the channel, not by the track. That is not a modelling
//! preference — a synthesiser's program is channel state, so it is what
//! `mid play` actually hands one, and two tracks writing the same channel are
//! writing one thing. The track still appears on a `StatedProgram`, because the
//! event lives in a track and an Edit has to name the one it means.

use crate::bars::BarRange;
use crate::error::Result;
use crate::reading::{Candidate, Reading, UnrankedSpan};
use crate::take::Take;
use serde::Serialize;
use std::sync::Arc;

mod history;
pub(crate) use history::{bank_byte, ProgramHistory};

/// The Bank bytes a Program reads. An unstated byte has no value in the Take (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct BankValue {
    pub msb: Option<u8>,
    pub lsb: Option<u8>,
}

/// A selected Bank, with the sources of the bytes the Program read (#147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Bank {
    pub msb: BankByte,
    pub lsb: BankByte,
}

/// A Bank Select byte as read by a Program. Equally valued sources can agree
/// without the Take ranking one source last (#42, #147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum BankByte {
    Unstated,
    Determinate {
        value: u8,
        sources: Vec<Candidate<u8>>,
    },
    Indeterminate {
        candidates: Vec<Candidate<u8>>,
        may_be_unstated: bool,
    },
}

impl Bank {
    pub(crate) const UNSTATED: Self = Self {
        msb: BankByte::Unstated,
        lsb: BankByte::Unstated,
    };

    pub(crate) fn is_unstated(&self) -> bool {
        matches!(
            (&self.msb, &self.lsb),
            (BankByte::Unstated, BankByte::Unstated)
        )
    }

    // Outer None means the Take settles no value for at least one byte.
    pub(crate) fn value(&self) -> Option<Option<BankValue>> {
        let value = BankValue {
            msb: self.msb.value()?,
            lsb: self.lsb.value()?,
        };
        Some((value.msb.is_some() || value.lsb.is_some()).then_some(value))
    }

    pub(crate) fn definitely_differs(&self, other: &Self) -> bool {
        !self.msb.overlaps(&other.msb) || !self.lsb.overlaps(&other.lsb)
    }
}

impl BankByte {
    fn value(&self) -> Option<Option<u8>> {
        match self {
            Self::Unstated => Some(None),
            Self::Determinate { value, .. } => Some(Some(*value)),
            Self::Indeterminate { .. } => None,
        }
    }

    fn possibilities(&self) -> (&[Candidate<u8>], bool) {
        match self {
            Self::Unstated => (&[], true),
            Self::Determinate { sources, .. } => (sources, false),
            Self::Indeterminate {
                candidates,
                may_be_unstated,
            } => (candidates, *may_be_unstated),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        let (mine, mine_unstated) = self.possibilities();
        let (theirs, theirs_unstated) = other.possibilities();
        (mine_unstated && theirs_unstated)
            || mine
                .iter()
                .any(|first| theirs.iter().any(|second| first.value == second.value))
    }
}

/// The Program and Bank in force when a strike occurs (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProgramSelection {
    pub program: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<BankValue>,
}

/// A channel's starting Program reading and any indeterminate intervals — #42.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct Program {
    pub channel: u8,
    pub program: Reading<u8>,
    pub unranked: Vec<UnrankedSpan<u8>>,
    /// The Bank read by the Program in force at the start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<Bank>,
}

/// One place a Take states a Program: which track says it, on which channel, at
/// which Tick, and which Program.
///
/// Not `ProgramChange`, although that is the MIDI event's own name.
/// `midly::MidiMessage::ProgramChange` is the event as the format holds it, and
/// two types under one name in one crate would read as one type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct StatedProgram {
    pub track: usize,
    /// The names that track states, in written order; empty where it states
    /// none. See #61.
    pub track_names: Arc<[String]>,
    pub channel: u8,
    pub tick: u32,
    pub program: u8,
    /// The Bank this statement reads on the shared timeline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<Bank>,
}

/// The orchestration of a passage: what each of its channels is on when it
/// begins, and where the passage states another.
///
/// The opening state gives the selection in force after the passage's first
/// Tick. The written Programs retain their own Bank readings, including any
/// other selections stated at the opening Tick (#147).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct Programs {
    pub programs: Vec<Program>,
    pub stated: Vec<StatedProgram>,
}

impl Take {
    /// Every place the Take states a Program, earliest Tick first, ties broken
    /// by track order.
    ///
    /// Read from wherever they are rather than from the notes' track: nothing
    /// obliges an export to put a channel's program change on the track whose
    /// notes play through it.
    pub fn stated_programs(&self) -> Result<Vec<StatedProgram>> {
        Ok(ProgramHistory::read(&self.smf()?, false).stated)
    }

    /// The Programs of a passage, or of the whole Take when no Bar range is
    /// given.
    ///
    /// Which channels are listed: those the passage has notes on, and those a
    /// Program is in force or stated for. A channel with notes and no Program is
    /// listed as stating none — that is the fact a reader most needs, since the
    /// notes will sound on whatever the bank defaults to. A channel with a
    /// Program and no notes is listed too: a switch on a silent channel is
    /// something done to the Piece. The other channels are left out rather than
    /// padded to sixteen rows of nothing.
    /// Requires a shared channel space (#138).
    pub fn programs_in(&self, bars: Option<BarRange>) -> Result<Programs> {
        self.require_shared_timeline()?;
        // Whole-Take queries have no upper endpoint; every Tick is valid. #80.
        let span = bars.map(|bars| self.bar_span(bars)).transpose()?;
        let start = span.map_or(0, |span| span.start);
        let end = span.and_then(|span| span.end_tick());
        let history = ProgramHistory::read(&self.smf()?, false);
        let all = &history.stated;

        let mut channels: Vec<u8> = self
            .notes_in(bars)?
            .iter()
            .map(|note| note.channel)
            .chain(
                all.iter()
                    .filter(|stated| end.is_none_or(|end| stated.tick < end))
                    .map(|stated| stated.channel),
            )
            .collect();
        channels.sort_unstable();
        channels.dedup();
        let programs = channels
            .into_iter()
            .map(|channel| {
                let reading = history.timeline(channel);
                Program {
                    channel,
                    program: reading.at(start),
                    unranked: reading.unranked(start, end),
                    bank: history.bank_at(channel, start).cloned(),
                }
            })
            .collect();
        let stated = history
            .stated
            .into_iter()
            .filter(|stated| start <= stated.tick && end.is_none_or(|end| stated.tick < end))
            .collect();
        Ok(Programs { programs, stated })
    }
}

/// What General Midi calls a Program, in lower case.
///
/// `None` above 127, which no Take can hold — a program byte is a `u7` and every
/// Edit lands through a range check — but which a caller can still ask about.
/// Total is not available here the way it is for `pitch_name`: a pitch name is a
/// claim about the file's own semantics, and this one is a claim about a
/// document outside the file.
///
/// General Midi numbers its instruments 1 to 128 and the byte in the file counts
/// 0 to 127, so this table is the specification's list shifted down by one:
/// program 40 is the 41st entry, `violin`. An off-by-one here would name the
/// wrong instrument in every command, and would sound like a plausible answer.
///
/// Lower case, and no name for a drum channel: both are decisions about what
/// this is a name *of*. See `mid`'s wording, and #12 for why the label saying
/// General Midi is part of the output rather than a decoration on it.
pub fn gm_name(program: u8) -> Option<&'static str> {
    const NAMES: [&str; 128] = [
        "acoustic grand piano",
        "bright acoustic piano",
        "electric grand piano",
        "honky-tonk piano",
        "electric piano 1",
        "electric piano 2",
        "harpsichord",
        "clavinet",
        "celesta",
        "glockenspiel",
        "music box",
        "vibraphone",
        "marimba",
        "xylophone",
        "tubular bells",
        "dulcimer",
        "drawbar organ",
        "percussive organ",
        "rock organ",
        "church organ",
        "reed organ",
        "accordion",
        "harmonica",
        "tango accordion",
        "acoustic guitar (nylon)",
        "acoustic guitar (steel)",
        "electric guitar (jazz)",
        "electric guitar (clean)",
        "electric guitar (muted)",
        "overdriven guitar",
        "distortion guitar",
        "guitar harmonics",
        "acoustic bass",
        "electric bass (finger)",
        "electric bass (pick)",
        "fretless bass",
        "slap bass 1",
        "slap bass 2",
        "synth bass 1",
        "synth bass 2",
        "violin",
        "viola",
        "cello",
        "contrabass",
        "tremolo strings",
        "pizzicato strings",
        "orchestral harp",
        "timpani",
        "string ensemble 1",
        "string ensemble 2",
        "synth strings 1",
        "synth strings 2",
        "choir aahs",
        "voice oohs",
        "synth voice",
        "orchestra hit",
        "trumpet",
        "trombone",
        "tuba",
        "muted trumpet",
        "french horn",
        "brass section",
        "synth brass 1",
        "synth brass 2",
        "soprano sax",
        "alto sax",
        "tenor sax",
        "baritone sax",
        "oboe",
        "english horn",
        "bassoon",
        "clarinet",
        "piccolo",
        "flute",
        "recorder",
        "pan flute",
        "blown bottle",
        "shakuhachi",
        "whistle",
        "ocarina",
        "lead 1 (square)",
        "lead 2 (sawtooth)",
        "lead 3 (calliope)",
        "lead 4 (chiff)",
        "lead 5 (charang)",
        "lead 6 (voice)",
        "lead 7 (fifths)",
        "lead 8 (bass + lead)",
        "pad 1 (new age)",
        "pad 2 (warm)",
        "pad 3 (polysynth)",
        "pad 4 (choir)",
        "pad 5 (bowed)",
        "pad 6 (metallic)",
        "pad 7 (halo)",
        "pad 8 (sweep)",
        "fx 1 (rain)",
        "fx 2 (soundtrack)",
        "fx 3 (crystal)",
        "fx 4 (atmosphere)",
        "fx 5 (brightness)",
        "fx 6 (goblins)",
        "fx 7 (echoes)",
        "fx 8 (sci-fi)",
        "sitar",
        "banjo",
        "shamisen",
        "koto",
        "kalimba",
        "bag pipe",
        "fiddle",
        "shanai",
        "tinkle bell",
        "agogo",
        "steel drums",
        "woodblock",
        "taiko drum",
        "melodic tom",
        "synth drum",
        "reverse cymbal",
        "guitar fret noise",
        "breath noise",
        "seashore",
        "bird tweet",
        "telephone ring",
        "helicopter",
        "applause",
        "gunshot",
    ];
    NAMES.get(usize::from(program)).copied()
}

/// The channel General Midi reserves for percussion, counted from zero as the
/// format counts it — channel 10 in every piece of documentation written for a
/// musician.
///
/// A Program selects a drum kit there rather than an instrument, so the melodic
/// name is not a name of it: program 40 on this channel is not a violin. The
/// number is still the number, which is why this suppresses a gloss rather than
/// a fact.
pub const GM_PERCUSSION_CHANNEL: u8 = 9;
