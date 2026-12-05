//! Rank as the oracle a comparison asks — ADR-0008's amendment, #33.
//!
//! The rule that decides which order is correct for *writing* decides which
//! order is correct for *comparing*. Two Takes may hold the same events at the
//! same Ticks and still be two different Pieces, because at one Tick one of them
//! meets a Program before the notes it governs and the other meets it after.
//! Nothing in `mid diff` could see that before this.
//!
//! A pair matters when swapping it changes what the Tick leaves behind. The MIDI messages' effects are recorded in one place (#98).
//!
//! Reading an order is not rewriting one. ADR-0008 refused normalising a Take's
//! event order on read and still refuses it: this reads what the file says and
//! reports it. A round trip through `apply` still produces the same events in
//! the same order (ADR-0003).

use crate::error::Result;
use crate::note::{Note, NoteId};
use crate::parameter::{
    Analysis as ParameterAnalysis, Effect as ParameterEffect, Operation as ParameterOperation,
    Selection as ParameterSelection,
};
use crate::program::{ProgramHistory, ProgramSelection};
use crate::take::Take;
use crate::{Parameter, ParameterKind, ParameterTarget};
use midly::{num::u7, MetaMessage, MidiMessage, TrackEventKind};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

const DAMPER: u8 = 64;
pub(crate) const PORTAMENTO: u8 = 65;
const SOSTENUTO: u8 = 66;
const ALL_SOUND_OFF: u8 = 120;
const ALL_NOTES_OFF: u8 = 123;

/// A pair of events at one Tick whose order the rule makes a claim about.
///
/// Named for the two participants, and for the placement convention where
/// one exists (ADR-0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive] // #107
pub enum RankedPairKind {
    /// A program change and the strikes of its channel at its Tick. The Program
    /// is met first: a note has to sound on the instrument the Take names.
    ProgramBeforeStrike,
    /// A damper — CC64 — and the releases of its channel at its Tick. The
    /// damper is met last: the foot comes down as the hand lifts, and does not
    /// catch what has just ended.
    DamperAfterRelease,
    /// An All Sound Off and a strike at the same Tick. #98.
    AllSoundOffAndStrike,
    /// An All Notes Off and a strike at the same Tick. #98.
    AllNotesOffAndStrike,
    /// A sostenuto pedal switched on and a strike at the same Tick. #98.
    SostenutoAndStrike,
    /// Bank Select and the Program that reads it. #98.
    BankSelectBeforeProgram,
    /// Parameter selection and the data message that reads it. #98.
    ParameterSelectBeforeData,
    /// Damper and an All Notes Off at the same Tick. #98.
    DamperAndAllNotesOff,
    /// Sostenuto and an All Notes Off at the same Tick. #98.
    SostenutoAndAllNotesOff,
    /// Sostenuto and a release at the same Tick. #98.
    SostenutoAndRelease,
    /// A reset and parameter data directed by its pointer. #98.
    ControllerResetAndData,
    /// A reset and a Bend. #98.
    ControllerResetAndBend,
    /// A reset and channel or polyphonic pressure. #98.
    ControllerResetAndPressure,
    /// A reset and a Controller statement for which its order matters. #98.
    ControllerResetOrder,
    /// Controller statements whose order changes the resulting state. #98.
    ControllerOrder,
    /// An unheld key’s release and strike at the same Tick. #111.
    ReleaseAndStrike,
    /// A portamento switch and a strike while another key is held. #134.
    PortamentoAndStrike,
    /// A broadcast General MIDI System On and a Program written at its Tick. #155.
    GmSystemOnAndProgram,
    /// Non-real-time tuning and the strike that reads its changed offset (#159).
    TuningAndStrike,
}

impl RankedPairKind {
    pub(crate) fn placement_order(self) -> Option<bool> {
        if self.is_preparation() || self == Self::ProgramBeforeStrike {
            Some(true)
        } else if self == Self::DamperAfterRelease {
            Some(false)
        } else {
            None
        }
    }

    pub(crate) fn is_preparation(self) -> bool {
        matches!(
            self,
            Self::BankSelectBeforeProgram | Self::ParameterSelectBeforeData
        )
    }

    /// Whether this pair has a placement convention to report.
    pub fn has_placement_convention(self) -> bool {
        self.placement_order().is_some()
    }

    /// What to call this where it is reported. `mid` owns the English
    /// (ADR-0005); this is the fact's own name, which the two consumers share.
    pub fn named(self) -> &'static str {
        match self {
            RankedPairKind::ProgramBeforeStrike => "program before its notes",
            RankedPairKind::DamperAfterRelease => "damper after its releases",
            RankedPairKind::AllSoundOffAndStrike => "all sound off and strike",
            RankedPairKind::AllNotesOffAndStrike => "all notes off and strike",
            RankedPairKind::SostenutoAndStrike => "sostenuto and strike",
            RankedPairKind::BankSelectBeforeProgram => "bank select before program",
            RankedPairKind::ParameterSelectBeforeData => "parameter select before data",
            RankedPairKind::DamperAndAllNotesOff => "damper and all notes off",
            RankedPairKind::SostenutoAndAllNotesOff => "sostenuto and all notes off",
            RankedPairKind::SostenutoAndRelease => "sostenuto and release",
            RankedPairKind::ControllerResetAndData => "controller reset and parameter data",
            RankedPairKind::ControllerResetAndBend => "controller reset and bend",
            RankedPairKind::ControllerResetAndPressure => "controller reset and pressure",
            RankedPairKind::ControllerResetOrder => "controller reset and statement",
            RankedPairKind::ControllerOrder => "controller order",
            RankedPairKind::ReleaseAndStrike => "release and strike of the same key",
            RankedPairKind::PortamentoAndStrike => "portamento and strike",
            RankedPairKind::GmSystemOnAndProgram => "General MIDI System On and program change",
            RankedPairKind::TuningAndStrike => "non-real-time tuning and strike",
        }
    }

    /// What the governing half of this pair is called in a refusal. Enough to
    /// point at the event, for `ChannelState::named`'s reason.
    pub(crate) fn governing_named(self) -> &'static str {
        match self {
            RankedPairKind::ProgramBeforeStrike => "program change",
            RankedPairKind::DamperAfterRelease => "damper",
            RankedPairKind::AllSoundOffAndStrike => "all sound off",
            RankedPairKind::AllNotesOffAndStrike => "all notes off",
            RankedPairKind::SostenutoAndStrike
            | RankedPairKind::SostenutoAndAllNotesOff
            | RankedPairKind::SostenutoAndRelease => "sostenuto",
            RankedPairKind::BankSelectBeforeProgram => "bank select",
            RankedPairKind::ParameterSelectBeforeData => "parameter select",
            RankedPairKind::DamperAndAllNotesOff => "damper",
            RankedPairKind::ControllerResetAndData
            | RankedPairKind::ControllerResetAndBend
            | RankedPairKind::ControllerResetAndPressure
            | RankedPairKind::ControllerResetOrder => "controller reset",
            RankedPairKind::ControllerOrder => "controller statement",
            RankedPairKind::ReleaseAndStrike => "release",
            RankedPairKind::PortamentoAndStrike => "portamento switch",
            RankedPairKind::GmSystemOnAndProgram => "General MIDI System On",
            RankedPairKind::TuningAndStrike => "non-real-time tuning",
        }
    }

    /// What the events it is ranked against are called, as a plural noun a
    /// refusal can put a channel after: "strikes of channel 0".
    pub(crate) fn governed_named(self) -> &'static str {
        match self {
            Self::ProgramBeforeStrike
            | Self::AllSoundOffAndStrike
            | Self::AllNotesOffAndStrike
            | Self::SostenutoAndStrike
            | Self::PortamentoAndStrike
            | Self::ReleaseAndStrike
            | Self::TuningAndStrike => "strikes",
            Self::DamperAfterRelease | Self::SostenutoAndRelease => "releases",
            Self::BankSelectBeforeProgram | Self::GmSystemOnAndProgram => "program changes",
            Self::ParameterSelectBeforeData | Self::ControllerResetAndData => "data messages",
            Self::ControllerResetAndBend => "bends",
            Self::ControllerResetAndPressure => "pressure statements",
            Self::ControllerResetOrder | Self::ControllerOrder => "controller statements",
            Self::DamperAndAllNotesOff | Self::SostenutoAndAllNotesOff => "all notes off messages",
        }
    }
}

/// One Tick where the two Takes carry a ranked pair in different orders.
///
/// The booleans summarise the whole site and are both false where the pair
/// has no placement convention. `relations`
/// identifies the corresponding pairs whose relative direction changed. #33.
///
/// A Rank runs within one track (ADR-0008). A pair split across tracks is
/// disclosed separately as an `UnrankedSite`, including at a Tick with a
/// disagreement in a written relation (#116).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct RankDisagreement {
    pub tick: u32,
    pub channel: u8,
    pub pair: RankedPairKind,
    pub before_is_correct: bool,
    pub after_is_correct: bool,
    pub relations: Vec<RankRelationChange>,
}

/// A state statement within a disagreement's Tick, channel and pair. #33.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct RankedStatement {
    pub track: usize,
    /// The names the statement's track states in each Take, in written order,
    /// empty where it states none. Two lists, as the notes are two: the
    /// statement corresponds across the Takes by its track's number, and each
    /// Take names that track for itself. See #61.
    pub before_track_names: Arc<[String]>,
    pub after_track_names: Arc<[String]>,
    /// The statement's value in the units selected by the enclosing pair.
    pub value: i16,
    /// The Control Change number, including Channel Mode, in a statement pair.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller: Option<u8>,
    /// The statement kind when the pair can contain several message forms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<RankedStatementKind>,
    /// Key of a polyphonic pressure statement, when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<u8>,
    /// Zero-based occurrence among statements with this track and value at
    /// the enclosing site, counted in their written order.
    pub occurrence: usize,
}

/// The non-Controller message forms in a Rank statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RankedStatementKind {
    Bend,
    ChannelPressure,
    PolyphonicPressure,
    Release,
    Strike,
}

/// What a statement corresponds across the two Takes by: its track's number,
/// never its name, and its value and occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Statement {
    track: usize,
    controller: Option<u8>,
    kind: Option<RankedStatementKind>,
    key: Option<u8>,
    value: i16,
    occurrence: usize,
}

/// One corresponding relation whose direction changed. The enclosing pair
/// determines which of the two forms is present. See #33 and #98.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum RankRelationChange {
    StatementNote {
        statement: RankedStatement,
        before_note: NoteId,
        after_note: NoteId,
        before_state_first: bool,
        after_state_first: bool,
    },
    Statements {
        statement: RankedStatement,
        other_statement: RankedStatement,
        before_statement_first: bool,
        after_statement_first: bool,
    },
}

/// One Tick where the comparison could not be made, because a Take writes the
/// pair across two tracks and the file states no order between them.
///
/// Reported for transparency and never as a difference: `Diff::is_empty` does
/// not consult these. What a Take arrived with is the author's (ADR-0003), and
/// a site left open is a property of the file rather than a complaint about it
/// — the same posture `Take::unranked` takes for `inspect`.
///
/// `in_before` and `in_after` say which of the two Takes leaves it open. Both
/// are true where both do, which is what a Take compared with itself produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct UnrankedSite {
    pub tick: u32,
    pub channel: u8,
    pub pair: RankedPairKind,
    pub in_before: bool,
    pub in_after: bool,
}

/// An address and its MIDI operation. Equal addresses are already compared
/// by value. Keeping them together also avoids comparing every two strikes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    ResetControllers,
    BankSelect(u8),
    Program,
    ParameterSelect(u8),
    ParameterData(u8),
    Controller(u8),
    Damper,
    Sostenuto,
    Bend,
    ChannelPressure,
    PolyPressure(u8),
    AllSoundOff,
    AllNotesOff,
    Strike,
    Release,
}

/// Values expressly reset by RP-015. Unlisted Controller behaviour is left
/// to the receiver. The selector bytes belong to the parameter pointer.
const RESET_CONTROLLERS: [(u8, u8); 10] = [
    (1, 0),
    (11, 127),
    (DAMPER, 0),
    (PORTAMENTO, 0),
    (SOSTENUTO, 0),
    (67, 0),
    (98, 127),
    (99, 127),
    (100, 127),
    (101, 127),
];

pub(crate) const RESET_BEND: i16 = 0;
pub(crate) const RESET_PRESSURE: u8 = 0;

pub(crate) fn resets_controller(number: u8) -> bool {
    RESET_CONTROLLERS.iter().any(|&(reset, _)| reset == number)
}

impl Part {
    fn of(message: &MidiMessage) -> Option<Self> {
        Some(match *message {
            MidiMessage::ProgramChange { .. } => Self::Program,
            _ if is_strike(message) => Self::Strike,
            MidiMessage::NoteOff { .. } | MidiMessage::NoteOn { .. } => Self::Release,
            MidiMessage::Controller { controller, .. } => {
                return Self::controller(controller.as_int())
            }
            MidiMessage::PitchBend { .. } => Self::Bend,
            MidiMessage::ChannelAftertouch { .. } => Self::ChannelPressure,
            MidiMessage::Aftertouch { key, .. } => Self::PolyPressure(key.as_int()),
        })
    }

    fn controller(number: u8) -> Option<Self> {
        if let Some(operation) = ParameterOperation::read(number, 0) {
            return Some(match operation {
                ParameterOperation::Select { .. } => Self::ParameterSelect(number),
                ParameterOperation::Entry { .. } | ParameterOperation::Adjust { .. } => {
                    Self::ParameterData(number)
                }
                ParameterOperation::ResetSelection => Self::ResetControllers,
                ParameterOperation::SystemOn => unreachable!("System On is a system message"),
            });
        }
        Some(match number {
            0 | 32 => Self::BankSelect(number),
            DAMPER => Self::Damper,
            SOSTENUTO => Self::Sostenuto,
            ALL_SOUND_OFF => Self::AllSoundOff,
            ALL_NOTES_OFF..=127 => Self::AllNotesOff, // #111
            _ if resets_controller(number) => Self::Controller(number),
            _ => return None,
        })
    }

    /// A coarse filter for disjoint effects. Intersecting footprints are only
    /// candidates: the resulting states decide whether the messages commute.
    fn footprint(self) -> u8 {
        const BANK: u8 = 1;
        const PRESET: u8 = 2;
        const PARAMETER: u8 = 4;
        const VOICES: u8 = 8;
        const CONTROLLERS: u8 = 16;
        const BEND: u8 = 32;
        const PRESSURE: u8 = 64;
        match self {
            Self::BankSelect(_) => BANK,
            Self::Program => BANK | PRESET,
            Self::ParameterSelect(_) | Self::ParameterData(_) => PARAMETER,
            Self::Strike => PRESET | VOICES,
            Self::Damper | Self::Sostenuto => VOICES | CONTROLLERS,
            Self::Release | Self::AllSoundOff | Self::AllNotesOff => VOICES,
            Self::Controller(_) => CONTROLLERS,
            Self::Bend => BEND,
            Self::ChannelPressure | Self::PolyPressure(_) => PRESSURE,
            Self::ResetControllers => PARAMETER | VOICES | CONTROLLERS | BEND | PRESSURE,
        }
    }

    fn could_order(self, other: Self) -> bool {
        self != other && self.footprint() & other.footprint() != 0
            // Different keys are independent. MIDI leaves duplicate strikes
            // on a held key and their voice assignment to the receiver.
            && !matches!((self, other), (Self::Strike, Self::Release))
    }

    /// The names keep the published pair identities. Only the result of the
    /// two executions admits a pair, including those with a general label.
    fn named_pair(self, other: Self) -> RankedPairKind {
        use RankedPairKind::*;
        match (self, other) {
            (Self::BankSelect(_), Self::Program) => BankSelectBeforeProgram,
            (Self::ParameterSelect(_), Self::ParameterData(_)) => ParameterSelectBeforeData,
            (Self::Program, Self::Strike) => ProgramBeforeStrike,
            (Self::Damper, Self::Release) => DamperAfterRelease,
            (Self::AllSoundOff, Self::Strike) => AllSoundOffAndStrike,
            (Self::AllNotesOff, Self::Strike) => AllNotesOffAndStrike,
            (Self::Sostenuto, Self::Strike) => SostenutoAndStrike,
            (Self::Damper, Self::AllNotesOff) => DamperAndAllNotesOff,
            (Self::Sostenuto, Self::AllNotesOff) => SostenutoAndAllNotesOff,
            (Self::Sostenuto, Self::Release) => SostenutoAndRelease,
            (Self::ResetControllers, Self::ParameterData(_)) => ControllerResetAndData,
            (Self::ResetControllers, Self::Bend) => ControllerResetAndBend,
            (Self::ResetControllers, Self::ChannelPressure | Self::PolyPressure(_)) => {
                ControllerResetAndPressure
            }
            (_, Self::ResetControllers) | (Self::ResetControllers, _) => ControllerResetOrder,
            _ => ControllerOrder,
        }
    }

    fn pair(self, first: MidiMessage, other: Self, second: MidiMessage) -> Option<RankedPairKind> {
        (self.could_order(other) && !commute(first, second)).then(|| self.named_pair(other))
    }
}

/// The channel messages that affect a held voice's release (#124).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PedalAction {
    Damper(bool),
    Sostenuto(bool),
    Reset,
    ReleaseKeys,
    Cut,
}

pub(crate) fn pedal_action(number: u8, value: u8) -> Option<PedalAction> {
    match Part::controller(number)? {
        Part::Damper => Some(PedalAction::Damper(value >= 64)),
        Part::Sostenuto => Some(PedalAction::Sostenuto(value >= 64)),
        Part::ResetControllers => Some(PedalAction::Reset),
        Part::AllNotesOff => Some(PedalAction::ReleaseKeys),
        Part::AllSoundOff => Some(PedalAction::Cut),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Preset {
    bank: [u8; 2],
    program: u8,
}

#[derive(Clone, PartialEq, Eq)]
struct Voice {
    key: u8,
    preset: Preset,
    sostenuto: bool,
    damper: bool,
    releasing: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Channel {
    bank: [u8; 2],
    preset: Preset,
    selection: ParameterSelection,
    parameters: BTreeMap<Parameter, [u8; 2]>,
    initial_parameter: [u8; 2],
    controls: [u8; 68],
    bend: i16,
    channel_pressure: u8,
    key_pressure: [u8; 128],
    held: [bool; 128],
    voices: Vec<Voice>,
}

impl Channel {
    /// A state against which a pair can be distinguished. Two bank values
    /// distinguish a write from an existing bank. The pointer can select
    /// either family and a fine or coarse registered parameter. A release can
    /// find its key held, and either pedal state may precede the pair.
    fn witness(
        first: MidiMessage,
        second: MidiMessage,
        family: usize,
        coarse: bool,
        initial_parameter: [u8; 2],
        key_held: bool,
    ) -> Self {
        let bank = [family as u8; 2];
        let preset = Preset {
            bank,
            program: family as u8,
        };
        let key = [first, second]
            .iter()
            .find_map(|message| match message {
                MidiMessage::NoteOff { key, .. } => Some(key.as_int()),
                MidiMessage::NoteOn { key, vel } if vel.as_int() == 0 => Some(key.as_int()),
                _ => None,
            })
            .unwrap_or_else(|| {
                [first, second]
                    .iter()
                    .find_map(|message| match message {
                        MidiMessage::NoteOn { key, .. } => Some((key.as_int() + 1) & 127),
                        _ => None,
                    })
                    .unwrap_or(60)
            });
        let mut held = [false; 128];
        held[usize::from(key)] = key_held;
        let mut controls = [0; 68];
        controls[usize::from(DAMPER)] = if family == 0 { 0 } else { 127 };
        controls[usize::from(SOSTENUTO)] = if key_held { 0 } else { 127 };
        Self {
            bank,
            preset,
            selection: ParameterSelection::with_numbers(
                [0, if coarse { 2 } else { 0 }],
                if family == 0 {
                    ParameterKind::Rpn
                } else {
                    ParameterKind::Nrpn
                },
            ),
            parameters: BTreeMap::new(),
            initial_parameter,
            controls,
            bend: 0,
            channel_pressure: 0,
            key_pressure: [0; 128],
            held,
            voices: vec![Voice {
                key,
                preset,
                sostenuto: !key_held,
                damper: false,
                releasing: false,
            }],
        }
    }

    /// MIDI 1.0 Detailed Specification 4.2.1 pp. 10–18, 25 and A-5.
    /// RP-015 specifies the reset; RP-018 specifies parameter increments.
    fn receive(&mut self, message: MidiMessage) -> Option<()> {
        match message {
            MidiMessage::ProgramChange { program } => {
                self.preset = Preset {
                    bank: self.bank,
                    program: program.as_int(),
                };
            }
            MidiMessage::NoteOn { key, vel } if vel.as_int() != 0 => {
                self.held[usize::from(key.as_int())] = true;
                self.voices.push(Voice {
                    key: key.as_int(),
                    preset: self.preset,
                    sostenuto: false,
                    damper: false,
                    releasing: false,
                });
            }
            MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                self.release_keys(Some(key.as_int()));
            }
            MidiMessage::Controller { controller, value } => {
                let (number, value) = (controller.as_int(), value.as_int());
                match Part::controller(number)? {
                    Part::BankSelect(_) => self.bank[usize::from(number == 32)] = value,
                    Part::ParameterSelect(_) => self.select(number, value),
                    Part::ParameterData(_) => self.data(number, value)?,
                    Part::Damper | Part::Sostenuto | Part::Controller(_) => {
                        self.control(number, value)
                    }
                    Part::AllNotesOff => self.release_keys(None),
                    Part::AllSoundOff => self.voices.clear(),
                    Part::ResetControllers => {
                        for (number, value) in RESET_CONTROLLERS {
                            if number < 98 {
                                self.control(number, value);
                            }
                        }
                        self.selection.reset();
                        self.bend = RESET_BEND;
                        self.channel_pressure = RESET_PRESSURE;
                        self.key_pressure.fill(RESET_PRESSURE);
                    }
                    _ => unreachable!("Controller has a non-Controller operation"),
                }
            }
            MidiMessage::PitchBend { bend } => self.bend = bend.as_int(),
            MidiMessage::ChannelAftertouch { vel } => self.channel_pressure = vel.as_int(),
            MidiMessage::Aftertouch { key, vel } => {
                self.key_pressure[usize::from(key.as_int())] = vel.as_int()
            }
        }
        Some(())
    }

    fn release_keys(&mut self, key: Option<u8>) {
        let damper_down = self.controls[usize::from(DAMPER)] >= 64;
        for voice in &mut self.voices {
            if self.held[usize::from(voice.key)] && key.is_none_or(|key| key == voice.key) {
                // A-5 gives the damper priority over releases received with
                // it down. It does not assign it notes already released.
                voice.damper = damper_down;
            }
        }
        if let Some(key) = key {
            self.held[usize::from(key)] = false;
        } else {
            self.held.fill(false);
        }
        self.release_unheld();
    }

    fn release_unheld(&mut self) {
        for voice in &mut self.voices {
            if !self.held[usize::from(voice.key)] && !voice.damper && !voice.sostenuto {
                voice.releasing = true;
            }
        }
    }

    fn control(&mut self, number: u8, value: u8) {
        let previous = std::mem::replace(&mut self.controls[usize::from(number)], value);
        match number {
            DAMPER if value < 64 => {
                for voice in &mut self.voices {
                    voice.damper = false;
                }
                self.release_unheld();
            }
            SOSTENUTO if value < 64 => {
                for voice in &mut self.voices {
                    voice.sostenuto = false;
                }
                self.release_unheld();
            }
            SOSTENUTO if previous < 64 => {
                for voice in &mut self.voices {
                    voice.sostenuto = self.held[usize::from(voice.key)];
                }
            }
            _ => {}
        }
    }

    fn select(&mut self, number: u8, value: u8) {
        let Some(ParameterOperation::Select { kind, part, value }) =
            ParameterOperation::read(number, value)
        else {
            unreachable!("not a parameter selection message")
        };
        self.selection.select(kind, part, value);
    }

    fn data(&mut self, number: u8, value: u8) -> Option<()> {
        let ParameterTarget::Selected { parameter } = self.selection.target() else {
            return Some(());
        };
        let original = self.initial_parameter;
        let mut data = self.parameters.get(&parameter).copied().unwrap_or(original);
        match ParameterOperation::read(number, value) {
            Some(ParameterOperation::Entry { part, value }) => {
                if part == 0 || !parameter.msb_only() {
                    data[part] = value;
                }
            }
            Some(ParameterOperation::Adjust { step }) => {
                if parameter.kind == ParameterKind::Nrpn {
                    // RP-018 leaves the amount and component to the receiver.
                    // It cannot cancel a known effect on a different address.
                    return Some(());
                }
                if parameter.msb == 0 && parameter.lsb <= 4 {
                    data = parameter.step(data, step)?;
                } else {
                    data[1] = data[1]
                        .checked_add_signed(step as i8)
                        .filter(|&v| v <= 127)?;
                }
            }
            _ => unreachable!("not a parameter data message"),
        }
        if data == original {
            self.parameters.remove(&parameter);
        } else {
            self.parameters.insert(parameter, data);
        }
        Some(())
    }
}

/// Execute both orders from the same state. Equality requires every channel
/// field and voice the two operations can leave behind to agree.
fn commute(first: MidiMessage, second: MidiMessage) -> bool {
    [0, 1].into_iter().all(|family| {
        [false, true].into_iter().all(|coarse| {
            [[2, 20], [12, 40]].into_iter().all(|initial_parameter| {
                [true, false].into_iter().all(|key_held| {
                    let mut left = Channel::witness(
                        first,
                        second,
                        family,
                        coarse,
                        initial_parameter,
                        key_held,
                    );
                    let mut right = left.clone();
                    let left_known = left.receive(first).and_then(|()| left.receive(second));
                    let right_known = right.receive(second).and_then(|()| right.receive(first));
                    left_known.is_none() || right_known.is_none() || left == right
                })
            })
        })
    })
}

/// General MIDI System On (Level 1 or Level 2) in a complete SysEx message.
pub(crate) fn gm_system_on(payload: &[u8]) -> bool {
    matches!(payload, [0x7e, device, 0x09, 0x01 | 0x03, 0xf7] if *device <= 0x7f)
}

/// Statements whose order is compared against General MIDI System On. #134, #143.
pub(crate) fn gm_system_on_resets(payload: &[u8], message: MidiMessage) -> bool {
    if !gm_system_on(payload) {
        return false;
    }
    match message {
        // #134 already compares Program order for device-specific resets.
        MidiMessage::ProgramChange { .. } => true,
        MidiMessage::Controller { controller, .. } => {
            payload[1] == 0x7f && controller.as_int() < crate::controller::FIRST_CHANNEL_MODE
        }
        MidiMessage::PitchBend { .. }
        | MidiMessage::ChannelAftertouch { .. }
        | MidiMessage::Aftertouch { .. } => payload[1] == 0x7f,
        MidiMessage::NoteOn { .. } => payload[1] == 0x7f && is_strike(&message),
        _ => false,
    }
}

/// Universal Real-Time Device Control / Master Volume, All Call address.
/// See the MIDI Association's Universal System Exclusive table and #156.
fn broadcast_master_volume(payload: &[u8]) -> Option<u16> {
    let [0x7f, 0x7f, 0x04, 0x01, low @ 0..=0x7f, high @ 0..=0x7f, 0xf7] = payload else {
        return None;
    };
    Some(u16::from(*high) << 7 | u16::from(*low))
}

pub(crate) fn broadcast_master_volumes_conflict(first: &[u8], second: &[u8]) -> bool {
    broadcast_master_volume(first)
        .zip(broadcast_master_volume(second))
        .is_some_and(|(first, second)| first != second)
}

/// Real-time Scale/Octave Tuning messages that disagree on a shared target
/// do not commute. Uses CA-021/RP-020 and complete SMF SysEx payloads,
/// including EOX (#113).
pub(crate) fn sysex_tunings_conflict(first: &[u8], second: &[u8]) -> bool {
    let Some((first, second)) = scale_tuning(first).zip(scale_tuning(second)) else {
        return false;
    };
    first.realtime
        && second.realtime
        && same_device(first.device, second.device)
        && first.channels & second.channels != 0
        && first.offsets != second.offsets
}

fn same_device(first: u8, second: u8) -> bool {
    first == second || first == 0x7f || second == 0x7f
}

/// The written order can matter on a receiver that uses the same default
/// tuning for octave and single-note messages (RP-020, #136).
pub(crate) fn mixed_default_tunings_conflict(first: &[u8], second: &[u8]) -> bool {
    let Some((scale, (device, notes))) = scale_tuning(first)
        .zip(default_note_tuning(second))
        .or_else(|| scale_tuning(second).zip(default_note_tuning(first)))
    else {
        return false;
    };
    scale.realtime
        && scale.channels != 0
        && same_device(scale.device, device)
        && notes
            .into_iter()
            .any(|(key, offset)| scale.offsets[usize::from(key % 12)] != offset)
}

fn default_note_tuning(bytes: &[u8]) -> Option<(u8, BTreeMap<u8, i32>)> {
    // Keep #136's existing mixed-message check on the unbanked form.
    if !matches!(bytes, [0x7f, _, 0x08, 0x02, ..]) {
        return None;
    }
    match note_tuning(bytes)? {
        (device, true, TuningAddress::Table((0, 0), offsets)) => Some((device, offsets)),
        _ => None,
    }
}

/// A completed tuning write, located by its Tick, track and completing event.
pub(crate) type TuningSite = (u32, usize, usize);

struct TuningWrite<'a> {
    payload: std::borrow::Cow<'a, [u8]>,
    port: Option<u7>,
    device: u8,
    realtime: bool,
    address: TuningAddress,
}

enum TuningAddress {
    Scale(ScaleTuning),
    Table((u8, u8), BTreeMap<u8, i32>),
}

impl TuningWrite<'_> {
    fn offset(&self, channel: u8, key: u8, table: Option<(u8, u8)>) -> Option<i32> {
        match &self.address {
            TuningAddress::Scale(scale) => (scale.channels & (1 << channel) != 0)
                .then_some(scale.offsets[usize::from(key % 12)]),
            TuningAddress::Table(address, offsets) if Some(*address) == table => {
                offsets.get(&key).copied()
            }
            _ => None,
        }
    }

    fn shares_address(&self, other: &Self) -> bool {
        match (&self.address, &other.address) {
            (TuningAddress::Scale(_), TuningAddress::Scale(_)) => true,
            (TuningAddress::Table(a, _), TuningAddress::Table(b, _)) => a == b,
            _ => false,
        }
    }
}

fn note_tuning(bytes: &[u8]) -> Option<(u8, bool, TuningAddress)> {
    let (device, realtime, bank, program, count, data) = match bytes {
        [mode @ (0x7e | 0x7f), device, 8, 7, bank, program, count, data @ .., 0xf7] => {
            (*device, *mode == 0x7f, *bank, *program, *count, data)
        }
        [0x7f, device, 8, 2, program, count, data @ .., 0xf7] => {
            (*device, true, 0, *program, *count, data)
        }
        _ => return None,
    };
    if [device, bank, program, count]
        .into_iter()
        .any(|byte| byte > 0x7f)
        || data.len() != usize::from(count) * 4
        || data.iter().any(|&byte| byte > 0x7f)
    {
        return None;
    }
    let mut offsets = BTreeMap::new();
    for note in data.chunks_exact(4) {
        let [key, semitone, high, low] = [note[0], note[1], note[2], note[3]];
        if [semitone, high, low] != [0x7f; 3] {
            let cents = (i32::from(semitone) - i32::from(key)) * 100;
            let fraction = i32::from(high) << 7 | i32::from(low);
            offsets.insert(key, cents * 8192 + fraction * 50);
        }
    }
    Some((
        device,
        realtime,
        TuningAddress::Table((bank, program), offsets),
    ))
}

#[derive(Default)]
pub(crate) struct TuningHistory<'a> {
    writes: BTreeMap<TuningSite, TuningWrite<'a>>,
    selectors: BTreeMap<(TuningSite, u8), (Option<u7>, ParameterOperation)>,
    ports: BTreeMap<(usize, usize), u7>,
    sequential: bool,
}

impl<'a> TuningHistory<'a> {
    pub(crate) fn read(smf: &midly::Smf<'a>) -> Self {
        if !smf
            .tracks
            .iter()
            .flatten()
            .any(|event| matches!(event.kind, TrackEventKind::SysEx(_)))
        {
            return Self::default();
        }
        Self::read_tracks(
            smf.header.format,
            smf.tracks.iter().map(|track| {
                track.iter().scan(0, |tick, event| {
                    *tick += event.delta.as_int();
                    Some((*tick, event.kind))
                })
            }),
        )
    }

    pub(crate) fn read_tracks<Events>(
        format: midly::Format,
        tracks: impl IntoIterator<Item = Events>,
    ) -> Self
    where
        Events: IntoIterator<Item = (u32, TrackEventKind<'a>)>,
    {
        let mut history = Self {
            sequential: format == midly::Format::Sequential,
            ..Self::default()
        };
        for (track, events) in tracks.into_iter().enumerate() {
            let mut port = None;
            let events = events
                .into_iter()
                .enumerate()
                .map(|(index, (tick, event))| {
                    let site = (tick, track, index);
                    match event {
                        TrackEventKind::Meta(MetaMessage::MidiPort(written)) => {
                            port = Some(written);
                            history.ports.insert((track, index), written);
                        }
                        TrackEventKind::Midi {
                            channel,
                            message: MidiMessage::Controller { controller, value },
                        } => {
                            if let Some(operation) =
                                ParameterOperation::read(controller.as_int(), value.as_int())
                            {
                                history
                                    .selectors
                                    .insert((site, channel.as_int()), (port, operation));
                            }
                        }
                        _ => {}
                    }
                    (tick, event)
                });
            for (_, tick, index, port, payload) in crate::uncompared::routed_sysex(events) {
                let tuning = scale_tuning(&payload)
                    .map(|scale| (scale.device, scale.realtime, TuningAddress::Scale(scale)))
                    .or_else(|| note_tuning(&payload));
                if let Some((device, realtime, address)) = tuning {
                    history.writes.insert(
                        (tick, track, index),
                        TuningWrite {
                            payload,
                            port,
                            device,
                            realtime,
                            address,
                        },
                    );
                }
            }
        }
        history
    }

    pub(crate) fn has_non_realtime_writes(&self) -> bool {
        self.writes.values().any(|write| !write.realtime)
    }

    pub(crate) fn meetings_at(
        &self,
        strike: TuningSite,
        channel: u8,
        message: MidiMessage,
    ) -> impl Iterator<Item = TuningSite> + '_ {
        self.tunings_at(strike.0)
            .map(|(site, _)| site)
            .filter(move |&site| {
                site.1 != strike.1 && self.prepares(site, strike, channel, message)
            })
    }

    pub(crate) fn tunings_at(&self, tick: u32) -> impl Iterator<Item = (TuningSite, &[u8])> {
        self.writes
            .range((tick, 0, 0)..=(tick, usize::MAX, usize::MAX))
            .filter(|(_, write)| !write.realtime)
            .map(|(&site, write)| (site, write.payload.as_ref()))
    }

    fn port_at(&self, (_, track, index): TuningSite) -> Option<u7> {
        self.ports
            .range((track, 0)..=(track, index))
            .next_back()
            .map(|(_, &port)| port)
    }

    fn precedes(&self, first: TuningSite, second: TuningSite) -> bool {
        first.1 == second.1 && (first.0, first.2) < (second.0, second.2)
            || !self.sequential && first.0 < second.0
    }

    fn selected_table(&self, strike: TuningSite, channel: u8) -> Option<(u8, u8)> {
        let port = self.port_at(strike);
        let events: Vec<_> = self
            .selectors
            .range(..=(strike, u8::MAX))
            .filter_map(|(&(site, written_channel), &(written_port, operation))| {
                (written_channel == channel
                    && self.precedes(site, strike)
                    && crate::uncompared::ports_may_share(port, written_port))
                .then_some((site, operation))
            })
            .collect();
        let mut selection = ParameterSelection::default();
        let mut bank = Some(0);
        let mut table = None;
        for moment in events.chunk_by(|(first, _), (second, _)| first.0 == second.0) {
            let (first, operation) = moment[0];
            let one_track = moment.iter().all(|(site, _)| site.1 == first.1);
            if !one_track && !moment.iter().all(|(_, other)| *other == operation) {
                // The file doesn't order these writes. Later definite entries
                // can still establish the table.
                selection = ParameterSelection::default();
                if moment.iter().any(|(_, operation)| {
                    matches!(
                        operation,
                        ParameterOperation::Entry { part: 0, .. }
                            | ParameterOperation::Adjust { .. }
                    )
                }) {
                    bank = None;
                    table = None;
                }
                continue;
            }
            for &(_, operation) in moment {
                match operation {
                    ParameterOperation::Select { kind, part, value } => {
                        selection.select(kind, part, value)
                    }
                    ParameterOperation::ResetSelection => selection.reset(),
                    ParameterOperation::Entry { part: 0, value } => {
                        if let ParameterTarget::Selected { parameter } = selection.target() {
                            match parameter {
                                Parameter {
                                    kind: ParameterKind::Rpn,
                                    msb: 0,
                                    lsb: 4,
                                } => bank = Some(value),
                                Parameter {
                                    kind: ParameterKind::Rpn,
                                    msb: 0,
                                    lsb: 3,
                                } => table = bank.map(|bank| (bank, value)),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        table
    }

    /// Whether swapping a completed non-real-time tuning and a strike changes
    /// the offset the strike reads (#159).
    pub(crate) fn prepares(
        &self,
        tuning: TuningSite,
        strike: TuningSite,
        channel: u8,
        message: MidiMessage,
    ) -> bool {
        let MidiMessage::NoteOn { key, vel } = message else {
            return false;
        };
        let Some(write) = self.writes.get(&tuning) else {
            return false;
        };
        let port = self.port_at(strike);
        if vel.as_int() == 0
            || write.realtime
            || (self.sequential && tuning.1 != strike.1)
            || !crate::uncompared::ports_may_share(write.port, port)
        {
            return false;
        }
        let key = key.as_int();
        let table = match write.address {
            TuningAddress::Scale(_) => None,
            TuningAddress::Table(..) => self.selected_table(strike, channel),
        };
        let Some(offset) = write.offset(channel, key, table) else {
            return false;
        };

        let previous_offset = |other: &TuningWrite<'_>| {
            (same_device(write.device, other.device)
                && write.shares_address(other)
                && crate::uncompared::ports_may_share(port, other.port)
                && crate::uncompared::ports_may_share(write.port, other.port))
            .then(|| other.offset(channel, key, table))
            .flatten()
        };
        if !self.sequential
            && self
                .writes
                .range((tuning.0, 0, 0)..=(tuning.0, usize::MAX, usize::MAX))
                .any(|(&site, other)| {
                    site.1 != tuning.1
                        && (site.1 != strike.1 || self.precedes(site, strike))
                        && previous_offset(other).is_some_and(|previous| previous != offset)
                })
        {
            return true;
        }
        let previous = self
            .writes
            .range(..tuning)
            .rev()
            .filter_map(|(&site, other)| {
                self.precedes(site, tuning)
                    .then(|| previous_offset(other))
                    .flatten()
                    .map(|offset| (site, offset))
            });
        let mut latest = None;
        let mut tracks = BTreeSet::new();
        for ((tick, track, _), previous) in previous {
            if *latest.get_or_insert(tick) != tick {
                break;
            }
            if tracks.insert(track) && previous != offset {
                return true;
            }
        }
        latest.is_none() && offset != 0
    }
}

struct ScaleTuning {
    realtime: bool,
    device: u8,
    channels: u16,
    offsets: [i32; 12],
}

fn scale_tuning(bytes: &[u8]) -> Option<ScaleTuning> {
    let [mode @ (0x7e | 0x7f), device, 0x08, form, high, middle, low, data @ .., 0xf7] = bytes
    else {
        return None;
    };
    if *device > 0x7f
        || *high > 0x03
        || *middle > 0x7f
        || *low > 0x7f
        || data.iter().any(|byte| *byte > 0x7f)
    {
        return None;
    }

    let channels = u16::from(*high) << 14 | u16::from(*middle) << 7 | u16::from(*low);
    // Both encodings are expressed in 1/8192 cent.
    let mut offsets = [0; 12];
    match (*form, data.len()) {
        (0x08, 12) => {
            for (offset, &value) in offsets.iter_mut().zip(data) {
                *offset = (i32::from(value) - 64) * 8192;
            }
        }
        (0x09, 24) => {
            for (offset, pair) in offsets.iter_mut().zip(data.chunks_exact(2)) {
                let value = i32::from(pair[0]) << 7 | i32::from(pair[1]);
                *offset = (value - 8192) * 100;
            }
        }
        _ => return None,
    }
    Some(ScaleTuning {
        realtime: *mode == 0x7f,
        device: *device,
        channels,
        offsets,
    })
}

pub(crate) fn participates(message: &MidiMessage) -> bool {
    Part::of(message).is_some()
}

pub(crate) fn is_strike(message: &MidiMessage) -> bool {
    matches!(message, MidiMessage::NoteOn { vel, .. } if vel.as_int() > 0)
}

/// What these messages claim, with the first message as the named statement.
/// The caller supplies the channel and Tick.
pub(crate) fn governs(message: &MidiMessage, other: &MidiMessage) -> Option<RankedPairKind> {
    let (first, second) = (Part::of(message)?, Part::of(other)?);
    if first >= second {
        return None;
    }
    first.pair(*message, second, *other)
}

/// Which causal pair two events at one Tick on one channel form (ADR-0008).
pub(crate) fn ranked_pair(
    (channel, message): (u8, &MidiMessage),
    (other_channel, other): (u8, &MidiMessage),
) -> Option<RankedPairKind> {
    if channel != other_channel {
        return None;
    }
    governs(message, other).or_else(|| governs(other, message))
}

pub(crate) fn midi_rank_pair(
    first: &TrackEventKind,
    second: &TrackEventKind,
) -> Option<RankedPairKind> {
    let (
        TrackEventKind::Midi { channel, message },
        TrackEventKind::Midi {
            channel: other_channel,
            message: other,
        },
    ) = (*first, *second)
    else {
        return None;
    };
    ranked_pair(
        (channel.as_int(), &message),
        (other_channel.as_int(), &other),
    )
}

/// Group by address first, so large same-Tick chords only compare candidate
/// kinds. Use the full message when comparing the resulting states.
type Participants<T> = BTreeMap<(u8, Part), Vec<(MidiMessage, T)>>;

struct PairReading {
    kind: RankedPairKind,
    causal: bool,
}

fn pairs<T>(
    groups: &Participants<T>,
    eligible: impl Fn(&T, &T) -> bool,
    rank_at: impl Fn(u8, MidiMessage, MidiMessage, &T, &T) -> Option<PairReading>,
    mut found: impl FnMut(u8, PairReading, &T, &T),
) {
    use std::ops::Bound::{Excluded, Included};

    for (&(channel, part), first) in groups {
        for (&(_, other), second) in groups.range((
            Excluded((channel, part)),
            Included((channel, Part::Release)),
        )) {
            if !part.could_order(other)
                && !matches!(
                    (part, other),
                    (Part::Strike, Part::Release) | (Part::Controller(PORTAMENTO), Part::Strike)
                )
            {
                continue;
            }
            for &(first_message, ref a) in first {
                for &(second_message, ref b) in second {
                    if !eligible(a, b) {
                        continue;
                    }
                    if let Some(pair) = part
                        .pair(first_message, other, second_message)
                        .map(|kind| PairReading { kind, causal: true })
                        .or_else(|| rank_at(channel, first_message, second_message, a, b))
                    {
                        found(channel, pair, a, b);
                    }
                }
            }
        }
    }
}

/// Causal pairs the Take writes across tracks. The first participant is the
/// addressed statement, whichever of the two an Edit wrote.
#[derive(Default)]
pub(crate) struct KeyHistory {
    notes: BTreeMap<(u8, u8), SwitchHistory>,
    cuts: BTreeMap<u8, SwitchHistory>,
    broadcasts: SwitchHistory,
    ports: BTreeMap<usize, BTreeMap<usize, u7>>,
    portamento: BTreeMap<u8, SwitchHistory>,
    sequential: bool,
}

type SwitchHistory = BTreeMap<u32, Vec<SwitchWrite>>;

#[derive(Clone, Copy)]
struct SwitchWrite {
    track: usize,
    order: usize,
    on: bool,
    port: Option<u7>,
}

impl KeyHistory {
    pub(crate) fn read(smf: &midly::Smf<'_>) -> Self {
        let mut keys = Self {
            sequential: smf.header.format == midly::Format::Sequential,
            ..Self::default()
        };
        for (track, events) in smf.tracks.iter().enumerate() {
            let positioned = events.iter().enumerate().scan(0, |tick, (order, event)| {
                *tick += event.delta.as_int();
                Some((order, *tick, event.kind))
            });
            keys.record_broadcasts(track, positioned.clone());
            for (order, tick, kind) in positioned {
                keys.record(track, tick, order, kind);
            }
        }
        keys
    }

    fn record_broadcasts<'a>(
        &mut self,
        track: usize,
        events: impl Iterator<Item = (usize, u32, TrackEventKind<'a>)> + Clone,
    ) {
        let mut resets = crate::uncompared::routed_gm_system_on(
            events.clone().map(|(_, tick, kind)| (tick, kind)),
        )
        .filter(|reset| reset.is_broadcast())
        .peekable();
        for (index, (order, tick, _)) in events.enumerate() {
            if resets.peek().is_none() {
                break;
            }
            if let Some(reset) = resets.next_if(|reset| reset.event == index) {
                self.broadcasts.entry(tick).or_default().push(SwitchWrite {
                    track,
                    order,
                    on: false,
                    port: reset.port,
                });
            }
        }
    }

    fn port_at(&self, (track, order): (usize, usize)) -> Option<u7> {
        self.ports
            .get(&track)?
            .range(..=order)
            .next_back()
            .map(|(_, port)| *port)
    }

    fn applies(&self, write: &SwitchWrite, track: usize, port: Option<u7>) -> bool {
        (!self.sequential || write.track == track)
            && crate::uncompared::ports_may_share(write.port, port)
    }

    fn record(&mut self, track: usize, tick: u32, order: usize, kind: TrackEventKind<'_>) {
        if let TrackEventKind::Meta(MetaMessage::MidiPort(port)) = kind {
            self.ports.entry(track).or_default().insert(order, port);
        }
        let TrackEventKind::Midi { channel, message } = kind else {
            return;
        };
        let channel = channel.as_int();
        let port = self.port_at((track, order));
        let (history, on) = match message {
            MidiMessage::NoteOn { key, vel } => (
                self.notes.entry((channel, key.as_int())).or_default(),
                vel.as_int() != 0,
            ),
            MidiMessage::NoteOff { key, .. } => (
                self.notes.entry((channel, key.as_int())).or_default(),
                false,
            ),
            MidiMessage::Controller { controller, value } if controller.as_int() == PORTAMENTO => (
                self.portamento.entry(channel).or_default(),
                value.as_int() >= 64,
            ),
            MidiMessage::Controller { controller, .. }
                if controller.as_int() == crate::controller::RESET_ALL_CONTROLLERS =>
            {
                (self.portamento.entry(channel).or_default(), false)
            }
            MidiMessage::Controller { controller, .. }
                if matches!(
                    Part::controller(controller.as_int()),
                    Some(Part::AllSoundOff | Part::AllNotesOff)
                ) =>
            {
                (self.cuts.entry(channel).or_default(), false)
            }
            _ => return,
        };
        history.entry(tick).or_default().push(SwitchWrite {
            track,
            order,
            on,
            port,
        });
    }

    /// Whether the history supplies an unheld key before the pair (#111, #133).
    fn unheld(
        &self,
        tick: u32,
        channel: u8,
        key: u8,
        first: (usize, usize),
        second: (usize, usize),
    ) -> bool {
        if self.sequential && first.0 != second.0 {
            return false;
        }
        let histories = [
            self.notes.get(&(channel, key)),
            self.cuts.get(&channel),
            Some(&self.broadcasts),
        ];
        let first_port = self.port_at(first);
        let second_port = self.port_at(second);
        if !crate::uncompared::ports_may_share(first_port, second_port) {
            return false;
        }
        let port = first_port.or(second_port);
        let mut prefix = BTreeMap::<usize, SwitchWrite>::new();
        let mut another_track_strikes = false;
        for write in histories
            .into_iter()
            .flatten()
            .filter_map(|events| events.get(&tick))
            .flatten()
        {
            if !self.applies(write, first.0, port) {
                continue;
            }
            let limit = [first, second]
                .into_iter()
                .filter(|(track, _)| *track == write.track)
                .map(|(_, order)| order)
                .min();
            match limit {
                Some(limit) if write.order < limit => {
                    let latest = prefix.entry(write.track).or_insert(*write);
                    if latest.order < write.order {
                        *latest = *write;
                    }
                }
                None if write.on => another_track_strikes = true,
                // The earlier events of this track can run up to this release
                // before either member of the pair. Its place is open (#133).
                None => return true,
                _ => {}
            }
        }
        if another_track_strikes {
            return false;
        }
        if !prefix.is_empty() {
            return prefix.values().all(|write| !write.on);
        }

        self.earlier_writes(histories, tick, first.0, port)
            .values()
            .all(|write| !write.on)
    }

    fn earlier_writes(
        &self,
        histories: [Option<&SwitchHistory>; 3],
        tick: u32,
        track: usize,
        port: Option<u7>,
    ) -> BTreeMap<usize, SwitchWrite> {
        let previous = histories
            .into_iter()
            .flatten()
            .filter_map(|events| {
                events
                    .range(..tick)
                    .rev()
                    .find(|(_, writes)| writes.iter().any(|write| self.applies(write, track, port)))
            })
            .map(|(&tick, _)| tick)
            .max();
        let mut last_by_track = BTreeMap::new();
        for write in histories
            .into_iter()
            .flatten()
            .filter_map(|events| events.get(&previous?))
            .flatten()
        {
            if !self.applies(write, track, port) {
                continue;
            }
            let latest = last_by_track.entry(write.track).or_insert(*write);
            if latest.order < write.order {
                *latest = *write;
            }
        }
        last_by_track
    }

    fn settled_before(
        &self,
        histories: [Option<&SwitchHistory>; 3],
        tick: u32,
        track: usize,
        order: usize,
    ) -> Option<bool> {
        let port = self.port_at((track, order));
        let at_tick = || {
            histories
                .into_iter()
                .flatten()
                .filter_map(|history| history.get(&tick))
                .flatten()
                .filter(|write| self.applies(write, track, port))
        };
        let on = if let Some(write) = at_tick()
            .filter(|write| write.track == track && write.order < order)
            .max_by_key(|write| write.order)
        {
            write.on
        } else {
            let mut preceding = self
                .earlier_writes(histories, tick, track, port)
                .into_values();
            let on = preceding.next().is_some_and(|write| write.on);
            if preceding.any(|write| write.on != on) {
                return None;
            }
            on
        };
        // Other tracks can reach any of their writes at this Tick before this
        // in-track position, or can still be waiting when it is reached.
        (self.sequential || at_tick().all(|write| write.track == track || write.on == on))
            .then_some(on)
    }

    fn portamento_changes_strike(
        &self,
        tick: u32,
        channel: u8,
        track: usize,
        order: usize,
        on: bool,
        key: u8,
    ) -> bool {
        // CC65 switches the glide on/off (MIDI 1.0 4.2.1, #134). Read the
        // written overlap and switch; CC84 belongs to its own consumed state.
        self.settled_before(
            [self.portamento.get(&channel), None, Some(&self.broadcasts)],
            tick,
            track,
            order,
        )
        .is_some_and(|before| before != on)
            && self
                .notes
                .range((channel, 0)..=(channel, 127))
                .any(|(&(_, other), writes)| {
                    other != key
                        && self.settled_before(
                            [
                                Some(writes),
                                self.cuts.get(&channel),
                                Some(&self.broadcasts),
                            ],
                            tick,
                            track,
                            order,
                        ) == Some(true)
                })
    }

    pub(crate) fn rank_pair_at(
        &self,
        tick: u32,
        (track, order, first): (usize, usize, TrackEventKind<'_>),
        (other_track, other_order, second): (usize, usize, TrackEventKind<'_>),
    ) -> Option<RankedPairKind> {
        let (
            TrackEventKind::Midi { channel, message },
            TrackEventKind::Midi {
                channel: other,
                message: second,
            },
        ) = (first, second)
        else {
            return None;
        };
        ranked_pair((channel.as_int(), &message), (other.as_int(), &second)).or_else(|| {
            (channel == other)
                .then(|| {
                    self.rank_at(
                        tick,
                        channel.as_int(),
                        (track, order, message),
                        (other_track, other_order, second),
                    )
                })
                .flatten()
        })
    }

    pub(crate) fn rank_at(
        &self,
        tick: u32,
        channel: u8,
        first: (usize, usize, MidiMessage),
        second: (usize, usize, MidiMessage),
    ) -> Option<RankedPairKind> {
        self.history_pair_at(tick, channel, first, second)
            .filter(|pair| pair.causal)
            .map(|pair| pair.kind)
    }

    // Compare written relations even when only one Take establishes that the
    // history made the pair causal (#133, #134).
    fn history_pair_at(
        &self,
        tick: u32,
        channel: u8,
        first: (usize, usize, MidiMessage),
        second: (usize, usize, MidiMessage),
    ) -> Option<PairReading> {
        if let Some(key) = release_strike_key(first.2, second.2) {
            return Some(PairReading {
                kind: RankedPairKind::ReleaseAndStrike,
                causal: self.unheld(tick, channel, key, (first.0, first.1), (second.0, second.1)),
            });
        }

        let ((track, order, switch), (strike_track, strike_order, strike)) = if is_strike(&first.2)
        {
            (second, first)
        } else {
            (first, second)
        };
        let (MidiMessage::Controller { controller, value }, MidiMessage::NoteOn { key, vel }) =
            (switch, strike)
        else {
            return None;
        };
        if controller.as_int() != PORTAMENTO
            || vel.as_int() == 0
            || (self.sequential && track != strike_track)
        {
            return None;
        }
        // One track has an order before both events. Across tracks the switch
        // has its own place, and the prefix reading checks possible writes
        // on the other tracks before settling either value.
        let before = if track == strike_track {
            order.min(strike_order)
        } else {
            order
        };
        Some(PairReading {
            kind: RankedPairKind::PortamentoAndStrike,
            causal: self.portamento_changes_strike(
                tick,
                channel,
                track,
                before,
                value.as_int() >= 64,
                key.as_int(),
            ),
        })
    }
}

pub(crate) fn release_strike_key(first: MidiMessage, second: MidiMessage) -> Option<u8> {
    let (strike, release) = if is_strike(&first) {
        (first, second)
    } else {
        (second, first)
    };
    let (
        MidiMessage::NoteOn { key, vel },
        MidiMessage::NoteOff { key: lifted, .. } | MidiMessage::NoteOn { key: lifted, .. },
    ) = (strike, release)
    else {
        return None;
    };
    (vel.as_int() != 0 && !is_strike(&release) && key == lifted).then_some(key.as_int())
}

pub(crate) fn cross_track_pairs<'a, T: Copy>(
    events: impl Iterator<Item = (usize, u32, TrackEventKind<'a>, T)>,
    relevant: impl Fn(T, T) -> bool,
    mut report: impl FnMut(u32, u8, RankedPairKind, (usize, MidiMessage, T), (usize, MidiMessage, T)),
) {
    let mut sites = BTreeMap::new();
    let mut keys = KeyHistory::default();
    let mut system_events = BTreeMap::<_, Vec<_>>::new();
    for (order, (track, tick, kind, fact)) in events.enumerate() {
        keys.record(track, tick, order, kind);
        if matches!(
            kind,
            TrackEventKind::SysEx(_)
                | TrackEventKind::Escape(_)
                | TrackEventKind::Meta(MetaMessage::MidiPort(_))
        ) {
            system_events
                .entry(track)
                .or_default()
                .push((order, tick, kind));
        }
        let TrackEventKind::Midi { channel, message } = kind else {
            continue;
        };
        if let Some(part) = Part::of(&message) {
            sites
                .entry(tick)
                .or_insert_with(BTreeMap::new)
                .entry((channel.as_int(), part))
                .or_insert_with(Vec::new)
                .push((message, (track, message, fact, order)));
        }
    }
    for (track, events) in system_events {
        keys.record_broadcasts(track, events.iter().copied());
    }
    for (tick, groups) in sites {
        pairs(
            &groups,
            |first, second| {
                // Deleting an earlier strike can change the claim even when
                // neither member of this pair was written (#133).
                first.0 != second.0
                    && (relevant(first.2, second.2)
                        || release_strike_key(first.1, second.1).is_some())
            },
            |channel, a, b, first, second| {
                // Admission and the generic cross-track site reader keep their
                // existing scope. Diff also reads the CC65 relation (#134).
                release_strike_key(a, b)?;
                keys.history_pair_at(
                    tick,
                    channel,
                    (first.0, first.3, a),
                    (second.0, second.3, b),
                )
                .filter(|pair| pair.causal)
            },
            |channel, pair, &first, &second| {
                let pair = pair.kind;
                let (first, second) = if pair == RankedPairKind::ReleaseAndStrike {
                    (second, first)
                } else {
                    (first, second)
                };
                report(
                    tick,
                    channel,
                    pair,
                    (first.0, first.1, first.2),
                    (second.0, second.1, second.2),
                )
            },
        );
    }
}

/// Whether the Controller prepares a subsequent Program or parameter operation.
pub(crate) fn prepares_controller(controller: u8) -> bool {
    matches!(
        Part::controller(controller),
        Some(Part::BankSelect(_) | Part::ParameterSelect(_))
    )
}

/// An event's occurrence at one track, Tick and address.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RankedEvent {
    pub(crate) channel: u8,
    pub(crate) message: MidiMessage,
    occurrence: usize,
}

/// A value change keeps the participant's address.
/// Strike occurrence is counted by pitch, as note identity is (ADR-0002).
pub(crate) fn participant_address(message: MidiMessage) -> MidiMessage {
    match message {
        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => MidiMessage::NoteOn {
            key,
            vel: u7::new(1),
        },
        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
            MidiMessage::NoteOff {
                key,
                vel: u7::new(0),
            }
        }
        MidiMessage::ProgramChange { .. } => MidiMessage::ProgramChange {
            program: u7::new(0),
        },
        MidiMessage::Controller { controller, .. } => MidiMessage::Controller {
            controller,
            value: u7::new(0),
        },
        MidiMessage::PitchBend { .. } => MidiMessage::PitchBend {
            bend: midly::PitchBend::from_int(0),
        },
        MidiMessage::ChannelAftertouch { .. } => MidiMessage::ChannelAftertouch { vel: u7::new(0) },
        MidiMessage::Aftertouch { key, .. } => MidiMessage::Aftertouch {
            key,
            vel: u7::new(0),
        },
    }
}

pub(crate) type Departure = (RankedPairKind, RankedEvent, RankedEvent);

pub(crate) struct ContextReadings {
    pub(crate) programs: ProgramHistory,
    pub(crate) parameters: ParameterAnalysis,
}

impl ContextReadings {
    pub(crate) fn read_pair(takes: [&midly::Smf<'_>; 2]) -> [Self; 2] {
        let [before, after] = ParameterAnalysis::read_pair(takes);
        [(takes[0], before), (takes[1], after)].map(|(smf, parameters)| Self {
            programs: ProgramHistory::read(smf, true),
            parameters,
        })
    }

    fn meaning(&self, reader: ContextualReader) -> Option<ReaderMeaning> {
        let ContextualReader {
            pair,
            track,
            tick,
            channel,
            index,
            ..
        } = reader;
        match pair {
            RankedPairKind::BankSelectBeforeProgram => self
                .programs
                .at_program(track, index)
                .map(ReaderMeaning::Program),
            RankedPairKind::ProgramBeforeStrike => self
                .programs
                .read_strike(track, index, channel, tick)
                .flatten()
                .map(ReaderMeaning::Program),
            RankedPairKind::ParameterSelectBeforeData | RankedPairKind::ControllerResetAndData => {
                self.parameters
                    .effect(track, index)
                    .map(ReaderMeaning::Parameter)
            }
            _ => None,
        }
    }
}

#[derive(PartialEq, Eq)]
enum ReaderMeaning {
    Program(ProgramSelection),
    Parameter(ParameterEffect),
}

#[derive(Clone, Copy)]
pub(crate) struct ContextualReader {
    pair: RankedPairKind,
    track: usize,
    tick: u32,
    channel: u8,
    index: usize,
    messages: [MidiMessage; 2],
}

impl ContextualReader {
    pub(crate) fn at(
        pair: RankedPairKind,
        (track, tick): (usize, u32),
        [first, second]: [TrackEventKind<'_>; 2],
        index: usize,
    ) -> Option<Self> {
        if !pair.has_contextual_reader() {
            return None;
        }
        let [TrackEventKind::Midi {
            channel,
            message: first,
        }, TrackEventKind::Midi {
            channel: other,
            message: second,
        }] = [first, second]
        else {
            return None;
        };
        (channel == other).then_some(Self {
            pair,
            track,
            tick,
            channel: channel.as_int(),
            index,
            messages: [first, second],
        })
    }
}

impl RankedPairKind {
    pub(crate) fn has_contextual_reader(self) -> bool {
        matches!(
            self,
            Self::BankSelectBeforeProgram
                | Self::ProgramBeforeStrike
                | Self::ParameterSelectBeforeData
                | Self::ControllerResetAndData
        )
    }
}

/// The same participants can swap places when the reader has the same proven
/// effect in both written contexts (#142).
pub(crate) fn equivalent_contextual_read<'a>(
    readers: [Option<ContextualReader>; 2],
    readings: impl FnOnce() -> [&'a ContextReadings; 2],
) -> bool {
    let [Some(before), Some(after)] = readers else {
        return false;
    };
    if before.messages != after.messages
        || before.pair != after.pair
        || before.channel != after.channel
    {
        return false;
    }
    let [mine, theirs] = readings();
    mine.meaning(before)
        .is_some_and(|reading| theirs.meaning(after) == Some(reading))
}

/// Counter-rule relations. Pairs with no placement convention use the written
/// direction for checking replay, without making that direction a convention.
pub(crate) fn departures(
    events: &[TrackEventKind<'_>],
) -> (HashMap<RankedEvent, usize>, HashSet<Departure>) {
    let mut occurrences = HashMap::new();
    let mut groups = BTreeMap::new();
    let mut departures = HashSet::new();
    let mut ranked = HashMap::new();
    for (at, event) in events.iter().enumerate() {
        let TrackEventKind::Midi { channel, message } = *event else {
            continue;
        };
        let Some(part) = Part::of(&message) else {
            continue;
        };
        let channel = channel.as_int();
        let address = participant_address(message);
        let occurrence = occurrences.entry((channel, address)).or_insert(0);
        let current = RankedEvent {
            channel,
            message: address,
            occurrence: *occurrence,
        };
        *occurrence += 1;
        ranked.insert(current, at);
        groups
            .entry((channel, part))
            .or_insert_with(Vec::new)
            .push((message, (at, current)));
    }
    pairs(
        &groups,
        |_, _| true,
        |_, _, _, _, _| None,
        |_, pair, &(at, event), &(other_at, other)| {
            let pair = pair.kind;
            if (at < other_at) != pair.placement_order().unwrap_or(true) {
                departures.insert((pair, event, other));
            }
        },
    );
    (ranked, departures)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct HistoryOrderChange {
    pub(crate) track: usize,
    pub(crate) tick: u32,
    pub(crate) channel: u8,
    pub(crate) pair: RankedPairKind,
    pub(crate) after_state_first: bool,
}

/// Where replay flips a written pair that depends on earlier key history,
/// including release and strike on a held key (#134).
pub(crate) fn history_order_changes(
    before: &midly::Smf<'_>,
    after: &midly::Smf<'_>,
) -> BTreeSet<HistoryOrderChange> {
    if before.tracks == after.tracks {
        return BTreeSet::new();
    }
    let mine = claims(before, &[], true);
    let theirs = claims(after, &[], true);
    let mut changes = BTreeSet::new();
    for (site, claim) in mine {
        let Some(other) = theirs.get(&site) else {
            continue;
        };
        let (tick, channel, kind) = site;
        for (pair, relation) in claim.relations {
            let (Participant::Statement(statement), Participant::Statement(_)) = pair else {
                continue;
            };
            let Some(new) = other.relations.get(&pair) else {
                continue;
            };
            if relation.first != new.first
                && (kind == RankedPairKind::ReleaseAndStrike || relation.causal || new.causal)
            {
                changes.insert(HistoryOrderChange {
                    track: statement.track,
                    tick,
                    channel,
                    pair: kind,
                    after_state_first: new.first,
                });
            }
        }
    }
    changes
}

/// Every ordering claim one Take makes, keyed by the site it makes it at.
type Claims = BTreeMap<(u32, u8, RankedPairKind), Claim>;

struct Claim {
    unranked: bool,
    follows_convention: bool,
    relations: BTreeMap<(Participant, Participant), Relation>,
}

#[derive(Clone, Copy)]
struct Relation {
    first: bool,
    causal: bool,
    reader: Option<ContextualReader>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Participant {
    Statement(Statement),
    Note(usize),
}

fn claims(smf: &midly::Smf<'_>, notes: &[Note], history_only: bool) -> Claims {
    let keys = KeyHistory::read(smf);
    let note_events: BTreeMap<_, _> = notes
        .iter()
        .enumerate()
        .flat_map(|(index, note)| {
            [
                ((note.track, note.on_event), index),
                ((note.track, note.off_event), index),
            ]
        })
        .collect();
    let mut occurrences = BTreeMap::new();
    let mut sites = BTreeMap::new();
    for (track, events) in smf.tracks.iter().enumerate() {
        let mut tick = 0u32;
        for (at, event) in events.iter().enumerate() {
            tick += event.delta.as_int();
            let TrackEventKind::Midi { channel, message } = event.kind else {
                continue;
            };
            let Some(part) = Part::of(&message) else {
                continue;
            };
            if history_only
                && !matches!(
                    part,
                    Part::Strike | Part::Release | Part::Controller(PORTAMENTO)
                )
            {
                continue;
            }
            let channel = channel.as_int();
            let participant = match message {
                MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. } => {
                    let (kind, key, value) = match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() != 0 => {
                            (RankedStatementKind::Strike, key, i16::from(vel.as_int()))
                        }
                        MidiMessage::NoteOff { key, vel } | MidiMessage::NoteOn { key, vel } => {
                            (RankedStatementKind::Release, key, i16::from(vel.as_int()))
                        }
                        _ => unreachable!("a strike or release has a key"),
                    };
                    let kind = Some(kind);
                    let key = Some(key.as_int());
                    let occurrence = occurrences
                        .entry((tick, channel, track, None, kind, key, value))
                        .or_insert(0);
                    let statement = Statement {
                        track,
                        controller: None,
                        kind,
                        key,
                        value,
                        occurrence: *occurrence,
                    };
                    *occurrence += 1;
                    let participant = note_events
                        .get(&(track, at))
                        .map_or(Participant::Statement(statement), |&note| {
                            Participant::Note(note)
                        });
                    (participant, Some(statement))
                }
                _ => {
                    let (controller, kind, key, value) = match message {
                        MidiMessage::ProgramChange { program } => {
                            (None, None, None, i16::from(program.as_int()))
                        }
                        MidiMessage::Controller { controller, value } => (
                            Some(controller.as_int()),
                            None,
                            None,
                            i16::from(value.as_int()),
                        ),
                        MidiMessage::PitchBend { bend } => {
                            (None, Some(RankedStatementKind::Bend), None, bend.as_int())
                        }
                        MidiMessage::ChannelAftertouch { vel } => (
                            None,
                            Some(RankedStatementKind::ChannelPressure),
                            None,
                            i16::from(vel.as_int()),
                        ),
                        MidiMessage::Aftertouch { key, vel } => (
                            None,
                            Some(RankedStatementKind::PolyphonicPressure),
                            Some(key.as_int()),
                            i16::from(vel.as_int()),
                        ),
                        _ => unreachable!("notes were already handled"),
                    };
                    let occurrence = occurrences
                        .entry((tick, channel, track, controller, kind, key, value))
                        .or_insert(0);
                    let statement = Statement {
                        track,
                        controller,
                        kind,
                        key,
                        value,
                        occurrence: *occurrence,
                    };
                    *occurrence += 1;
                    (Participant::Statement(statement), None)
                }
            };
            sites
                .entry(tick)
                .or_insert_with(BTreeMap::new)
                .entry((channel, part))
                .or_insert_with(Vec::new)
                .push((message, (track, at, participant)));
        }
    }
    let mut claims = BTreeMap::new();
    for (tick, groups) in sites {
        pairs(
            &groups,
            |_, _| true,
            |channel, a, b, &(track, at, _), &(other_track, other_at, _)| {
                keys.history_pair_at(tick, channel, (track, at, a), (other_track, other_at, b))
            },
            |channel,
             pair,
             &(track, at, (state, first_note)),
             &(other_track, other_at, (note, second_note))| {
                let PairReading { kind: pair, causal } = pair;
                let (at, state, other_at, note) = if pair == RankedPairKind::ReleaseAndStrike {
                    (
                        other_at,
                        Participant::Statement(second_note.expect("a release")),
                        at,
                        Participant::Statement(first_note.expect("a strike")),
                    )
                } else {
                    (at, state, other_at, note)
                };
                if track != other_track && !causal {
                    return;
                }
                let claim = claims
                    .entry((tick, channel, pair))
                    .or_insert_with(|| Claim {
                        unranked: false,
                        follows_convention: pair.has_placement_convention(),
                        relations: BTreeMap::new(),
                    });
                if track != other_track {
                    claim.unranked = true;
                    return;
                }
                let first = at < other_at;
                claim.follows_convention &= pair.placement_order() == Some(first);
                let written = &smf.tracks[track];
                let reader = ContextualReader::at(
                    pair,
                    (track, tick),
                    [written[at].kind, written[other_at].kind],
                    other_at,
                );
                claim.relations.insert(
                    (state, note),
                    Relation {
                        first,
                        causal,
                        reader,
                    },
                );
            },
        );
    }
    if !history_only && smf.header.format == midly::Format::Parallel && smf.tracks.len() > 1 {
        let tuning = TuningHistory::read(smf);
        if tuning.has_non_realtime_writes() {
            for (track, events) in smf.tracks.iter().enumerate() {
                let mut tick = 0;
                for (index, event) in events.iter().enumerate() {
                    tick += event.delta.as_int();
                    if let TrackEventKind::Midi { channel, message } = event.kind {
                        let channel = channel.as_int();
                        if is_strike(&message)
                            && tuning
                                .meetings_at((tick, track, index), channel, message)
                                .next()
                                .is_some()
                        {
                            claims
                                .entry((tick, channel, RankedPairKind::TuningAndStrike))
                                .or_insert_with(|| Claim {
                                    unranked: true,
                                    follows_convention: false,
                                    relations: BTreeMap::new(),
                                });
                        }
                    }
                }
            }
        }
    }
    claims
}

#[derive(Default)]
pub(crate) struct RankDifferences {
    pub(crate) disagreements: Vec<RankDisagreement>,
    pub(crate) unranked: Vec<UnrankedSite>,
    // Track, Tick, channel and pitch at each reversed written pair (#134).
    pub(crate) held_key_orders: BTreeSet<(usize, u32, u8, u8)>,
}

/// Where the two Takes place a ranked pair in different orders, and where
/// neither order could be read.
///
/// Compare corresponding written relations; disclose Unranked over the union
/// of both Takes' sites. See #33 and #116.
pub(crate) fn rank_differences(
    before: &Take,
    after: &Take,
    before_notes: &[Note],
    after_notes: &[Note],
    matched_to: &[Option<usize>],
    readings: [&ContextReadings; 2],
) -> Result<RankDifferences> {
    let before_claims = claims(&before.smf()?, before_notes, false);
    let after_claims = claims(&after.smf()?, after_notes, false);
    let matched = |participant| match participant {
        Participant::Note(index) => matched_to[index].map(Participant::Note),
        Participant::Statement(_) => Some(participant),
    };
    let describe = |statement: Statement, show_controller: bool| -> Result<RankedStatement> {
        let before_names = before.names_of(statement.track)?;
        let after_names = after.names_of(statement.track)?;
        Ok(RankedStatement {
            track: statement.track,
            before_track_names: before_names,
            after_track_names: after_names,
            value: statement.value,
            controller: if show_controller {
                statement.controller
            } else {
                None
            },
            kind: statement.kind,
            key: statement.key,
            occurrence: statement.occurrence,
        })
    };
    let mut result = RankDifferences::default();
    let all_sites: BTreeSet<_> = before_claims
        .keys()
        .chain(after_claims.keys())
        .copied()
        .collect();
    for site in all_sites {
        let mine = before_claims.get(&site);
        let theirs = after_claims.get(&site);
        let (tick, channel, pair) = site;
        let in_before = mine.is_some_and(|claim| claim.unranked);
        let in_after = theirs.is_some_and(|claim| claim.unranked);
        if in_before || in_after {
            result.unranked.push(UnrankedSite {
                tick,
                channel,
                pair,
                in_before,
                in_after,
            });
        }
        let (Some(mine), Some(theirs)) = (mine, theirs) else {
            continue;
        };
        let mut relations = Vec::new();
        for (&(first, second), &before) in &mine.relations {
            let Some((after_first, after_second)) = matched(first).zip(matched(second)) else {
                continue;
            };
            let Some(&after) = theirs.relations.get(&(after_first, after_second)) else {
                continue;
            };
            if before.first == after.first {
                continue;
            }
            if equivalent_contextual_read([before.reader, after.reader], || readings) {
                continue;
            }
            if !before.causal && !after.causal {
                if let (RankedPairKind::ReleaseAndStrike, Participant::Statement(release)) =
                    (pair, first)
                {
                    result.held_key_orders.insert((
                        release.track,
                        tick,
                        channel,
                        release.key.expect("a release has a key"),
                    ));
                }
                continue;
            }
            relations.push(match (first, second, after_second) {
                (
                    Participant::Statement(statement),
                    Participant::Note(note),
                    Participant::Note(after_note),
                ) => RankRelationChange::StatementNote {
                    statement: describe(
                        statement,
                        statement
                            .controller
                            .is_some_and(|cc| cc >= 124 || cc == PORTAMENTO),
                    )?,
                    before_note: before_notes[note].id.clone(),
                    after_note: after_notes[after_note].id.clone(),
                    before_state_first: before.first,
                    after_state_first: after.first,
                },
                (Participant::Statement(statement), Participant::Statement(other_statement), _) => {
                    RankRelationChange::Statements {
                        statement: describe(statement, true)?,
                        other_statement: describe(other_statement, true)?,
                        before_statement_first: before.first,
                        after_statement_first: after.first,
                    }
                }
                _ => unreachable!("Rank relations start with a statement"),
            });
        }
        if !relations.is_empty() {
            result.disagreements.push(RankDisagreement {
                tick,
                channel,
                pair,
                before_is_correct: mine.follows_convention,
                after_is_correct: theirs.follows_convention,
                relations,
            });
        }
    }
    Ok(result)
}
