use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

mod matching;
pub use matching::AmbiguousNoteMatch;
pub(crate) use matching::{match_notes, NoteMatching};

/// A note's identity, derived from its content: track, channel, pitch, start
/// tick, and an occurrence index separating notes that collide on all four.
///
/// The occurrence index is always present, even when nothing collides. Omitting
/// it while a note is unique would mean that adding a second note at the same
/// place silently renamed the first — and identity stability across an Edit Set
/// is exactly what ADR-0002 is protecting.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NoteId(String);

impl NoteId {
    pub(crate) fn new(track: usize, channel: u8, pitch: u8, start: u32, occurrence: u32) -> Self {
        NoteId(format!(
            "t{track}:c{channel}:p{pitch}:s{start}:n{occurrence}"
        ))
    }
}

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One note of a Take, in the Take's own units: ticks, not seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Note {
    pub id: NoteId,
    pub track: usize,
    /// The names that track states, in written order; empty where it states
    /// none. Not part of the identity: a name is what the track calls itself,
    /// and the track is still the same track when it states another. See #61.
    pub track_names: Arc<[String]>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub track_name_bytes: Arc<[crate::TrackNameBytes]>,
    pub channel: u8,
    pub pitch: u8,
    pub start: u32,
    pub duration: u32,
    pub velocity: u8,

    /// Which of the notes colliding on track, channel, pitch and start Tick this
    /// one is, counted in note-on order — the fifth component of `id`, and the
    /// only one `Note` did not publish as a number.
    ///
    /// Not serialised: `id` already carries it, and an agent consuming the
    /// payload is entitled to one spelling of an identity rather than two.
    #[serde(skip)]
    pub occurrence: u32,

    /// Where the note-on lives in its track's event list. Carried so that an
    /// Edit changes the event it names and leaves every other byte of the Take
    /// alone; never part of the published contract.
    #[serde(skip)]
    pub(crate) on_event: usize,

    /// Where the note-off that ends it lives, in the same list. Carried so that
    /// restricting a Take to a passage can keep a note whole — both of its
    /// events or neither — without pairing the track a second time.
    #[serde(skip)]
    pub(crate) off_event: usize,

    /// The written release: a NoteOff velocity, or None for a velocity-zero NoteOn.
    #[serde(skip)]
    pub(crate) release_velocity: Option<u8>,
}

/// How a paired release is written in the Take (#122).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum NoteRelease {
    NoteOff { velocity: u8 },
    VelocityZeroNoteOn,
}

impl Note {
    /// The note's paired release, as the file writes it.
    pub fn release(&self) -> NoteRelease {
        match self.release_velocity {
            Some(velocity) => NoteRelease::NoteOff { velocity },
            None => NoteRelease::VelocityZeroNoteOn,
        }
    }
}

/// Notes sharing their track, channel, pitch and strike Tick with another note
/// in the listing.
pub fn notes_in_stacks(notes: &[Note]) -> impl Iterator<Item = &Note> {
    let mut counts = HashMap::<_, usize>::new();
    for note in notes {
        *counts.entry(strike_address(note)).or_default() += 1;
    }
    let stacks: HashSet<_> = counts
        .into_iter()
        .filter_map(|(address, count)| (count > 1).then_some(address))
        .collect();
    notes
        .iter()
        .filter(move |note| stacks.contains(&strike_address(note)))
}

type StrikeAddress = (usize, u8, u8, u32);

pub(crate) fn strike_address(note: &Note) -> StrikeAddress {
    (note.track, note.channel, note.pitch, note.start)
}

/// The correspondence used at a stack whose membership count changed (#122).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct StackedNoteMatch {
    pub track: usize,
    pub channel: u8,
    pub pitch: u8,
    pub tick: u32,
    pub before_count: usize,
    pub after_count: usize,
    /// All matched pairs touching this address, including moves into or out of it.
    pub pairs: Vec<NotePair>,
    pub removed: Vec<NoteId>,
    pub added: Vec<NoteId>,
}

/// The identities of one matched note in the two Takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct NotePair {
    pub before: NoteId,
    pub after: NoteId,
}

impl NoteMatching {
    pub(crate) fn stacked(&self, before: &[Note], after: &[Note]) -> Vec<StackedNoteMatch> {
        let mut counts = HashMap::<StrikeAddress, [usize; 2]>::new();
        for (side, notes) in [before, after].into_iter().enumerate() {
            for note in notes {
                counts.entry(strike_address(note)).or_default()[side] += 1;
            }
        }
        let mut stacks: BTreeMap<_, _> = counts
            .into_iter()
            .filter(|(_, [before, after])| before != after && (*before > 1 || *after > 1))
            .map(|(address, [before_count, after_count])| {
                let (track, channel, pitch, tick) = address;
                (
                    address,
                    StackedNoteMatch {
                        track,
                        channel,
                        pitch,
                        tick,
                        before_count,
                        after_count,
                        pairs: Vec::new(),
                        removed: Vec::new(),
                        added: Vec::new(),
                    },
                )
            })
            .collect();
        if stacks.is_empty() {
            return Vec::new();
        }

        for (note, partner) in before.iter().zip(&self.partners) {
            let address = strike_address(note);
            if let Some(other) = partner.map(|index| &after[index]) {
                let other_address = strike_address(other);
                for site in [
                    Some(address),
                    (address != other_address).then_some(other_address),
                ]
                .into_iter()
                .flatten()
                {
                    if let Some(stack) = stacks.get_mut(&site) {
                        stack.pairs.push(NotePair {
                            before: note.id.clone(),
                            after: other.id.clone(),
                        });
                    }
                }
            } else if let Some(stack) = stacks.get_mut(&address) {
                stack.removed.push(note.id.clone());
            }
        }
        for (note, taken) in after.iter().zip(&self.taken) {
            if !taken {
                if let Some(stack) = stacks.get_mut(&strike_address(note)) {
                    stack.added.push(note.id.clone());
                }
            }
        }
        stacks.into_values().collect()
    }
}

/// A pitch under the two conventions a MIDI file does not carry: which letter
/// and accidental name a semitone, and which octave number it sits in.
///
/// Sharps only, and pitch 60 is C4. Both are choices about a file that states
/// neither — see #7. Held apart into letter, accidental and octave rather
/// than handed over as `"F#4"`, because the choice of *which note this is* is
/// the library's and the choice of how to write it down is the consumer's; the
/// same cut as ADR-0005.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PitchName {
    /// `A` through `G`.
    pub letter: char,

    /// Whether the letter is raised a semitone. Never lowered: a MIDI file
    /// carries no enharmonic spelling, so G♭ is not available to be wrong about.
    pub sharp: bool,

    /// Middle C — pitch 60 — is octave 4, which puts pitch 0 in octave −1 and
    /// pitch 127 in octave 9.
    pub octave: i8,
}

/// What to call a pitch.
///
/// Total over every value MIDI can hold: the table has an entry per semitone and
/// the octave is arithmetic, so there is no pitch this refuses to name.
pub fn pitch_name(pitch: u8) -> PitchName {
    /// The twelve semitones from C, as a letter and whether it is raised.
    const SEMITONES: [(char, bool); 12] = [
        ('C', false),
        ('C', true),
        ('D', false),
        ('D', true),
        ('E', false),
        ('F', false),
        ('F', true),
        ('G', false),
        ('G', true),
        ('A', false),
        ('A', true),
        ('B', false),
    ];

    let (letter, sharp) = SEMITONES[usize::from(pitch % 12)];
    PitchName {
        letter,
        sharp,
        // At most 127 / 12 = 10, so the subtraction cannot leave `i8`.
        octave: (pitch / 12) as i8 - 1,
    }
}
