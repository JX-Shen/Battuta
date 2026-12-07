//! How `mid` writes down where a note is and what it is called.
//!
//! The library decides which Bar a Tick falls in and which note a pitch is; this
//! decides that they read as `bar 5 beat 1` and `F#4`. The same cut as ADR-0005,
//! applied twice more: the fact is `battuta`'s, the sentence is `mid`'s.
//!
//! `names` says which note, and `note` is that plus how hard it was struck and
//! how long it lasts; `listed` is `note` for a line that ends with the
//! identity. Every note line `inspect` and `diff` print is built out of these
//! cells, so the two commands cannot drift into two vocabularies for the same
//! thing. They surround it differently — a listing ends with the identity an
//! Edit Set copies, a diff opens with what became of the note — and a diff row
//! describing a change stops at `names`, because the fields it goes on to talk
//! about are the ones `note` would have printed.
//!
//! Not `render`: that is `mid render`'s module, which turns a Take into audio.
//! `wording` is ADR-0005's own word for what this does.

use battuta::{
    Bank, BankByte, BankValue, BarPositions, BendDifference, BendSide, Controller,
    ControllerDifference, ControllerSide, ElapsedTimes, Note, Program, ProgramDifference,
    StatedController, StatedProgram, TempoDifference, TempoSide,
};

pub type TrackNameBytes = [Vec<battuta::TrackNameBytes>];

#[derive(Clone, Copy, Default)]
pub struct TrackNames<'a> {
    pub before: &'a TrackNameBytes,
    pub after: &'a TrackNameBytes,
}

impl<'a> TrackNames<'a> {
    pub fn in_take(names: &'a TrackNameBytes) -> Self {
        Self {
            before: names,
            after: names,
        }
    }

    pub fn json(self, report: &impl serde::Serialize) -> String {
        if self.before.iter().chain(self.after).all(Vec::is_empty) {
            return crate::json(report);
        }
        let mut payload = serde_json::to_value(report).expect("battuta's own types serialise");
        self.attach_bytes(&mut payload);
        crate::json(&payload)
    }

    /// Put each lossy name's original bytes beside the corresponding track names.
    fn attach_bytes(self, payload: &mut serde_json::Value) {
        match payload {
            serde_json::Value::Array(items) => {
                for item in items {
                    self.attach_bytes(item);
                }
            }
            serde_json::Value::Object(row) => {
                for (key, value) in row.iter_mut() {
                    let names = match key.as_str() {
                        "before" | "removed" => Self::in_take(self.before),
                        "after" | "added" => Self::in_take(self.after),
                        _ => self,
                    };
                    names.attach_bytes(value);
                }
                for key in ["track", "against_track"] {
                    let Some(track) = row.get(key).and_then(|value| value.as_u64()) else {
                        continue;
                    };
                    for (prefix, names) in [
                        ("", self.before),
                        ("before_", self.before),
                        ("after_", self.after),
                    ] {
                        let bytes = bytes_for_track(names, track as usize);
                        if !bytes.is_empty() && row.contains_key(&format!("{prefix}{key}_names")) {
                            row.insert(
                                format!("{prefix}{key}_name_bytes"),
                                serde_json::json!(bytes),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn bytes_for_track(names: &TrackNameBytes, track: usize) -> &[battuta::TrackNameBytes] {
    names.get(track).map_or(&[], Vec::as_slice)
}

pub fn bar_grid_assumption(assumption: &battuta::bars::BarGridAssumption) -> String {
    format!(
        "Bar positions assume bb = {} (notated thirty-second notes per MIDI quarter).",
        assumption.assumed_bb
    )
}

/// What a Take's Ticks are read against: its Bar lines where it derives them,
/// and its Elapsed time where it states the tempos for one — #73.
pub struct Readings<'a> {
    pub bars: Option<BarPositions>,
    pub elapsed: Option<ElapsedTimes>,
    pub track_names: TrackNames<'a>,
    /// Whether `at` has given any Tick an Elapsed time yet.
    gave_elapsed: std::cell::Cell<bool>,
}

impl<'a> Readings<'a> {
    pub fn of(take: &battuta::Take) -> Self {
        Readings {
            bars: take.bar_positions(),
            elapsed: take.elapsed_times().ok(),
            track_names: TrackNames::default(),
            gave_elapsed: std::cell::Cell::new(false),
        }
    }

    pub fn with_track_names(mut self, track_names: TrackNames<'a>) -> Self {
        self.track_names = track_names;
        self
    }

    /// Nothing to read a Tick against, so that every Tick is printed as itself.
    pub fn none(track_names: TrackNames<'a>) -> Self {
        Readings {
            bars: None,
            elapsed: None,
            track_names,
            gave_elapsed: std::cell::Cell::new(false),
        }
    }

    /// Whether any row worded so far carries an Elapsed time.
    pub fn gave_elapsed(&self) -> bool {
        self.gave_elapsed.get()
    }
}

/// Where a Tick is: musically if the Take says enough to tell, and in Ticks
/// otherwise, with the Elapsed time beside the Tick where the Take states the
/// tempos for one — #73.
///
/// The fallback is not a lesser answer. Ticks are the truth and a Bar is the
/// derived view, so a Take that states no time signature is reported in the
/// units it actually has. What it must not do is refuse — see `Take::bar_lines`.
/// A row whose Tick has no Elapsed time says nothing about it; `mid info` says
/// why, once.
///
/// Not `position`, although a Position is what it usually returns. `GLOSSARY.md`
/// admits **Position** past **Tick**'s avoid list on the grounds that a Position
/// is a reading of a Tick and never a Tick under another word — and this is the
/// one function that would have made that false, by answering `tick 8640` to a
/// question spelled `position`. `at` is true of both answers and claims neither.
pub fn at(readings: &Readings, tick: u32) -> String {
    match readings.bars.and_then(|bars| bars.position_of(tick)) {
        Some(at) if at.ticks_into_beat == 0 => format!("bar {} beat {}", at.bar, at.beat),
        Some(at) => format!("bar {} beat {}+{}", at.bar, at.beat, at.ticks_into_beat),
        None => match readings
            .elapsed
            .as_ref()
            .and_then(|times| times.elapsed_at(tick).ok())
        {
            Some(elapsed) => {
                readings.gave_elapsed.set(true);
                format!("tick {tick} ({})", elapsed_time(elapsed))
            }
            None => format!("tick {tick}"),
        },
    }
}

/// An Elapsed time as a player's counter shows it: `0:05.67`, `75:03.20`.
/// Hundredths, truncated rather than rounded — #73.
pub fn elapsed_time(elapsed: std::time::Duration) -> String {
    let hundredths = elapsed.as_millis() / 10;
    format!(
        "{}:{:02}.{:02}",
        hundredths / 6000,
        hundredths / 100 % 60,
        hundredths % 100
    )
}

/// How long a Take with no Bars lasts, or why that cannot be said, which is
/// the reason for every row of `inspect` and `diff` without one — #73.
pub fn take_elapsed(times: &battuta::ElapsedTimes, length_ticks: u32) -> String {
    use battuta::NoElapsedTime;
    match times.elapsed_at(length_ticks) {
        Ok(elapsed) => elapsed_time(elapsed),
        Err(NoElapsedTime::NoTempo) => "no elapsed time: no tempo stated".to_string(),
        Err(NoElapsedTime::TempoStartsLate { at }) => {
            format!("no elapsed time: no tempo stated until tick {at}")
        }
        Err(NoElapsedTime::TempoIndeterminate { from }) => {
            format!("elapsed time stops at tick {from}: the tempo there is indeterminate")
        }
        Err(NoElapsedTime::ZeroTempo { from: 0 }) => {
            "no elapsed time: the opening tempo is zero".to_string()
        }
        Err(NoElapsedTime::ZeroTempo { from }) => {
            format!("elapsed time stops at tick {from}: the tempo there is zero")
        }
        Err(_) => "no elapsed time".to_string(),
    }
}

/// A pitch by name: `F#4`, `A2`, `C-1`.
///
/// ASCII, not `♯`. This output is meant to be pasted — into an Edit Set beside
/// the identity on the same line, into a message to an agent, into an issue —
/// and a sharp sign survives fewer of those journeys than it is worth.
pub fn pitch(pitch: u8) -> String {
    let name = battuta::pitch_name(pitch);
    let accidental = if name.sharp { "#" } else { "" };
    format!("{}{}{}", name.letter, accidental, name.octave)
}

/// Which track, and every name it states: `track 3`, `track 3 "viola"`, or
/// `track 3 "Violin" "Vln I"` for a track stating two, in written order.
///
/// Quoted as the file has it, never trimmed or improved — an empty name prints
/// as `""` and a `control track` as itself. The quotation is Rust's, so a quote
/// mark or a control character inside a name is escaped rather than allowed to
/// end the quotation or break the row. Only ever beside a track's number, never
/// on a channel's row. See #61.
fn track(number: usize, names: &[String], bytes: &TrackNameBytes) -> String {
    match names {
        [] => format!("track {number}"),
        names => format!(
            "track {number} {}",
            quoted(names, bytes_for_track(bytes, number))
        ),
    }
}

/// Every name a track states, each quoted, in written order: `"Violin" "Vln I"`.
/// The one place a track's names are quoted (#61).
fn quoted(names: &[String], bytes: &[battuta::TrackNameBytes]) -> String {
    use std::fmt::Write as _;
    let mut bytes = bytes.iter().peekable();
    names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            if let Some(raw) = bytes.next_if(|raw| raw.name_index == index) {
                let mut escaped = String::from("\"");
                for byte in &raw.bytes {
                    let _ = write!(escaped, "\\x{byte:02X}");
                }
                escaped.push('"');
                escaped
            } else {
                format!("{name:?}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The cells that *name* a note on a line that does not print its identity:
/// where it is, whose part it is on, which channel, and what it is called — one
/// note and no other. A `diff` row is such a line.
///
/// These are the components of the identity, each in its own spelling, the
/// channel included (#66). Velocity and duration are not part of an identity at
/// all, which is why they are not here — they are properties of the note a diff
/// talks *about*, not part of pointing at it.
///
/// `among` is how many notes share this one's address in the Take being
/// described. Where it is more than one the cells above cannot name a note,
/// because the notes collide on every one of them, and the occurrence index is
/// all that separates them. It has no musical name, so it is spelled the way
/// the identity spells it: `E4 n1` is the note `inspect` lists as
/// `t1:c0:p64:s960:n1`.
pub fn names(
    readings: &Readings,
    track_names: &TrackNameBytes,
    note: &Note,
    among: usize,
) -> Vec<String> {
    let mut called = pitch(note.pitch);
    if among > 1 {
        called.push_str(&format!(" n{}", note.occurrence));
    }
    vec![
        at(readings, note.start),
        track(note.track, &note.track_names, track_names),
        channel(note.channel),
        called,
    ]
}

/// One note, described: what names it, then how hard it was struck and how long
/// it lasts. What `diff` says of a note that arrived or left.
///
/// It never needs the disambiguator `names` can add: the row says how loud and
/// how long the note is, which is what tells two notes at one address apart
/// when they differ at all.
pub fn note(readings: &Readings, track_names: &TrackNameBytes, note: &Note) -> Vec<String> {
    let mut row = names(readings, track_names, note, 1);
    row.extend(struck(note));
    row
}

/// One note as `inspect` lists it: `note` without the channel, because the
/// listing ends every line with the identity, which carries it and points at
/// the note on its own.
pub fn listed(
    readings: &Readings,
    note: &Note,
    release: Option<battuta::note::NoteRelease>,
) -> Vec<String> {
    let mut row = vec![
        at(readings, note.start),
        track(note.track, &note.track_names, readings.track_names.before),
        pitch(note.pitch),
    ];
    let [velocity, mut duration] = struck(note);
    if let Some(release) = release.and_then(release_reading) {
        duration.push_str(", ");
        duration.push_str(&release);
    }
    row.extend([velocity, duration]);
    row
}

fn release_reading(release: battuta::note::NoteRelease) -> Option<String> {
    use battuta::note::NoteRelease;
    match release {
        NoteRelease::NoteOff { velocity } => Some(format!("release velocity {velocity}")),
        NoteRelease::VelocityZeroNoteOn => Some("release velocity-0 NoteOn".to_string()),
        _ => None,
    }
}

fn struck(note: &Note) -> [String; 2] {
    [
        format!("velocity {}", note.velocity),
        format!("duration {}", note.duration),
    ]
}

/// How many notes struck before a passage are still sounding as it begins —
/// the ones its listing leaves out (#67).
pub fn held_in(count: usize) -> String {
    if count == 1 {
        "1 note started earlier sounds into this passage, not listed".to_string()
    } else {
        format!("{count} notes started earlier sound into this passage, not listed")
    }
}

pub fn held_in_indeterminate(notes: &[battuta::NoteId]) -> String {
    let notes = notes
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("earlier notes may still be sounding: {notes}")
}

/// Print rows as columns, each as wide as the widest thing in it.
///
/// A row's last cell sets no width, and is never padded. That is what lets rows
/// of different shapes share a table: `diff` describes a changed note in one
/// trailing sentence where it describes an added one in four aligned columns,
/// and the sentence does not stretch the columns the other rows line up on.
pub fn table(rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        for (column, cell) in row.iter().enumerate().take(row.len().saturating_sub(1)) {
            if widths.len() <= column {
                widths.resize(column + 1, 0);
            }
            widths[column] = widths[column].max(cell.chars().count());
        }
    }

    for row in rows {
        let mut line = String::new();
        for (column, cell) in row.iter().enumerate() {
            if column > 0 {
                line.push_str("  ");
            }
            line.push_str(cell);
            if column + 1 < row.len() {
                let width = widths.get(column).copied().unwrap_or(0);
                for _ in cell.chars().count()..width {
                    line.push(' ');
                }
            }
        }
        println!("{line}");
    }
}

/// Which channel, as the format counts them.
///
/// Counted from zero, because that is the number in the file and the number in
/// every identity `inspect` prints. General Midi's documentation counts the same
/// channels from one, so its percussion channel is 10 there and 9 here; where
/// that matters it is said in words rather than by renumbering, since a number
/// that disagreed with the identity beside it would be worse than a number a
/// reader has to shift.
pub fn channel(channel: u8) -> String {
    format!("channel {channel}")
}

/// Which of the two Takes puts a ranked pair in the order the rule calls
/// correct.
///
/// Reports the site summaries and each changed state/note relation. See #33.
///
/// It says *the rule* and not *right*. ADR-0008's rule is what a Take this
/// project writes obeys; a Take that arrived the other way round is the author's
/// (ADR-0003), and `mid` reports the disagreement rather than grading it.
pub fn rank_difference(names: TrackNames, difference: &battuta::RankDisagreement) -> String {
    let mut text = if difference.pair.has_placement_convention() {
        match (difference.before_is_correct, difference.after_is_correct) {
            (true, false) => "before follows the rule, after does not",
            (false, true) => "after follows the rule, before does not",
            (false, false) => "neither follows the rule",
            (true, true) => "both follow the rule",
        }
    } else {
        "no placement convention"
    }
    .to_string();
    use battuta::rank::RankRelationChange;
    use battuta::RankedPairKind;

    for relation in &difference.relations {
        match relation {
            RankRelationChange::StatementNote {
                statement,
                before_note,
                after_note,
                before_state_first,
                after_state_first,
            } => {
                let (state, event) = match difference.pair {
                    RankedPairKind::ProgramBeforeStrike => ("program", "strike"),
                    RankedPairKind::DamperAfterRelease => ("CC64", "release"),
                    RankedPairKind::AllSoundOffAndStrike => ("CC120", "strike"),
                    RankedPairKind::AllNotesOffAndStrike => ("CC123", "strike"),
                    RankedPairKind::SostenutoAndStrike => ("CC66", "strike"),
                    RankedPairKind::PortamentoAndStrike => ("CC65", "strike"),
                    RankedPairKind::SostenutoAndRelease => ("CC66", "release"),
                    RankedPairKind::ReleaseAndStrike => ("release", "strike"),
                    _ => unreachable!("this pair has two statements"),
                };
                let direction = |state_first| {
                    if state_first {
                        "state before note"
                    } else {
                        "state after note"
                    }
                };
                let note = if before_note == after_note {
                    before_note.to_string()
                } else {
                    format!("{before_note} -> {after_note}")
                };
                let mode;
                let state = if let Some(number) = statement.controller {
                    mode = format!("CC{number}");
                    &mode
                } else {
                    state
                };
                let statement = rank_statement(names, statement, state);
                text.push_str(&format!(
                    "; {statement} vs {event} {note}: {} -> {}",
                    direction(*before_state_first),
                    direction(*after_state_first),
                ));
            }
            RankRelationChange::Statements {
                statement,
                other_statement,
                before_statement_first,
                after_statement_first,
            } => {
                use battuta::rank::RankedStatementKind;
                let describe = |stated: &battuta::rank::RankedStatement| {
                    let label = match (stated.controller, stated.kind, stated.key) {
                        (Some(number), _, _) => format!("CC{number}"),
                        (_, Some(RankedStatementKind::Bend), _) => "bend".to_string(),
                        (_, Some(RankedStatementKind::Release), _) => "release".to_string(),
                        (_, Some(RankedStatementKind::Strike), _) => "strike".to_string(),
                        (_, Some(RankedStatementKind::ChannelPressure), _) => {
                            "channel pressure".to_string()
                        }
                        (_, Some(RankedStatementKind::PolyphonicPressure), Some(key)) => {
                            format!("polyphonic pressure for key {key}")
                        }
                        _ => "program".to_string(),
                    };
                    rank_statement(names, stated, &label)
                };
                let first = describe(statement);
                let second = describe(other_statement);
                let direction = |statement_first| {
                    if statement_first {
                        "first before second"
                    } else {
                        "second before first"
                    }
                };
                text.push_str(&format!(
                    "; {first} vs {second}: {} -> {}",
                    direction(*before_statement_first),
                    direction(*after_statement_first),
                ));
            }
            _ => unreachable!("unknown Rank relation in this version"),
        }
    }
    text
}

/// One track named by both Takes (#61).
fn track_in_both(number: usize, before: &[String], after: &[String], names: TrackNames) -> String {
    let before = (before, bytes_for_track(names.before, number));
    let after = (after, bytes_for_track(names.after, number));
    if before == after {
        track(number, before.0, names.before)
    } else {
        let names = |(names, bytes): (&[String], &[battuta::TrackNameBytes])| {
            if names.is_empty() {
                "unnamed".to_string()
            } else {
                quoted(names, bytes)
            }
        };
        format!("track {number} {} -> {}", names(before), names(after))
    }
}

fn rank_statement(
    names: TrackNames,
    statement: &battuta::rank::RankedStatement,
    label: &str,
) -> String {
    let named = track_in_both(
        statement.track,
        &statement.before_track_names,
        &statement.after_track_names,
        names,
    );
    let key = if matches!(
        statement.kind,
        Some(
            battuta::rank::RankedStatementKind::Release
                | battuta::rank::RankedStatementKind::Strike
        )
    ) {
        format!(" of pitch {}", statement.key.expect("release has a key"))
    } else {
        String::new()
    };
    format!(
        "{named} {label}{key} {} occurrence {}",
        statement.value, statement.occurrence
    )
}

/// Which of the two Takes leaves a site with no order to read.
pub fn unranked_site(site: &battuta::UnrankedSite) -> String {
    match (site.in_before, site.in_after) {
        (true, true) => "neither states an order between the tracks".to_string(),
        (true, false) => "before states no order between the tracks".to_string(),
        _ => "after states no order between the tracks".to_string(),
    }
}

/// Which Program, with what General Midi calls it.
///
/// The label is load-bearing. A pitch name is a claim about the file's own
/// semantics — pitch 66 is F#4 in every Take — but a program name is a claim
/// about *which bank is loaded*, and the bank is the Rig. An unlabelled `violin`
/// would be a Rig fact printed by a command that reports only the Piece, which
/// is the confusion `CHARTER.md` opens by refusing. `GM violin` says whose word
/// it is; `program 40` is what the Piece actually says.
///
/// No name on the drum channel, where a Program selects a kit rather than an
/// instrument: program 40 there is not a violin, and General Midi's melodic list
/// is not a list of what it is. The number stands alone rather than being
/// glossed wrongly.
///
/// `None` is a Take that states no Program for this channel, which is never
/// printed as program 0 — see #12.
pub fn program(on_channel: u8, program: Option<u8>) -> String {
    match program {
        None => "unstated".to_string(),
        Some(program) => format!("program {}", numbered(on_channel, program)),
    }
}

/// A Program as a number and, where there is one to have, its General Midi
/// name: `40 (GM violin)`.
///
/// Without the word `program` in front, for the rows that have already said it.
fn numbered(on_channel: u8, program: u8) -> String {
    match battuta::gm_name(program) {
        Some(name) if on_channel != battuta::GM_PERCUSSION_CHANNEL => {
            format!("{program} (GM {name})")
        }
        _ => program.to_string(),
    }
}

/// The two Programs a channel is on in two Takes: `unstated -> 60 (GM french
/// horn)`.
///
/// Both sides in the same shape, including `unstated`, because that side is a
/// difference like any other and a blank there would read as nothing having been
/// said rather than as the Take saying nothing.
pub fn program_difference(difference: &ProgramDifference) -> String {
    let side = |program: Option<u8>, bank| match program {
        None => "unstated".to_string(),
        Some(program) => with_bank_value(numbered(difference.channel, program), bank),
    };
    format!(
        "{} -> {}",
        side(difference.before, difference.before_bank),
        side(difference.after, difference.after_bank)
    )
}

pub fn program_strike_difference(difference: &battuta::ProgramStrikeDifference) -> String {
    let side = |reading: Option<battuta::ProgramSelection>| match reading {
        None => "unstated".to_string(),
        Some(reading) => with_bank_value(
            program(difference.channel, Some(reading.program)),
            reading.bank,
        ),
    };
    format!(
        "strike {} reads {} -> {}",
        difference.before_note,
        side(difference.before),
        side(difference.after)
    )
}

fn with_bank_value(programme: String, bank: Option<BankValue>) -> String {
    let Some(bank) = bank else { return programme };
    let byte = |value: Option<u8>| value.map_or_else(|| "unstated".to_string(), |n| n.to_string());
    format!(
        "{programme}, Bank MSB {}, LSB {}",
        byte(bank.msb),
        byte(bank.lsb)
    )
}

/// What one channel holds for one Controller: the state a passage begins in.
///
/// `CC11` rather than `controller 11`: `CC` is MIDI's own shorthand, and it is
/// where the attribution for any name printed beside it sits.
/// Show both complete extremes when the passage states another value — #58,
/// under ADR-0009; always disclose incomplete coverage — #42.
///
/// Every reset inside the passage is said beside the extremes, which are values
/// and cannot say it themselves — #63 — and in time order among them (#69).
pub fn controller(readings: &Readings, held: &Controller, inside: bool) -> Vec<String> {
    let mut row = vec![
        channel(held.channel),
        controller_number(held.controller),
        controller_reading(
            readings,
            readings.track_names.before,
            &held.value,
            match held.value {
                battuta::Reading::Reset { at } => {
                    battuta::ResetAt::sources_at(&held.reset_sources, at)
                }
                _ => &[],
            },
        ),
    ];
    let mut said = Vec::new();
    let mut clauses: Vec<(u32, String)> = Vec::new();
    use battuta::ControllerExtreme::{Complete, Incomplete};
    match (held.peak, held.lowest) {
        (
            Complete {
                value: peak,
                at: peak_at,
            },
            Complete {
                value: lowest,
                at: lowest_at,
            },
        ) if inside => clauses.extend([
            (peak_at, format!("peak {peak} at {}", at(readings, peak_at))),
            (
                lowest_at,
                format!("lowest {lowest} at {}", at(readings, lowest_at)),
            ),
        ]),
        (Incomplete, _) | (_, Incomplete) => {
            said.push("peak and lowest not summarised across unranked intervals".to_string())
        }
        _ => {}
    }
    // Every clause, extreme or reset, in time order — #69.
    clauses.extend(held.resets.iter().map(|&tick| {
        (
            tick,
            reset(
                readings,
                tick,
                battuta::ResetAt::sources_at(&held.reset_sources, tick),
            ),
        )
    }));
    said.extend(in_time_order(clauses));
    if !said.is_empty() {
        row.push(said.join(", "));
    }
    row
}

/// Where a Controller reset occurred and what sent it, each by its own name
/// (#63, #158). Two senders at one place are both named: the file does not say
/// which the reading answers to.
pub fn reset(readings: &Readings, tick: u32, sources: &[battuta::ResetSource]) -> String {
    let names: Vec<_> = sources
        .iter()
        .map(|source| match source {
            battuta::ResetSource::ResetAllControllers => "Reset All Controllers",
            battuta::ResetSource::GmSystemOn => "General MIDI System On",
        })
        .collect();
    let said = format!("reset at {}", at(readings, tick));
    if names.is_empty() {
        said
    } else {
        format!("{said} ({})", names.join(" and "))
    }
}

/// A Controller's reading as a cell, a reset naming what sent it.
fn controller_reading(
    readings: &Readings,
    track_names: &TrackNameBytes,
    reading: &battuta::Reading<u8, Option<u8>>,
    sources: &[battuta::ResetSource],
) -> String {
    match reading {
        battuta::Reading::Reset { at } => reset(readings, *at, sources),
        _ => named_state_reading(
            readings,
            track_names,
            reading,
            u8::to_string,
            controller_value,
        ),
    }
}

/// What a Controller candidate holds: a value, or `reset` where the track's
/// last word at that Tick is an applicable reset (#63, #158).
pub fn controller_value(value: &Option<u8>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "reset".to_string(),
    }
}

/// One state reading as a cell: its value, `unstated`, its candidates, or the
/// reset that left it. `candidate` words what a candidate holds, which for a
/// Controller is not the value's own type.
pub fn state_reading<T, C>(
    readings: &Readings,
    reading: &battuta::Reading<T, C>,
    value: impl Fn(&T) -> String,
    candidate: impl Fn(&C) -> String,
) -> String {
    named_state_reading(
        readings,
        readings.track_names.before,
        reading,
        value,
        candidate,
    )
}

fn named_state_reading<T, C>(
    readings: &Readings,
    track_names: &TrackNameBytes,
    reading: &battuta::Reading<T, C>,
    value: impl Fn(&T) -> String,
    candidate: impl Fn(&C) -> String,
) -> String {
    match reading {
        battuta::Reading::Unstated => "unstated".to_string(),
        battuta::Reading::Determinate { value: held } => value(held),
        battuta::Reading::Indeterminate { candidates } => {
            format!(
                "indeterminate ({})",
                state_candidates(track_names, candidates, candidate)
            )
        }
        battuta::Reading::Reset { at } => reset(readings, *at, &[]),
        _ => "unrecognised reading".to_string(),
    }
}

pub fn state_candidates<T>(
    track_names: &TrackNameBytes,
    candidates: &[battuta::Candidate<T>],
    format: impl Fn(&T) -> String,
) -> String {
    candidates
        .iter()
        .map(|candidate| {
            format!(
                "{} from {} at tick {}",
                format(&candidate.value),
                track(candidate.track, &candidate.track_names, track_names,),
                candidate.tick
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn tempo_value(tempo: &battuta::Tempo) -> String {
    let beats = tempo
        .beats_per_minute()
        .map_or_else(|| "undeterminable".to_string(), |beats| beats.to_string());
    format!("{beats} bpm ({} us per quarter)", tempo.micros_per_quarter)
}

pub fn stated_tempo(track_names: &TrackNameBytes, statement: &battuta::StatedTempo) -> Vec<String> {
    vec![
        format!("tick {}", statement.tick),
        track(statement.track, &statement.track_names, track_names),
        "tempo".to_string(),
        tempo_value(&statement.tempo),
    ]
}

pub fn tempo_at(track_names: TrackNames, tempo: &battuta::take::TempoAt) -> String {
    let value = state_reading(
        &Readings::none(track_names),
        &tempo.reading,
        tempo_value,
        tempo_value,
    );
    let tick = tempo.tick;
    match tempo.stated_from {
        Some(from) => format!("tempo at tick {tick}: {value}, stated at tick {from}"),
        None => format!("tempo at tick {tick}: {value}"),
    }
}

pub fn indeterminate_span<T>(
    readings: &Readings,
    address: String,
    interval: &battuta::UnrankedSpan<T>,
    format: impl Fn(&T) -> String,
) -> Vec<String> {
    vec![
        address,
        span(readings, interval.from, interval.until),
        format!(
            "indeterminate: {}",
            state_candidates(readings.track_names.before, &interval.candidates, format)
        ),
    ]
}

pub fn unranked_comparison<T>(
    readings: &Readings,
    address: String,
    interval: &battuta::UnrankedComparison<T>,
    format: impl Fn(&T) -> String,
) -> Vec<Vec<String>> {
    [
        ("before", readings.track_names.before, &interval.before),
        ("after", readings.track_names.after, &interval.after),
    ]
    .into_iter()
    .filter(|(_, _, candidates)| !candidates.is_empty())
    .map(|(side, track_names, candidates)| {
        vec![
            format!("unranked {address}"),
            side.to_string(),
            span(readings, interval.from, interval.until),
            format!(
                "not compared: {}",
                state_candidates(track_names, candidates, &format)
            ),
        ]
    })
    .collect()
}

/// How far a channel is bent where the passage begins, and how far the passage
/// takes it: `channel 0  bend  -2000 (down to -6000 at bar 2 beat 1)`.
///
/// `controller`'s row with the Controller's number left out, because a bend has
/// none: nothing sub-addresses it, so `bend` is the whole of what it is. The
/// word is still in the row rather than left implicit, so that a reader
/// scanning the column meets the same kind of word the Controller rows put
/// there.
///
/// Two excursions: a bend is signed about a centre, so the two directions are
/// two facts and either alone can hide the other. Each is printed only where it
/// went somewhere `value` does not already say — a bend that only rose says
/// only that it rose. Worded by `extremes`, the rule `diff`'s sides follow: one
/// clause per distinct extreme, in time order (#68).
///
/// The signed value, never converted to semitones. Any range stated through
/// RPN 0 stays in the Controller reading. See #44.
pub fn bend(readings: &Readings, held: &battuta::Bend) -> Vec<String> {
    let starting = match &held.value {
        battuta::Reading::Determinate { value } => Some(*value),
        _ => None,
    };
    let mut cell = state_reading(
        readings,
        &held.value,
        |value| value.to_string(),
        |value| value.to_string(),
    );
    match held.extremes {
        battuta::BendExtremes::Incomplete => {
            cell.push_str("; extremes not summarised across unranked intervals")
        }
        battuta::BendExtremes::Complete {
            furthest_down,
            furthest_down_at,
            furthest_up,
            furthest_up_at,
        } => {
            let went = in_time_order(extremes(
                [
                    (furthest_up, furthest_up_at),
                    (furthest_down, furthest_down_at),
                ]
                .map(|(reached, reached_at)| {
                    (Some(reached) != starting).then(|| {
                        (
                            reached_at,
                            format!("{reached} at {}", at(readings, reached_at)),
                        )
                    })
                }),
                None,
            ));
            if !went.is_empty() {
                cell = format!("{cell} ({})", went.join(", "));
            }
        }
    }
    vec![channel(held.channel), "bend".to_string(), cell]
}

pub fn channel_pressure(readings: &Readings, held: &battuta::ChannelPressureAt) -> Vec<String> {
    let value = state_reading(readings, &held.reading, u8::to_string, u8::to_string);
    vec![
        channel(held.channel),
        format!("pressure {value}, stated at tick {}", held.stated_from),
    ]
}

pub fn bend_candidates(
    track_names: &TrackNameBytes,
    candidates: &[battuta::Candidate<i16>],
) -> String {
    state_candidates(track_names, candidates, |value| value.to_string())
}

pub fn unranked_bend(
    readings: &Readings,
    track_names: &TrackNameBytes,
    channel_number: u8,
    from: u32,
    until: Option<u32>,
    candidates: &[battuta::Candidate<i16>],
) -> Vec<String> {
    vec![
        "unranked bend".to_string(),
        span(readings, from, until),
        channel(channel_number),
        format!("not compared: {}", bend_candidates(track_names, candidates)),
    ]
}

/// One place the passage bends a channel, as an event: where it happens, which
/// track says it, and how far.
///
/// `stated_controller`'s row, and the track is here for its reason: this
/// describes an event somebody can go and look at, where the state above
/// describes what the channel is.
pub fn stated_bend(readings: &Readings, stated: &battuta::StatedBend) -> Vec<String> {
    vec![
        at(readings, stated.tick),
        track(
            stated.track,
            &stated.track_names,
            readings.track_names.before,
        ),
        channel(stated.channel),
        "bend".to_string(),
        stated.value.to_string(),
    ]
}

/// One place the passage states a Controller, as an event: where it happens,
/// which track says it, and what it says.
///
/// The track is here where it is absent from the state above, for the reason it
/// is on a `StatedProgram` row: this row describes an event somebody can go and
/// change, and it is what a reader copies a `set_controller` address out of.
/// A Controller as MIDI's shorthand and, where its table names one, that name:
/// `CC64 (damper pedal on/off (sustain))`.
///
/// The `CC` prefix is the attribution. A name here depends on nothing but MIDI —
/// the way `pitch 66` is `F#4` — so unlike `GM violin` it needs no label saying
/// whose word it is, and `pitch_name` carries none either. Where the table names
/// nothing there is no parenthesis: *undefined* is the table saying nothing, and
/// a bare number says that faithfully.
pub fn controller_number(controller: u8) -> String {
    match battuta::spec_name(controller) {
        Some(name) => format!("CC{controller} ({})", trimmed(name)),
        None => format!("CC{controller}"),
    }
}

/// The specification's name with the two clauses a table cell has no use for
/// taken out, and nothing else touched.
///
/// Deleting some of a quotation is not the same as replacing a word of it, and
/// only these two are deleted:
///
/// - a cross reference to another document — `sound controller 6 (default: decay
///   time - see mma rp-021)` loses ` - see mma rp-021`. It points at a paper the
///   reader does not have and says nothing about the control.
/// - a historical alias — `channel volume (formerly main volume)` loses the
///   whole parenthesis and `lsb for control 7 (channel volume, formerly main
///   volume)` loses only the clause, because the rest of that parenthesis is the
///   name. What a control used to be called is not what it is.
///
/// What is deliberately *kept* is everything that says what the control does:
/// `on/off`, which is how the specification says a control is a switch, and
/// `default: brightness`, which is the whole of why CC74 is used as brightness.
/// Trimming those would leave a name that had stopped being informative rather
/// than one that had stopped being long.
///
/// This is `mid`'s decision, not `battuta`'s: the library hands over the
/// quotation whole and a consumer with room for all of it may print all of it
/// (ADR-0005).
fn trimmed(name: &str) -> String {
    let mut name = name.to_string();
    // The cross reference runs to the end of whatever clause holds it.
    if let Some(start) = name.find(" - see ") {
        let end = name[start..]
            .find(')')
            .map(|offset| start + offset)
            .unwrap_or(name.len());
        name.replace_range(start..end, "");
    }
    // The alias, as a whole parenthesis where it is the whole of one and as a
    // clause where it is not.
    if let Some(start) = name.find(", formerly ") {
        let end = name[start..]
            .find(')')
            .map(|offset| start + offset)
            .unwrap_or(name.len());
        name.replace_range(start..end, "");
    } else if let Some(start) = name.find(" (formerly ") {
        let end = name[start..]
            .find(')')
            .map(|offset| start + offset + 1)
            .unwrap_or(name.len());
        name.replace_range(start..end, "");
    }
    name
}

pub fn stated_controller(readings: &Readings, stated: &StatedController) -> Vec<String> {
    vec![
        at(readings, stated.tick),
        track(
            stated.track,
            &stated.track_names,
            readings.track_names.before,
        ),
        channel(stated.channel),
        controller_number(stated.controller),
        parameter_data(stated.value.to_string(), stated.parameter_target),
    ]
}

fn parameter_address(parameter: battuta::Parameter) -> String {
    let family = match parameter.kind {
        battuta::ParameterKind::Rpn => "RPN",
        battuta::ParameterKind::Nrpn => "NRPN",
        _ => "parameter",
    };
    format!("{family} ({},{})", parameter.msb, parameter.lsb)
}

fn parameter_data(written: String, target: Option<battuta::ParameterTarget>) -> String {
    use battuta::ParameterTarget::*;
    match target {
        Some(Selected { parameter }) => format!("{written} to {}", parameter_address(parameter)),
        Some(Disabled) => format!("{written}, parameter selection disabled"),
        Some(Undeterminable) => format!("{written}, parameter undeterminable"),
        _ => written,
    }
}

fn parameter_value(parameter: battuta::Parameter, value: battuta::ParameterValue) -> String {
    if let Some(semitones) = parameter.coarse_tuning_semitones(value) {
        return if semitones == 0 {
            "0 semitones".to_string()
        } else {
            format!("{semitones:+} semitones")
        };
    }
    let byte = |value: Option<u8>| value.map_or_else(|| "unstated".to_string(), |v| v.to_string());
    if parameter.kind == battuta::ParameterKind::Rpn && parameter.msb == 0 {
        match (parameter.lsb, value.msb, value.lsb) {
            (0, Some(msb), Some(lsb)) => return format!("{msb} semitones, {lsb} cents"),
            (0, Some(msb), None) => return format!("{msb} semitones, cents unstated"),
            _ => {}
        }
    }
    format!("MSB {}, LSB {}", byte(value.msb), byte(value.lsb))
}

fn parameter_reading(parameter: battuta::Parameter, reading: battuta::ParameterReading) -> String {
    use battuta::ParameterReading::*;
    match reading {
        Determinate { value } => parameter_value(parameter, value),
        Undeterminable { known } if known.msb.is_some() || known.lsb.is_some() => {
            let bytes = [("MSB", known.msb), ("LSB", known.lsb)]
                .into_iter()
                .filter_map(|(name, value)| Some(format!("{name} {}", value?)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("undeterminable (known {bytes})")
        }
        Undeterminable { .. } => "undeterminable".to_string(),
        _ => "unstated".to_string(),
    }
}

pub fn parameter_at(readings: &Readings, opening: &battuta::ParameterAt) -> Vec<String> {
    vec![
        at(readings, opening.tick),
        channel(opening.channel),
        parameter_address(opening.parameter),
        parameter_reading(opening.parameter, opening.reading),
    ]
}

pub fn parameter_difference(
    readings: &Readings,
    change: &battuta::ParameterDifference,
) -> Vec<String> {
    vec![
        "parameter".to_string(),
        at(readings, change.from),
        channel(change.channel),
        parameter_address(change.parameter),
        format!(
            "{} -> {}",
            parameter_reading(change.parameter, change.before),
            parameter_reading(change.parameter, change.after)
        ),
        change
            .until
            .map_or_else(String::new, |end| format!("until {}", at(readings, end))),
    ]
}

/// The rows one controller difference occupies: `controller`, the span, the
/// channel, the Controller, and what each Take holds for it across the span.
///
/// The same rows a tempo and a bend take, on the same one-row-or-three
/// threshold. `span`'s doc comment gives the reason the three share one
/// sentence for the stretch — a reader who has learnt to read one row has
/// learnt to read all three — and it holds for the sides as well as for the
/// span. Two readers' worth of habit for one kind of fact is what #45 is about.
///
/// Both excursions, as a tempo and a bend have: #58, under ADR-0009. So the one
/// row is printed only where both sides hold one value across the whole span,
/// and a side that moves says where it ends — see `Side`.
///
/// `unstated` on either side, in the same shape as the numbers, for the reason
/// `program_difference` prints it: a blank would read as nothing having been
/// said rather than as the Take saying nothing. It is not a reason to stop
/// reading — an `unstated` side still says the extremes it reaches inside the
/// span and where the span leaves it. That silence is the fault #32 inherited
/// from this row and fixed one state over.
///
/// A reset is said where it happens, among the extremes in time order, and in
/// place of a value where the span begins on one. A side ending reset says no
/// `ends at`; its last clause is the reset — #63. An extreme after a reset has
/// no direction — see `extremes` (#69).
pub fn controller_rows(readings: &Readings, difference: &ControllerDifference) -> Vec<Vec<String>> {
    let side = |side: &ControllerSide| {
        let mut excursions = extremes(
            [(side.peak, side.peak_at), (side.lowest, side.lowest_at)].map(
                |(reached, reached_at)| {
                    let (reached, reached_at) = (reached?, reached_at?);
                    (Some(reached) != side.at_start).then(|| {
                        (
                            reached_at,
                            format!("{reached} at {}", at(readings, reached_at)),
                        )
                    })
                },
            ),
            side.reset_at_start.or_else(|| side.resets.first().copied()),
        );
        excursions.extend(side.resets.iter().map(|&tick| {
            (
                tick,
                reset(
                    readings,
                    tick,
                    battuta::ResetAt::sources_at(&side.reset_sources, tick),
                ),
            )
        }));
        Side {
            at_start: match (side.reset_at_start, side.at_start) {
                (Some(tick), _) => reset(
                    readings,
                    tick,
                    battuta::ResetAt::sources_at(&side.reset_sources, tick),
                ),
                (None, None) => "unstated".to_string(),
                (None, Some(at_start)) => at_start.to_string(),
            },
            excursions,
            at_end: side.at_end.map(|at_end| at_end.to_string()),
            ends_elsewhere: side.at_end != side.at_start,
        }
    };
    span_rows(
        "controller",
        span(readings, difference.from, difference.until),
        vec![
            channel(difference.channel),
            controller_number(difference.controller),
        ],
        side(&difference.before),
        side(&difference.after),
    )
}

pub fn controller_candidate_difference(
    readings: &Readings,
    difference: &battuta::ControllerCandidateDifference,
) -> Vec<String> {
    let side =
        |reading, track_names, sources| controller_reading(readings, track_names, reading, sources);
    let outcome = if difference.definite {
        "definite difference"
    } else {
        "may be unchanged"
    };
    vec![
        format!(
            "controller channel {} CC{}",
            difference.channel, difference.controller
        ),
        span(readings, difference.from, difference.until),
        format!(
            "before {} -> after {} ({outcome})",
            side(
                &difference.before,
                readings.track_names.before,
                &difference.before_reset_sources
            ),
            side(
                &difference.after,
                readings.track_names.after,
                &difference.after_reset_sources
            )
        ),
    ]
}

/// Where a stretch of the Piece two Takes disagree over begins and ends.
///
/// One sentence for every state compared as a span — a Controller, a tempo, a
/// bend — because a reader who has learnt to read one row has learnt to read
/// all three, and three spellings of *until* would be three things to learn for
/// nothing. `until` is exclusive, so a stretch that never closes reads
/// *onwards* rather than naming a Tick it does not reach.
pub fn span(readings: &Readings, from: u32, until: Option<u32>) -> String {
    match until {
        None => format!("{} onwards", at(readings, from)),
        Some(until) => format!("{} until {}", at(readings, from), at(readings, until)),
    }
}

/// One side of a span difference, and everything it has to say: what it holds
/// where the span begins, every extreme it reaches and every reset inside, and
/// what it holds where the span ends.
///
/// The excursions are in time order, through `in_time_order`, rather than a fixed up-then-down, because a
/// reader follows a stretch forwards and two clauses in the order they happened
/// are two facts rather than a shape. Saying which of them moved furthest, or
/// calling the pair a rise or a fall, would be the inference ADR-0007 rejects;
/// this states the extremes and leaves the gesture to whoever is reading.
///
/// `ends at` is said by every side that says anything beyond where the span
/// begins, even where the end is the start: #58, under ADR-0009.
struct Side {
    at_start: String,
    excursions: Vec<(u32, String)>,
    /// What the side holds where the span ends, whether or not it moved.
    at_end: Option<String>,
    /// Whether that is a different value from the one it began on.
    ends_elsewhere: bool,
}

impl Side {
    /// Whether this side says anything beyond where the span begins. Where
    /// neither side of a difference does, the whole difference is one row.
    fn has_interior(&self) -> bool {
        !self.excursions.is_empty() || self.ends_elsewhere
    }

    fn in_full(self) -> String {
        let interior = self.has_interior();
        let mut said = self.at_start;
        for excursion in in_time_order(self.excursions) {
            said.push_str(", ");
            said.push_str(&excursion);
        }
        if let Some(at_end) = self.at_end.filter(|_| interior) {
            said.push_str(", ends at ");
            said.push_str(&at_end);
        }
        said
    }
}

/// One side's two extremes as clauses, each already carrying its reading and the
/// Tick it was reached at: `up to 144 at bar 6 beat 1`.
///
/// Both verbs where there are genuinely two extremes, and neither where the two
/// are one reading. A direction is a claim about where the side started, and a
/// side that started nowhere — `unstated` — has both its extremes stated and no
/// point to have moved from, so a span containing a single value would otherwise
/// come out as *up to 4000, down to 4000*: two clauses about one fact, each
/// asserting a direction off a floor that is not there. `reaching` says what the
/// pair actually knows in that case.
///
/// One extreme alone is a different thing and keeps its verb: the other was
/// dropped for equalling where the span began, so there is a point to have moved
/// from and the direction is read off it.
///
/// An extreme reached after `first_reset` has no such point: the reset ended
/// the value the side began on. It is named `peak` or `lowest`, as `inspect`
/// names a Controller's extremes, and carries no verb (#69).
///
/// Unordered: `in_time_order` orders them, with whatever else the side says.
fn extremes(reached: [Option<(u32, String)>; 2], first_reset: Option<u32>) -> Vec<(u32, String)> {
    let [up, down] = reached;
    let named = |(tick, said): (u32, String), verb: &str, name: &str| {
        let after_reset = first_reset.is_some_and(|reset| reset < tick);
        (
            tick,
            format!("{} {said}", if after_reset { name } else { verb }),
        )
    };
    match (up, down) {
        (Some(up), Some(down)) if up == down => vec![(up.0, format!("reaching {}", up.1))],
        (up, down) => up
            .map(|up| named(up, "up to", "peak"))
            .into_iter()
            .chain(down.map(|down| named(down, "down to", "lowest")))
            .collect(),
    }
}

/// Clauses each placed at a Tick, in the order they happen. The one place a
/// row's clauses are ordered, so that `inspect`'s rows and `diff`'s sides cannot
/// come to disagree about it (#68, #69). Stable: clauses at one Tick keep the
/// order they were given in.
fn in_time_order(mut clauses: Vec<(u32, String)>) -> Vec<String> {
    clauses.sort_by_key(|&(tick, _)| tick);
    clauses.into_iter().map(|(_, clause)| clause).collect()
}

/// The rows one span difference occupies.
///
/// One row where neither side has anything to say beyond where the span begins
/// — `tempo  bar 1 beat 1 onwards  60 -> 120` — and three where either does: a
/// heading naming the span, then a line for each side saying the whole of what
/// it holds across it.
///
/// Three rows rather than a longer one because a side's full reading is four
/// clauses and two of them side by side on one line is a line nobody finishes
/// reading. ADR-0007's *collapse into the one difference that states it* is
/// about not reporting an accelerando as forty differences and is untouched:
/// this is one difference either way, and the rows are its layout. What is not
/// allowed is what the single row used to do — hold a projection of the reading
/// and drop the rest of it (#32).
fn span_rows(
    label: &str,
    span: String,
    subject: Vec<String>,
    before: Side,
    after: Side,
) -> Vec<Vec<String>> {
    if !before.has_interior() && !after.has_interior() {
        let mut row = vec![label.to_string(), span];
        row.extend(subject);
        row.push(format!("{} -> {}", before.at_start, after.at_start));
        return vec![row];
    }
    let mut heading = vec![label.to_string(), span];
    heading.extend(subject);
    vec![
        heading,
        vec!["  before".to_string(), before.in_full()],
        vec!["  after".to_string(), after.in_full()],
    ]
}

/// The rows one tempo difference occupies: `tempo`, the span, and what each Take
/// is doing with the tempo across it.
///
/// Beats per minute, because that is the number a musician holds and the one
/// `mid info` already prints; the microseconds the file carries are in `--json`
/// for anyone who needs them — except where the beats alone would print two of
/// this difference's tempos identically, which `tempo_reading` covers.
///
/// `unstated` where a Take states no tempo across the span, in the same shape as
/// the numbers, for the reason `program_difference` prints it: a Take that names
/// no tempo is not a Take at 120. It is not a reason to stop reading, either —
/// an `unstated` side still says every extreme reached inside the span, since a
/// span the other Take opens is a span this one may still move about in.
pub fn tempo_rows(readings: &Readings, difference: &TempoDifference) -> Vec<Vec<String>> {
    let micros = beats_alone_collide(difference);
    let side = |side: &TempoSide| {
        let start = side.at_start.map(|start| start.micros_per_quarter);
        Side {
            at_start: match side.at_start {
                None => "unstated".to_string(),
                Some(at_start) => tempo_reading(at_start, micros),
            },
            excursions: extremes(
                [
                    (side.fastest, side.fastest_at),
                    (side.slowest, side.slowest_at),
                ]
                .map(|(reached, reached_at)| {
                    let (reached, reached_at) = (reached?, reached_at?);
                    (Some(reached.micros_per_quarter) != start).then(|| {
                        (
                            reached_at,
                            format!(
                                "{} at {}",
                                tempo_reading(reached, micros),
                                at(readings, reached_at)
                            ),
                        )
                    })
                }),
                None,
            ),
            at_end: side.at_end.map(|at_end| tempo_reading(at_end, micros)),
            ends_elsewhere: side.at_end.map(|at_end| at_end.micros_per_quarter) != start,
        }
    };
    span_rows(
        "tempo",
        span(readings, difference.from, difference.until),
        Vec::new(),
        side(&difference.before),
        side(&difference.after),
    )
}

pub fn tempo_candidate_difference(
    readings: &Readings,
    difference: &battuta::TempoCandidateDifference,
) -> Vec<String> {
    use battuta::Reading::{Determinate, Indeterminate};
    let values = |reading: &battuta::Reading<_>| match reading {
        Determinate { value } => vec![*value],
        Indeterminate { candidates } => {
            let mut distinct: Vec<_> = candidates.iter().map(|candidate| candidate.value).collect();
            distinct.sort_unstable_by_key(|tempo: &battuta::Tempo| {
                std::cmp::Reverse(tempo.micros_per_quarter)
            });
            distinct.dedup_by_key(|tempo| tempo.micros_per_quarter);
            distinct
        }
        _ => unreachable!("a Tempo candidate comparison has a Tempo on each side"),
    };
    let before = values(&difference.before);
    let after = values(&difference.after);
    let micros = tempo_labels_collide(before.iter().chain(&after).copied());
    let options = |values: Vec<_>| {
        values
            .into_iter()
            .map(|tempo| tempo_reading(tempo, micros))
            .collect::<Vec<_>>()
            .join(" or ")
    };
    let before = options(before);
    let after = options(after);
    let qualification = if difference.definite {
        ""
    } else {
        " (may be unchanged)"
    };
    let mut row = vec![
        "tempo".to_string(),
        span(readings, difference.from, difference.until),
        format!("{before} -> {after}{qualification}"),
    ];
    for (side, track_names, reading) in [
        ("before", readings.track_names.before, &difference.before),
        ("after", readings.track_names.after, &difference.after),
    ] {
        if let Indeterminate { candidates } = reading {
            row.push(format!(
                "{side} candidates: {}",
                state_candidates(track_names, candidates, tempo_value)
            ));
        }
    }
    row
}

/// A tempo as a musician says it, with the microseconds beside it where the
/// beats alone would not tell two of one difference's tempos apart.
///
/// The beats are a rounding — see `bpm` — and two tempos a hair apart in
/// microseconds round to the same whole beat. A row asserting two sides differ
/// and then printing the same number on both of them is the failure `TempoSide`
/// carries two extremes to avoid, arriving by another road: the reader is told
/// of a difference and shown none. So where the collision happens the number the
/// file actually carries goes beside every tempo in that difference, and where
/// it does not the row stays as short as it reads.
///
/// Beside it, not instead of it, and never only in `--json`: ADR-0004's
/// carve-out for a convention holds only while the number it is a convention
/// about stays in view.
fn tempo_reading(tempo: battuta::Tempo, micros: bool) -> String {
    let Some(beats) = tempo.beats_per_minute() else {
        return format!("undeterminable ({} us)", tempo.micros_per_quarter);
    };
    if micros {
        format!("{} ({} us)", bpm(beats), tempo.micros_per_quarter)
    } else {
        bpm(beats)
    }
}

/// Whether two tempos of one difference are different tempos that print as the
/// same number of beats.
fn beats_alone_collide(difference: &TempoDifference) -> bool {
    let tempos = [&difference.before, &difference.after]
        .into_iter()
        .flat_map(|side| [side.at_start, side.at_end, side.fastest, side.slowest])
        .flatten();
    tempo_labels_collide(tempos)
}

fn tempo_labels_collide(tempos: impl IntoIterator<Item = battuta::Tempo>) -> bool {
    let readings: Vec<_> = tempos
        .into_iter()
        .filter_map(|tempo| Some((bpm(tempo.beats_per_minute()?), tempo.micros_per_quarter)))
        .collect();
    readings.iter().any(|(beats, micros)| {
        readings
            .iter()
            .any(|(other_beats, other_micros)| beats == other_beats && micros != other_micros)
    })
}

/// A tempo as a musician says it. Whole beats where the file means whole beats:
/// the microseconds a tempo is stored as do not all divide evenly into a
/// minute, so a tempo written as 140 arrives back as 140.00014 and printing
/// that would be reporting the encoding rather than the Piece. 120 divides
/// exactly and never needed this; the tempos either side of it do.
fn bpm(bpm: f64) -> String {
    if (bpm - bpm.round()).abs() < 0.005 {
        format!("{}", bpm.round() as i64)
    } else {
        format!("{bpm:.2}")
    }
}

/// The rows one bend difference occupies: `bend`, the span, the channel, and how
/// far each Take bends it across the span.
///
/// The signed value, never converted to semitones. Any range stated through
/// RPN 0 stays in the Controller comparison. See #44. `0` is the centre and is a
/// value: a channel bent back to nought is not a channel never bent, which is
/// what `unstated` says.
///
/// Both directions are said, in time order, which is the whole reason `BendSide`
/// carries two extremes: a bend is signed about a centre MIDI fixes, so a dive
/// below the note and a rise above it are two facts and neither stands in for
/// the other.
pub fn bend_rows(readings: &Readings, difference: &BendDifference) -> Vec<Vec<String>> {
    let side = |side: &BendSide| Side {
        at_start: match side.at_start {
            None => "unstated".to_string(),
            Some(at_start) => at_start.to_string(),
        },
        excursions: extremes(
            [
                (side.furthest_up, side.furthest_up_at),
                (side.furthest_down, side.furthest_down_at),
            ]
            .map(|(reached, reached_at)| {
                let (reached, reached_at) = (reached?, reached_at?);
                (Some(reached) != side.at_start).then(|| {
                    (
                        reached_at,
                        format!("{reached} at {}", at(readings, reached_at)),
                    )
                })
            }),
            None,
        ),
        at_end: side.at_end.map(|at_end| at_end.to_string()),
        ends_elsewhere: side.at_end != side.at_start,
    };
    span_rows(
        "bend",
        span(readings, difference.from, difference.until),
        vec![channel(difference.channel)],
        side(&difference.before),
        side(&difference.after),
    )
}

/// What one channel is on: the state a passage begins in.
pub fn programs(readings: &Readings, state: &Program) -> Vec<String> {
    let named = |value: &u8| program(state.channel, Some(*value));
    let reading = state_reading(readings, &state.program, named, named);
    vec![
        channel(state.channel),
        with_bank(readings, reading, state.bank.as_ref()),
    ]
}

/// One place the Take states a Program, as an event: where it happens, which
/// track says it, and what it says.
///
/// The track is here where it is absent from the state above, and for the reason
/// the state has no use for it: this row describes an event somebody can go and
/// change, and `set_program` names the track it lands in. The row is what a
/// reader copies that argument out of.
pub fn stated_program(readings: &Readings, stated: &StatedProgram) -> Vec<String> {
    vec![
        at(readings, stated.tick),
        track(
            stated.track,
            &stated.track_names,
            readings.track_names.before,
        ),
        channel(stated.channel),
        with_bank(
            readings,
            program(stated.channel, Some(stated.program)),
            stated.bank.as_ref(),
        ),
    ]
}

fn with_bank(readings: &Readings, programme: String, bank: Option<&Bank>) -> String {
    match bank {
        Some(bank) => format!(
            "{programme}, {}",
            bank_reading(readings, readings.track_names.before, bank)
        ),
        None => programme,
    }
}

pub fn bank_reading(readings: &Readings, names: &TrackNameBytes, bank: &Bank) -> String {
    let address = |source: &battuta::Candidate<u8>| {
        format!(
            "{} at {}",
            track(source.track, &source.track_names, names),
            at(readings, source.tick)
        )
    };
    let byte = |reading: &BankByte| match reading {
        BankByte::Unstated => "unstated".to_string(),
        BankByte::Determinate { value, sources } => {
            let locations = sources.iter().map(address).collect::<Vec<_>>().join(" or ");
            format!("{value} from {locations}")
        }
        BankByte::Indeterminate {
            candidates,
            may_be_unstated,
        } => {
            let mut choices: Vec<_> = candidates
                .iter()
                .map(|source| format!("{} from {}", source.value, address(source)))
                .collect();
            if *may_be_unstated {
                choices.push("unstated".to_string());
            }
            format!("indeterminate ({})", choices.join(" or "))
        }
        _ => unreachable!("a Bank byte has a known reading"),
    };
    format!("Bank MSB {}, LSB {}", byte(&bank.msb), byte(&bank.lsb))
}

/// The first Tick's sequence, where the continuing readings alone omit an
/// ordering or a change of value, and the form of any written releases.
pub fn first_tick_events(
    readings: &Readings,
    tracks: &[battuta::TrackChannelEvents],
) -> Vec<Vec<String>> {
    use battuta::ChannelEventKind::*;

    tracks
        .iter()
        .filter_map(|found| {
            let mut events: Vec<_> = found.events.iter().collect();
            events.dedup_by(|a, b| {
                a == b
                    && !a.event.is_note()
                    && !matches!(a.event, ChannelMode { .. } | ResetAllControllers)
                    && !matches!(
                        a.event,
                        Controller {
                            controller: 96 | 97,
                            ..
                        }
                    )
            });
            let has_other_messages = events.iter().any(|event| {
                event.parameter_target.is_some()
                    || matches!(
                        event.event,
                        ChannelMode { .. }
                            | ResetAllControllers
                            | ChannelPressure { .. }
                            | PolyphonicKeyPressure { .. }
                            | Controller {
                                controller: 96 | 97,
                                ..
                            }
                    )
            });
            if !found.orders_with_note
                && !has_other_messages
                && events.iter().filter(|event| !event.event.is_note()).count() < 2
            {
                events.retain(|event| matches!(event.event, Release { .. }));
            }
            let first = events.first()?;
            let same_channel = events.iter().all(|event| event.channel == first.channel);
            let said = events
                .iter()
                .filter_map(|event| {
                    let cell = match event.event {
                        Program { program: value } => program(event.channel, Some(value)),
                        Controller { controller, value } | ChannelMode { controller, value } => {
                            parameter_data(
                                format!("CC{controller}={value}"),
                                event.parameter_target,
                            )
                        }
                        ChannelPressure { value } => format!("channel pressure {value}"),
                        PolyphonicKeyPressure { pitch: key, value } => {
                            format!("{} key pressure {value}", pitch(key))
                        }
                        Bend { value } => format!("bend {value}"),
                        ResetAllControllers => "Reset All Controllers".to_string(),
                        Strike { pitch: key } => format!("{} strike", pitch(key)),
                        Release { pitch: key } => {
                            let release = event.release.and_then(release_reading);
                            format!("{} {}", pitch(key), release.as_deref().unwrap_or("release"))
                        }
                        _ => return None,
                    };
                    Some(if same_channel {
                        cell
                    } else {
                        format!("{} {cell}", channel(event.channel))
                    })
                })
                .collect::<Vec<_>>()
                .join(" → ");
            let mut row = vec![
                at(readings, found.tick),
                track(found.track, &found.track_names, readings.track_names.before),
            ];
            if same_channel {
                row.push(channel(first.channel));
            }
            row.push(said);
            Some(row)
        })
        .collect()
}

/// A place the Take states no order between two of its tracks.
///
/// One sentence rather than a table row. The other blocks answer a question the
/// reader asked — what is each channel on, where does the passage state another
/// — and this one answers a question they did not: it is a warning, and a
/// warning laid out as a table reads as data. It also has to say what to do,
/// which no row of four cells has room for.
///
/// It names both tracks, because knowing only one of them does not tell you
/// which way to move anything, and it spells the site the way
/// `--allow-unranked` takes it, so that a reader who decides to answer for it
/// can copy the argument out of the line.
pub fn unranked(
    readings: &Readings,
    track_names: &TrackNameBytes,
    row: &battuta::Unranked,
) -> String {
    let state = match (row.state, row.controller) {
        (battuta::State::Controller, Some(number)) => {
            format!("the control change for CC {number}")
        }
        (battuta::State::Controller, None) => "the control change".to_string(),
        (battuta::State::Program, _) => "the program change".to_string(),
        (battuta::State::Bend, _) => "the bend".to_string(),
        (battuta::State::Tempo, _) => "the tempo".to_string(),
        (battuta::State::Release, _) => "the release".to_string(),
        _ => "the state change".to_string(),
    };
    let against_track = track(row.against_track, &row.against_track_names, track_names);
    let against = match row.against {
        battuta::Against::Notes => format!("notes of that channel on {against_track}"),
        battuta::Against::Value => format!("a different value for it on {against_track}"),
        battuta::Against::RankedPair(pair) => {
            format!("{} on {against_track}", ranked_against(pair))
        }
        _ => format!("an event on {against_track}"),
    };
    let on = track(row.track, &row.track_names, track_names);
    match row.channel {
        Some(channel) => format!(
            "{}  {} for channel {} on {} has no order the file states against {}  \
             (t{}:c{}:s{})",
            at(readings, row.tick),
            state,
            channel,
            on,
            against,
            row.track,
            channel,
            row.tick,
        ),
        // No site to copy. `--allow-unranked` takes a track, a channel and a
        // tick, and no Edit in the contract writes a state that has no channel
        // — so there is nothing here for a caller to answer for, and a line
        // offering an argument the flag would refuse would be advertising a
        // grammar that does not exist. See #42.
        None => format!(
            "{}  {} on {} has no order the file states against {}",
            at(readings, row.tick),
            state,
            on,
            against,
        ),
    }
}

/// That the two Takes of a diff have different Bar lines, and which every
/// position it prints is read against: the before Take's, or Ticks where it has
/// none — #64. Only that the time signatures differ, never how: #62 names them
/// as not compared.
pub fn frame(before_lines: Option<BarPositions>) -> String {
    match before_lines {
        Some(_) => "time signatures differ; every position is in the before Take's Bar lines",
        None => {
            "time signatures differ; every position is a Tick, as the before Take has no Bar lines"
        }
    }
    .to_string()
}

/// That the two Takes of a diff read some Tick at different Elapsed times, and
/// that every Elapsed time it prints is the before Take's — #73.
pub fn elapsed_frame() -> String {
    "tempos differ; every elapsed time is the before Take's".to_string()
}

/// The kinds a diff did not compare and the two Takes differ in, each with its
/// count in its own unit — #62.
pub fn not_compared(track_names: TrackNames, kinds: &[battuta::NotCompared]) -> String {
    let named = kinds
        .iter()
        .map(|entry| {
            let count = match entry.count {
                battuta::Counted::Events { before, after } => {
                    format!("before {before}, after {after}")
                }
                battuta::Counted::Notes { notes_differing: 1 } => {
                    "1 matched note differs".to_string()
                }
                battuta::Counted::Notes { notes_differing } => {
                    format!("{notes_differing} matched notes differ")
                }
            };
            let unit = if entry.kind == battuta::Uncompared::IndependentSequences {
                " written Time Signature, Tempo and channel-state events"
            } else {
                ""
            };
            format!("{} ({count}{unit})", uncompared(entry.kind))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut disclosure = format!("not compared: {named}");
    for location in kinds.iter().flat_map(|entry| &entry.locations) {
        use battuta::{NotComparedLocation, ReleaseMessage};
        use std::fmt::Write as _;
        match location {
            NotComparedLocation::UnpairedRelease {
                track,
                before_track_names,
                after_track_names,
                tick,
                channel,
                message,
                before,
                after,
            } => {
                let (kind, pitch, velocity) = match message {
                    ReleaseMessage::NoteOff { pitch, velocity } => ("NoteOff", pitch, velocity),
                    ReleaseMessage::NoteOn { pitch, velocity } => ("NoteOn", pitch, velocity),
                };
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                write!(
                    disclosure,
                    "\n  unpaired release at {named}, Tick {tick}, channel {channel}, \
                     {kind} pitch {pitch} velocity {velocity} (before {before}, after {after})"
                )
                .expect("writing to a string cannot fail");
            }
            NotComparedLocation::SysExOrder {
                track,
                before_track_names,
                after_track_names,
                tick,
            } => {
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                write!(disclosure, "\n  SysEx order on {named} at Tick {tick}")
                    .expect("writing to a string cannot fail");
            }
            NotComparedLocation::DamperLift {
                track,
                before_track_names,
                after_track_names,
                tick,
                channel,
                before_notes,
                after_notes,
            } => {
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                let ended = |notes: &[battuta::NoteId]| {
                    if notes.is_empty() {
                        "none".to_string()
                    } else {
                        notes
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                };
                write!(disclosure, "\n  damper lift on {named} at Tick {tick}, channel {channel} ends notes (before {}, after {})", ended(before_notes), ended(after_notes))
                     .expect("writing to a string cannot fail");
            }
            NotComparedLocation::SostenutoLift {
                track,
                before_track_names,
                after_track_names,
                tick,
                channel,
                before_notes,
                after_notes,
            } => {
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                let ended = |notes: &[battuta::NoteId]| {
                    if notes.is_empty() {
                        "none".to_string()
                    } else {
                        notes
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                };
                write!(disclosure, "\n  sostenuto lift on {named} at Tick {tick}, channel {channel} ends notes (before {}, after {})", ended(before_notes), ended(after_notes))
                     .expect("writing to a string cannot fail");
            }
            NotComparedLocation::EndOfTrack {
                track,
                before_track_names,
                after_track_names,
                before_tick,
                after_tick,
            } => {
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                let tick = |value: Option<u32>| match value {
                    Some(tick) => format!("Tick {tick}"),
                    None => "absent".to_string(),
                };
                write!(
                    disclosure,
                    "\n  end of track on {named} (before {}, after {})",
                    tick(*before_tick),
                    tick(*after_tick)
                )
                .expect("writing to a string cannot fail");
            }
            NotComparedLocation::PrematureEndOfTrack {
                track: number,
                before_track_names,
                after_track_names,
                before,
                after,
            } => {
                for (side, names, bytes, fault) in [
                    ("before", before_track_names, track_names.before, before),
                    ("after", after_track_names, track_names.after, after),
                ] {
                    if let Some(fault) = fault {
                        let named = track(*number, names, bytes);
                        let following = if fault.events_after == 1 {
                            "event follows"
                        } else {
                            "events follow"
                        };
                        write!(disclosure, "\n  premature end of track on {side} {named} at Tick {} ({} {following})", fault.tick, fault.events_after)
                            .expect("writing to a string cannot fail");
                    }
                }
            }
            NotComparedLocation::WrittenOrder {
                kind,
                track,
                before_track_names,
                after_track_names,
                tick,
                channel,
                pitch,
            } => {
                let label = match kind {
                    battuta::Uncompared::Text => "instrument name",
                    battuta::Uncompared::Other => "standalone F7",
                    battuta::Uncompared::HeldKeyOrder => "held-key release and strike",
                    _ => uncompared(*kind),
                };
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                write!(disclosure, "\n  {label} order on {named} at Tick {tick}")
                    .expect("writing to a string cannot fail");
                if let Some(channel) = channel {
                    write!(disclosure, ", channel {channel}")
                        .expect("writing to a string cannot fail");
                }
                if let Some(pitch) = pitch {
                    write!(disclosure, ", pitch {pitch}").expect("writing to a string cannot fail");
                }
            }
            NotComparedLocation::IndependentSequences {
                before_format,
                after_format,
                before_tracks,
                after_tracks,
                before_sequences,
                after_sequences,
                state_statements_differ_on,
                ..
            } => {
                for (side, format, tracks, sequences) in [
                    ("before", before_format, before_tracks, before_sequences),
                    ("after", after_format, after_tracks, after_sequences),
                ] {
                    let unit = if sequences.is_some() {
                        "independent sequence"
                    } else {
                        "track"
                    };
                    let plural = if *tracks == 1 { "" } else { "s" };
                    write!(
                        disclosure,
                        "\n  {side} has MIDI format {format} and {tracks} {unit}{plural}"
                    )
                    .expect("writing to a string cannot fail");
                    for sequence in sequences.iter().flatten() {
                        write!(
                            disclosure,
                            "\n    sequence {} {}",
                            sequence.sequence,
                            sequence_end(sequence.end_tick)
                        )
                        .expect("writing to a string cannot fail");
                    }
                }
                if !state_statements_differ_on.is_empty() {
                    let tracks = state_statements_differ_on
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(disclosure, "\n  written Time Signature, Tempo or channel-state statements differ at track numbers {tracks}")
                        .expect("writing to a string cannot fail");
                }
            }
            NotComparedLocation::MessageContext {
                track,
                before_track_names,
                after_track_names,
                tick,
            } => {
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                write!(
                    disclosure,
                    "\n  message placement differs on {named} at Tick {tick}"
                )
                .expect("writing to a string cannot fail");
            }
            NotComparedLocation::ParameterData {
                track,
                before_track_names,
                after_track_names,
                tick,
                unranked_parameter_data,
            } => {
                let named =
                    track_in_both(*track, before_track_names, after_track_names, track_names);
                let status = if *unranked_parameter_data {
                    "parameter data is unranked"
                } else {
                    "parameter data is undeterminable"
                };
                write!(disclosure, "\n  {status} on {named} at Tick {tick}")
                    .expect("writing to a string cannot fail");
            }
            _ => {}
        }
    }
    disclosure
}

fn uncompared(kind: battuta::Uncompared) -> &'static str {
    use battuta::Uncompared;
    match kind {
        Uncompared::TimeSignature => "time signature",
        Uncompared::KeySignature => "key signature",
        Uncompared::ChannelPressure => "channel pressure",
        Uncompared::PolyphonicKeyPressure => "polyphonic key pressure",
        Uncompared::ChannelMode => "channel mode message",
        Uncompared::DamperLift => "damper lift",
        Uncompared::SostenutoLift => "sostenuto lift",
        Uncompared::ReleaseVelocity => "release velocity",
        Uncompared::UnpairedRelease => "unpaired release",
        Uncompared::HeldKeyOrder => "held-key release and strike order",
        Uncompared::SysEx => "SysEx",
        Uncompared::Lyric => "lyric",
        Uncompared::Text => "text",
        Uncompared::TrackName => "track name",
        Uncompared::EndOfTrack => "end of track",
        Uncompared::PrematureEndOfTrack => "premature end of track",
        Uncompared::Other => "other event",
        Uncompared::IndependentSequences => {
            "shared state, Rank, Bars and Elapsed time for independent sequences"
        }
        Uncompared::MessageContext => "MIDI messages in context",
        _ => "unrecognised content kind",
    }
}

/// That a side of a combination replayed to exactly the Take supplied for it.
///
/// Counted from 0, as `--json` counts them, so that a line here and an entry
/// there name a side the same way; the paths are beside it for a reader who
/// does not count.
pub fn verified_side(side: usize, take: &std::path::Path, edits: &std::path::Path) -> String {
    format!(
        "verified: side {side} {} is what {} makes of the common Take",
        take.display(),
        edits.display()
    )
}

/// What a field of a note is called in a line about a combination.
fn field(field: battuta::Field) -> &'static str {
    match field {
        battuta::Field::Velocity => "velocity",
        battuta::Field::Duration => "duration",
        _ => "unrecognised field",
    }
}

/// A request that asked a note for what it already had.
pub fn no_effect(entry: &battuta::NoEffect) -> String {
    format!(
        "no effect: side {} asks {} for the {} it already has in the common Take",
        entry.side,
        entry.id,
        field(entry.field)
    )
}

/// A site where the convention, not either side, decided an order.
///
/// It says what the convention was, because a judgement made for the human is
/// stated with its answer (ADR-0004), and how to decline it.
pub fn disclosed_site(readings: &Readings, site: &battuta::DisclosedSite) -> String {
    format!(
        "disclosed: {}  track {}  {}  the two sides wrote events here in opposite orders the \
         file gives no meaning to; ordered by where their notes begin in the common Take. Narrow \
         an Edit Set to choose the other",
        at(readings, site.tick),
        site.track,
        channel(site.channel)
    )
}

/// An End-of-Track the combination moved.
pub fn track_end(readings: &Readings, end: &battuta::TrackEnd) -> String {
    format!(
        "track end: track {} moved from {} to {}",
        end.track,
        at(readings, end.before),
        at(readings, end.after)
    )
}

/// That the combined Take is the common Take, event for event.
pub fn unchanged() -> String {
    "unchanged: the combined Take holds exactly the events of the common Take".to_string()
}

/// One conflict, with what each side asked for.
pub fn conflict(conflict: &battuta::Conflict) -> String {
    match conflict {
        battuta::Conflict::Field {
            id,
            field: which,
            demands,
        } => format!(
            "conflict: {id} {}: {}",
            field(*which),
            demands
                .iter()
                .map(|demand| format!("side {} asks {}", demand.side, demand.value))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        battuta::Conflict::DeleteAgainstChange {
            id,
            deleted_by,
            changes,
        } => format!(
            "conflict: {id}: {}; {}",
            deleted_by
                .iter()
                .map(|side| format!("side {side} deletes it"))
                .collect::<Vec<_>>()
                .join(", "),
            changes
                .iter()
                .map(|change| format!(
                    "side {} asks {} {}",
                    change.side,
                    field(change.field),
                    change.value
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => "conflict: unrecognised kind".to_string(),
    }
}

/// One ranked pair the two sides wrote in opposite orders.
pub fn order_contradiction(contradiction: &battuta::OrderContradiction) -> String {
    format!(
        "contradiction: track {}  tick {}  {}  {}: the two sides wrote it in opposite orders",
        contradiction.track,
        contradiction.tick,
        channel(contradiction.channel),
        contradiction.pair.named()
    )
}

/// Which Rig a Take was heard or rendered through, as `play` and `render` both
/// state it.
pub fn disclose_rig(rig: &battuta::Rig) {
    eprintln!("rig: {}", rig.soundfont.display());
}

/// Keep the synthesiser's console output with the CLI's diagnostics (#132).
pub fn synthesiser_stdout() -> battuta::Result<std::os::fd::OwnedFd> {
    use std::os::fd::AsFd;

    std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map_err(battuta::Error::FluidsynthUnusable)
}

/// That a file was rendered, and that rendering it was not hearing it.
pub fn rendered(rendering: &battuta::Rendering) -> String {
    format!(
        "rendered: {} — not heard; nobody has listened to it yet",
        rendering.output.display()
    )
}

pub fn tolerance(ticks: u32) -> String {
    format!("tolerance: {ticks} ticks")
}

pub fn diff_tolerance(diff: &battuta::Diff) -> String {
    if diff.same_tick_only {
        "tolerance: same Tick only".to_string()
    } else {
        tolerance(diff.tolerance_ticks)
    }
}

pub fn length_difference(length: battuta::diff::LengthDifference) -> String {
    format!("length: {} -> {} Ticks", length.before, length.after)
}

pub fn ambiguous_note_match(site: &battuta::note::AmbiguousNoteMatch) -> String {
    format!(
        "ambiguous note matching on track {} channel {}: Tick {} -> Tick {} admits another pairing at the same total pitch distance",
        site.track, site.channel, site.before_tick, site.after_tick
    )
}

pub fn stacked_note_match(stack: &battuta::note::StackedNoteMatch) -> String {
    let mut reading = format!(
        "stacked notes at track {}, channel {}, {}, tick {}  {} → {}",
        stack.track,
        stack.channel,
        pitch(stack.pitch),
        stack.tick,
        stack.before_count,
        stack.after_count
    );
    for pair in &stack.pairs {
        reading.push_str(&format!(", {}→{}", pair.before, pair.after));
    }
    for id in &stack.removed {
        reading.push_str(&format!(", {id} removed"));
    }
    for id in &stack.added {
        reading.push_str(&format!(", {id} added"));
    }
    reading
}

pub fn replay_precision(
    replay: battuta::derive::ReplayPrecision,
    rescaling: Option<battuta::derive::Rescaling>,
) -> String {
    use battuta::derive::ReplayPrecision;

    let coordinates = if rescaling.is_some() {
        " at the source PPQ"
    } else {
        ""
    };
    match replay {
        ReplayPrecision::EventForEvent => {
            format!("replay matches the target event for event{coordinates}")
        }
        ReplayPrecision::RankEquivalent { first_difference } => format!(
            "replay matches the target under Rank{coordinates}. First written event difference at track {}, tick {}",
            first_difference.track, first_difference.tick
        ),
        _ => "replay verified".to_string(),
    }
}

pub fn rescaling(scaling: battuta::derive::Rescaling) -> String {
    format!(
        "rescaled target from {} PPQ to {} PPQ (factor {})",
        scaling.after_ppq, scaling.before_ppq, scaling.factor
    )
}

/// Describe the separate sequences in a Format 2 Take (#99).
pub fn independent_sequences(info: &battuta::Info) {
    table(&[
        vec!["format".to_string(), info.format.to_string()],
        vec!["tracks".to_string(), info.tracks.to_string()],
        vec!["ppq".to_string(), info.ppq.to_string()],
        vec![
            "length".to_string(),
            format!("up to {} ticks in a track", info.length_ticks),
        ],
    ]);
    println!("Each track is an independent sequence. No shared timeline is computed.");
}

fn sequence_end(tick: Option<u32>) -> String {
    tick.map_or_else(
        || "end tick unavailable".to_string(),
        |end| format!("ends at tick {end}"),
    )
}

pub fn sequence_ends(sequences: &[battuta::take::IndependentSequence]) {
    let rows: Vec<_> = sequences
        .iter()
        .map(|sequence| {
            vec![
                format!("sequence {}", sequence.sequence),
                sequence_end(sequence.end_tick),
            ]
        })
        .collect();
    table(&rows);
}

pub fn incomplete_take(fact: &battuta::take::Truncated) -> String {
    let mut causes = Vec::new();
    if let Some(missing) = fact.missing_tracks {
        causes.push(if missing.first == missing.last {
            format!("missing track {}", missing.first)
        } else {
            format!("missing tracks {}–{}", missing.first, missing.last)
        });
    }
    if let Some(cut) = fact.truncated_track {
        causes.push(format!(
            "track {} is truncated at byte {} (declared end {})",
            cut.track, cut.byte, cut.declared_end
        ));
    }
    let mut line = format!("incomplete Take — {}", causes.join(", "));
    for strike in &fact.unreleased_strikes {
        use std::fmt::Write;
        write!(
            line,
            "\nunreleased strike on track {}, channel {}, pitch {}, tick {}",
            strike.track, strike.channel, strike.pitch, strike.tick
        )
        .expect("writing to a String succeeds");
    }
    line
}

fn ranked_against(pair: battuta::RankedPairKind) -> &'static str {
    use battuta::RankedPairKind::*;
    match pair {
        ProgramBeforeStrike | AllSoundOffAndStrike | AllNotesOffAndStrike | SostenutoAndStrike
        | ReleaseAndStrike => "strikes of that channel",
        DamperAfterRelease | SostenutoAndRelease => "releases of that channel",
        BankSelectBeforeProgram => "a program change",
        ParameterSelectBeforeData | ControllerResetAndData => "a parameter data message",
        ControllerResetAndBend => "a bend",
        ControllerResetAndPressure => "a pressure statement",
        ControllerResetOrder | ControllerOrder => "another controller statement",
        DamperAndAllNotesOff | SostenutoAndAllNotesOff => "an all notes off message",
        _ => "a causal event",
    }
}

#[derive(serde::Serialize)]
pub struct WithPassageDisclosure<T> {
    #[serde(flatten)]
    pub receipt: T,
    #[serde(flatten)]
    pub passage: PassageDisclosures,
}

#[derive(Default, serde::Serialize)]
pub struct PassageDisclosures {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    passage_note_overlaps: Vec<battuta::passage::PassageNoteOverlap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    passage_rig_limits: Option<battuta::rig::PassageRigLimits>,
}

impl PassageDisclosures {
    pub fn disclose(&mut self, passage: battuta::rig::PassageDisclosure<'_>) {
        for note in passage.note_overlaps {
            eprintln!("{}", passage_note_overlap(note));
        }
        self.passage_note_overlaps
            .extend_from_slice(passage.note_overlaps);
        if let Some(limits) = passage.rig_limits {
            for site in &limits.sites {
                eprintln!("{}", passage_rig_limit(&limits.fluidsynth, site));
            }
            self.passage_rig_limits = Some(limits.clone());
        }
    }
}

fn passage_rig_limit(version: &str, site: &battuta::rig::SostenutoSite) -> String {
    use battuta::rig::SostenutoSiteKind::*;
    let effect = match site.kind {
        SostenutoLiftUnderDamper => "can release CC66-latched notes while the damper is still held",
        SostenutoRestatementWhileKeyHeld => "can latch held keys at a same-value CC66 restatement",
        _ => "may play these pitches differently at this CC66 event",
    };
    format!(
        "FluidSynth {version} {effect} at passage track {}, tick {} (channel {}, pitches {:?}). \
         The passage may sound different from the whole Take.",
        site.track, site.tick, site.channel, site.pitches,
    )
}

fn passage_note_overlap(overlap: &battuta::passage::PassageNoteOverlap) -> String {
    use battuta::passage::OmittedNoteEvent;
    let event = match overlap.event {
        OmittedNoteEvent::Strike => "strike",
        OmittedNoteEvent::Release => "release",
        _ => "event",
    };
    format!(
        "the passage omits the {event} at tick {} of note {}, which overlaps kept note {} on the same channel and pitch. \
         Playback may differ from the whole Take.", overlap.tick, overlap.omitted_note, overlap.kept_note,
    )
}

pub fn error_detail(error: &battuta::Error) -> String {
    use battuta::{Error, SysExOrderAgainst};
    match error {
        Error::CausalPairUnranked {
            stating,
            against: resetting,
            tick,
            channel,
            pair: battuta::RankedPairKind::GmSystemOnAndProgram,
        } => format!(
            "at tick {tick}, this Edit Set leaves a program change for channel {channel} on track \
             {stating} unordered against General MIDI System On on track {resetting}. A player \
             that reads the reset second may clear the Program. Nothing has been written.\n\n\
             Move the statement to another Tick, or name the affected Program site: \
             --allow-unranked t{stating}:c{channel}:s{tick}"
        ),
        Error::PassageWouldLoseSysExOrder {
            sysex_track,
            sysex_tick,
            other_track,
            other_tick,
            against,
        } => {
            let (message, against) = match against {
                SysExOrderAgainst::Tuning => ("a SysEx message", "another SysEx tuning"),
                SysExOrderAgainst::ChannelMessage => ("a SysEx message", "a channel message"),
                SysExOrderAgainst::Strike => ("a SysEx message", "a strike that reads the tuning"),
                SysExOrderAgainst::MasterVolume => (
                    "a broadcast Master Volume write",
                    "another broadcast Master Volume write",
                ),
                _ => ("a SysEx message", "another message"),
            };
            format!(
                "this passage would put {message} from tick {sysex_tick} on track {sysex_track} \
                 and {against} from tick {other_tick} on track {other_track} at its first Tick. The Take \
                 orders those messages by Tick. On different tracks the passage would state no order \
                 between them. Nothing has been written.\n\n\
                 Play the whole Take or choose a passage that does not collapse these messages."
            )
        }
        Error::StrikeAtCut {
            track,
            tick,
            channel,
            pitch,
            controller,
        } => {
            let cut = match controller {
                120 => "all sound off",
                123 => "all notes off",
                124 => "omni mode off",
                125 => "omni mode on",
                126 => "mono mode on",
                127 => "poly mode on",
                _ => "cut",
            };
            format!(
                "on track {track}, at tick {tick}, the strike of pitch {pitch} on channel {channel} \
                 meets CC{controller} ({cut}). The cut can silence the strike or the strike can follow \
                 the cut; the Edit Set cannot choose an order."
            )
        }
        Error::SourceReplayFailed { side, take, source } => format!(
            "side {side} ({}) cannot be checked: its Edit Set does not apply to the common Take. \
             {} An Alternative is checked by replaying the Edit Set that made it on the Take it \
             was made from, so this is not the Edit Set, or not the common Take, it was made with. \
             Nothing has been written.",
            take.display(),
            error_detail(source),
        ),
        Error::CoreInvalid(source) => format!(
            "each Alternative is sound and the two cannot be made together: {} This was found \
             building the combined Take and is reported as found, which is not a claim that nothing \
             else stands in the way. Nothing has been written.",
            error_detail(source),
        ),
        Error::CombinedReleaseOrder {
            tick,
            first,
            second,
            via,
        } => {
            let path = if via.is_empty() {
                String::new()
            } else {
                let notes = via.iter().map(ToString::to_string).collect::<Vec<_>>();
                format!(" through {}", notes.join(", "))
            };
            format!(
                "at tick {tick}, note {first} needs to release before {second} to keep its release \
                 message, but the Alternatives require the opposite order{path}."
            )
        }
        Error::CombinedReleaseChanged(id) => {
            format!("the finished Take pairs note {id} with a different release message.")
        }
        Error::CombinedSharedChannelReleaseOrder { first, second } => format!(
            "note {first} would finish after {second}, one note ending inside another on the same \
             channel and pitch across tracks. A release cannot identify which note it ends."
        ),
        _ => error.to_string(),
    }
}

pub fn error(error: &battuta::Error) -> String {
    use battuta::derive::PpqTickRefusal;
    use battuta::Error;

    match error {
        Error::CarriedStrikeOrder { track, tick, channel, pitch, against, pair } => {
            let counterpart = match against {
                midly::MidiMessage::ProgramChange { program } => format!("program change to {}", program.as_int()),
                midly::MidiMessage::Controller { controller, value } => format!("CC{} value {}", controller.as_int(), value.as_int()),
                _ => pair.named().to_string(),
            };
            format!(
                "mid: on track {track}, at tick {tick}, the strike of pitch {pitch} on channel {channel} \
                 cannot keep its carried Rank against {counterpart}. Nothing has been written."
            )
        }
        Error::CausalPairUnranked { tick, channel, stating, against, pair }
            if *pair != battuta::RankedPairKind::GmSystemOnAndProgram => format!(
            "mid: at tick {tick}, this Edit Set leaves {} across tracks {stating} and {against} on channel {channel}. \
             The file states no order between them. Nothing has been written.\n\n\
             If you know what you are doing here, name the site: --allow-unranked t{stating}:c{channel}:s{tick}",
            pair.named(),
        ),
        Error::TruncatedTake { path, truncated } => {
            format!(
                "mid: {} is an {}",
                path.display(),
                incomplete_take(truncated)
            )
        }
        Error::DeriveInexactPpq {
            before_ppq,
            after_ppq,
            ..
        } => format!(
            "mid: cannot rescale the target from {after_ppq} PPQ to {before_ppq} PPQ: \
             one PPQ must be a positive integer multiple of the other"
        ),
        Error::DerivePpqTick {
            rescaling, reason, ..
        } => {
            let reason = match reason {
                PpqTickRefusal::OffGrid => "its Tick is not divisible by the factor",
                PpqTickRefusal::TickOverflow => "the resulting Tick exceeds the range of a Tick",
                PpqTickRefusal::DeltaOverflow => {
                    "the resulting gap exceeds the range of a MIDI delta"
                }
            };
            format!(
                "mid: cannot rescale the target from {} PPQ to {} PPQ by factor {}: {reason}",
                rescaling.after_ppq, rescaling.before_ppq, rescaling.factor
            )
        }
        _ => format!("mid: {}", error_detail(error)),
    }
}

pub fn input_track_end(
    side: &str,
    path: &std::path::Path,
    difference: &battuta::derive::UnreachableDifference,
) -> String {
    format!(
        "{side} {}: {}",
        path.display(),
        unreachable_difference(difference)
    )
}

pub fn unreachable_difference(difference: &battuta::derive::UnreachableDifference) -> String {
    use battuta::derive::UnreachableKind;
    let kind = match difference.kind {
        UnreachableKind::Ppq => "PPQ",
        UnreachableKind::Header => "header",
        UnreachableKind::TrackStructure => "track structure",
        UnreachableKind::TrackEnd => "track end",
        UnreachableKind::Note => "note",
        UnreachableKind::Controller => "Controller",
        UnreachableKind::Program => "Program",
        UnreachableKind::Tempo => "tempo",
        UnreachableKind::Bend => "Bend",
        UnreachableKind::EventOrder => "event order",
        UnreachableKind::SysExOrder => "SysEx order",
        UnreachableKind::Unranked => "order across tracks",
        UnreachableKind::Uncompared(kind) => uncompared(kind),
        _ => "unrecognised difference kind",
    };
    match (difference.track, difference.tick) {
        (Some(track), Some(tick)) => format!("{kind} on track {track} at Tick {tick}"),
        (Some(track), None) => format!("{kind} on track {track}"),
        (None, _) => kind.to_string(),
    }
}
