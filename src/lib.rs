//! `battuta` — the core of Battuta.
//!
//! A Take is one `.mid` file. This crate reads one, names every note in it,
//! applies mechanical Edits to produce a new Take, says what differs between
//! two, and hands one to a Rig to be heard or rendered. It holds no musical intent: naming
//! what a change *means* is the agent's job, and this crate's job is to never
//! encode it.
//!
//! The `mid` binary is one consumer of this library, not the program itself.

pub mod bars;
pub mod bend;
pub mod channel_event;
pub mod combine;
pub mod controller;
pub mod derive;
pub mod diff;
pub mod edit;
pub mod elapsed;
mod error;
pub mod note;
pub mod parameter;
pub mod passage;
pub mod program;
pub mod rank;
pub mod reading;
pub mod render;
pub mod rig;
pub mod take;
mod temporary;
mod track;
pub mod uncompared;
pub mod unranked;

pub use bars::{BarLines, BarPositions, BarRange, HeldVoices, Position, TickSpan};
pub use bend::{Bend, BendExtremes, Bends, StatedBend};
pub use channel_event::{ChannelEvent, ChannelEventKind, ChannelPressureAt, TrackChannelEvents};
pub use combine::{
    combine, Combined, Conflict, Demand, DisclosedSite, Field, FieldChange, NoEffect,
    OrderContradiction, TrackEnd,
};
pub use controller::{
    spec_name, Controller, ControllerExtreme, Controllers, ResetAt, ResetSource, StatedController,
    FIRST_CHANNEL_MODE,
};
pub use diff::{
    BendDifference, BendSide, Change, ControllerCandidateDifference, ControllerDifference,
    ControllerSide, Diff, NoteChange, ProgramDifference, ProgramStrikeDifference,
    ProgramStrikeReading, TempoCandidateDifference, TempoDifference, TempoSide, UnrankedAcross,
    UnrankedBend, UnrankedController, UnrankedProgram, UnrankedProgramBank, UnrankedProgramStrike,
    UnrankedStateSite,
};
pub use edit::{apply, apply_allowing, Edit, EditSet, Site};
pub use elapsed::{ElapsedTimes, NoElapsedTime};
pub use error::{Error, Result, SysExOrderAgainst};
pub use note::{pitch_name, Note, NoteId, PitchName};
pub use parameter::{
    Parameter, ParameterAt, ParameterDifference, ParameterKind, ParameterReading, ParameterTarget,
    ParameterValue,
};
pub use program::{
    gm_name, Bank, BankByte, BankValue, Program, ProgramSelection, Programs, StatedProgram,
    GM_PERCUSSION_CHANNEL,
};
pub use rank::{RankDisagreement, RankedPairKind, UnrankedSite};
pub use reading::{Candidate, Reading, UnrankedComparison, UnrankedSpan};
pub use render::{Attribution, Rendering};
pub use rig::{Audition, Rig};
pub use take::{Info, NoBars, StatedTempo, Take, Tempo, TimeSignature, TrackNameBytes};
pub use temporary::clean_up_on_signals;
pub use track::PrematureTrackEnd;
pub use uncompared::{Counted, NotCompared, NotComparedLocation, ReleaseMessage, Uncompared};
pub use unranked::{Against, State, Unranked};
