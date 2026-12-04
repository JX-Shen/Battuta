//! Musical position: Bars, and the span of Ticks one covers.
//!
//! Ticks are the truth; a Bar is a derived view of them. Deriving it needs a
//! time signature, and nothing here invents one — see #3. Cutting the
//! passage a span selects out of a Take is `crate::passage`.

use crate::error::{Error, Result};
use crate::note::Note;
use crate::take::{length_ticks, Take};
use midly::{MetaMessage, Smf, TrackEventKind};
use std::str::FromStr;

const BAR_GRID_BB: u8 = 8;
// With one Tick per Bar, the last Tick can open Bar 4294967296 (#136).
const MAX_BAR: u64 = u32::MAX as u64 + 1;

/// A Time Signature whose count of notated thirty-seconds differs from the Bar grid (#140).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive] // #146
pub struct StatedBb {
    pub track: usize,
    pub tick: u32,
    pub bb: u8,
}

/// The Bar grid's count of notated thirty-seconds per MIDI quarter and the
/// Time Signatures that state a different one (#140).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct BarGridAssumption {
    pub assumed_bb: u8,
    pub statements: Vec<StatedBb>,
}

/// A range of Bars: 1-indexed, and inclusive at both ends, so `5:8` is Bars
/// five through eight — the four Bars a musician would point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarRange {
    first: u64,
    last: u64,
}

/// The Ticks a Bar range covers, as a half-open span: `[start, end)`.
///
/// Half-open because it makes "the note belongs to the Bar it starts in" a
/// single comparison, and because a Bar's end Tick is the next Bar's first —
/// naming it as belonging to both is how off-by-one Bars happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickSpan {
    pub start: u32,
    pub end: u32,
}

/// The selection's exclusive limit can fall beyond every representable Tick (#136).
#[derive(Clone, Copy)]
pub(crate) struct BarSpan {
    pub(crate) start: u32,
    pub(crate) end: u64,
}

impl BarSpan {
    pub(crate) fn contains(self, tick: u32) -> bool {
        self.start <= tick && u64::from(tick) < self.end
    }

    /// A missing upper bound includes every representable Tick after the start.
    pub(crate) fn end_tick(self) -> Option<u32> {
        self.end.try_into().ok()
    }
}

/// Notes started earlier whose voices may reach a passage's opening (#137).
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive] // #146
pub struct HeldVoices {
    /// How many still sound in every ordering of the Take's tracks.
    pub sounding: usize,
    /// Notes which sound in some orderings and have stopped in others.
    pub indeterminate: Vec<crate::NoteId>,
}

/// `FIRST:LAST`, and nothing else. The rules a range must satisfy live here
/// rather than in the command that accepts it: `mid play --bars` reads the same
/// syntax, and a second parser would be a second set of rules to keep in step.
impl FromStr for BarRange {
    type Err = Error;

    fn from_str(text: &str) -> Result<BarRange> {
        let malformed = || Error::BarRangeMalformed(text.to_string());
        let (first, last) = text.split_once(':').ok_or_else(malformed)?;
        let first: u64 = first.trim().parse().map_err(|_| malformed())?;
        let last: u64 = last.trim().parse().map_err(|_| malformed())?;

        if first > MAX_BAR || last > MAX_BAR {
            return Err(malformed());
        }
        if first == 0 || last == 0 {
            return Err(Error::BarZero);
        }
        if first > last {
            return Err(match (first.try_into(), last.try_into()) {
                (Ok(first), Ok(last)) => Error::BarRangeInverted { first, last },
                _ => malformed(),
            });
        }
        Ok(BarRange { first, last })
    }
}

/// Written the way it is typed: `5:8`. `mid play --json` records the passage it
/// auditioned in the form the flag accepts, so nothing has to be reassembled to
/// ask for it again.
impl std::fmt::Display for BarRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.first, self.last)
    }
}

impl serde::Serialize for BarRange {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Cover the written length and every strike, including a strike at the end (#136).
pub(crate) fn bar_count(smf: &Smf<'_>, written_end: u32, bar_ticks: u32) -> u64 {
    let strike_at_final_bar_line = written_end % bar_ticks == 0
        && smf.tracks.iter().any(|events| {
            let mut tick = 0;
            events.iter().any(|event| {
                tick += event.delta.as_int();
                tick == written_end
                    && matches!(event.kind, TrackEventKind::Midi { message, .. }
                        if crate::rank::is_strike(&message))
            })
        });
    u64::from(written_end.div_ceil(bar_ticks)) + u64::from(strike_at_final_bar_line)
}

impl Take {
    /// Report the grid assumption when any Time Signature states another count.
    pub fn bar_grid_assumption(&self) -> Result<Option<BarGridAssumption>> {
        let smf = self.smf()?;
        let mut statements = Vec::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let mut tick = 0;
            for event in events {
                tick += event.delta.as_int();
                if let TrackEventKind::Meta(MetaMessage::TimeSignature(_, _, _, bb)) = event.kind {
                    if bb != BAR_GRID_BB {
                        statements.push(StatedBb { track, tick, bb });
                    }
                }
            }
        }
        statements.sort_by_key(|statement| statement.tick);
        Ok((!statements.is_empty()).then_some(BarGridAssumption {
            assumed_bb: BAR_GRID_BB,
            statements,
        }))
    }

    /// The notes of the Take, restricted to a Bar range when one is given.
    ///
    /// A note belongs to the Bar it *starts* in. One that sustains across a Bar
    /// line is still sounding in the next Bar but was played in this one, and an
    /// Edit naming it is an Edit to this passage.
    pub fn notes_in(&self, bars: Option<BarRange>) -> Result<Vec<Note>> {
        let Some(bars) = bars else {
            return self.notes_in_fragment();
        };
        let span = self.bar_span(bars)?;
        Ok(self
            .notes_in_fragment()?
            .into_iter()
            .filter(|note| span.contains(note.start))
            .collect())
    }

    /// How many notes started before a Bar range are still sounding at its
    /// first Tick for every ordering the Take permits (#67, #137).
    ///
    /// Nought for the whole Take: nothing starts before Tick 0.
    pub fn notes_held_into(&self, bars: Option<BarRange>) -> Result<usize> {
        Ok(self.held_voices(bars)?.sounding)
    }

    /// Read the sounding and indeterminate voices after the opening Tick's events.
    pub fn held_voices(&self, bars: Option<BarRange>) -> Result<HeldVoices> {
        let Some(bars) = bars else {
            return Ok(HeldVoices::default());
        };
        let span = self.bar_span(bars)?;
        let notes = self.notes_in_fragment()?;
        if span.start == 0 {
            return Ok(HeldVoices::default());
        }
        Ok(crate::passage::pedal_tail::sounding_at(
            &self.smf()?.tracks,
            &notes,
            span.start,
        ))
    }

    /// The Ticks a Bar range covers in this Take.
    ///
    /// This representation saturates an exclusive limit beyond `u32::MAX`.
    /// Selection methods can still read events inside that last Bar (#136).
    pub fn tick_span(&self, bars: BarRange) -> Result<TickSpan> {
        let span = self.bar_span(bars)?;
        Ok(TickSpan {
            start: span.start,
            end: span.end_tick().unwrap_or(u32::MAX),
        })
    }

    pub(crate) fn bar_span(&self, bars: BarRange) -> Result<BarSpan> {
        self.bar_span_and_length(bars).map(|(span, _)| span)
    }

    pub(crate) fn bar_span_and_length(&self, bars: BarRange) -> Result<(BarSpan, u32)> {
        let bar_ticks = self.bar_ticks(self.ppq()?)?;
        let smf = self.smf()?;
        let length = length_ticks(&smf);
        let count = bar_count(&smf, length, bar_ticks);
        if bars.last > count {
            let path = self.described_path();
            return Err(match (bars.last.try_into(), count.try_into()) {
                (Ok(last), Ok(bars)) => Error::BarRangeBeyondTake { path, last, bars },
                _ => Error::BarRangeBeyondTakeWide {
                    path,
                    last: bars.last,
                    bars: count,
                },
            });
        }
        // Admission ensures the first selected Bar begins inside the Take.
        let bar_ticks = u64::from(bar_ticks);
        let start = ((bars.first - 1) * bar_ticks)
            .try_into()
            .expect("an admitted Bar starts at a representable Tick");
        Ok((
            BarSpan {
                start,
                end: bars.last * bar_ticks,
            },
            length,
        ))
    }

    /// The length of one Bar, in Ticks. Never zero.
    ///
    /// Takes the PPQ rather than reading it, because `info` is one of its
    /// callers: `Info` carries the Bar count, so a `bar_ticks` that asked `info`
    /// for the PPQ would ask itself.
    pub(crate) fn bar_ticks(&self, ppq: u16) -> Result<u32> {
        self.bar_grid(ppq).map(|(bar_ticks, _)| bar_ticks)
    }

    /// Ticks per Bar and Beats per Bar, including Bars with fractional Beat lines.
    pub(crate) fn bar_grid(&self, ppq: u16) -> Result<(u32, u32)> {
        self.require_shared_timeline()?;
        if ppq == 0 {
            return Err(Error::ZeroPpq {
                path: self.described_path(),
            });
        }
        let stated = self.stated_time_signature()?;
        // PPQ is Ticks per quarter note, so a Bar is `numerator` notes of value
        // `denominator`: 3/4 at 480 PPQ is 1440 Ticks, and so is 6/8.
        if stated.numerator == 0 {
            return Err(Error::TimeSignatureWithNoBeats {
                path: self.described_path(),
                denominator: stated.denominator,
            });
        }
        let quarters_per_whole = 32 / u32::from(BAR_GRID_BB);
        let quarters_worth = u32::from(stated.numerator) * u32::from(ppq) * quarters_per_whole;
        let denominator = u32::from(stated.denominator);
        if quarters_worth % denominator != 0 {
            return Err(Error::BarNotWholeTicks {
                path: self.described_path(),
                numerator: stated.numerator,
                denominator: stated.denominator,
                ppq,
            });
        }
        Ok((quarters_worth / denominator, u32::from(stated.numerator)))
    }
}

/// Where a Tick falls in the Bars of a Take: which Bar, which Beat of that Bar,
/// and how far past that Beat it lands.
///
/// A derived view, like every other reading of a Tick. Nothing here is written
/// in the file — the Take says 5760, and this says that 5760 is the first Beat
/// of Bar 5 in a Take whose Bars are 1440 Ticks long.
///
/// It carries no wording. Whether that reads as `bar 5 beat 1` is the
/// consumer's, on the same cut as ADR-0005: the placement is a fact about the
/// Take, the sentence about it is `mid`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// 1-indexed, the same counting as `--bars`.
    pub bar: u64,

    /// 1-indexed within the Bar. A Bar has as many Beats as the time
    /// signature's numerator says notes: three in 3/4, six in 6/8. That is the
    /// signature read literally, and reading it any other way — 6/8 felt in two
    /// — is an interpretation of the music, which a derived view of a Tick has
    /// no standing to make.
    pub beat: u32,

    /// Ticks past that Beat, so 0 when the Tick lands on it. Never rounded to
    /// the nearest Beat: two notes a sixteenth apart are in two places, and
    /// saying otherwise would report the Take as having said something it did
    /// not.
    pub ticks_into_beat: u32,
}

/// The lines a Take's Ticks are read against: one Bar's worth of them, and one
/// Beat's.
///
/// Derived once and then asked repeatedly, because placing every note of a
/// passage is the ordinary case and re-reading the Take's time signature per
/// note would be the same answer computed each time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarLines(BarPositions);

impl BarLines {
    /// Where a Tick falls. Total: every Tick a Take can hold is inside some Bar,
    /// including one past the end of the Take.
    pub fn position_of(&self, tick: u32) -> Position {
        // `Take::bar_lines` only constructs this grid for whole-Tick Beats.
        let (position, _) = self.0.position_and_fraction(tick);
        position
    }
}

impl Take {
    /// The Bar and Beat lines this Take is measured by, or `None` when it states
    /// nothing to derive them from.
    ///
    /// `None` rather than an error, because a caller asking this is asking
    /// whether a musical position is available at all — and the answer for a
    /// Take that states no time signature, or states one only part way in, is
    /// that it is not. Every reason is #3's, and `inspect --bars` is where
    /// each one is reported with its remedy; a listing that refused the Take
    /// would refuse exactly the Take a human most needs to look at.
    ///
    /// The last reason is not #3's: a Bar has one Beat per numerator, and
    /// a Take whose Bar is not a whole number of Beats has none to be placed on.
    /// It takes a PPQ small enough that a Bar is fewer Ticks than it has Beats.
    pub fn bar_lines(&self) -> Option<BarLines> {
        let positions = self.bar_positions()?;
        (positions.bar_ticks % positions.beats == 0).then_some(BarLines(positions))
    }
}

/// A Take's Bar and Beat lines, including Bars whose Beats fall between Ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarPositions {
    bar_ticks: u32,
    beats: u32,
}

impl BarPositions {
    /// Place a Tick when its offset from the preceding Beat is a whole number
    /// of Ticks. A fractional offset leaves the Tick as the exact reading.
    pub fn position_of(&self, tick: u32) -> Option<Position> {
        let (position, fraction) = self.position_and_fraction(tick);
        (fraction == 0).then_some(position)
    }

    // The Position's offset in whole Ticks and its remainder in 1 / beats Ticks.
    fn position_and_fraction(&self, tick: u32) -> (Position, u64) {
        let bar_ticks = u64::from(self.bar_ticks);
        let beats = u64::from(self.beats);
        let tick = u64::from(tick);
        let scaled = (tick % bar_ticks) * beats;
        let offset = scaled % bar_ticks;
        (
            Position {
                bar: tick / bar_ticks + 1,
                beat: (scaled / bar_ticks + 1) as u32,
                ticks_into_beat: (offset / beats) as u32,
            },
            offset % beats,
        )
    }
}

impl Take {
    /// The Bar and Beat lines used for exact Positions, when Bars are selectable.
    pub fn bar_positions(&self) -> Option<BarPositions> {
        let (bar_ticks, beats) = self.bar_grid(self.ppq().ok()?).ok()?;
        Some(BarPositions { bar_ticks, beats })
    }
}
