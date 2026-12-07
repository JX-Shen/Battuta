use crate::error::{Error, Result};
use crate::note::{Note, NoteId};
use crate::reading::{Candidate, Reading, Timeline, UnrankedSpan};
use midly::{EventIter, Format, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One `.mid` file — a version of the Piece that can be heard.
///
/// A Take holds its file's bytes and derives everything else — the header, the
/// notes, the length — from them on demand, which keeps the file the single
/// source of truth and lets a Take nothing edited go back out as it arrived.
///
/// Holding the bytes is not the same as *being* them. Two encodings of the same
/// events are the same Take: what a Take is, is its event stream, and how a
/// status byte or a varint got packed belongs to whichever program wrote the
/// file. That is ADR-0003, and it is the reading `apply`'s round-trip guarantee
/// is stated in.
///
/// Every Tick in a Take fits a `u32`. Both constructors refuse one whose delta
/// times accumulate past that, which is what lets the rest of the crate add a
/// delta to a Tick and know the sum is a Tick — see `within_tick_range`.
#[derive(Debug, Clone)]
pub struct Take {
    path: Option<PathBuf>,
    bytes: Vec<u8>,
    truncated: Option<Truncated>,
}

/// What is missing from the file that holds a Take (#97).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Truncated {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_tracks: Option<MissingTracks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated_track: Option<TruncatedTrack>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreleased_strikes: Vec<UnreleasedStrike>,
}

/// The missing track numbers, zero-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MissingTracks {
    pub first: usize,
    pub last: usize,
}

/// The track chunk cut short and the first unavailable byte of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TruncatedTrack {
    pub track: usize,
    /// Zero-based offset from the start of the file.
    pub byte: usize,
    /// Zero-based byte offset immediately after the declared chunk.
    pub declared_end: u64,
}

/// A strike read from a cut track that has no release in the bytes available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct UnreleasedStrike {
    pub track: usize,
    pub channel: u8,
    pub pitch: u8,
    pub tick: u32,
}

/// One independent sequence in a Format 2 Take (#99, #138).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct IndependentSequence {
    /// The track number, zero-based.
    pub sequence: usize,
    /// The local absolute Tick of a complete track's final End-of-Track event.
    pub end_tick: Option<u32>,
}

/// What a Take is, before anything in it is looked at.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct Info {
    /// SMF format: 0 single track, 1 parallel tracks, 2 sequential tracks.
    pub format: u8,
    /// Whether each track is an independent sequence (#99).
    #[serde(skip)]
    pub independent_sequences: bool,
    pub tracks: usize,
    /// Ticks per quarter note.
    pub ppq: u16,
    /// The reading at the earliest stated Tempo Tick, or Unstated — #42.
    /// Absent for format 2, whose sequences have no shared Tempo (#99).
    pub tempo: Option<Reading<Tempo>>,
    /// The Tick `tempo` is first stated at, absent when it never is. Before it
    /// the Take states no tempo, whatever `tempo` reads — #65.
    pub tempo_stated_from: Option<u32>,
    /// How many times the tempo in force changes after `tempo` — #65.
    pub tempo_changes: usize,
    /// The earliest stated, when that Tick determines a time signature.
    pub time_signature: Option<TimeSignature>,
    /// The earliest Tick stating a time signature, even if it is unranked.
    pub time_signature_stated_from: Option<u32>,
    /// How many times a different time signature is stated after
    /// `time_signature`; restating the one in force is not a change — #65.
    pub time_signature_changes: usize,
    /// The largest tick any track reaches, end-of-track included.
    pub length_ticks: u32,
    /// Bars covering the written length and every strike. Absent when the Take
    /// has no derivable Bar grid or the count exceeds `u32` (#136).
    /// [`Self::exact_length_bars`] carries the count in the latter case.
    pub length_bars: Option<u32>,
    /// Why the Bar grid cannot be derived, when the time signature prevents it.
    #[serde(skip)]
    pub no_bars: Option<NoBars>,
    /// The file ends before its declarations, or `None` when it does not.
    pub truncated: Option<Truncated>,
    /// Indeterminate Time Signature intervals and their sources (#137).
    pub time_signature_conflicts: Vec<UnrankedSpan<TimeSignature>>,
    /// The exact Bar count when it exceeds [`Self::length_bars`]'s capacity (#136).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_length_bars: Option<u64>,
}

/// Why a Take has no Bar lines: each of the refusals `--bars` reports, as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive] // #107
pub enum NoBars {
    /// `Error::NoTimeSignature`.
    NoTimeSignature,
    /// `Error::TimeSignatureStartsLate`.
    TimeSignatureStartsLate,
    /// `Error::TimeSignatureChanges`.
    TimeSignatureChanges,
    /// `Error::TimeSignatureWithNoBeats`.
    TimeSignatureWithNoBeats,
    /// `Error::BarNotWholeTicks`.
    BarNotWholeTicks,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Tempo {
    pub micros_per_quarter: u32,
    /// NaN for a zero-microsecond statement, which has no BPM (#117).
    pub bpm: f64,
}

impl PartialEq for Tempo {
    fn eq(&self, other: &Self) -> bool {
        self.micros_per_quarter == other.micros_per_quarter
            && (self.bpm == other.bpm
                || (self.micros_per_quarter == 0 && self.bpm.is_nan() && other.bpm.is_nan()))
    }
}

impl Tempo {
    /// The beats per minute the statement determines, if any.
    pub fn beats_per_minute(&self) -> Option<f64> {
        self.bpm.is_finite().then_some(self.bpm)
    }

    /// A Tempo from what the MIDI tempo meta event carries.
    ///
    /// The two fields are one fact, and this is the only place the arithmetic
    /// between them is written: a beats-per-minute computed at a second call
    /// site is a second writer of a derived number, which `AGENTS.md` puts one
    /// step below deleting the copy and one above gating it.
    pub fn from_micros_per_quarter(micros_per_quarter: u32) -> Tempo {
        Tempo {
            micros_per_quarter,
            bpm: if micros_per_quarter == 0 {
                f64::NAN
            } else {
                60_000_000.0 / f64::from(micros_per_quarter)
            },
        }
    }
}

/// The tempo in force at one requested Tick, with its source moment (#92).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct TempoAt {
    pub tick: u32,
    /// The latest Tick stating a tempo, absent when the tempo is unstated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stated_from: Option<u32>,
    #[serde(flatten)]
    pub reading: Reading<Tempo>,
}

/// One place a Take states a tempo: which track says it, at which Tick, and
/// what it says.
///
/// Not per channel, because tempo is not channel state: one tempo governs the
/// whole Take from the moment it is stated, wherever it was written. Otherwise
/// it is read as a Program or a Controller is (ADR-0007), preserving conflicting
/// cross-track final values rather than choosing one — #42.
///
/// Not `TempoChange`, for the reason `StatedController` is not `ControlChange`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive] // #146
pub struct StatedTempo {
    pub track: usize,
    /// The names that track states, in written order; empty where it states
    /// none. See #61.
    pub track_names: Arc<[String]>,
    pub tick: u32,
    pub tempo: Tempo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TimeSignature {
    pub numerator: u8,
    pub denominator: u8,
}

impl std::fmt::Display for TimeSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.numerator, self.denominator)
    }
}

/// The Tick of a malformed event, when its delta is still readable.
fn event_tick(previous: u32, unread: &[u8]) -> Option<u32> {
    let mut delta = 0;
    for &byte in unread.iter().take(4) {
        delta = (delta << 7) | u32::from(byte & 0x7f);
        if byte < 0x80 {
            return previous.checked_add(delta);
        }
    }
    None
}

/// The original bytes of a track name which needs a lossy UTF-8 reading (#137).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrackNameBytes {
    /// Index in this track's written list of names, counting from zero.
    pub name_index: usize,
    pub bytes: Vec<u8>,
}

/// The names a track states, in written order (#61).
pub(crate) fn track_names(events: &[midly::TrackEvent]) -> Arc<[String]> {
    written_track_names(events)
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}

fn written_track_names<'events, 'bytes>(
    events: &'events [TrackEvent<'bytes>],
) -> impl Iterator<Item = &'bytes [u8]> + 'events {
    events.iter().filter_map(|event| match event.kind {
        TrackEventKind::Meta(MetaMessage::TrackName(name)) => Some(name),
        _ => None,
    })
}

impl Take {
    /// The names one track of this Take states — `track_names` of it, and
    /// empty for a track the Take does not have.
    pub(crate) fn names_of(&self, track: usize) -> Result<Arc<[String]>> {
        Ok(self
            .smf()?
            .tracks
            .get(track)
            .map(|events| track_names(events))
            .unwrap_or_default())
    }

    /// Original bytes for each track's lossy names, indexed by track number (#137).
    pub fn track_name_bytes(&self) -> Result<Vec<Vec<TrackNameBytes>>> {
        Ok(self
            .smf()?
            .tracks
            .iter()
            .map(|events| {
                written_track_names(events)
                    .enumerate()
                    .filter(|(_, name)| std::str::from_utf8(name).is_err())
                    .map(|(name_index, name)| TrackNameBytes {
                        name_index,
                        bytes: name.to_vec(),
                    })
                    .collect()
            })
            .collect())
    }
}

pub(crate) fn length_ticks(smf: &Smf<'_>) -> u32 {
    smf.tracks
        .iter()
        .map(|track| track_length(track))
        .max()
        .unwrap_or(0)
}

pub(crate) fn format_number(format: Format) -> u8 {
    match format {
        Format::SingleTrack => 0,
        Format::Parallel => 1,
        Format::Sequential => 2,
    }
}

fn track_length(track: &[TrackEvent<'_>]) -> u32 {
    track.iter().map(|event| event.delta.as_int()).sum()
}

pub(crate) fn sequence_ends(
    smf: &Smf<'_>,
    truncated: Option<&Truncated>,
) -> Vec<IndependentSequence> {
    let cut = truncated.and_then(|fragment| fragment.truncated_track.map(|track| track.track));
    smf.tracks
        .iter()
        .enumerate()
        .map(|(sequence, track)| IndependentSequence {
            sequence,
            end_tick: if cut == Some(sequence) {
                None
            } else {
                crate::track::TrackEnding::read(track).final_tick()
            },
        })
        .collect()
}

pub(crate) fn tempo_timeline(stated: &[StatedTempo]) -> Timeline<u32> {
    Timeline::read(stated.iter().map(|statement| Candidate {
        track: statement.track,
        track_names: statement.track_names.clone(),
        tick: statement.tick,
        value: statement.tempo.micros_per_quarter,
    }))
}

impl Take {
    pub fn read(path: &Path) -> Result<Take> {
        let bytes = std::fs::read(path).map_err(|source| Error::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let mut take = Take {
            path: Some(path.to_path_buf()),
            bytes,
            truncated: None,
        };
        take.truncated = take.check_file()?;
        Ok(take)
    }

    /// A Take from an event stream, encoded back to bytes.
    ///
    /// The only way a Take is made from anything but a file, and so the only
    /// place the encoder is called: `apply` hands it an edited stream and
    /// `passage` a restricted one. Neither has a path, because neither is a
    /// file until somebody writes it.
    pub(crate) fn from_smf(smf: &Smf) -> Result<Take> {
        let mut bytes = Vec::new();
        smf.write(&mut bytes)
            .map_err(|source| Error::Encode(source.to_string()))?;
        let take = Take {
            path: None,
            bytes,
            truncated: None,
        };
        // Checked here as well as in `read`, at the cost of parsing back what
        // was just written. No Edit can reach past the range — every one of them
        // lands its Ticks through a `u32` conversion, and a passage only ever
        // moves events earlier — so this holds today by argument. The invariant
        // is worth more than the argument: it is what every unchecked `+=` in
        // this crate rests on, and an argument is a thing a later Edit breaks
        // silently.
        take.within_tick_range(&take.smf()?)?;
        Ok(take)
    }

    /// Where the file read ends before what it declares, if it does (#97).
    pub fn truncated(&self) -> Option<&Truncated> {
        self.truncated.as_ref()
    }

    /// Require all the track data stated by the file before comparing or editing it (#97).
    pub(crate) fn require_complete(&self) -> Result<()> {
        if let Some(truncated) = self.truncated() {
            return Err(Error::TruncatedTake {
                path: self.described_path(),
                truncated: truncated.clone(),
            });
        }
        Ok(())
    }

    /// Require one timeline across the tracks, as Format 2 does not have (#99, #138).
    pub(crate) fn require_shared_timeline(&self) -> Result<()> {
        let (header, _) = self.parse_tracks()?;
        if header.format == Format::Sequential {
            return Err(Error::NoSharedTimeline {
                path: self.described_path(),
            });
        }
        Ok(())
    }

    fn parse_tracks(&self) -> Result<(midly::Header, midly::TrackIter<'_>)> {
        midly::parse(&self.bytes).map_err(|source| Error::Malformed {
            path: self.described_path(),
            source,
        })
    }

    /// The declared track count and the remaining SMF chunks.
    fn file_layout(&self) -> Result<(usize, &[u8])> {
        let (_, tracks) = self.parse_tracks()?;
        // Before iteration, midly's hint is the count stated in MThd.
        Ok((tracks.size_hint().0, tracks.unread()))
    }

    pub(crate) fn declared_track_count(&self) -> Result<usize> {
        self.file_layout().map(|(declared, _)| declared)
    }

    fn check_file(&self) -> Result<Option<Truncated>> {
        let (declared, mut chunks) = self.file_layout()?;
        let mut found = 0;
        let mut truncated_track = None;
        while let Some((header, data)) = chunks.split_first_chunk::<8>() {
            let len = u32::from_be_bytes(header[4..].try_into().expect("four length bytes"));
            let len = len as usize;
            if &header[..4] == b"MTrk" {
                let body = &data[..len.min(data.len())];
                let complete = body.len() == len;
                self.check_track_events(found, body, complete)?;
                if !complete {
                    let end = self.offset_of(body) + body.len();
                    truncated_track = Some(TruncatedTrack {
                        track: found,
                        byte: end,
                        declared_end: end as u64 + (len - data.len()) as u64,
                    });
                }
                found += 1;
            }
            let Some(rest) = data.get(len..) else {
                break;
            };
            chunks = rest;
        }
        let missing_tracks = (found < declared).then(|| MissingTracks {
            first: found,
            last: declared - 1,
        });
        if missing_tracks.is_none() && truncated_track.is_none() {
            return Ok(None);
        }
        let mut unreleased = Vec::new();
        if let Some(cut) = truncated_track {
            if let Some(events) = self.smf()?.tracks.get(cut.track) {
                for ((channel, pitch), strikes) in pair_track(cut.track, events, |_| {}) {
                    unreleased.extend(strikes.into_iter().map(|strike| {
                        (
                            strike.on_event,
                            UnreleasedStrike {
                                track: cut.track,
                                channel,
                                pitch,
                                tick: strike.start,
                            },
                        )
                    }));
                }
            }
        }
        unreleased.sort_unstable_by_key(|(event, _)| *event);
        Ok(Some(Truncated {
            missing_tracks,
            truncated_track,
            unreleased_strikes: unreleased.into_iter().map(|(_, strike)| strike).collect(),
        }))
    }

    /// A chunk from an SMF or RMID is a slice of the original file.
    fn offset_of(&self, bytes: &[u8]) -> usize {
        bytes.as_ptr() as usize - self.bytes.as_ptr() as usize
    }

    fn check_track_events(&self, track: usize, body: &[u8], complete: bool) -> Result<()> {
        let mut events = EventIter::new(body);
        let mut tick = 0;
        while !events.unread().is_empty() {
            let unread = events.unread();
            match events.next() {
                Some(Ok(event)) => tick = self.advance_tick(tick, event.delta.as_int())?,
                // A physically cut chunk still reports its readable prefix (#97).
                _ if !complete => break,
                // midly's lenient iterator also returns None when an event fails (#132).
                _ => {
                    return Err(Error::MalformedTrack {
                        path: self.described_path(),
                        track,
                        byte: self.offset_of(unread),
                        tick: event_tick(tick, unread),
                    });
                }
            }
        }
        Ok(())
    }

    fn advance_tick(&self, tick: u32, delta: u32) -> Result<u32> {
        tick.checked_add(delta).ok_or_else(|| Error::TakeTooLong {
            path: self.described_path(),
        })
    }

    /// Refuse a Take whose events accumulate past the largest absolute Tick this
    /// model holds.
    ///
    /// A delta time is a `u28` and a track may carry any number of them, so a
    /// well-formed file can be built out of gaps that are each writable and
    /// whose running total leaves `u32` behind. Every Tick in `battuta` is a
    /// `u32` — a Note's start and duration, `Info`'s length, the span a Bar range
    /// resolves to, every number a `--json` payload carries — so the total is
    /// checked once, here, at the only two places a Take comes into existence.
    ///
    /// Once, rather than at each of the five places that accumulate a Tick; and
    /// checked, rather than left to wrap. Unchecked, one file gave two answers:
    /// a debug build panicked, and a release build reported a wrapped Tick as
    /// though it were the length. Refusing at the boundary is what makes the
    /// two agree and what licenses the plain `+=` everywhere downstream.
    ///
    /// The alternative was widening every public Tick to `u64`; #15 records
    /// why refusing was chosen over paying that on every Take anyone has.
    fn within_tick_range(&self, smf: &Smf<'_>) -> Result<()> {
        for track in &smf.tracks {
            let mut tick = 0u32;
            for event in track {
                tick = self.advance_tick(tick, event.delta.as_int())?;
            }
        }
        Ok(())
    }

    /// Write this Take to a path, as a new file there rather than into the file
    /// that path already names.
    ///
    /// The bytes go to a temporary file beside the destination and are renamed
    /// onto it. Two things follow, and both are load bearing.
    ///
    /// Nothing is ever written *through* the destination. A path can name a file
    /// the input also names — a second hard link to a Take canonicalises to a
    /// different pathname and the same inode — and an in-place write through
    /// such a path would edit the Take it was reading. `apply` refuses that path
    /// before it reads anything, but that refusal is a check and this is a
    /// structure: the input keeps its bytes even if the check is ever wrong.
    ///
    /// And the destination holds either the Take it held before or the whole of
    /// this one. An in-place write that ran out of disk part way through would
    /// leave a truncated file that is not a Take at all, under a name its owner
    /// is about to trust.
    pub fn write(&self, path: &Path) -> Result<()> {
        write_atomically(path, &self.bytes)
    }

    /// The original file bytes, used to attribute a render to its source.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn smf(&self) -> Result<Smf<'_>> {
        Smf::parse(&self.bytes).map_err(|source| Error::Malformed {
            path: self.described_path(),
            source,
        })
    }

    pub(crate) fn described_path(&self) -> PathBuf {
        self.path.clone().unwrap_or_else(|| PathBuf::from("<take>"))
    }

    /// The independent sequences of a Format 2 Take, in track order (#138).
    /// A fragment describes the sequences it can read. Other formats return `None`.
    pub fn independent_sequences(&self) -> Result<Option<Vec<IndependentSequence>>> {
        if self.parse_tracks()?.0.format != Format::Sequential {
            return Ok(None);
        }
        Ok(Some(sequence_ends(&self.smf()?, self.truncated())))
    }

    /// Ticks per quarter note: the unit every Tick in this Take is counted in.
    ///
    /// Public because a Tick only means something alongside it. Two Takes are
    /// comparable when they agree on this and not otherwise, which is what
    /// `diff` checks before it compares a single Tick.
    pub fn ppq(&self) -> Result<u16> {
        let ppq = match self.smf()?.header.timing {
            Timing::Metrical(ppq) => ppq.as_int(),
            Timing::Timecode(..) => {
                return Err(Error::NotMetrical {
                    path: self.described_path(),
                })
            }
        };
        if ppq == 0 {
            return Err(Error::ZeroPpq {
                path: self.described_path(),
            });
        }
        Ok(ppq)
    }

    /// Every place the Take states a tempo, earliest Tick first, ties broken by
    /// track order.
    ///
    /// Read from wherever they are rather than from the notes' track: an
    /// ordinary export puts tempo on a conductor track of its own.
    pub fn stated_tempos(&self) -> Result<Vec<StatedTempo>> {
        let smf = self.smf()?;
        let mut found = Vec::new();

        for (track, events) in smf.tracks.iter().enumerate() {
            let name = track_names(events);
            let mut tick = 0u32;
            for event in events {
                tick += event.delta.as_int();
                if let TrackEventKind::Meta(MetaMessage::Tempo(micros)) = event.kind {
                    found.push(StatedTempo {
                        track,
                        track_names: name.clone(),
                        tick,
                        tempo: Tempo::from_micros_per_quarter(micros.as_int()),
                    });
                }
            }
        }

        // Stable event listing order; tempo_timeline reads continuing state — #42.
        found.sort_by_key(|found| found.tick);
        Ok(found)
    }

    /// Written Tempo statements inside the passage, including its opening Tick (#117).
    pub fn stated_tempos_in(&self, bars: Option<crate::BarRange>) -> Result<Vec<StatedTempo>> {
        let mut statements = self.stated_tempos()?;
        if let Some(bars) = bars {
            let span = self.bar_span(bars)?;
            statements.retain(|statement| span.contains(statement.tick));
        }
        Ok(statements)
    }

    /// Read the tempo in force at a Tick, including beyond the last event (#92).
    /// Requires a shared timeline (#138).
    pub fn tempo_at(&self, tick: u32) -> Result<TempoAt> {
        self.require_shared_timeline()?;
        let tempos = tempo_timeline(&self.stated_tempos()?);
        let (stated_from, reading) = match tempos.moment_at(tick) {
            Some((stated_from, reading)) => (
                Some(*stated_from),
                reading.clone().map(Tempo::from_micros_per_quarter),
            ),
            None => (None, Reading::Unstated),
        };
        Ok(TempoAt {
            tick,
            stated_from,
            reading,
        })
    }

    /// Continuing Tempo conflicts intersecting a window, including inherited ones — #42.
    /// Requires a shared timeline (#138).
    pub fn unranked_tempos(
        &self,
        bars: Option<crate::BarRange>,
    ) -> Result<Vec<UnrankedSpan<Tempo>>> {
        self.require_shared_timeline()?;
        let span = bars.map(|bars| self.bar_span(bars)).transpose()?;
        Ok(tempo_timeline(&self.stated_tempos()?)
            .unranked(
                span.map_or(0, |span| span.start),
                span.and_then(|span| span.end_tick()),
            )
            .into_iter()
            .map(|span| span.map(Tempo::from_micros_per_quarter))
            .collect())
    }

    /// Summarise the Take and include the candidates at Time Signature conflicts.
    pub fn info(&self) -> Result<Info> {
        let ppq = self.ppq()?;
        let smf = self.smf()?;

        let length_ticks = length_ticks(&smf);

        let independent_sequences = smf.header.format == Format::Sequential;
        let (length_bars, no_bars) = if independent_sequences {
            (None, None)
        } else {
            match self.bar_ticks(ppq) {
                Ok(bar_ticks) => (
                    Some(crate::bars::bar_count(&smf, length_ticks, bar_ticks)),
                    None,
                ),
                Err(refused) => (
                    None,
                    Some(match refused {
                        Error::NoTimeSignature { .. } => NoBars::NoTimeSignature,
                        Error::TimeSignatureStartsLate { .. } => NoBars::TimeSignatureStartsLate,
                        Error::TimeSignatureChanges { .. } => NoBars::TimeSignatureChanges,
                        Error::TimeSignatureWithNoBeats { .. } => NoBars::TimeSignatureWithNoBeats,
                        Error::BarNotWholeTicks { .. } => NoBars::BarNotWholeTicks,
                        // Not a reason about Bars: the Take was refused above already.
                        other => return Err(other),
                    }),
                ),
            }
        };
        let (stated_tempos, time_signatures) = if independent_sequences {
            (Vec::new(), Vec::new())
        } else {
            (self.stated_tempos()?, self.time_signatures(&smf, None)?)
        };
        let tempo_stated_from = stated_tempos.first().map(|first| first.tick);
        let tempos = tempo_timeline(&stated_tempos);
        let time_signatures = Timeline::read(time_signatures);
        let opening_signature = time_signatures.moments.first();

        let exact_length_bars = length_bars.filter(|&count| count > u64::from(u32::MAX));
        Ok(Info {
            format: format_number(smf.header.format),
            independent_sequences,
            tracks: smf.tracks.len(),
            ppq,
            tempo: (!independent_sequences).then(|| {
                tempos
                    .at(tempo_stated_from.unwrap_or(0))
                    .map(Tempo::from_micros_per_quarter)
            }),
            tempo_stated_from,
            tempo_changes: tempos.changes(),
            time_signature: opening_signature
                .and_then(|(_, reading)| reading.determinate().flatten()),
            time_signature_stated_from: opening_signature.map(|(tick, _)| *tick),
            time_signature_changes: time_signatures.changes(),
            length_ticks,
            // A reason a Bar length cannot be derived is not a refusal here:
            // `info` describes a Take rather than diagnosing it.
            length_bars: length_bars.and_then(|count| count.try_into().ok()),
            no_bars,
            truncated: self.truncated.clone(),
            time_signature_conflicts: time_signatures.unranked(0, None),
            exact_length_bars,
        })
    }

    /// Time signatures the Take states, in the order they take effect.
    ///
    /// Read from wherever they are rather than from the notes' track: an
    /// ordinary export carries them on a conductor track of its own.
    fn time_signatures(
        &self,
        smf: &Smf<'_>,
        except_tick: Option<u32>,
    ) -> Result<Vec<Candidate<TimeSignature>>> {
        let mut stated = Vec::new();

        for (track, events) in smf.tracks.iter().enumerate() {
            let names = track_names(events);
            let mut tick = 0u32;
            for event in events {
                tick += event.delta.as_int();
                let TrackEventKind::Meta(MetaMessage::TimeSignature(num, power, _, _)) = event.kind
                else {
                    continue;
                };
                if except_tick == Some(tick) {
                    continue;
                }
                // The denominator is stored as a power of two. A power this
                // model cannot represent is reported as such: a denominator of 0
                // would be a wrong answer, and a wrong answer about the time
                // signature is worse than no answer.
                let Some(denominator) = 1u8.checked_shl(power as u32) else {
                    return Err(Error::UnreadableTimeSignature {
                        path: self.described_path(),
                        power,
                    });
                };
                stated.push(Candidate {
                    track,
                    track_names: names.clone(),
                    tick,
                    value: TimeSignature {
                        numerator: num,
                        denominator,
                    },
                });
            }
        }

        // Earliest tick first, ties broken by track order.
        stated.sort_by_key(|statement| statement.tick);
        Ok(stated)
    }

    /// The one time signature that governs this whole Take.
    ///
    /// Three refusals rather than an answer, because they are three different
    /// things to go and look at: a Take that says nothing, a Take that does not
    /// say until part way in, and a Take that says two different things. See
    /// #3 for why none of them is answered with 4/4.
    pub(crate) fn stated_time_signature(&self) -> Result<TimeSignature> {
        let smf = self.smf()?;
        // Skip a later statement at the written end when there is an opening (#136).
        // Keep Tick 0 and the first statement of a Take with no opening (#3).
        let written_end = length_ticks(&smf);
        let has_opening = smf.tracks.iter().any(|events| {
            events
                .iter()
                .take_while(|event| event.delta.as_int() == 0)
                .any(|event| {
                    matches!(
                        event.kind,
                        TrackEventKind::Meta(MetaMessage::TimeSignature(..))
                    )
                })
        });
        let terminal = (written_end != 0 && has_opening).then_some(written_end);
        let stated = self.time_signatures(&smf, terminal)?;
        let Some(opening) = stated.first() else {
            return Err(Error::NoTimeSignature {
                path: self.described_path(),
            });
        };
        let at_tick = opening.tick;
        let first = opening.value;
        // A time signature stated at Tick 500 says nothing about Ticks 0-499.
        // Gridding those Bars from it would be applying a time signature
        // backwards to before the Take stated it.
        if at_tick != 0 {
            return Err(Error::TimeSignatureStartsLate {
                path: self.described_path(),
                at_tick,
            });
        }
        // Restating the same time signature is what some exports do at every
        // Bar; it changes nothing. Stating a different one moves every later Bar
        // line, which is what this cannot answer for.
        if let Some(changed) = stated.iter().find(|statement| statement.value != first) {
            return Err(Error::TimeSignatureChanges {
                path: self.described_path(),
                at_tick: changed.tick,
                from: first,
                to: changed.value,
            });
        }
        Ok(first)
    }

    /// Every note in the Take, in track order and then in note-on event order.
    ///
    /// The order is what fixes the occurrence index in each identity, so it is
    /// part of the contract rather than an implementation convenience.
    pub fn notes(&self) -> Result<Vec<Note>> {
        self.paired_notes(None)
    }

    /// Read closed notes in a fragment, leaving open strikes to the truncation report.
    pub(crate) fn notes_in_fragment(&self) -> Result<Vec<Note>> {
        let cut = self.truncated().and_then(|fact| fact.truncated_track);
        self.paired_notes(cut.map(|chunk| chunk.track))
    }

    fn paired_notes(&self, cut_track: Option<usize>) -> Result<Vec<Note>> {
        let smf = self.smf()?;
        let mut pairs: Vec<Pairing> = Vec::new();

        for (track_index, events) in smf.tracks.iter().enumerate() {
            let open = pair_track(track_index, events, |pair| pairs.push(pair));
            if cut_track == Some(track_index) {
                continue;
            }
            let first_pending = open
                .iter()
                .filter_map(|(key, strikes)| strikes.first().map(|strike| (key, strike)))
                .min_by_key(|(_, strike)| strike.on_event);
            if let Some((&(channel, pitch), strike)) = first_pending {
                if let Some((release_track, release_tick)) =
                    release_elsewhere(&smf.tracks, track_index, channel, pitch, strike.start)
                {
                    return Err(Error::ReleasedOnAnotherTrack {
                        track: track_index,
                        channel,
                        pitch,
                        release_track,
                        release_tick,
                    });
                }
                return Err(Error::UnterminatedNote {
                    track: track_index,
                    channel,
                    pitch,
                });
            }
        }

        // Pairing emits a note when it *ends*, so put the notes back into note-on
        // order before numbering them: the occurrence index has to be a function
        // of where a note starts, not of which of two collided notes ended first.
        pairs.sort_by_key(|p| (p.track, p.on_event));

        let names: Vec<_> = smf.tracks.iter().map(|track| track_names(track)).collect();
        let mut occurrences: HashMap<(usize, u8, u8, u32), u32> = HashMap::new();
        Ok(pairs
            .into_iter()
            .map(|p| {
                let occurrence = occurrences
                    .entry((p.track, p.channel, p.pitch, p.start))
                    .or_insert(0);
                let note = Note {
                    id: NoteId::new(p.track, p.channel, p.pitch, p.start, *occurrence),
                    occurrence: *occurrence,
                    track: p.track,
                    track_names: names[p.track].clone(),
                    channel: p.channel,
                    pitch: p.pitch,
                    start: p.start,
                    duration: p.duration,
                    velocity: p.velocity,
                    on_event: p.on_event,
                    off_event: p.off_event,
                    release_velocity: p.release_velocity,
                };
                *occurrence += 1;
                note
            })
            .collect())
    }
}

/// The first release of a channel and pitch on a track other than the strike's,
/// at or after the strike's Tick: the earliest Tick, then the lowest track (#149).
fn release_elsewhere(
    tracks: &[Vec<TrackEvent<'_>>],
    strike_track: usize,
    channel: u8,
    pitch: u8,
    strike_tick: u32,
) -> Option<(usize, u32)> {
    let mut found: Option<(u32, usize)> = None;
    for (index, events) in tracks.iter().enumerate() {
        if index == strike_track {
            continue;
        }
        let mut tick = 0u32;
        for event in events {
            tick += event.delta.as_int();
            let TrackEventKind::Midi {
                channel: ch,
                message,
            } = event.kind
            else {
                continue;
            };
            let released = match message {
                MidiMessage::NoteOff { key, .. } => key.as_int() == pitch,
                MidiMessage::NoteOn { key, vel } => key.as_int() == pitch && vel.as_int() == 0,
                _ => false,
            };
            if released && ch.as_int() == channel && tick >= strike_tick {
                if found.is_none_or(|(best, _)| tick < best) {
                    found = Some((tick, index));
                }
                break;
            }
        }
    }
    found.map(|(tick, track)| (track, tick))
}

/// A note-on waiting for the note-off that ends it.
struct OpenNote {
    on_event: usize,
    start: u32,
    velocity: u8,
}

/// A matched note-on/note-off pair, before it has been given an identity.
struct Pairing {
    track: usize,
    channel: u8,
    pitch: u8,
    start: u32,
    duration: u32,
    velocity: u8,
    on_event: usize,
    off_event: usize,
    release_velocity: Option<u8>,
}

fn pair_track(
    track: usize,
    events: &[TrackEvent<'_>],
    mut emit: impl FnMut(Pairing),
) -> HashMap<(u8, u8), Vec<OpenNote>> {
    // Note-ons waiting for their release, oldest first per (channel, pitch).
    let mut open: HashMap<(u8, u8), Vec<OpenNote>> = HashMap::new();
    let mut tick = 0u32;

    for (event_index, event) in events.iter().enumerate() {
        tick += event.delta.as_int();
        let TrackEventKind::Midi { channel, message } = event.kind else {
            continue;
        };
        let channel = channel.as_int();
        match message {
            MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                open.entry((channel, key.as_int()))
                    .or_default()
                    .push(OpenNote {
                        on_event: event_index,
                        start: tick,
                        velocity: vel.as_int(),
                    });
            }
            // A note-on with velocity 0 is a note-off; the two spellings
            // are interchangeable in the format and must be here too.
            MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. } => {
                let pitch = key.as_int();
                let Some(pending) = open.get_mut(&(channel, pitch)) else {
                    continue;
                };
                if pending.is_empty() {
                    continue;
                }
                let open_note = pending.remove(0);
                emit(Pairing {
                    track,
                    channel,
                    pitch,
                    start: open_note.start,
                    duration: tick - open_note.start,
                    velocity: open_note.velocity,
                    on_event: open_note.on_event,
                    off_event: event_index,
                    release_velocity: match message {
                        MidiMessage::NoteOff { vel, .. } => Some(vel.as_int()),
                        _ => None,
                    },
                });
            }
            _ => {}
        }
    }

    open
}

/// Write a complete artefact beside its destination before replacing it.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let failed = |source: std::io::Error| Error::Write {
        path: path.to_path_buf(),
        source,
    };
    // Beside the destination, because a rename across two filesystems is
    // not a rename and not atomic. Named so that one left behind by a
    // process that died mid-write does not read as somebody's Take.
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::Builder::new()
        .prefix(".battuta-writing-")
        .tempfile_in(directory)
        .map_err(failed)?;
    std::io::Write::write_all(&mut file, bytes).map_err(failed)?;
    // A temporary file is created private to its owner, and a Take is not a
    // secret — it is a file somebody is about to open in something else. Set
    // the mode rather than let it depend on which route wrote the file.
    file.as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o644))
        .map_err(failed)?;
    file.persist(path).map_err(|unrenamed| Error::Write {
        path: path.to_path_buf(),
        source: unrenamed.error,
    })?;
    Ok(())
}
