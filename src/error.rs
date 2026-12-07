use std::path::{Path, PathBuf};

const TRACK_END_REQUIREMENT: &str =
    "each input track must have exactly one trailing End-of-Track event";

/// The event a passage would leave unordered against a SysEx message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive] // #107
pub enum SysExOrderAgainst {
    Tuning,
    ChannelMessage,
    Strike,
    MasterVolume,
}

/// Everything `battuta` can fail at. One variant per condition a caller could
/// reasonably want to tell apart — the messages are the product surface, so
/// they say what to do next rather than only what went wrong.
///
/// Open by construction, and it says so. `CHARTER.md` requires a refusal to name
/// what was wrong rather than fail vaguely, so every word the vocabulary gains
/// arrives with its own refusals: an Edit kind, an event kind the tool learns to
/// read, a Rig it learns to resolve. A closed enum would promise a list this
/// crate cannot stop adding to, and would break an exhaustive match inside a
/// version range Cargo calls compatible — which is a smaller version of the
/// project stating what it does not do. See #23.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("cannot write {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("{path} is an incomplete Take")]
    TruncatedTake {
        path: PathBuf,
        truncated: crate::take::Truncated,
    },

    #[error("{path}: track {track}, tick {tick}: {}", TRACK_END_REQUIREMENT)]
    InvalidTrackEnd {
        path: PathBuf,
        track: usize,
        tick: u32,
    },

    #[error("{path} is not a MIDI file this tool can read: {source}")]
    Malformed {
        path: PathBuf,
        #[source]
        source: midly::Error,
    },

    #[error("{path}: track {track}, byte {byte}{at_tick}: malformed MIDI event",
        at_tick = .tick.map_or_else(String::new, |tick| format!(", tick {tick}")))]
    MalformedTrack {
        path: PathBuf,
        track: usize,
        byte: usize,
        tick: Option<u32>,
    },

    #[error(
        "{path} uses SMPTE timecode division; battuta reads metrical (ticks-per-quarter) files only"
    )]
    NotMetrical { path: PathBuf },

    #[error(
        "{path} uses MIDI format 2, whose tracks are independent sequences without a shared timeline"
    )]
    NoSharedTimeline { path: PathBuf },

    #[error("{path}: track {track}, tick {tick}: the current Rig cannot read MIDI event F7")]
    RigCannotReadF7 {
        path: PathBuf,
        track: usize,
        tick: u32,
    },
    #[error(
        "{path}: passage track {track}, tick {tick}: the current Rig cannot read MIDI event F7"
    )]
    RigCannotReadPassageF7 {
        path: PathBuf,
        track: usize,
        tick: u32,
    },

    #[error(
        "{path} states a time signature this version cannot represent: \
         the largest supported time-signature denominator is 128; the file declares {}",
        time_signature_denominator(*power)
    )]
    UnreadableTimeSignature { path: PathBuf, power: u8 },

    #[error(
        "track {track} has a note on channel {channel}, pitch {pitch}, that is never released"
    )]
    UnterminatedNote {
        track: usize,
        channel: u8,
        pitch: u8,
    },

    #[error(
        "track {track} has a note on channel {channel}, pitch {pitch}, that is released on \
         track {release_track} at tick {release_tick}, not on the track that strikes it"
    )]
    ReleasedOnAnotherTrack {
        track: usize,
        channel: u8,
        pitch: u8,
        release_track: usize,
        release_tick: u32,
    },

    #[error("{path} states 0 ticks per quarter note, so nothing in it can be placed in time")]
    ZeroPpq { path: PathBuf },

    #[error(
        "{before} counts {before_ppq} ticks to the quarter note and {after} counts {after_ppq}, \
         so a Tick in one names no place in the other and the two cannot be compared. battuta \
         compares Ticks and never converts them. Export copies at a common PPQ that \
         preserves every event position in both Takes; rounding can introduce timing differences."
    )]
    PpqMismatch {
        before: PathBuf,
        before_ppq: u16,
        after: PathBuf,
        after_ppq: u16,
    },

    #[error(
        "{path} places an event past Tick 4294967295, the largest absolute Tick battuta holds. \
         Ticks accumulate along a track and a delta time is only 28 bits, so a file can be built \
         out of gaps that are each writable and whose running total runs further than this. A \
         Take reaching this far is some nine million quarter notes long, which is almost always a \
         corrupt delta time rather than music: check what wrote it."
    )]
    TakeTooLong { path: PathBuf },

    #[error(
        "{path} states no time signature, so it has no Bars to select. battuta never \
         assumes 4/4: a Bar number derived from a time signature the Take does not state is a \
         wrong answer with nothing to reveal it. Inspect the whole Take, or state the time \
         signature in the file."
    )]
    NoTimeSignature { path: PathBuf },

    #[error(
        "{path} does not state a time signature until tick {at_tick}, so the Bars before that \
         one have none to derive Bar lines from. Inspect the whole Take, or state the time \
         signature from the start of the file."
    )]
    TimeSignatureStartsLate { path: PathBuf, at_tick: u32 },

    #[error(
        "{path} changes time signature from {from} to {to} at tick {at_tick}. battuta derives \
         Bar lines from one time signature governing the whole Take, so it cannot say which Bar \
         a tick is in here. Inspect the whole Take instead."
    )]
    TimeSignatureChanges {
        path: PathBuf,
        at_tick: u32,
        from: crate::take::TimeSignature,
        to: crate::take::TimeSignature,
    },

    #[error(
        "{path} states a time signature of 0/{denominator}, which describes no Bar. Inspect the \
         whole Take instead."
    )]
    TimeSignatureWithNoBeats { path: PathBuf, denominator: u8 },

    #[error(
        "{path} states {numerator}/{denominator}, whose Bar is not a whole number of ticks at \
         {ppq} ticks per quarter. battuta will not round a Bar line. Inspect the whole Take \
         instead."
    )]
    BarNotWholeTicks {
        path: PathBuf,
        numerator: u8,
        denominator: u8,
        ppq: u16,
    },

    #[error(
        "a Bar range is written FIRST:LAST, 1-indexed and inclusive of both ends, as in 5:8; \
         {0} is not that"
    )]
    BarRangeMalformed(String),

    #[error("Bars are 1-indexed: the first Bar of a Take is Bar 1, and there is no Bar 0")]
    BarZero,

    #[error(
        "the Bar range {first}:{last} runs backwards; the first Bar must not come after the last"
    )]
    BarRangeInverted { first: u32, last: u32 },

    #[error("{path} is {bars} Bars long, so there is no Bar {last} to select")]
    BarRangeBeyondTake { path: PathBuf, last: u32, bars: u32 },

    /// The requested Bar index exceeds the width of `BarRangeBeyondTake` (#136).
    #[error("{path} is {bars} Bars long, so there is no Bar {last} to select")]
    BarRangeBeyondTakeWide { path: PathBuf, last: u64, bars: u64 },

    #[error("cannot read the Edit Set {path}: {source}")]
    EditSetUnreadable {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("no note in the input Take has the identity {0}")]
    UnknownNote(String),

    #[error("the edited Take could not be encoded as MIDI: {0}")]
    Encode(String),

    #[error("velocity {0} is out of range; a note velocity is 1-127")]
    VelocityOutOfRange(i64),

    #[error(
        "transposing {id} by {semitones} semitones lands on {landed}, which is not a MIDI pitch; \
         pitches are 0-127"
    )]
    TransposeOutOfRange {
        id: String,
        semitones: i64,
        landed: i128,
    },

    #[error(
        "on track {track}, channel {channel}, pitch {pitch}, the note starting at tick {first} \
         would finish after the note starting at tick {second} — one note ending inside another, \
         on the same channel and pitch. A note-off names a channel and a pitch, never the note it \
         ends, so re-reading this Take would give each of the two the other's length. Put one on \
         another channel, or make sure neither finishes inside the other."
    )]
    NotesIndistinguishable {
        track: usize,
        channel: u8,
        pitch: u8,
        first: u32,
        second: u32,
    },

    #[error(
        "note {id} would be released at tick {actual} rather than the requested tick {expected}. \
         A carried release would end a different note after this Edit Set. Move or resize the \
         note so it does not cross that release, or use another pitch or channel. \
         Nothing has been written."
    )]
    NoteReleaseChanged {
        id: String,
        expected: u32,
        actual: u32,
    },

    #[error(
        "at tick {tick}, note {id} would read back with a different release message{description}. Nothing has been written.",
        description = .other.as_ref().map(|note| format!(", taking the release for {note}")).unwrap_or_default()
    )]
    NoteReleaseMessageChanged {
        id: crate::NoteId,
        other: Option<crate::NoteId>,
        tick: u32,
    },

    #[error("track {track} is not in the Take; it has {tracks} tracks, numbered from 0")]
    NoSuchTrack { track: i64, tracks: usize },

    #[error("channel {0} is out of range; a MIDI channel is 0-15")]
    ChannelOutOfRange(i64),

    #[error("pitch {0} is out of range; a MIDI pitch is 0-127")]
    PitchOutOfRange(i64),

    #[error("a note cannot start at tick {0}; the first Tick of a Take is 0")]
    StartOutOfRange(i64),

    #[error("program {0} is out of range; a MIDI program is 0-127")]
    ProgramOutOfRange(i64),

    #[error("a Program cannot be stated at tick {0}; the first Tick of a Take is 0")]
    ProgramTickOutOfRange(i64),

    #[error(
        "controller {0} is out of range; a Controller is 0-119; 120-127 are channel mode messages"
    )]
    ControllerOutOfRange(i64),

    #[error("controller value {0} is out of range; a MIDI controller value is 0-127")]
    ControllerValueOutOfRange(i64),

    #[error("a Controller cannot be stated at tick {0}; a Tick is 0-{max}", max = u32::MAX)]
    ControllerTickOutOfRange(i64),

    #[error("tempo tick {0} is out of range; a Tick is 0-{max}", max = u32::MAX)]
    TempoTickOutOfRange(i64),

    #[error("the input Take states no tempo on track {track} at tick {tick}")]
    UnknownTempo { track: usize, tick: u32 },

    #[error("the input tempo on track {track} at tick {tick} was already deleted")]
    TempoAlreadyDeleted { track: usize, tick: u32 },

    #[error("tempo {0} is out of range; a MIDI tempo is 1-{max} microseconds per quarter note", max = midly::num::u24::max_value().as_int())]
    TempoOutOfRange(i64),

    #[error(
        "the Edit Set leaves conflicting tempo statements at tick {tick}: track {track} states \
         {value} and track {other_track} states {other_value} microseconds per quarter note. \
         The file states no order between tracks."
    )]
    TemposUnranked {
        tick: u32,
        track: usize,
        value: u32,
        other_track: usize,
        other_value: u32,
    },

    #[error(
        "moving a Controller from tick {from} by {delta_ticks} ticks lands it at {landed}; \
         a Tick is 0-{max}", max = u32::MAX
    )]
    ControllerMoveOutOfRange {
        from: u32,
        delta_ticks: i64,
        landed: i128,
    },

    #[error(
        "no Controller is stated on track {track} channel {channel} controller {controller} at tick {tick}"
    )]
    UnknownController {
        track: i64,
        channel: i64,
        controller: i64,
        tick: i64,
    },

    #[error(
        "a note cannot last {0} ticks; a note lasts at least 1 tick, and has to end at a Tick the \
         Take can hold"
    )]
    DurationOutOfRange(i64),

    #[error(
        "an earlier Edit in this Edit Set deleted {0}, so this one has nothing to change. Every \
         identity is resolved against the input Take, so a deleted note still answers to its name."
    )]
    NoteAlreadyDeleted(String),

    #[error(
        "an earlier Edit in this Edit Set deleted the Controller on track {track} channel \
         {channel} controller {controller} at tick {tick}, so this one has nothing to change. \
         Every target is resolved against the input Take, so a deleted Controller still answers \
         to the address it was stated at — and this Edit means that event, not the other \
         statement there."
    )]
    ControllerAlreadyDeleted {
        track: usize,
        channel: u8,
        controller: u8,
        tick: u32,
    },

    #[error(
        "moving {id} by {delta_ticks} ticks lands it at {landed}, which is not a Tick; \
         a Tick is 0-{max}", max = u32::MAX
    )]
    MoveOutOfRange {
        id: String,
        delta_ticks: i64,
        landed: i128,
    },

    #[error(
        "resizing {id} by {delta_ticks} ticks leaves it {duration} ticks long; a note lasts at \
         least 1 tick and must end at a Tick in 0-{max}", max = u32::MAX
    )]
    ResizeOutOfRange {
        id: String,
        delta_ticks: i64,
        duration: i128,
    },

    #[error(
        "{0} ticks separate two events, and a MIDI delta time cannot reach that far — 268435455 \
         ticks is as far as one goes, so this Take cannot be written. If an Edit moved a note, \
         move it a shorter distance. If a Bar range was asked for, the events left behind either \
         side of it are further apart than the format can write; ask for a range that does not \
         span this much silence."
    )]
    GapUnwritable(u32),

    #[error(
        "the events {0} was found at no longer carry a note. That is a fault in battuta rather \
         than in your Take or your Edit Set; nothing has been written."
    )]
    NoteEventsLost(String),

    #[error(
        "on track {track}, at tick {tick}, this Edit Set placed a release on channel {channel}, \
         pitch {pitch} behind a strike of that same pitch. A synthesiser stops a pitch, not a \
         note, so it would strike that note and silence it again immediately. That is a fault in \
         battuta rather than in your Take or your Edit Set; nothing has been written."
    )]
    ReleaseBehindItsStrike {
        track: usize,
        tick: u32,
        channel: u8,
        pitch: u8,
    },

    #[error(
        "on track {track}, at tick {tick}, this Edit Set placed a {state} on channel {channel} \
         behind a note it governs there. Those notes would sound under the state the channel held \
         before, while inspect reports the one the Edit asked for. That is a fault in battuta \
         rather than in your Take or your Edit Set; nothing has been written."
    )]
    StateBehindItsStrikes {
        track: usize,
        tick: u32,
        channel: u8,
        state: String,
    },

    #[error(
        "on track {track}, at tick {tick}, this Edit Set placed a preparation behind its reader \
         on channel {channel} ({pair:?}). That is a fault in battuta; nothing has been written."
    )]
    PreparationBehindItsReader {
        track: usize,
        tick: u32,
        channel: u8,
        pair: crate::rank::RankedPairKind,
    },

    #[error(
        "on track {track}, at tick {tick}, the strike of pitch {pitch} on channel {channel} \
         meets CC{controller}. The cut can silence the strike or the strike can follow \
         the cut; the Edit Set cannot choose an order."
    )]
    StrikeAtCut {
        track: usize,
        tick: u32,
        channel: u8,
        pitch: u8,
        controller: u8,
    },

    #[error("on track {track}, at tick {tick}, the strike of pitch {pitch} on channel {channel} cannot keep its carried Rank against {against:?} ({pair:?})")]
    CarriedStrikeOrder {
        track: usize,
        tick: u32,
        channel: u8,
        pitch: u8,
        against: midly::MidiMessage,
        pair: crate::rank::RankedPairKind,
    },

    #[error(
        "on track {track}, at tick {tick}, this Edit Set placed a {first} and then a {second} on \
         channel {channel} at one position, and they came out in the other order. The Edit Set \
         asked for the second one last, so the second one is what the channel should hold there, \
         and it would hold the first. That is a fault in battuta rather than in your Take or your \
         Edit Set; nothing has been written."
    )]
    StatesOutOfOrder {
        track: usize,
        tick: u32,
        channel: u8,
        first: String,
        second: String,
    },

    #[error(
        "this passage cannot carry the complete SysEx message with its written packet timing: \
         track {track}, tick {tick}."
    )]
    PassageCannotCarrySysEx { track: usize, tick: u32 },

    #[error(
        "the passage from tick {start} to bar line {end} is longer than a Take can hold. \
         Choose a shorter range."
    )]
    PassageTooLong { start: u32, end: u64 },

    #[error(
        "padding the final Bar would extend a pedal-held voice on channel {channel}, pitch {pitch}, \
         struck on track {note_track} at tick {strike} and sounding until track {end_track} ends \
         the Take at tick {end_tick}. Play the whole Take to hear the voice end there."
    )]
    PassagePaddingWouldExtendVoice {
        note_track: usize,
        strike: u32,
        channel: u8,
        pitch: u8,
        end_track: usize,
        end_tick: u32,
    },

    #[error(
        "the passage would reactivate the Channel Prefix for channel {channel} at tick {prefix_tick} on track {track}, \
         changing the scope of the Instrument Name at tick {tick}. Play the whole Take or include the event that ends the prefix."
    )]
    PassageWouldReactivateChannelPrefix {
        track: usize,
        tick: u32,
        prefix_tick: u32,
        channel: u8,
    },

    #[error(
        "the passage would omit an earlier strike and leave the release on track {release_track} \
         and the strike on track {strike_track} at tick {tick}, channel {channel}, pitch {pitch}, \
         with no Rank between them. Include the earlier strike or choose a different passage."
    )]
    PassageWouldUnrankReleaseAndStrike {
        release_track: usize,
        strike_track: usize,
        tick: u32,
        channel: u8,
        pitch: u8,
    },

    #[error(
        "a passage would lose the order between SysEx at tick {sysex_tick} on track {sysex_track} \
         and {against:?} at tick {other_tick} on track {other_track}"
    )]
    PassageWouldLoseSysExOrder {
        sysex_track: usize,
        sysex_tick: u32,
        other_track: usize,
        other_tick: u32,
        against: SysExOrderAgainst,
    },

    #[error(
        "this passage would inherit a {state} for channel {channel} from tick {from} on track \
         {stating}, and track {sounding} carries {against} of that channel at tick {at}, where \
         the passage begins. The Take orders those two by Tick. The passage puts both at its \
         first Tick, and a Rank orders events within one track — these are on two, so the \
         passage would state no order between them where the Take stated one, and a synthesiser \
         would meet them either way round. Nothing has been written.\n\
         \n\
         Ask for a passage beginning where track {sounding} carries no {against} of channel \
         {channel}, or state the {state} on track {sounding}, which carries them."
    )]
    PassageWouldLoseAnOrder {
        stating: usize,
        sounding: usize,
        from: u32,
        at: u32,
        channel: u8,
        state: &'static str,
        against: &'static str,
    },

    #[error(
        "this passage would put {state} value {first_value} from tick {first_tick} on track \
         {first_track} and value {second_value} from tick {second_tick} on track {second_track} \
         at its first Tick. The Take orders those statements by Tick. On different tracks the \
         passage would state no order between them, leaving different values possible. \
         Nothing has been written.\n\
         \n\
         Play the whole Take, or choose a passage that does not collapse these statements."
    )]
    PassageWouldLoseStateOrder {
        state: String,
        first_track: usize,
        first_tick: u32,
        first_value: i32,
        second_track: usize,
        second_tick: u32,
        second_value: i32,
    },

    #[error(
        "this passage would put CC{controller} on channel {channel} from tick {stated_tick} on \
         track {stated_track} and Reset All Controllers from tick {reset_tick} on track \
         {reset_track} at its first Tick. The Take orders them by Tick. On different tracks the \
         passage would state no order between them, leaving a value or reset possible. \
         Nothing has been written.\n\n\
         Play the whole Take, or choose a passage that does not collapse these events."
    )]
    PassageWouldLoseControllerResetOrder {
        controller: u8,
        channel: u8,
        stated_track: usize,
        stated_tick: u32,
        reset_track: usize,
        reset_tick: u32,
    },

    #[error(
        "at tick {tick}, after this Edit Set, track {stating} and track {stated} leave a {state} \
         for channel {channel} unordered against Reset All Controllers. The file states no order \
         between these tracks, leaving a value or reset possible. Nothing has been written.\n\n\
         Move the statement to another Tick or resolve the other track's final state. If you \
         know what you are doing here, name the affected Controller site: \
         --allow-unranked t{stating}:c{channel}:s{tick}"
    )]
    ControllerUnrankedAgainstReset {
        stating: usize,
        stated: usize,
        tick: u32,
        channel: u8,
        state: String,
    },

    #[error(
        "--allow-unranked {0} is not a site. A site is a track, a channel and a tick, in that \
         order and spelled as a note's identity spells them: t2:c0:s1920."
    )]
    UnrankedSiteMalformed(String),

    #[error(
        "at tick {tick}, this Edit Set leaves a {state} for channel {channel} on track {stating}, \
         while track {sounding} strikes that channel at the same tick. A Rank orders events within \
         one track; these are on two, and the file states no order between them, so which one a \
         synthesiser meets first is not something your Take says. Those notes would sound under \
         either state depending on the player. Nothing has been written.\n\
         \n\
         State it on track {sounding}, which carries those notes, or at a tick where channel \
         {channel} strikes nothing. For a note Edit, move the strike to a tick without this \
         cross-track statement. If you know what you are doing here, name the site: \
         --allow-unranked t{stating}:c{channel}:s{tick}"
    )]
    StateUnrankedAgainstNotes {
        stating: usize,
        sounding: usize,
        tick: u32,
        channel: u8,
        state: String,
    },

    #[error(
        "causal events on tracks {stating} and {against} at tick {tick}, channel {channel}, have no Rank between them ({name})",
        name = .pair.named()
    )]
    CausalPairUnranked {
        tick: u32,
        channel: u8,
        stating: usize,
        against: usize,
        pair: crate::rank::RankedPairKind,
    },

    #[error(
        "at tick {tick}, after this Edit Set, track {stating} states a {state} for channel {channel} \
         with value {asked}, while track {stated} states the same thing there and says {carried}. \
         A Rank orders events within one track; these are on two, and the file states no order \
         between them, so the channel would end up on either value depending on the player. \
         Nothing has been written.\n\
         \n\
         Change the statement on track {stated} as well, or take it away, or put yours at a tick \
         that one does not share. If you know what you are doing here, name the site: \
         --allow-unranked t{stating}:c{channel}:s{tick}"
    )]
    StatesUnrankedAgainstEachOther {
        stating: usize,
        stated: usize,
        tick: u32,
        channel: u8,
        state: String,
        asked: u8,
        carried: u8,
    },

    #[error(
        "apply never writes in place: -o {0} names the input Take. One file has as many names as \
         something has given it, and a symlink or a second hard link to your input is still your \
         input. Choose an output that does not already name it."
    )]
    WriteInPlace(PathBuf),

    #[error("apply never writes in place: -o {output} names the Edit Set {input}. Choose a separate output.")]
    ApplyOverEditSet { output: PathBuf, input: PathBuf },

    #[error("{}", TRACK_END_REQUIREMENT)]
    DeriveInvalidTrackEnds {
        differences: Vec<crate::derive::UnreachableDifference>,
    },

    #[error("{}", TRACK_END_REQUIREMENT)]
    DeriveInvalidInputTrackEnds {
        differences: Vec<crate::derive::UnreachableDifference>,
        before: Vec<crate::derive::UnreachableDifference>,
        after: Vec<crate::derive::UnreachableDifference>,
    },

    #[error("the target PPQ cannot be rescaled by an integer factor")]
    DeriveInexactPpq {
        before_ppq: u16,
        after_ppq: u16,
        difference: crate::derive::UnreachableDifference,
    },

    #[error("a target event cannot be placed at the source PPQ")]
    DerivePpqTick {
        rescaling: crate::derive::Rescaling,
        difference: crate::derive::UnreachableDifference,
        reason: crate::derive::PpqTickRefusal,
    },

    #[error("{source}")]
    DeriveAfterRescaling {
        rescaling: crate::derive::Rescaling,
        #[source]
        source: Box<Error>,
    },

    #[error("the shared note correspondence keeps these strike pitches. Its replay cannot exchange them across the sostenuto.")]
    DeriveMatchedStrikeOrder {
        differences: Vec<crate::derive::UnreachableDifference>,
    },

    #[error("some differences cannot be reached by the Edit Set language")]
    DeriveUnreachable {
        differences: Vec<crate::derive::UnreachableDifference>,
    },

    #[error("the derived Edit Set did not reproduce the target Take (verification defect)")]
    DeriveVerificationFailed {
        differences: Vec<crate::derive::UnreachableDifference>,
    },

    #[error("the derived Edit Set could not be replayed: {source}")]
    DeriveReplayFailed {
        differences: Vec<crate::derive::UnreachableDifference>,
        #[source]
        source: Box<Error>,
    },

    #[error("derive never writes in place: -o {0} names one of its input Takes")]
    DeriveWriteInPlace(PathBuf),

    #[error(
        "combine takes exactly two Alternatives and the common Take they were both made from; \
         {0} were given"
    )]
    CombineNeedsTwoSides(usize),

    #[error(
        "combine never writes in place: -o {0} names one of its inputs. One file has as many \
         names as something has given it, and a symlink or a second hard link to an input is \
         still that input. Choose an output that names none of them."
    )]
    CombineOverInput(PathBuf),

    #[error("side {side} ({take}) failed replay on the common Take: {source}")]
    SourceReplayFailed {
        side: usize,
        take: PathBuf,
        #[source]
        source: Box<Error>,
    },

    #[error(
        "side {side} ({take}) is not what its Edit Set makes of the common Take: replaying the \
         Edit Set gives different events, so the account it offers cannot be trusted and nothing \
         has been read from it. Nothing has been written. Supply the Edit Set that made this \
         Take, or the Take that this Edit Set makes."
    )]
    SourceEvidenceMismatch { side: usize, take: PathBuf },

    #[error("{}", edit_outside_combination(*side, take, *edit, None))]
    EditOutsideCombination {
        side: usize,
        take: PathBuf,
        edit: usize,
    },

    #[error("{}", edit_outside_combination(*side, take, *edit, Some(*kind)))]
    TempoEditOutsideCombination {
        side: usize,
        take: PathBuf,
        edit: usize,
        kind: &'static str,
    },

    #[error(
        "the two Alternatives demand different things of the same note, in {} place(s). Neither \
         is chosen and none is settled by arithmetic, so nothing has been written. Narrow one \
         side's Edit Set until the two no longer ask different things of one note, and combine \
         again.",
        .0.len()
    )]
    Conflicts(Vec<crate::combine::Conflict>),

    #[error(
        "the two Alternatives write {} pair(s) of events at one Tick in opposite orders, where \
         the order is a claim the file makes — one `mid diff` would report between them. \
         Nothing has been written. Narrow one side's Edit Set so that only one of them places \
         that pair, and combine again.",
        .0.len()
    )]
    OrderContradiction(Vec<crate::combine::OrderContradiction>),

    #[error(
        "each Alternative is sound and the two cannot be made together: {0} This was found \
         building the combined Take and is reported as found, which is not a claim that nothing \
         else stands in the way. Nothing has been written."
    )]
    CoreInvalid(#[source] Box<Error>),

    #[error(
        "on track {track}, at tick {tick}, the orders the common Take and the two Alternatives \
         establish go round in a circle, so no order satisfies them all. That is a fault in \
         battuta rather than in your Takes or your Edit Sets; nothing has been written."
    )]
    CombinedRanksCircular { track: usize, tick: u32 },

    #[error("combined_release_order")]
    CombinedReleaseOrder {
        tick: u32,
        first: crate::NoteId,
        second: crate::NoteId,
        via: Vec<crate::NoteId>,
    },

    #[error("combined_release_changed")]
    CombinedReleaseChanged(crate::NoteId),

    #[error("combined_shared_channel_release_order")]
    CombinedSharedChannelReleaseOrder {
        first: crate::NoteId,
        second: crate::NoteId,
    },

    #[error(
        "at tick {tick}, notes {first} and {second} would release with different messages on the same channel and pitch across tracks. The Take gives these releases no order."
    )]
    CombinedSharedChannelReleaseCoincidence {
        tick: u32,
        first: crate::NoteId,
        second: crate::NoteId,
    },

    #[error(
        "no Rig configured. Pass --rig <soundfont.sf2>, or set BATTUTA_SOUNDFONT to a soundfont \
         path.\n\
         \n\
         No soundfont yet? GeneralUser GS, by S. Christian Collins, is the bank this project is \
         developed against: all 128 General MIDI melodic presets, and a real grand piano at \
         program 0. The bank is named rather than linked so that the recipe outlives any one \
         download page.\n\
         \n\
         Not the demo bank that arrives beside fluid-synth — it holds no piano at all, so a Take \
         stating no program renders as bells. It makes sound, which is exactly what makes it the \
         worse failure.\n\
         \n\
         battuta never picks a soundfont for you: an audition heard through a Rig you did not \
         choose is a judgement you cannot trust."
    )]
    NoRig,

    #[error("the Rig's soundfont {0} does not exist")]
    RigMissing(PathBuf),

    #[error("the Rig's soundfont {0} is a MIDI file. Choose a SoundFont for the Rig.")]
    SoundfontIsMidi(PathBuf),

    #[error("cannot prepare a private copy of the Take {path}: {source}")]
    TakeSnapshotUnwritable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("cannot prepare a private copy of the Rig's soundfont {path}: {source}")]
    SoundfontSnapshot {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("{path} declares {declared} tracks and contains {actual}. The Rig needs the written count to match the Take.")]
    RigTrackCount {
        path: PathBuf,
        declared: usize,
        actual: usize,
    },

    /// Legacy Rig track-count refusal (#132, #145).
    #[error("{path} contains {tracks} tracks. FluidSynth {version} cannot load that track count.")]
    RigCannotReadTrackCount {
        path: PathBuf,
        tracks: usize,
        version: String,
    },

    #[error(
        "the passage could not be written to a temporary file: {0}. A Bar range is played from \
         a temporary Take, never from one written beside your own files, so playing one needs a \
         writable temporary directory."
    )]
    PassageUnwritable(#[source] std::io::Error),

    #[error("fluidsynth is not on PATH. Install it — on macOS, `brew install fluid-synth`.")]
    NoFluidsynth,

    #[error("fluidsynth is on PATH but could not be started: {0}")]
    FluidsynthUnusable(#[source] std::io::Error),

    #[error("fluidsynth failed: {0}")]
    FluidsynthFailed(std::process::ExitStatus),

    #[error("fluidsynth could not finish writing the audio for {0}.")]
    FluidsynthAudioWriteFailed(PathBuf),

    #[error(
        "render never writes over what it reads: -o {output} names {input}. One file has as many \
         names as something has given it, and a symlink or a second hard link to it is still it. \
         Choose an output that does not already name it."
    )]
    RenderOverInput { output: PathBuf, input: PathBuf },

    #[error(
        "`fluidsynth --version` did not say which version it is, so battuta could not \
         identify the runtime in use. It answered: {0:?}"
    )]
    FluidsynthVersionUnreadable(String),

    #[error(
        "fluidsynth reported success but did not write a WAV file, so there is nothing to \
         attribute and nothing has been written to {0}."
    )]
    RenderNotWav(PathBuf),

    #[error("fluidsynth wrote an incomplete WAV for {0}: the RIFF or chunk lengths disagree with the file size.")]
    RenderIncompleteWav(PathBuf),
}

fn edit_outside_combination(side: usize, take: &Path, edit: usize, kind: Option<&str>) -> String {
    let kind = match kind {
        Some(kind) => format!("is `{kind}`, a kind"),
        None => String::from("is of a kind"),
    };
    format!(
        "side {side} ({}): Edit {edit} of its Edit Set, counted from 0, {kind} \
         combine does not take up in this release; `mid combine --help` names the kinds it does. \
         Nothing has been written. Leave that Edit out of the Alternative and apply it to the \
         combined Take afterwards. If the Edit addresses a note, inspect the combined Take and \
         compare it with the original Alternative to find the intended note. Address it by its ID \
         in the combined Take. If the note was deleted or cannot be told apart, leave the Edit out.",
        take.display(),
    )
}

fn time_signature_denominator(power: u8) -> String {
    1u128
        .checked_shl(u32::from(power))
        .map_or_else(|| format!("2^{power}"), |value| value.to_string())
}

pub type Result<T> = std::result::Result<T, Error>;
