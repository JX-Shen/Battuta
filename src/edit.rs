use crate::controller::{FIRST_CHANNEL_MODE, RESET_ALL_CONTROLLERS};
use crate::error::{Error, Result};
use crate::note::{Note, NoteId};
use crate::reading::{Candidate, Reading, Timeline};
use crate::take::Take;
use crate::track::{invalid_track_ends, ChannelState, Placement, Rewrite, Stated, Statement};
use midly::num::{u24, u4, u7};
use midly::{Format, MetaMessage, MidiMessage, TrackEventKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A batch of Edits, applied together. The on-disk form is `edits.json`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EditSet {
    pub edits: Vec<Edit>,
}

/// One mechanical change to a Take.
///
/// Mechanical is the whole point: an Edit says which note and what number, never
/// what the change is *for*. Musical intent belongs to the agent holding it, and
/// this enum is where it would leak in if it ever did.
///
/// The discriminator is `kind`, not `op`: an Edit Set contains Edits, and a key
/// that called them operations would seed the word into every sentence written
/// about them. See `GLOSSARY.md` under **Edit**.
///
/// Every number is `i64` on purpose. A field typed to what MIDI can hold would
/// turn an out-of-range value into a JSON parse failure that does not say which
/// number was wrong; kept wide, the number is reported as itself.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive] // #107
pub enum Edit {
    SetVelocity {
        id: NoteId,
        velocity: i64,
    },
    TransposeNote {
        id: NoteId,
        semitones: i64,
    },
    MoveNote {
        id: NoteId,
        delta_ticks: i64,
    },
    ResizeNote {
        id: NoteId,
        delta_ticks: i64,
    },
    DeleteNote {
        id: NoteId,
    },
    AddNote {
        track: i64,
        channel: i64,
        pitch: i64,
        start: i64,
        duration: i64,
        velocity: i64,
    },
    /// Which Program a channel is on from a Tick: the first Edit that names no
    /// note at all.
    ///
    /// It states an address rather than naming an identity, because there may be
    /// nothing there yet to name — a Take that states no Program for this
    /// channel is the ordinary case, and it is the one where saying so matters
    /// most. ADR-0002's content addressing is for notes; this does not go
    /// through it and is not an exception to it.
    ///
    /// The track is stated rather than inferred. Which track carries a channel's
    /// program change is the author's arrangement of the file, and a tool that
    /// guessed would move somebody's orchestration onto a track they did not put
    /// it on.
    SetProgram {
        track: i64,
        channel: i64,
        tick: i64,
        program: i64,
    },

    /// What a channel holds for a Controller from a Tick.
    ///
    /// States an address for the reason `set_program` does: the ordinary case is
    /// a Take that holds nothing there yet, and that is the case where saying so
    /// matters most. One address holds one value, so this changes the statement
    /// at that Tick when there is one and creates it when there is not.
    ///
    /// A curve is dozens of these, and that is what an Edit Set is for. There is
    /// no Edit that names a stretch: a selector would be a query language, one
    /// step from the composition DSL `CHARTER.md` forbids by name, and it would
    /// reopen the hole ADR-0002's amendment closed. See #13.
    SetController {
        track: i64,
        channel: i64,
        controller: i64,
        tick: i64,
        value: i64,
    },

    /// Take away what a channel states for a Controller at a Tick.
    ///
    /// Names rather than states: there has to be something there to take away,
    /// and an address holding nothing is an Edit Set written against a different
    /// Take. It is refused for the reason `delete_note` refuses an identity it
    /// cannot find.
    DeleteController {
        track: i64,
        channel: i64,
        controller: i64,
        tick: i64,
    },

    /// Move what a channel states for a Controller from one Tick to another.
    ///
    /// Names, like `delete_controller`. It exists rather than being left to a
    /// delete and a state because the *action* is what a diff can see: a whole
    /// crescendo arriving a Bar later is a move, and expressing it as thirty
    /// deletions and thirty statements would leave the Edit Set unable to say
    /// even that much.
    ///
    /// Landing on an address that already holds a value overwrites it: reading
    /// effects as ordered makes this move the thing that happened last, so what
    /// it carries is what the channel holds there afterwards. Where the
    /// destination states one Controller twice, the statement in force is the one
    /// overwritten and the other stays — it was named by nothing (ADR-0003), so
    /// the address is left holding two events and one value, as it arrived.
    ///
    /// It names, so it means the event it resolved against for the whole Edit
    /// Set. A second `move_controller` on that event asks for a further distance
    /// from wherever the first one left it, as a second `move_note` does. See
    /// #18.
    MoveController {
        track: i64,
        channel: i64,
        controller: i64,
        tick: i64,
        delta_ticks: i64,
    },

    /// State the tempo from a Tick, changing the statement in force there or
    /// inserting one on the named track. See #84.
    SetTempo {
        track: i64,
        tick: i64,
        micros_per_quarter: i64,
    },

    /// Remove the statement in force at this track and Tick in the input Take.
    /// See #85.
    DeleteTempo {
        track: i64,
        tick: i64,
    },
}

impl EditSet {
    pub fn read(path: &Path) -> Result<EditSet> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::Read {
            path: path.to_path_buf(),
            source,
        })?;
        serde_json::from_str(&text).map_err(|source| Error::EditSetUnreadable {
            path: path.to_path_buf(),
            source,
        })
    }
}

/// What one Edit does to the note it named.
///
/// Only the kinds that name a note are here. `add_note` is deliberately not,
/// and neither is anything that states what a channel is on — those create a
/// note or address a channel, and keeping them apart is what lets every match
/// below be exhaustive: a kind fitting neither shape cannot be routed into the
/// wrong one, because there is nowhere for it to go until somebody says where.
/// That is what happened when the Program and Controller kinds arrived: each
/// needed its own shape, and neither could be squeezed into this one.
enum Change {
    Velocity(i64),
    Transpose(i64),
    Move(i64),
    Resize(i64),
    Delete,
}

/// The note `add_note` states. Wide numbers, for the reason `Edit`'s are.
struct NewNote {
    track: i64,
    channel: i64,
    pitch: i64,
    start: i64,
    duration: i64,
    velocity: i64,
}

/// The Controller `set_controller` states. Wide numbers, for the reason `Edit`'s
/// are.
struct NewController {
    track: i64,
    channel: i64,
    controller: i64,
    tick: i64,
    value: i64,
}

/// What one named Controller Edit does to the event it named.
enum ControllerChange {
    Delete,
    Move(i64),
}

/// The Program `set_program` states. Wide numbers, for the reason `Edit`'s are.
struct NewProgram {
    track: i64,
    channel: i64,
    tick: i64,
    program: i64,
}

/// An Edit once it has been looked up against the input Take. One shape per sort
/// of Edit: those naming a note, the one stating a note, the one stating which
/// Program a channel is on, and those stating or naming a Controller or tempo.
///
/// An Edit that states an address carries the address, because there may be
/// nothing there to name; an Edit that names carries what it found, because
/// finding it again later would be finding something else.
enum Landing {
    Named(Change, Note),
    Stated(NewNote),
    Orchestrated(NewProgram),
    Controlled(NewController),
    NamedController(ControllerChange, crate::controller::ControllerEvent),
    SetTempo {
        track: i64,
        tick: i64,
        micros_per_quarter: i64,
    },
    DeleteTempo {
        track: usize,
        tick: u32,
        event: usize,
    },
}

/// Every identity in the Edit Set, resolved against the input Take before any
/// effect lands (ADR-0002).
///
/// This is the one place the kinds are told apart. Those naming a note are paired
/// here with the note they named. `add_note` names none: it is the only kind that
/// creates an identity, so it states a note rather than naming one, and it has
/// nothing to look up. A consequence falls straight out — an Edit can never name
/// a note an earlier `add_note` created, because that note is not in the list
/// being searched. The Controller kinds that name rather than state are looked up
/// here too, against the input Take and for the same reason.
fn resolve(
    notes: &[Note],
    stated: &[crate::controller::ControllerEvent],
    tracks: &[Rewrite],
    edits: &[Edit],
) -> Result<Vec<Landing>> {
    // A named Controller Edit is looked up in the *input* Take, before any
    // effect lands, for the reason an identity is: targets are fixed while
    // effects are ordered. So a `move_controller` naming an address an earlier
    // `set_controller` in the same Edit Set created is refused — that address
    // held nothing in the Take this Edit Set was written against.
    //
    // The *last* statement at the address, because that is the one in force and
    // so the one an Edit naming the address means. What is carried away from
    // here is the event, not the address: a second Edit naming the same address
    // means the same event, wherever an earlier Edit has since put it, and the
    // other statement at that address was named by nothing and stays put
    // (ADR-0003). See #18.
    let named = |track: i64, channel: i64, controller: i64, tick: i64, change| {
        stated
            .iter()
            .rev()
            .find(|event| {
                i64::try_from(event.stated.track) == Ok(track)
                    && i64::from(event.stated.channel) == channel
                    && i64::from(event.stated.controller) == controller
                    && i64::from(event.stated.tick) == tick
            })
            .map(|event| Landing::NamedController(change, event.clone()))
            .ok_or(Error::UnknownController {
                track,
                channel,
                controller,
                tick,
            })
    };
    let note = |id: &NoteId, change| {
        notes
            .iter()
            .find(|note| &note.id == id)
            .cloned()
            .map(|note| Landing::Named(change, note))
            .ok_or_else(|| Error::UnknownNote(id.to_string()))
    };
    edits
        .iter()
        .map(|edit| match *edit {
            Edit::SetVelocity { ref id, velocity } => note(id, Change::Velocity(velocity)),
            Edit::TransposeNote { ref id, semitones } => note(id, Change::Transpose(semitones)),
            Edit::MoveNote {
                ref id,
                delta_ticks,
            } => note(id, Change::Move(delta_ticks)),
            Edit::ResizeNote {
                ref id,
                delta_ticks,
            } => note(id, Change::Resize(delta_ticks)),
            Edit::DeleteNote { ref id } => note(id, Change::Delete),
            Edit::AddNote {
                track,
                channel,
                pitch,
                start,
                duration,
                velocity,
            } => Ok(Landing::Stated(NewNote {
                track,
                channel,
                pitch,
                start,
                duration,
                velocity,
            })),
            // Nothing to look up: the address may name a moment the Take says
            // nothing at, which is the case this kind exists for.
            Edit::SetProgram {
                track,
                channel,
                tick,
                program,
            } => Ok(Landing::Orchestrated(NewProgram {
                track,
                channel,
                tick,
                program,
            })),
            // Nothing to look up either: the address may hold nothing yet, which
            // is the ordinary case and the one this kind exists for.
            Edit::SetController {
                track,
                channel,
                controller,
                tick,
                value,
            } => Ok(Landing::Controlled(NewController {
                track,
                channel,
                controller,
                tick,
                value,
            })),
            Edit::DeleteController {
                track,
                channel,
                controller,
                tick,
            } => named(track, channel, controller, tick, ControllerChange::Delete),
            Edit::MoveController {
                track,
                channel,
                controller,
                tick,
                delta_ticks,
            } => named(
                track,
                channel,
                controller,
                tick,
                ControllerChange::Move(delta_ticks),
            ),
            Edit::SetTempo {
                track,
                tick,
                micros_per_quarter,
            } => Ok(Landing::SetTempo {
                track,
                tick,
                micros_per_quarter,
            }),
            Edit::DeleteTempo { track, tick } => {
                let (track, tick) = tempo_address(tracks.len(), track, tick)?;
                let event = tracks[track]
                    .tempo_at(tick)
                    .ok_or(Error::UnknownTempo { track, tick })?;
                Ok(Landing::DeleteTempo { track, tick, event })
            }
        })
        .collect()
}

/// Apply an Edit Set to a Take, producing a new one. The input is never touched.
///
/// Every identity is resolved before the first effect lands, so Edits apply in
/// the order given with their effects ordered while their targets were all fixed
/// in advance.
pub fn apply(take: &Take, edit_set: &EditSet) -> Result<Take> {
    apply_allowing(take, edit_set, &[])
}

/// The same, allowing named sites to be left in an order the file does not
/// state.
///
/// Separate from `apply` rather than a parameter on it, because an allowance is
/// not part of an Edit Set: the Edit Set says what to do to the music, and this
/// says who is answering for a place where the file cannot say what the music
/// is. A caller that has nothing to answer for never has to mention it. See #26.
pub fn apply_allowing(take: &Take, edit_set: &EditSet, allowed: &[Site]) -> Result<Take> {
    Ok(apply_traced(take, edit_set, allowed)?.0)
}

/// Which event of the input Take each written event is: per track, per
/// position in the written track, the index the event arrived at — `None` for
/// one an Edit added and for the end-of-track, which is re-appended.
pub(crate) type Origins = Vec<Vec<Option<usize>>>;

/// `apply_allowing`, saying as well which input event each written one is.
///
/// One path, not two: `apply_allowing` is this with the trace dropped, so what
/// `combine` replays an Alternative's account through is exactly what `mid
/// apply` ran when the Alternative was made.
pub(crate) fn apply_traced(
    take: &Take,
    edit_set: &EditSet,
    allowed: &[Site],
) -> Result<(Take, Origins)> {
    take.require_complete()?;
    if let Some((track, tick)) = invalid_track_ends(&take.smf()?).next() {
        return Err(Error::InvalidTrackEnd {
            path: take.described_path(),
            track,
            tick,
        });
    }
    apply_checked(take, edit_set, allowed, &mut Err)
}

/// Construct a candidate once, visiting checks in ordinary apply's order (#83).
pub(crate) fn apply_checked(
    take: &Take,
    edit_set: &EditSet,
    allowed: &[Site],
    conflict: &mut impl FnMut(Error) -> Result<()>,
) -> Result<(Take, Origins)> {
    let notes = take.notes()?;
    let mut smf = take.smf()?;
    let shared_timeline = smf.header.format != Format::Sequential;
    // Every track is opened before the first Edit lands, and every Edit reaches
    // its events by the index its identity resolved to. Those indices stay valid
    // for the whole loop because nothing here ever shifts one — see `track`.
    let mut tracks: Vec<Rewrite> = smf.tracks.iter().map(|track| Rewrite::of(track)).collect();
    let resolved = resolve(&notes, &take.controller_events()?, &tracks, &edit_set.edits)?;
    let tempos_edited = resolved.iter().any(|landing| {
        matches!(
            landing,
            Landing::SetTempo { .. } | Landing::DeleteTempo { .. }
        )
    });

    // Every note the finished Take will hold, named by the two slots that carry
    // it rather than by an identity: identities are what the finished Take is
    // read *for*, and this list is what says whether reading it will come back
    // with the notes that were put in.
    let mut sounding: Vec<NoteSlots> = notes
        .iter()
        .map(|note| NoteSlots {
            track: note.track,
            on: note.on_event,
            off: note.off_event,
        })
        .collect();

    for landing in resolved {
        match landing {
            Landing::Named(change, note) => change_note(&mut tracks[note.track], change, &note)?,
            Landing::Stated(new) => sounding.push(add(&mut tracks, new)?),
            Landing::Orchestrated(new) => set_program(&mut tracks, new)?,
            Landing::Controlled(new) => state_controller(&mut tracks, new)?,
            Landing::NamedController(change, named) => {
                change_controller(&mut tracks, change, named)?
            }
            Landing::SetTempo {
                track,
                tick,
                micros_per_quarter,
            } => state_tempo(&mut tracks, track, tick, micros_per_quarter)?,
            Landing::DeleteTempo { track, tick, event } => {
                if !tracks[track].holds(event) {
                    return Err(Error::TempoAlreadyDeleted { track, tick });
                }
                tracks[track].remove(event);
            }
        }
    }
    for (number, track) in tracks.iter_mut().enumerate() {
        track.restore_carried_strike_ranks();
        track.keep_carried_strike_order(number, conflict)?;
    }
    let expected = stay_distinct(&tracks, &sounding, conflict)?;
    if shared_timeline {
        stay_rankable(&tracks, &smf, allowed, conflict)?;
    }
    let same_tick_strikes: BTreeMap<_, _> = sounding
        .iter()
        .filter(|note| {
            let track = &tracks[note.track];
            track.holds(note.on) && track.tick(note.on) == track.tick(note.off)
        })
        .map(|note| ((note.track, note.off), note.on))
        .collect();
    for (number, track) in tracks.iter().enumerate() {
        track.stay_placed(
            number,
            |release| same_tick_strikes.get(&(number, release)).copied(),
            conflict,
        )?;
    }

    let mut origins: Origins = Vec::with_capacity(tracks.len());
    smf.tracks = tracks
        .into_iter()
        .zip(&smf.tracks)
        .map(|(track, source)| {
            let (events, indices) = track.finish()?;
            origins.push(
                indices
                    .iter()
                    .map(|&index| (index < source.len()).then_some(index))
                    .chain([None])
                    .collect(),
            );
            Ok(events)
        })
        .collect::<Result<_>>()?;
    let result = Take::from_smf(&smf)?;
    if shared_timeline && tempos_edited {
        tempos_stay_rankable(take, &result, conflict)?;
    }
    let found = result.notes()?;
    let by_id: BTreeMap<_, _> = found.iter().map(|note| (&note.id, note)).collect();
    for wanted in &expected {
        match by_id.get(&wanted.id) {
            None => conflict(Error::NoteEventsLost(wanted.id.to_string()))?,
            Some(actual) if actual.start + actual.duration != wanted.tick => {
                conflict(Error::NoteReleaseChanged {
                    id: wanted.id.to_string(),
                    expected: wanted.tick,
                    actual: actual.start + actual.duration,
                })?;
            }
            _ => {}
        }
    }
    if smf.header.format == Format::Parallel && smf.tracks.len() > 1 {
        let original: BTreeMap<_, _> = notes
            .iter()
            .map(|note| ((note.track, note.on_event), note))
            .collect();
        let kept = found.iter().map(|note| {
            let source = origins[note.track][note.on_event]
                .and_then(|index| original.get(&(note.track, index)).copied());
            (note, source)
        });
        shared_release_conflicts(kept, allowed, &mut |error| {
            if matches!(error, Error::CombinedSharedChannelReleaseCoincidence { .. }) {
                conflict(error)?;
            }
            Ok(())
        })?;
    }
    Ok((result, origins))
}

/// Compare candidate statements at their original Ticks, using the same
/// reduction as inspection. An unchanged conflicting pair may be carried (#82).
fn tempos_stay_rankable(
    before: &Take,
    after: &Take,
    conflict: &mut impl FnMut(Error) -> Result<()>,
) -> Result<()> {
    let spans = after.unranked_tempos(None)?;
    if spans.is_empty() {
        return Ok(());
    }
    let carried = before.unranked_tempos(None)?;
    for span in spans {
        let previous = carried
            .binary_search_by_key(&span.from, |previous| previous.from)
            .ok()
            .map_or(&[][..], |index| carried[index].candidates.as_slice());
        for changed in &span.candidates {
            let value = changed.value.micros_per_quarter;
            if previous
                .binary_search_by_key(&changed.track, |candidate| candidate.track)
                .is_ok_and(|index| previous[index].value.micros_per_quarter == value)
            {
                continue;
            }
            let other = span
                .candidates
                .iter()
                .find(|candidate| candidate.value.micros_per_quarter != value)
                .expect("a conflict has differing values");
            conflict(Error::TemposUnranked {
                tick: span.from,
                track: changed.track,
                value,
                other_track: other.track,
                other_value: other.value.micros_per_quarter,
            })?;
            // The clock is global. These candidates describe one conflicting Tick.
            break;
        }
    }
    Ok(())
}

/// The two slots carrying one note of the Take being built.
struct NoteSlots {
    track: usize,
    on: usize,
    off: usize,
}

/// What a note-off can name, and so the group inside which two notes can be
/// mistaken for one another: a track, a channel and a pitch.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Addressed {
    track: usize,
    channel: u8,
    pitch: u8,
}

/// One note as this check sees it: where its strike lands among the events of
/// its Tick, and the Tick its release falls on.
///
/// The strike carries its rank because two notes struck together still begin
/// in an order.
struct Sounding {
    strike: (u32, i64),
    released: u32,
}

struct ExpectedNote {
    id: NoteId,
    tick: u32,
}

/// Check note order and collect the expected releases. The reread checks
/// every release Tick (#77). A release message can change hands at that Tick
/// and `diff` reports it (#133).
///
/// A note-off names a channel and a pitch, never the note-on it ends, so a
/// reader hands the first release to the earliest note of that channel and pitch
/// still sounding. That is right only while such notes finish in the order they
/// began. Let one finish inside another and re-reading the Take gives each of
/// them the other's length — an `apply` that succeeded, a file that plays, and
/// two lengths quietly swapped. It cannot even be undone: a later `delete_note`
/// would take the release the reader had given to the *other* note.
///
/// Notes no Edit touched cannot reach this. They kept the slots they were paired
/// in, and pairing produced them in finishing order to begin with — so anything
/// caught here is something an Edit did.
fn stay_distinct(
    tracks: &[Rewrite],
    sounding: &[NoteSlots],
    conflict: &mut impl FnMut(Error) -> Result<()>,
) -> Result<Vec<ExpectedNote>> {
    let mut grouped: BTreeMap<Addressed, Vec<Sounding>> = BTreeMap::new();
    for note in sounding {
        let track = &tracks[note.track];
        if !track.holds(note.on) {
            continue;
        }
        let Some((channel, pitch)) = track.struck(note.on) else {
            continue;
        };
        grouped
            .entry(Addressed {
                track: note.track,
                channel,
                pitch,
            })
            .or_default()
            .push(Sounding {
                strike: track.place(note.on),
                released: track.tick(note.off),
            });
    }

    let mut expected = Vec::new();
    for (addressed, mut notes) in grouped {
        notes.sort_by_key(|note| note.strike);
        // Struck in this order, they have to be released in it too: a reader
        // hands the first release to the earliest note still sounding, so one
        // that began first and ends last would be handed the shorter length.
        let mut inverted = false;
        for pair in notes.windows(2) {
            if pair[0].released > pair[1].released {
                conflict(Error::NotesIndistinguishable {
                    track: addressed.track,
                    channel: addressed.channel,
                    pitch: addressed.pitch,
                    first: pair[0].strike.0,
                    second: pair[1].strike.0,
                })?;
                inverted = true;
            }
        }
        // After reporting inversions, compare the release sequence a FIFO
        // reader should find. Otherwise the same inversion would also be
        // reported as two mismatches and obscure independent carried releases.
        let mut releases = Vec::new();
        if inverted {
            releases.extend(notes.iter().map(|note| note.released));
            releases.sort_unstable();
        }
        let mut releases = releases.into_iter();
        let mut previous = None;
        let mut occurrence = 0;
        for note in notes {
            if previous == Some(note.strike.0) {
                occurrence += 1;
            } else {
                occurrence = 0;
                previous = Some(note.strike.0);
            }
            expected.push(ExpectedNote {
                id: NoteId::new(
                    addressed.track,
                    addressed.channel,
                    addressed.pitch,
                    note.strike.0,
                    occurrence,
                ),
                tick: releases.next().unwrap_or(note.released),
            });
        }
    }
    Ok(expected)
}

/// One site the run is allowed to leave unranked: a track, channel and Tick.
///
/// For a channel-state statement and a strike, name the statement (#42).
/// For two notes' coincident releases across tracks, name either release (#133).
/// Spelled `t2:c0:s1920` — the same three letters a note's
/// identity uses for the same three facts (ADR-0002), so that one grammar
/// answers "which track, which channel, which Tick" wherever it is asked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Site {
    pub track: usize,
    pub channel: u8,
    pub tick: u32,
}

impl std::str::FromStr for Site {
    type Err = Error;

    /// `t2:c0:s1920`, and nothing else. Three parts, each a letter and a number,
    /// in one order — the grammar a note's identity already uses, so that a
    /// reader who can read one can read the other.
    fn from_str(site: &str) -> Result<Site> {
        let malformed = || Error::UnrankedSiteMalformed(site.to_string());
        let [track, channel, tick] =
            <[&str; 3]>::try_from(site.split(':').collect::<Vec<_>>()).map_err(|_| malformed())?;
        fn number<T: std::str::FromStr>(part: &str, letter: char, site: &str) -> Result<T> {
            part.strip_prefix(letter)
                .and_then(|digits| digits.parse().ok())
                .ok_or_else(|| Error::UnrankedSiteMalformed(site.to_string()))
        }
        Ok(Site {
            track: number(track, 't', site)?,
            channel: number(channel, 'c', site)?,
            tick: number(tick, 's', site)?,
        })
    }
}

/// Compare the completed tuning/strike meetings in the final Edit Set with
/// the meetings those same participants already had on input (#159).
fn new_tuning_meetings(
    tracks: &[Rewrite<'_>],
    source: &midly::Smf<'_>,
) -> BTreeSet<(u32, u8, usize, usize)> {
    use crate::rank::{is_strike, TuningHistory};

    let before = TuningHistory::read(source);
    // There is no Edit that creates a tuning SysEx.
    if !before.has_non_realtime_writes() {
        return BTreeSet::new();
    }
    let events: Vec<Vec<_>> = tracks
        .iter()
        .map(|track| track.ranked_events().collect())
        .collect();
    let after = TuningHistory::read_tracks(
        source.header.format,
        events
            .iter()
            .map(|track| track.iter().map(|&(tick, kind, _)| (tick, kind))),
    );
    let mut new = BTreeSet::new();
    for (against, track) in events.iter().enumerate() {
        for (index, &(tick, kind, origin)) in track.iter().enumerate() {
            let TrackEventKind::Midi { channel, message } = kind else {
                continue;
            };
            if !is_strike(&message) {
                continue;
            }
            let channel = channel.as_int();
            for tuning @ (_, stating, write) in
                after.meetings_at((tick, against, index), channel, message)
            {
                let write_origin = events[stating][write].2;
                let carried = origin.tick == Some(tick)
                    && write_origin.tick == Some(tuning.0)
                    && matches!(origin.kind, TrackEventKind::Midi { channel: old, message }
                    if old.as_int() == channel
                        && before.prepares(
                            (tick, stating, write_origin.index),
                            (tick, against, origin.index),
                            channel,
                            message,
                        ));
                if !carried {
                    new.insert((tick, channel, stating, against));
                }
            }
        }
    }
    new
}

/// Refuse a Take this Edit Set left depending on an order the file does not
/// state.
///
/// A Rank orders events within one track (ADR-0008). A channel's state written
/// on one track and a strike of that channel on another have no order the file
/// states, and none this project may invent: a Type-1 player merges the tracks,
/// the format does not say in which order, and a rule resting on how one
/// synthesiser happens to merge them would be a Rig deciding something about a
/// Piece. So the answer is a refusal, not a guess (`CHARTER.md`, ADR-0008).
///
/// Two shapes, and they are one condition seen from either end:
///
/// - a channel-state event, and a strike of its channel on another track at its
///   Tick. Reached from either side — a `set_program` landing where another
///   track already strikes, and an `add_note` landing where another track
///   already states — because the Edit Set created the collision either way and
///   which of the two it moved is not the point.
/// - a channel-state event, and another track stating the same address at its
///   Tick with a *different* value. Nothing is said where the values agree: both
///   orders leave the channel where the Take says, so the file determining no
///   order determines nothing.
///
/// Causal pairs are compared with the input events (#98). The legacy value
/// and strike checks cover the remaining cases, including a move or deletion's
/// source for continuing values (#78). Inspection reports carried sites.
fn stay_rankable(
    tracks: &[Rewrite],
    source: &midly::Smf<'_>,
    allowed: &[Site],
    conflict: &mut impl FnMut(Error) -> Result<()>,
) -> Result<()> {
    let named = |track: usize, channel: u8, tick: u32| {
        allowed.contains(&Site {
            track,
            channel,
            tick,
        })
    };

    let mut causal = BTreeSet::new();
    let mut causal_strikes = BTreeMap::new();
    let mut new_programs = Vec::new();
    let mut new_strike_ports = BTreeMap::<_, BTreeSet<_>>::new();
    if source.header.format == Format::Parallel && tracks.len() > 1 {
        let source_keys = crate::rank::KeyHistory::read(source);
        let events = tracks
            .iter()
            .enumerate()
            .flat_map(|(track, events)| {
                let mut port = None;
                events.ranked_events().map(move |(tick, kind, origin)| {
                    if let TrackEventKind::Meta(MetaMessage::MidiPort(written)) = kind {
                        port = Some(written);
                    }
                    (track, tick, kind, origin, port)
                })
            })
            .inspect(|&(track, tick, kind, origin, port)| {
                if let TrackEventKind::Midi { channel, message } = kind {
                    let channel = channel.as_int();
                    // An existing Program already met any reset at its Tick.
                    if origin.tick.is_none() && matches!(message, MidiMessage::ProgramChange { .. })
                    {
                        new_programs.push((track, tick, channel, port));
                    }
                    if origin.tick != Some(tick) && crate::rank::is_strike(&message) {
                        new_strike_ports
                            .entry((track, tick, channel))
                            .or_default()
                            .insert(port);
                    }
                }
            })
            .map(|(track, tick, kind, origin, _)| (track, tick, kind, origin));
        crate::rank::cross_track_pairs(
            events,
            |first, second| first.written || second.written,
            |tick, channel, pair, first, second| {
                use crate::RankedPairKind;
                let (from, against) = (first.2, second.2);
                let carried = from.tick == Some(tick)
                    && against.tick == Some(tick)
                    && source_keys.rank_pair_at(
                        tick,
                        (first.0, from.index, from.kind),
                        (second.0, against.index, against.kind),
                    ) == Some(pair);
                // Keep the existing Program/strike diagnostic in its traversal
                // order, but decide admission here with the other causal pairs.
                // Do not report other causal strike pairs again below.
                if crate::rank::is_strike(&second.1) {
                    let statement = match first.1 {
                        MidiMessage::ProgramChange { .. } => Some(Statement::program(channel)),
                        MidiMessage::Controller { controller, .. } => {
                            Some(Statement::controller(channel, controller.as_int()))
                        }
                        _ => None,
                    };
                    if let Some(statement) = statement {
                        let report = causal_strikes
                            .entry((first.0, second.0, tick, statement))
                            .or_insert(false);
                        *report |= pair == RankedPairKind::ProgramBeforeStrike && !carried;
                    }
                }
                let controller_against_reset = matches!(
                    (pair, second.1),
                    (RankedPairKind::ControllerResetOrder, MidiMessage::Controller { controller, .. })
                        if controller.as_int() < FIRST_CHANNEL_MODE
                );
                // The continuing reset rule addresses the affected
                // Controller's site and reads the final batch (#79).
                if !carried
                    && pair != RankedPairKind::ProgramBeforeStrike
                    && !controller_against_reset
                {
                    causal.insert((tick, channel, first.0, second.0, pair));
                }
            },
        );
    }
    if source.header.format == Format::Parallel && tracks.len() > 1 {
        causal.extend(new_tuning_meetings(tracks, source).into_iter().map(
            |(tick, channel, stating, against)| {
                (
                    tick,
                    channel,
                    stating,
                    against,
                    crate::RankedPairKind::TuningAndStrike,
                )
            },
        ));
    }
    for (tick, channel, stating, against, pair) in causal {
        if !named(stating, channel, tick) {
            conflict(Error::CausalPairUnranked {
                tick,
                channel,
                stating,
                against,
                pair,
            })?;
        }
    }

    let gm_reset_ticks: Vec<_> = source
        .tracks
        .iter()
        .map(|events| gm_resets_by_tick(events))
        .collect();
    for (stating, tick, channel, port) in new_programs {
        if named(stating, channel, tick) {
            continue;
        }
        for (resetting, resets) in gm_reset_ticks.iter().enumerate() {
            if resetting != stating && resets.get(&tick).is_some_and(|r| r.broadcast_to(port)) {
                conflict(Error::CausalPairUnranked {
                    stating,
                    against: resetting,
                    tick,
                    channel,
                    pair: crate::RankedPairKind::GmSystemOnAndProgram,
                })?;
            }
        }
    }

    let reports_against_strike = |stating, sounding, tick, statement| {
        causal_strikes
            .get(&(stating, sounding, tick, statement))
            .copied()
            .unwrap_or(true)
    };

    // Continuing values are reduced by the same reader as inspection (#42,
    // #78). Strike ordering below is a separate relation (ADR-0008).
    let final_statements: Vec<Vec<_>> = tracks
        .iter()
        .map(|track| track.stated().collect())
        .collect();
    let timelines = channel_timelines(&final_statements);
    let source_timelines = std::cell::OnceCell::new();
    for (stating, track) in tracks.iter().enumerate() {
        for (tick, statement) in track.affected_states() {
            if named(stating, statement.channel, tick) {
                continue;
            }
            let Some(timeline) = timelines.get(&statement) else {
                continue;
            };
            let Reading::Indeterminate { candidates } = timeline.at(tick) else {
                continue;
            };
            let Some(own) = candidates
                .iter()
                .find(|candidate| candidate.track == stating && candidate.tick == tick)
            else {
                continue;
            };
            for other in candidates
                .iter()
                .filter(|candidate| candidate.value != own.value)
            {
                if matches!(statement.state, ChannelState::Controller(_)) {
                    let source_timelines = source_timelines.get_or_init(|| {
                        let source: Vec<_> = source
                            .tracks
                            .iter()
                            .map(|events| {
                                let mut tick = 0;
                                events
                                    .iter()
                                    .filter_map(|event| {
                                        tick += event.delta.as_int();
                                        Stated::at(tick, &event.kind, false)
                                    })
                                    .collect()
                            })
                            .collect();
                        channel_timelines(&source)
                    });
                    if let Some((_, Reading::Indeterminate { candidates })) = source_timelines
                        .get(&statement)
                        .and_then(|timeline| timeline.moment_at(tick))
                    {
                        if candidates.contains(own) && candidates.contains(other) {
                            continue;
                        }
                    }
                }
                if own.value.is_none() || other.value.is_none() {
                    conflict(Error::ControllerUnrankedAgainstReset {
                        stating,
                        stated: other.track,
                        tick,
                        channel: statement.channel,
                        state: statement.state.named(),
                    })?;
                    continue;
                }
                conflict(Error::StatesUnrankedAgainstEachOther {
                    stating,
                    stated: other.track,
                    tick,
                    channel: statement.channel,
                    state: statement.state.named(),
                    asked: own.value.expect("a numeric statement"),
                    carried: other.value.expect("a numeric statement"),
                })?;
            }
        }
        for state in final_statements[stating]
            .iter()
            .filter(|state| state.written)
        {
            let statement = state.statement;
            if named(stating, statement.channel, state.tick) {
                continue;
            }
            for (other, elsewhere) in tracks.iter().enumerate() {
                if other == stating
                    || !reports_against_strike(stating, other, state.tick, statement)
                {
                    continue;
                }
                if elsewhere
                    .struck_notes()
                    .any(|note| note.tick == state.tick && note.channel == statement.channel)
                {
                    conflict(Error::StateUnrankedAgainstNotes {
                        stating,
                        sounding: other,
                        tick: state.tick,
                        channel: statement.channel,
                        state: statement.state.named(),
                    })?;
                }
            }
        }

        // The same condition from the notes' end: a strike this Edit Set wrote,
        // landing at a Tick another track states its channel at. The state event
        // is the site somebody would name, so it is the one the refusal is
        // addressed from, whichever end the Edit Set moved.
        for note in track.struck_notes().filter(|note| note.written) {
            for (other, elsewhere) in tracks.iter().enumerate() {
                if other == stating || named(other, note.channel, note.tick) {
                    continue;
                }
                let mut report = |state| {
                    conflict(Error::StateUnrankedAgainstNotes {
                        stating: other,
                        sounding: stating,
                        tick: note.tick,
                        channel: note.channel,
                        state,
                    })
                };
                for state in final_statements[other].iter().filter(|state| {
                    state.tick == note.tick
                        && state.statement.channel == note.channel
                        && reports_against_strike(other, stating, note.tick, state.statement)
                }) {
                    report(state.statement.state.named())?;
                }
                // A note can land on a carried Bend without editing it (#42).
                if note.source_tick != Some(note.tick)
                    && elsewhere.states_bend_at(note.channel, note.tick)
                {
                    report("bend".to_string())?;
                }
                if source.header.format == Format::Parallel
                    && note.source_tick != Some(note.tick)
                    && gm_reset_ticks[other].get(&note.tick).is_some_and(|resets| {
                        resets.single_packet
                            || new_strike_ports
                                .get(&(stating, note.tick, note.channel))
                                .is_some_and(|ports| {
                                    ports.iter().any(|port| resets.broadcast_to(*port))
                                })
                    })
                {
                    report("General MIDI System On".to_string())?;
                }
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct GmResets {
    single_packet: bool,
    broadcasts: BTreeSet<Option<u7>>,
}

impl GmResets {
    fn broadcast_to(&self, port: Option<u7>) -> bool {
        self.broadcasts
            .iter()
            .any(|&reset| crate::uncompared::ports_may_share(reset, port))
    }
}

fn gm_resets_by_tick(events: &[midly::TrackEvent<'_>]) -> BTreeMap<u32, GmResets> {
    let timed = events.iter().scan(0, |tick, event| {
        *tick += event.delta.as_int();
        Some((*tick, event.kind))
    });
    let mut by_tick: BTreeMap<u32, GmResets> = BTreeMap::new();
    for reset in crate::uncompared::routed_gm_system_on(timed) {
        let broadcast = reset.is_broadcast();
        if broadcast || reset.single_packet {
            let resets = by_tick.entry(reset.tick).or_default();
            // The single-packet strike check predates broadcast admission (#143).
            resets.single_packet |= reset.single_packet;
            if broadcast {
                resets.broadcasts.insert(reset.port);
            }
        }
    }
    by_tick
}

fn channel_timelines(by_track: &[Vec<Stated>]) -> BTreeMap<Statement, Timeline<Option<u8>>> {
    let mut statements: BTreeMap<Statement, Vec<_>> = BTreeMap::new();
    let mut resets: BTreeMap<u8, Vec<_>> = BTreeMap::new();
    for (track, stated) in by_track.iter().enumerate() {
        for (order, state) in stated.iter().enumerate() {
            let reset = state.statement.state == ChannelState::Controller(RESET_ALL_CONTROLLERS);
            let candidate = (
                order,
                Candidate {
                    track,
                    track_names: Vec::new().into(),
                    tick: state.tick,
                    value: (!reset).then_some(state.value),
                },
            );
            if reset {
                resets
                    .entry(state.statement.channel)
                    .or_default()
                    .push(candidate);
            } else if !matches!(state.statement.state, ChannelState::Controller(number) if number >= FIRST_CHANNEL_MODE)
            {
                statements
                    .entry(state.statement)
                    .or_default()
                    .push(candidate);
            }
        }
    }
    statements
        .into_iter()
        .map(|(statement, mut values)| {
            let timeline = if let ChannelState::Controller(number) = statement.state {
                if crate::rank::resets_controller(number) {
                    values.extend(
                        resets
                            .get(&statement.channel)
                            .into_iter()
                            .flatten()
                            .cloned(),
                    );
                }
                crate::controller::timeline(&crate::controller::ordered_effects(values))
            } else {
                Timeline::read(values.into_iter().map(|(_, candidate)| candidate))
            };
            (statement, timeline)
        })
        .collect()
}

/// One change, applied to the track the note it names is on.
fn change_note(track: &mut Rewrite, change: Change, note: &Note) -> Result<()> {
    // Every identity was resolved against the input Take, so one an earlier Edit
    // deleted still resolves — it simply has nowhere left for an effect to land.
    // Refused rather than quietly skipped.
    if !track.holds(note.on_event) {
        return Err(Error::NoteAlreadyDeleted(note.id.to_string()));
    }
    let lost = || Error::NoteEventsLost(note.id.to_string());

    match change {
        Change::Velocity(velocity) => {
            let velocity = midi_value(velocity, 127)
                .filter(|velocity| *velocity >= 1)
                .ok_or(Error::VelocityOutOfRange(velocity))?;
            track
                .set_velocity(note.on_event, velocity)
                .ok_or_else(lost)?;
        }

        // A note's key is on both of its events. Changing only the note-on would
        // leave a note struck and never released, and the Take would stop being
        // readable at all.
        Change::Transpose(semitones) => {
            // Keep the requested sum exact before checking the MIDI range. #81.
            let current_pitch = track.key(note.on_event).ok_or_else(lost)?;
            let landed = i128::from(current_pitch) + i128::from(semitones);
            let pitch = u8::try_from(landed)
                .ok()
                .filter(|pitch| *pitch <= 127)
                .ok_or(Error::TransposeOutOfRange {
                    id: note.id.to_string(),
                    semitones,
                    landed,
                })?;
            if pitch != current_pitch {
                track.set_key(note.on_event, pitch).ok_or_else(lost)?;
                track.set_key(note.off_event, pitch).ok_or_else(lost)?;
                // A strike enters a different occurrence address. Its release
                // keeps the written place at the same Tick (#143).
                let strike = if track.tick(note.on_event) == track.tick(note.off_event) {
                    Placement::TransposedZeroDurationStrike
                } else {
                    Placement::Strike
                };
                track.place_again(note.on_event, strike);
            }
        }

        // Both events move by the same amount, so the note keeps its length. The
        // delta times around them are re-derived at the end, from Ticks: nothing
        // here touches a neighbour.
        Change::Move(delta_ticks) => {
            let destination = |index| {
                let landed = i128::from(track.tick(index)) + i128::from(delta_ticks);
                u32::try_from(landed).map_err(|_| Error::MoveOutOfRange {
                    id: note.id.to_string(),
                    delta_ticks,
                    landed,
                })
            };
            let start = destination(note.on_event)?;
            let end = destination(note.off_event)?;
            if start != track.tick(note.on_event) {
                track.set_tick(note.on_event, start);
                track.place_again(note.on_event, Placement::Strike);
                track.set_tick(note.off_event, end);
                let release = if start == end {
                    Placement::ReleaseAfterStrike(note.on_event)
                } else {
                    Placement::Release
                };
                track.place_again(note.off_event, release);
            }
        }

        // The note-off alone moves, so the note keeps its start and with it its
        // identity. The two events are therefore placed by different rules, and
        // only one of them by ADR-0002's.
        //
        // The strike is deliberately left where it sits. Placing a note again is
        // how an Edit that *changes* an identity keeps from renumbering the notes
        // already at a Tick; a resize changes no identity, so re-placing its
        // strike would renumber notes nobody asked to touch and get nothing back.
        //
        // The release is placed again all the same, by the audible rule on
        // `Placement::Release` rather than the identity one — it arrived ranked
        // for the Tick it left. A release that goes nowhere never left, so it
        // keeps the rank it was written with; carried-in order is the author's
        // (ADR-0008). See #25.
        Change::Resize(delta_ticks) => {
            let landed = i128::from(track.tick(note.off_event)) + i128::from(delta_ticks);
            let duration = landed - i128::from(track.tick(note.on_event));
            let end = u32::try_from(landed)
                .ok()
                .filter(|_| duration >= 1)
                .ok_or_else(|| Error::ResizeOutOfRange {
                    id: note.id.to_string(),
                    delta_ticks,
                    duration,
                })?;
            if end != track.tick(note.off_event) {
                track.set_tick(note.off_event, end);
                track.place_again(note.off_event, Placement::Release);
            }
        }

        // Both events go or neither does. A note-off left behind would release a
        // note nothing in the Take ever struck.
        Change::Delete => {
            track.remove(note.on_event);
            track.remove(note.off_event);
        }
    }
    Ok(())
}

/// The one kind that creates a note rather than naming one.
///
/// Nothing states the new note's identity. It falls out of where the note lands,
/// derived from track, channel, pitch and start exactly as every other note's is
/// — which is what makes it indistinguishable, on a later `inspect`, from a note
/// that was always there.
fn add(tracks: &mut [Rewrite], new: NewNote) -> Result<NoteSlots> {
    let index = usize::try_from(new.track)
        .ok()
        .filter(|index| *index < tracks.len())
        .ok_or(Error::NoSuchTrack {
            track: new.track,
            tracks: tracks.len(),
        })?;
    let channel = midi_value(new.channel, 15).ok_or(Error::ChannelOutOfRange(new.channel))?;
    let pitch = midi_value(new.pitch, 127).ok_or(Error::PitchOutOfRange(new.pitch))?;
    // Velocity 0 is refused with the rest of the out-of-range values, and for a
    // sharper reason than range: a note-on at velocity 0 is how the format
    // spells a note-off, so it would add a release rather than a note.
    let velocity = midi_value(new.velocity, 127)
        .filter(|velocity| *velocity >= 1)
        .ok_or(Error::VelocityOutOfRange(new.velocity))?;
    let start = u32::try_from(new.start).map_err(|_| Error::StartOutOfRange(new.start))?;
    let end = new
        .start
        .checked_add(new.duration)
        .filter(|_| new.duration >= 1)
        .and_then(|end| u32::try_from(end).ok())
        .ok_or(Error::DurationOutOfRange(new.duration))?;

    let on_channel = |message| TrackEventKind::Midi {
        channel: u4::new(channel),
        message,
    };
    let track = &mut tracks[index];
    Ok(NoteSlots {
        track: index,
        on: track.push(
            start,
            on_channel(MidiMessage::NoteOn {
                key: u7::new(pitch),
                vel: u7::new(velocity),
            }),
            Placement::Strike,
        ),
        off: track.push(
            end,
            on_channel(MidiMessage::NoteOff {
                key: u7::new(pitch),
                vel: u7::new(0),
            }),
            Placement::Release,
        ),
    })
}

/// The one kind that changes the orchestration rather than a note.
///
/// What it means is a state: from this Tick, this channel is on this Program. So
/// it changes the statement the Take makes at that Tick when there is one, and
/// inserts one when there is not — a Take that states no Program for a channel
/// is the ordinary case and must not need a different Edit.
///
/// What it deliberately does not do is reach a *later* statement. "From this
/// Tick" is true until the Take says otherwise, and the Take may say otherwise
/// two Bars later; silently deleting that would be an Edit changing something it
/// was not asked about, and an Edit stays mechanical. What the passage is
/// actually on afterwards is what `inspect` reports and `diff` compares, which
/// is where a reader finds out.
fn set_program(tracks: &mut [Rewrite], new: NewProgram) -> Result<()> {
    let index = usize::try_from(new.track)
        .ok()
        .filter(|index| *index < tracks.len())
        .ok_or(Error::NoSuchTrack {
            track: new.track,
            tracks: tracks.len(),
        })?;
    let channel = midi_value(new.channel, 15).ok_or(Error::ChannelOutOfRange(new.channel))?;
    let program = midi_value(new.program, 127).ok_or(Error::ProgramOutOfRange(new.program))?;
    let tick = u32::try_from(new.tick).map_err(|_| Error::ProgramTickOutOfRange(new.tick))?;

    let track = &mut tracks[index];
    let placement = Placement::State(Statement::program(channel));
    match track.program_at(channel, tick) {
        Some(statement) => {
            // `program_at` found a program change, so the setter cannot decline
            // this one. Its `Option` is honesty about being handed any index at
            // all, not a case that arises here.
            let replaced = track.set_program(statement, program);
            debug_assert!(replaced.is_some(), "program_at found a program change");
            if !track.program_is_read_before_reset(statement, channel) {
                track.place_again(statement, placement);
            }
        }
        None => {
            track.push(
                tick,
                TrackEventKind::Midi {
                    channel: u4::new(channel),
                    message: MidiMessage::ProgramChange {
                        program: u7::new(program),
                    },
                },
                placement,
            );
        }
    }
    Ok(())
}

/// The kind that states what a channel holds for a Controller.
///
/// It changes the statement in force at that Tick when there is one and creates
/// it when there is not (ADR-0003 for what happens to a second statement there;
/// see `Edit::MoveController`).
///
/// It does not reach a *later* statement, for the reason `set_program` does not:
/// "from this Tick" is true until the Take says otherwise, and silently deleting
/// what it says two Bars later would be an Edit changing something it was not
/// asked about. What the passage actually holds afterwards is what `inspect`
/// reports and `diff` compares.
fn state_controller(tracks: &mut [Rewrite], new: NewController) -> Result<()> {
    let index = usize::try_from(new.track)
        .ok()
        .filter(|index| *index < tracks.len())
        .ok_or(Error::NoSuchTrack {
            track: new.track,
            tracks: tracks.len(),
        })?;
    let channel = midi_value(new.channel, 15).ok_or(Error::ChannelOutOfRange(new.channel))?;
    let controller = midi_value(new.controller, FIRST_CHANNEL_MODE - 1)
        .ok_or(Error::ControllerOutOfRange(new.controller))?;
    let tick = u32::try_from(new.tick).map_err(|_| Error::ControllerTickOutOfRange(new.tick))?;
    let value = midi_value(new.value, 127).ok_or(Error::ControllerValueOutOfRange(new.value))?;

    let track = &mut tracks[index];
    let statement = Statement::controller(channel, controller);
    let placement = Placement::State(statement);
    match track.controller_at(channel, controller, tick) {
        Some(held) => {
            // `controller_at` found a control change, so the setter cannot
            // decline it. Its `Option` is honesty about being handed any index
            // at all.
            let replaced = track.set_controller(held, value);
            debug_assert!(replaced.is_some(), "controller_at found a control change");
            // A carried statement keeps its Rank unless a reset clears it (#143).
            if track.state_is_overwritten(held, statement) {
                track.place_again(held, placement);
            }
        }
        None => {
            track.push(
                tick,
                TrackEventKind::Midi {
                    channel: u4::new(channel),
                    message: MidiMessage::Controller {
                        controller: u7::new(controller),
                        value: u7::new(value),
                    },
                },
                placement,
            );
        }
    }
    Ok(())
}

fn tempo_address(tracks: usize, track: i64, tick: i64) -> Result<(usize, u32)> {
    let index = usize::try_from(track)
        .ok()
        .filter(|index| *index < tracks)
        .ok_or(Error::NoSuchTrack { track, tracks })?;
    let tick = u32::try_from(tick).map_err(|_| Error::TempoTickOutOfRange(tick))?;
    Ok((index, tick))
}

fn state_tempo(
    tracks: &mut [Rewrite],
    track: i64,
    tick: i64,
    micros_per_quarter: i64,
) -> Result<()> {
    let (index, tick) = tempo_address(tracks.len(), track, tick)?;
    let value = u32::try_from(micros_per_quarter)
        .ok()
        .filter(|value| *value > 0)
        .and_then(u24::try_from)
        .ok_or(Error::TempoOutOfRange(micros_per_quarter))?;
    let track = &mut tracks[index];
    if let Some(held) = track.tempo_at(tick) {
        track.set_tempo(held, value);
    } else {
        track.push(
            tick,
            TrackEventKind::Meta(MetaMessage::Tempo(value)),
            Placement::Tempo,
        );
    }
    Ok(())
}

/// The kinds that reach a Controller the channel already holds.
///
/// Neither asks the track where its statement is. It was resolved to an event of
/// the input Take and that is the event it means; asking the address again would
/// find whichever statement is in force after the Edits that have already run,
/// and at an address stating one Controller twice those are different events.
/// See #18.
///
/// A move counts from where its event now is, as `move_note` does, so a second
/// Edit on a target an earlier one carried off asks for a further distance.
fn change_controller(
    tracks: &mut [Rewrite],
    change: ControllerChange,
    named: crate::controller::ControllerEvent,
) -> Result<()> {
    let stated = named.stated;
    let track = &mut tracks[stated.track];
    // Resolved against the input Take, so an event an earlier Edit in this same
    // Set already removed still resolved and now has nowhere to land. Refused
    // rather than quietly skipped, as a deleted note is. The address is named as
    // the Edit Set wrote it, not as the event now stands: an earlier Edit may
    // have moved it, and a Tick nobody wrote is no help in finding the Edit.
    if !track.holds(named.event) {
        return Err(Error::ControllerAlreadyDeleted {
            track: stated.track,
            channel: stated.channel,
            controller: stated.controller,
            tick: stated.tick,
        });
    }

    match change {
        ControllerChange::Delete => track.remove(named.event),
        ControllerChange::Move(delta_ticks) => {
            let from = track.tick(named.event);
            let landed = i128::from(from) + i128::from(delta_ticks);
            let moved = u32::try_from(landed).map_err(|_| Error::ControllerMoveOutOfRange {
                from,
                delta_ticks,
                landed,
            })?;
            if moved == from {
                return Ok(());
            }
            // The destination first, so that a move onto an address already
            // holding this Controller leaves the mover in force rather than
            // under it. Found before the mover is placed, or it would find the
            // mover itself.
            if let Some(occupied) = track.controller_at(stated.channel, stated.controller, moved) {
                if occupied != named.event {
                    track.remove(occupied);
                }
            }
            track.set_tick(named.event, moved);
            track.place_again(
                named.event,
                Placement::State(Statement::controller(stated.channel, stated.controller)),
            );
        }
    }
    Ok(())
}

/// A number the format can hold in one of its restricted integers.
fn midi_value(value: i64, largest: u8) -> Option<u8> {
    u8::try_from(value).ok().filter(|value| *value <= largest)
}

/// The whole of `mid apply`: read the Take, read the Edit Set, and write a new
/// Take somewhere else.
///
/// "Somewhere else" is enforced here rather than left to the caller. `apply`
/// never writes in place — losing the Take you liked has to be impossible, not
/// merely discouraged — so an output naming the same file as the input is
/// refused before anything is read, whichever of its names it was asked for by.
///
/// The refusal is the message; it is not what makes the input safe. That is
/// `Take::write`, which writes a new file and renames it onto the output and so
/// never writes through a file the input also names. A check tells the user
/// what they did; the structure is what holds when a check is wrong.
pub fn apply_to_new_take(
    input: &Path,
    edit_set: &Path,
    output: &Path,
    allowed: &[Site],
) -> Result<()> {
    if same_file(input, output) {
        return Err(Error::WriteInPlace(output.to_path_buf()));
    }
    if same_file(edit_set, output) {
        return Err(Error::ApplyOverEditSet {
            output: output.to_path_buf(),
            input: edit_set.to_path_buf(),
        });
    }
    let take = Take::read(input)?;
    let edit_set = EditSet::read(edit_set)?;
    apply_allowing(&take, &edit_set, allowed)?.write(output)
}

/// Whether two paths name the same file.
///
/// By identity — device and inode — wherever the filesystem can be asked,
/// because a pathname cannot answer this question. Two hard links to one Take
/// are one file under two canonical pathnames, so comparing names calls them
/// different and `apply` writes through one of them into the other.
///
/// The pathname comparison is kept for the ordinary case where the output does
/// not exist yet. A path naming nothing cannot be the input, which had to exist
/// to be read, so that comparison is answering a different and easier question.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // `metadata` follows symlinks, which is what makes an output symlinked at
    // the input resolve to the file it points at rather than to itself.
    if let (Ok(a), Ok(b)) = (std::fs::metadata(a), std::fs::metadata(b)) {
        return a.dev() == b.dev() && a.ino() == b.ino();
    }
    match (resolved(a), resolved(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// A path with symlinks and `..` resolved as far as the filesystem allows. An
/// output file usually does not exist yet, so its directory is resolved and the
/// file name put back on the end.
fn resolved(path: &Path) -> Option<std::path::PathBuf> {
    if let Ok(canonical) = path.canonicalize() {
        return Some(canonical);
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty())?;
    Some(parent.canonicalize().ok()?.join(path.file_name()?))
}

/// The release relations across tracks that would change how their notes
/// have to be paired, read against their source notes (#114, #133).
pub(crate) fn shared_release_conflicts<'a>(
    kept: impl Iterator<Item = (&'a Note, Option<&'a Note>)>,
    allowed: &[Site],
    conflict: &mut impl FnMut(Error) -> Result<()>,
) -> Result<()> {
    let mut by_pitch = BTreeMap::<_, Vec<_>>::new();
    for (built, original) in kept {
        by_pitch
            .entry((built.channel, built.pitch))
            .or_default()
            .push((built, original));
    }
    let end = |note: &Note| note.start + note.duration;
    let named = |note: &Note, tick| {
        allowed.contains(&Site {
            track: note.track,
            channel: note.channel,
            tick,
        })
    };
    for notes in by_pitch.values_mut() {
        notes.sort_by_key(|&(built, _)| (built.start, built.track));
        for (index, &(first, original_first)) in notes.iter().enumerate() {
            let first_end = end(first);
            for &(second, original_second) in &notes[index + 1..] {
                if second.start > first_end {
                    break;
                }
                if first.track == second.track {
                    continue;
                }
                let second_end = end(second);
                let origins = original_first
                    .zip(original_second)
                    .filter(|(a, b)| (a.channel, a.pitch) == (b.channel, b.pitch));
                let had_coincidence =
                    origins.is_some_and(|(a, b)| end(a) == first_end && end(b) == first_end);
                if first_end == second_end
                    && !had_coincidence
                    && original_first.unwrap_or(first).release()
                        != original_second.unwrap_or(second).release()
                    && !named(first, first_end)
                    && !named(second, second_end)
                {
                    conflict(Error::CombinedSharedChannelReleaseCoincidence {
                        tick: first_end,
                        first: original_first.unwrap_or(first).id.clone(),
                        second: original_second.unwrap_or(second).id.clone(),
                    })?;
                }
                if first.start < second.start && first_end > second_end {
                    if let Some((a, b)) = origins.filter(|(a, b)| end(a) <= end(b)) {
                        conflict(Error::CombinedSharedChannelReleaseOrder {
                            first: a.id.clone(),
                            second: b.id.clone(),
                        })?;
                    }
                }
            }
        }
    }
    Ok(())
}
