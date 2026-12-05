//! Rewriting one track's event list, once, for a whole Edit Set.
//!
//! `apply` began by reaching a single event at a stored address and changing
//! one byte of it. That works for exactly one kind of Edit. Every other kind
//! moves events, removes them or inserts them — and every one of those
//! invalidates an address some later Edit is still holding.
//!
//! The fix is to stop asking one number to mean three things. In an encoded
//! track, an event's place in the list is at once its *address* (how a resolved
//! Edit finds it), its *musical time* (delta times accumulate along it), and its
//! *Rank* among the events sharing that Tick (which of two notes struck together
//! is the first occurrence). Inserting an event has to change the second, so it
//! drags the first with it, and every address taken before the insertion is
//! wrong.
//!
//! Here they are three separate quantities:
//!
//! | | what carries it |
//! |---|---|
//! | address | a `Slot`'s index, which never moves |
//! | musical time | `Slot::tick`, an absolute Tick |
//! | Rank at one Tick | `Slot::rank` |
//!
//! Nothing shifts an index: removing an event marks its slot dead, adding one
//! pushes onto the end. Delta times are derived once, at the end, from the
//! ticks — so an Edit changes a Tick and never a delta, and every event it did
//! not name keeps the Tick it arrived with. That is ADR-0003's guarantee, held
//! by a different mechanism than the one that held it for `set_velocity`.
//!
//! A slot index is an address for the length of one `apply` and is never
//! written down. Across files a note is addressed by its `NoteId`, derived from
//! content (ADR-0002). The two schemes meet exactly once, where every identity
//! in an Edit Set is resolved before the first Edit lands.

use crate::error::{Error, Result};
use crate::rank::{self, RankedPairKind};
use midly::num::{u24, u28, u7};
use midly::{MetaMessage, MidiMessage, Smf, TrackEvent, TrackEventKind};
use std::collections::BTreeSet;

/// The first End-of-Track on a track that continues past it (#134).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct PrematureTrackEnd {
    pub tick: u32,
    pub events_after: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum TrackEnding {
    Final { tick: u32, last_event_tick: u32 },
    Premature(PrematureTrackEnd),
    Missing { tick: u32 },
}

impl TrackEnding {
    pub(crate) fn read(events: &[TrackEvent<'_>]) -> Self {
        let mut tick = 0;
        for (index, event) in events.iter().enumerate() {
            let last_event_tick = tick;
            tick += event.delta.as_int();
            if matches!(event.kind, TrackEventKind::Meta(MetaMessage::EndOfTrack)) {
                return if index + 1 == events.len() {
                    Self::Final {
                        tick,
                        last_event_tick,
                    }
                } else {
                    Self::Premature(PrematureTrackEnd {
                        tick,
                        events_after: events.len() - index - 1,
                    })
                };
            }
        }
        Self::Missing { tick }
    }

    pub(crate) fn final_tick(self) -> Option<u32> {
        match self {
            Self::Final { tick, .. } => Some(tick),
            Self::Premature(_) | Self::Missing { .. } => None,
        }
    }
}

/// Locate an invalid track end at the first nonfinal End-of-Track, or the
/// last Tick of a track with no End-of-Track (#86, #94).
pub(crate) fn invalid_track_ends<'a>(take: &'a Smf<'_>) -> impl Iterator<Item = (usize, u32)> + 'a {
    take.tracks
        .iter()
        .enumerate()
        .filter_map(|(track, events)| match TrackEnding::read(events) {
            TrackEnding::Final { .. } => None,
            TrackEnding::Premature(PrematureTrackEnd { tick, .. })
            | TrackEnding::Missing { tick } => Some((track, tick)),
        })
}

struct BroadcastGmReset {
    port: Option<u7>,
}

/// One event of a track, found by its index and placed by its Tick and Rank.
struct Slot<'a> {
    tick: u32,
    /// Input site retained while this operation moves or removes the slot (#78).
    source_tick: Option<u32>,
    source_kind: TrackEventKind<'a>,
    kind: TrackEventKind<'a>,
    /// A completed broadcast and its written port, if known (#143, #158).
    broadcast_gm_reset: Option<BroadcastGmReset>,
    source_port: Option<u7>,
    /// Where this event falls among the events sharing its Tick — which of
    /// them a synthesiser meets first. Starts spaced by `RANK_SPACING` from an
    /// original's own index, rather than equal to it, so a Rank can always be
    /// found between any two original Ranks; a track no Edit touched still
    /// re-encodes to exactly what it was, because spacing them preserves every
    /// original's Rank relative to every other. See GLOSSARY.md's **Rank**.
    rank: i64,
    /// Cleared by `remove`. A slot is never taken out of the list, because
    /// taking one out would renumber every slot after it and a later Edit is
    /// holding those numbers.
    alive: bool,
    /// Which of this Edit Set's writes to this track last touched the event,
    /// counting from 0 — Edits land in the order the Edit Set gave them, so it
    /// is that order. `None` for an event that arrived in the Take and no Edit
    /// has touched: ADR-0003 keeps those exactly where they were, and
    /// `stay_placed` asserts nothing about them. See #27.
    written: Option<usize>,
    /// The write that placed or moved this event. A value can change in place.
    placed: Option<usize>,
}

/// The distance between two originals' Ranks. Spacing them, rather than
/// numbering them 0, 1, 2, ..., is what leaves room to place an event between
/// any two of them — which a `Slot`'s index cannot do, because an index is an
/// address and never moves.
///
/// The size is not load bearing, only the room: any value above the number of
/// events one Edit Set can place at a single Tick would do, and this one leaves
/// 65535 of them. It is a power of two so that a Rank reads as an index and an
/// offset when one is printed while debugging.
const RANK_SPACING: i64 = 1 << 16;

/// What an event placed or re-placed at a Tick is — named by the caller, which
/// is the one place that knows, rather than guessed here from the event's own
/// kind. A kind arriving with no rule of its own would otherwise be a fresh
/// chance to guess one; naming it is how the next kind instead has to say what
/// it is. See #24.
#[derive(Clone, Copy)]
pub(crate) enum Placement {
    /// Starts a note. A strike new to a Tick goes after every event there; a
    /// returning strike preserves its carried Rank and takes the next
    /// occurrence index if it changes to a pitch already struck there.
    /// See ADR-0002 and #98.
    Strike,
    /// A transposed zero-duration strike follows the strikes of its new key
    /// and otherwise keeps its place, leaving its release in place (#133, #143).
    TransposedZeroDurationStrike,
    /// Ends a note, by either spelling: a note-off, or a note-on at velocity
    /// zero. Placed before every event already at its Tick — a release landing
    /// exactly on the next strike of the same pitch would, placed last, silence
    /// the note that strike had just begun.
    Release,
    /// Ends a zero-duration note immediately after its arriving strike (#133).
    ReleaseAfterStrike(usize),
    /// States what a channel is on or holds: a program change or a control
    /// change. ADR-0008 is the principle it is placed by — state before the
    /// strikes or other readers it governs — and `before_the_readers` is the
    /// rule #20 and #98 settled from it.
    State(Statement),
    /// A new tempo statement goes immediately before the first strike of any
    /// channel, or at the end of its Tick if there is no strike (#84).
    Tempo,
}

/// What one event states about a channel: which channel, and which of its
/// states.
///
/// One type answers two questions that must not drift apart — where a state
/// event is *written* (the first clause of the placement rule looks for the
/// other statements of its own address) and which state event is *found* (a
/// lookup for the one in force means the last of them by Rank). They agree by
/// asking `is_stated_by`, rather than by two searches spelling out the same
/// match.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Statement {
    pub(crate) channel: u8,
    pub(crate) state: ChannelState,
}

/// Which state of a channel a `Statement` is about.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ChannelState {
    /// Which Program the channel is on.
    Program,
    /// What the channel holds for one Controller, by its CC number.
    Controller(u8),
}

impl ChannelState {
    /// What to call this in a refusal. Enough to point at the event, not a
    /// Controller's name — `mid` names Controllers where it reports them, and a
    /// fault report is not the place to learn a second way to do it.
    pub(crate) fn named(self) -> String {
        match self {
            ChannelState::Program => "program change".to_string(),
            ChannelState::Controller(number) => format!("control change for CC {number}"),
        }
    }
}

impl Statement {
    /// The address a channel's Program is stated at.
    pub(crate) fn program(channel: u8) -> Self {
        Statement {
            channel,
            state: ChannelState::Program,
        }
    }

    /// The address one Controller of a channel is stated at.
    pub(crate) fn controller(channel: u8, number: u8) -> Self {
        Statement {
            channel,
            state: ChannelState::Controller(number),
        }
    }

    /// Whether this event strikes a note this statement governs: a strike of
    /// its own channel. The address is not asked about — a Program and a
    /// Controller are both set for the same notes.
    fn governs(self, kind: &TrackEventKind) -> bool {
        strikes(kind, self.channel)
    }

    /// Whether this event states exactly this address.
    fn is_stated_by(self, kind: &TrackEventKind) -> bool {
        let TrackEventKind::Midi {
            channel: on,
            message,
        } = kind
        else {
            return false;
        };
        on.as_int() == self.channel
            && match (self.state, message) {
                (ChannelState::Program, MidiMessage::ProgramChange { .. }) => true,
                (ChannelState::Controller(number), MidiMessage::Controller { controller, .. }) => {
                    controller.as_int() == number
                }
                _ => false,
            }
    }

    /// A reset also writes the state it clears for placement (#110, #143).
    fn is_written_by(self, slot: &Slot<'_>, writing: &Slot<'_>) -> bool {
        let writing_port = writing
            .source_port
            .filter(|_| writing.source_tick == Some(writing.tick));
        slot.broadcast_gm_reset
            .as_ref()
            .is_some_and(|reset| crate::uncompared::ports_may_share(reset.port, writing_port))
            || self.is_stated_by(&slot.kind)
            || matches!(
                (self.state, slot.kind),
                (ChannelState::Controller(number), TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::Controller { controller, .. },
                }) if channel.as_int() == self.channel
                    && controller.as_int() == crate::controller::RESET_ALL_CONTROLLERS
                    && rank::resets_controller(number)
            )
    }
}

/// Input provenance for deciding whether a cross-track causal pair is new.
#[derive(Clone, Copy)]
pub(crate) struct EventOrigin<'a> {
    pub(crate) index: usize,
    pub(crate) tick: Option<u32>,
    pub(crate) kind: TrackEventKind<'a>,
    pub(crate) written: bool,
}

/// A track opened up so a whole Edit Set can be applied to it.
pub(crate) struct Rewrite<'a> {
    slots: Vec<Slot<'a>>,
    /// How many writes this rewrite has made, which numbers the next one.
    writes: usize,
}

impl<'a> Rewrite<'a> {
    /// Open a track. Every event becomes a slot, end-of-track included, because
    /// a slot's index has to be the index a resolved Edit is holding.
    pub(crate) fn of(track: &[TrackEvent<'a>]) -> Rewrite<'a> {
        let mut slots = Vec::with_capacity(track.len());
        for (tick, kind, source_port) in crate::uncompared::timed_track(track) {
            slots.push(Slot {
                tick,
                source_tick: Some(tick),
                source_kind: kind,
                kind,
                broadcast_gm_reset: None,
                source_port,
                rank: slots.len() as i64 * RANK_SPACING,
                alive: true,
                written: None,
                placed: None,
            });
        }
        let resets: Vec<_> =
            crate::uncompared::routed_gm_system_on(slots.iter().map(|slot| (slot.tick, slot.kind)))
                .filter(|reset| reset.is_broadcast())
                .collect();
        for reset in resets {
            slots[reset.event].broadcast_gm_reset = Some(BroadcastGmReset { port: reset.port });
        }
        Rewrite { slots, writes: 0 }
    }

    /// Put a new event into the track. It goes on the end of the list, where it
    /// cannot shift any index a resolved Edit is holding, and is placed among
    /// the events at its Tick by the same rule as any changed one.
    pub(crate) fn push(
        &mut self,
        tick: u32,
        kind: TrackEventKind<'a>,
        placement: Placement,
    ) -> usize {
        self.slots.push(Slot {
            tick,
            source_tick: None,
            source_kind: kind,
            kind,
            broadcast_gm_reset: None,
            source_port: None,
            rank: 0,
            alive: true,
            written: None,
            placed: None,
        });
        let index = self.slots.len() - 1;
        self.place_again(index, placement);
        index
    }

    /// Take an event out of the track, without moving anything.
    pub(crate) fn remove(&mut self, index: usize) {
        self.slots[index].alive = false;
    }

    /// Whether an event is still in the track. An Edit reaching one an earlier
    /// Edit removed has nothing to change, and is refused rather than ignored.
    pub(crate) fn holds(&self, index: usize) -> bool {
        self.slots[index].alive
    }

    /// The key a note event names, whichever of the two spellings it uses.
    /// `None` if the event does not carry a note at all.
    pub(crate) fn key(&self, index: usize) -> Option<u8> {
        key(&self.slots[index].kind)
    }

    /// Put a note event on another key, reporting the key it was on. `None`, and
    /// nothing changed, if the event does not carry a note.
    pub(crate) fn set_key(&mut self, index: usize, key: u8) -> Option<u8> {
        let TrackEventKind::Midi {
            message:
                MidiMessage::NoteOn { key: current, .. } | MidiMessage::NoteOff { key: current, .. },
            ..
        } = &mut self.slots[index].kind
        else {
            return None;
        };
        let previous = current.as_int();
        *current = u7::new(key);
        self.wrote(index);
        Some(previous)
    }

    /// Strike a note-on at another velocity, reporting the velocity it had.
    /// `None`, and nothing changed, if the event is not a note-on.
    pub(crate) fn set_velocity(&mut self, index: usize, velocity: u8) -> Option<u8> {
        let TrackEventKind::Midi {
            message: MidiMessage::NoteOn { vel, .. },
            ..
        } = &mut self.slots[index].kind
        else {
            return None;
        };
        let previous = vel.as_int();
        *vel = u7::new(velocity);
        self.wrote(index);
        Some(previous)
    }

    /// The channel and key a note-on strikes — everything a note-off is able to
    /// name, and so everything that decides which notes can be confused for one
    /// another. `None` if the event is not a note-on.
    pub(crate) fn struck(&self, index: usize) -> Option<(u8, u8)> {
        match self.slots[index].kind {
            TrackEventKind::Midi {
                channel,
                message: MidiMessage::NoteOn { key, .. },
            } => Some((channel.as_int(), key.as_int())),
            _ => None,
        }
    }

    /// The program change this channel is given at exactly this Tick, if the
    /// track holds one.
    ///
    /// Exactly: a `set_program` naming a Tick changes what the Take says *there*
    /// and inserts a statement when it says nothing there. It does not reach the
    /// statement before it, which is about an earlier moment, nor the one after,
    /// which the Take still makes and a later `inspect` still reports.
    ///
    /// The *last* such event by Rank rather than the first, as `controller_at`
    /// finds the last control change by Rank. Two program changes at one
    /// address are both carried (ADR-0003 — an Edit Set naming neither may not
    /// fold them), and the one in force is the one last by Rank, which is what
    /// `inspect` reports and what a synthesiser plays. See #19.
    ///
    /// By Rank, and not by slot index: an event a resolved Edit re-places keeps
    /// the index it was given when the track was opened, so an index search
    /// answers "which of these was written first", not "which is in force" —
    /// the two agree only while nothing has been re-placed. See #24.
    pub(crate) fn program_at(&self, channel: u8, tick: u32) -> Option<usize> {
        self.in_force_at(tick, Statement::program(channel))
    }

    /// Whether a strike reads the last Program before a reset overwrites it (#143).
    pub(crate) fn program_is_read_before_reset(&self, index: usize, channel: u8) -> bool {
        let program = &self.slots[index];
        let statement = Statement::program(channel);
        let reset = self
            .sharing(index)
            .filter(|slot| slot.rank > program.rank && statement.is_written_by(slot, program))
            .map(|slot| slot.rank)
            .min();
        reset.is_some_and(|rank| self.has_reader_between(index, channel, program, rank))
    }

    /// Put a program change on another Program, reporting the one it carried.
    /// `None`, and nothing changed, if the event is not a program change.
    pub(crate) fn set_program(&mut self, index: usize, program: u8) -> Option<u8> {
        let TrackEventKind::Midi {
            message: MidiMessage::ProgramChange { program: current },
            ..
        } = &mut self.slots[index].kind
        else {
            return None;
        };
        let previous = current.as_int();
        *current = u7::new(program);
        self.wrote(index);
        Some(previous)
    }

    /// Where a Controller is stated on a channel at a Tick, or `None`.
    ///
    /// The *last* such event by Rank rather than the first, as `program_at`
    /// finds the last program change by Rank. Two control changes at one
    /// address are both carried (ADR-0003 — an Edit Set naming neither may not
    /// fold them), and the one in force is the one last by Rank, so that is the
    /// one an Edit naming the address means.
    ///
    /// By Rank, and not by slot index, for the reason `program_at` is: an
    /// index search answers which was written first, and stops agreeing with
    /// which is in force the moment anything has been re-placed. A Controller
    /// moved onto an address a duplicate already occupies is exactly that
    /// moment — the mover keeps the slot index it arrived with, which need not
    /// be the highest of the two. See #24.
    pub(crate) fn controller_at(&self, channel: u8, controller: u8, tick: u32) -> Option<usize> {
        self.in_force_at(tick, Statement::controller(channel, controller))
    }

    /// The last live tempo statement at this Tick, by Rank (#84).
    pub(crate) fn tempo_at(&self, tick: u32) -> Option<usize> {
        self.last_at(tick, |kind| {
            matches!(kind, TrackEventKind::Meta(MetaMessage::Tempo(_)))
        })
    }

    /// The alive slot stating this channel state at this Tick, last by Rank —
    /// "in force", by ADR-0008's rule. `None` if the track states none there.
    ///
    /// The one place `program_at` and `controller_at` ask "which is in force",
    /// so that the answer is the same question asked twice rather than two
    /// searches that could drift apart. It is also the question the placement
    /// rule's first clause asks, through the same `Statement`.
    fn in_force_at(&self, tick: u32, statement: Statement) -> Option<usize> {
        self.last_at(tick, |kind| statement.is_stated_by(kind))
    }

    /// Whether another event at the Tick overwrites this statement.
    pub(crate) fn state_is_overwritten(&self, index: usize, statement: Statement) -> bool {
        let written = &self.slots[index];
        self.sharing(index)
            .any(|slot| slot.rank > written.rank && statement.is_written_by(slot, written))
    }

    fn last_at(&self, tick: u32, matches: impl Fn(&TrackEventKind) -> bool) -> Option<usize> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.alive && slot.tick == tick && matches(&slot.kind))
            .max_by_key(|(_, slot)| slot.rank)
            .map(|(index, _)| index)
    }

    /// Change only the value of the tempo statement found by `tempo_at` (#84).
    pub(crate) fn set_tempo(&mut self, index: usize, value: u24) {
        self.slots[index].kind = TrackEventKind::Meta(MetaMessage::Tempo(value));
        self.wrote(index);
    }

    /// Put a control change on another value, reporting the one it carried.
    /// `None`, and nothing changed, if the event is not a control change.
    pub(crate) fn set_controller(&mut self, index: usize, value: u8) -> Option<u8> {
        let TrackEventKind::Midi {
            message: MidiMessage::Controller { value: current, .. },
            ..
        } = &mut self.slots[index].kind
        else {
            return None;
        };
        let previous = current.as_int();
        *current = u7::new(value);
        self.wrote(index);
        Some(previous)
    }

    /// Live statements in final within-track order, as the state reader needs
    /// them. No Rank escapes the track (#78).
    pub(crate) fn stated(&self) -> impl Iterator<Item = Stated> + '_ {
        let mut slots: Vec<_> = self.slots.iter().filter(|slot| slot.alive).collect();
        slots.sort_by_key(|slot| (slot.tick, slot.rank));
        slots
            .into_iter()
            .filter_map(|slot| Stated::at(slot.tick, &slot.kind, slot.written.is_some()))
    }

    /// Value addresses whose final role may have changed, including a removed
    /// or moved statement's source. This provenance lasts only for apply (#78).
    pub(crate) fn affected_states(&self) -> impl Iterator<Item = (u32, Statement)> + '_ {
        self.slots.iter().filter_map(|slot| {
            if slot.alive && slot.written.is_none() {
                return None;
            }
            let statement = stated_by(&slot.kind)?;
            if matches!(statement.state, ChannelState::Controller(number) if number >= crate::controller::FIRST_CHANNEL_MODE) {
                return None;
            }
            Some((slot, statement))
        }).flat_map(|(slot, statement)| {
            slot.source_tick.into_iter()
                .chain(slot.alive.then_some(slot.tick))
                .map(move |tick| (tick, statement))
        })
    }

    /// Whether this track states a Bend at the given channel and Tick — #42.
    pub(crate) fn states_bend_at(&self, channel: u8, tick: u32) -> bool {
        self.slots.iter().any(|slot| {
            slot.alive
                && slot.tick == tick
                && matches!(slot.kind, TrackEventKind::Midi {
                    channel: on,
                    message: MidiMessage::PitchBend { .. },
                } if on.as_int() == channel)
        })
    }

    /// The still-live events read by Rank, with the input site and message.
    pub(crate) fn ranked_events(
        &self,
    ) -> impl Iterator<Item = (u32, TrackEventKind<'a>, EventOrigin<'a>)> + '_ {
        let mut slots: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.alive)
            .collect();
        slots.sort_unstable_by_key(|(_, slot)| (slot.tick, slot.rank));
        slots.into_iter().map(|(index, slot)| {
            (
                slot.tick,
                slot.kind,
                EventOrigin {
                    index,
                    tick: slot.source_tick,
                    kind: slot.source_kind,
                    written: slot.written.is_some(),
                },
            )
        })
    }

    /// Every strike the track still holds, as the cross-track check reads them.
    pub(crate) fn struck_notes(&self) -> impl Iterator<Item = Struck> + '_ {
        self.slots
            .iter()
            .filter(|slot| slot.alive)
            .filter_map(|slot| {
                Some(Struck {
                    tick: slot.tick,
                    channel: striking_channel(&slot.kind)?,
                    source_tick: slot.source_tick,
                    written: slot.written.is_some(),
                })
            })
    }

    /// Where an event will end up: its Tick, and its Rank among the events
    /// sharing that Tick. The pair the track is finally sorted by, so comparing
    /// two of them answers "which of these comes first" without sorting.
    pub(crate) fn place(&self, index: usize) -> (u32, i64) {
        let slot = &self.slots[index];
        (slot.tick, slot.rank)
    }

    pub(crate) fn tick(&self, index: usize) -> u32 {
        self.slots[index].tick
    }

    pub(crate) fn set_tick(&mut self, index: usize, tick: u32) {
        self.slots[index].tick = tick;
        self.placed(index);
    }

    /// Give a slot the Rank its `Placement` calls for, against the track as it
    /// now stands.
    ///
    /// Which position each `Placement` asks for, and why, is written on its
    /// variant. Every Edit that changes what a note's identity is derived from,
    /// every Edit that creates a note, and every Edit that places or changes
    /// what a channel is on or holds ends here — and nothing here looks at the
    /// event to decide *which* rule to apply, because the caller has already
    /// said what it is placing.
    ///
    /// Read against the Tick rather than against a running counter: an Edit that
    /// ran earlier may have carried an event onto this Tick or off it, and each
    /// position is a claim about what is there now. Every position is derived
    /// from the Ranks already in use and steps clear of them, so no two live
    /// slots at a Tick share a Rank and a search for the last by Rank has one
    /// answer — for as many placements at one position as `RANK_SPACING` leaves
    /// room for.
    pub(crate) fn place_again(&mut self, index: usize, placement: Placement) {
        let rank = match placement {
            Placement::Strike | Placement::TransposedZeroDurationStrike
                if self.slots[index].source_tick == Some(self.slots[index].tick) =>
            {
                self.strike_at_source(index, self.writes)
            }
            Placement::Strike => self.after_everything(index),
            Placement::TransposedZeroDurationStrike => self.strike_after_peers(index),
            Placement::Release => self.before_everything(index),
            Placement::ReleaseAfterStrike(strike) => {
                self.after_rank(index, self.slots[strike].rank)
            }
            Placement::State(statement) => self.before_the_readers(index, statement),
            Placement::Tempo => {
                let strike = self
                    .sharing(index)
                    .filter(|slot| striking_channel(&slot.kind).is_some())
                    .map(|slot| slot.rank)
                    .min();
                self.before_rank_or_at_end(index, strike)
            }
        };
        self.slots[index].rank = rank;
        self.placed(index);
    }

    fn strike_after_peers(&self, index: usize) -> i64 {
        let (channel, pitch) = self.struck(index).expect("a strike has a channel and key");
        let current = self.slots[index].rank;
        let last = self
            .sharing(index)
            .filter(|slot| {
                slot.rank > current
                    && strikes(&slot.kind, channel)
                    && key(&slot.kind) == Some(pitch)
            })
            .map(|slot| slot.rank)
            .max();
        last.map_or(current, |rank| self.after_rank(index, rank))
    }

    /// A strike still at its source Tick keeps its original Rank when it can.
    /// A new pitch may give it a new occurrence at an already-held address.
    fn strike_at_source(&self, index: usize, written: usize) -> i64 {
        let slot = &self.slots[index];
        let original = index as i64 * RANK_SPACING;
        let channel = striking_channel(&slot.kind).expect("a strike has a channel");
        let pitch = key(&slot.kind);
        let carried_address = key(&slot.source_kind) == pitch;
        let mut after = None;
        let mut before = None;
        let mut occupied = BTreeSet::new();
        for (other_index, other) in self.sharing_indexed(index) {
            occupied.insert(other.rank);
            let TrackEventKind::Midi {
                channel: on,
                message,
            } = other.kind
            else {
                continue;
            };
            if on.as_int() != channel {
                continue;
            }
            let carried_tick = other.source_tick == Some(slot.tick);
            let direction = if rank::is_strike(&message) && key(&other.kind) == pitch {
                // Residents keep their occurrence; an arriving address follows
                // the strikes that already have it.
                let other_resident = carried_tick && key(&other.source_kind) == pitch;
                Some(if carried_address {
                    other_resident && other_index < index
                } else {
                    other_resident || other.placed.is_none_or(|placed| placed < written)
                })
            } else if carried_tick && rank::midi_rank_pair(&slot.kind, &other.kind).is_some() {
                Some(other_index < index)
            } else {
                None
            };
            match direction {
                Some(true) => {
                    after = Some(after.map_or(other.rank, |rank: i64| rank.max(other.rank)))
                }
                Some(false) => {
                    before = Some(before.map_or(other.rank, |rank: i64| rank.min(other.rank)))
                }
                None => (),
            }
        }
        let low = after.map_or(i64::MIN, |rank| rank + 1);
        let high = before.map_or(i64::MAX, |rank| rank - 1);
        if low <= high {
            let preferred = original.clamp(low, high);
            let mut rank = preferred;
            while rank <= high && occupied.contains(&rank) {
                rank += 1;
            }
            if rank <= high {
                return rank;
            }
            let mut rank = preferred - 1;
            while rank >= low && occupied.contains(&rank) {
                rank -= 1;
            }
            if rank >= low {
                return rank;
            }
        }
        // Leave placement valid for the next Edit. Only the completed Edit
        // Set decides whether the conflicting counterpart remains here.
        self.after_everything(index)
    }

    /// An earlier Edit may have met an occupied address or a causal counterpart
    /// that a later Edit moved. Resolve the returning strikes against what the
    /// complete Edit Set leaves at their Tick.
    pub(crate) fn restore_carried_strike_ranks(&mut self) {
        let mut placed: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                (slot.alive
                    && slot.source_tick == Some(slot.tick)
                    && striking_channel(&slot.kind).is_some())
                .then_some(slot.placed)
                .flatten()
                .map(|written| (written, index))
            })
            .collect();
        placed.sort_unstable();
        for (written, index) in placed {
            self.slots[index].rank = self.strike_at_source(index, written);
        }
    }

    /// A re-placed strike that finishes where it began keeps its carried order with
    /// surviving causal counterparts. Read original order from slot index,
    /// even if either event was placed again in the meantime (#98).
    pub(crate) fn keep_carried_strike_order(
        &self,
        track: usize,
        conflict: &mut impl FnMut(Error) -> Result<()>,
    ) -> Result<()> {
        for (index, slot) in self.slots.iter().enumerate() {
            if !slot.alive || slot.placed.is_none() || slot.source_tick != Some(slot.tick) {
                continue;
            }
            let TrackEventKind::Midi {
                channel,
                message: strike @ MidiMessage::NoteOn { key, .. },
            } = slot.kind
            else {
                continue;
            };
            if !rank::is_strike(&strike) {
                continue;
            }
            for (other_index, other) in self.sharing_indexed(index) {
                if other.source_tick != Some(slot.tick)
                    || (index < other_index) == (slot.rank < other.rank)
                {
                    continue;
                }
                let Some(pair) = rank::midi_rank_pair(&slot.kind, &other.kind) else {
                    continue;
                };
                let TrackEventKind::Midi {
                    message: against, ..
                } = other.kind
                else {
                    unreachable!("a causal pair has two MIDI messages");
                };
                conflict(Error::CarriedStrikeOrder {
                    track,
                    tick: slot.tick,
                    channel: channel.as_int(),
                    pitch: key.as_int(),
                    against,
                    pair,
                })?;
            }
        }
        Ok(())
    }

    fn placed(&mut self, index: usize) {
        self.slots[index].placed = Some(self.writes);
        self.wrote(index);
    }

    /// Mark an event as one this Edit Set has written, and number the write.
    ///
    /// Every mutation here comes through it, not only the ones that set a Rank.
    /// `stay_placed` checks what this Edit Set wrote, and the defect it exists
    /// to catch is an event an Edit moved and *failed* to place — which reaches
    /// `set_tick` and never reaches `place_again`. Marking only the placements
    /// would leave the check blind to exactly the shape of bug it is for.
    fn wrote(&mut self, index: usize) {
        self.slots[index].written = Some(self.writes);
        self.writes += 1;
    }

    /// The alive slots sharing a Tick with the one being placed.
    ///
    /// Never the slot itself: it is alive and at that Tick already, carrying the
    /// stale Rank this placement is about to replace, and counting it would let
    /// an event be placed relative to where it used to be.
    ///
    /// The Tick is read here rather than asked for. Every caller was passing
    /// the placed slot's own — an argument that cannot disagree with its
    /// sibling and would be a defect if it ever did. See #41.
    fn sharing(&self, placing: usize) -> impl Iterator<Item = &Slot<'a>> + '_ {
        self.sharing_indexed(placing).map(|(_, slot)| slot)
    }

    fn sharing_indexed(&self, placing: usize) -> impl Iterator<Item = (usize, &Slot<'a>)> + '_ {
        let tick = self.slots[placing].tick;
        self.slots
            .iter()
            .enumerate()
            .filter(move |(index, slot)| *index != placing && slot.alive && slot.tick == tick)
    }

    /// Behind every event already at the Tick.
    fn after_everything(&self, placing: usize) -> i64 {
        self.sharing(placing)
            .map(|slot| slot.rank)
            .max()
            .map_or(0, |last| last + RANK_SPACING)
    }

    /// In front of every event already at the Tick.
    fn before_everything(&self, placing: usize) -> i64 {
        self.sharing(placing)
            .map(|slot| slot.rank)
            .min()
            .map_or(0, |first| first - RANK_SPACING)
    }

    fn after_rank(&self, placing: usize, preceding: i64) -> i64 {
        let following = self
            .sharing(placing)
            .map(|slot| slot.rank)
            .filter(|rank| *rank > preceding)
            .min();
        self.before_rank_or_at_end(placing, following)
    }

    /// Where a channel-state event goes among the events sharing its Tick.
    ///
    /// ADR-0008 is the principle — state before the strikes it governs — and
    /// these are the three clauses #20 settled from it. Each is load bearing,
    /// and `mid apply --help` states all three so that an agent can predict a
    /// placement rather than discover it.
    fn before_the_readers(&self, placing: usize, statement: Statement) -> i64 {
        // 1. After every other statement of its own address that remains here.
        //    Without this, a statement moved onto a Tick that already states its
        //    address can land behind the one it was meant to replace, and the
        //    Edit's value is not the one in force.
        let after = self
            .sharing(placing)
            .filter(|slot| statement.is_written_by(slot, &self.slots[placing]))
            .map(|slot| slot.rank)
            .max();
        // 2. Find the first reader or output change after the last statement.
        let written = &self.slots[placing];
        let port = written
            .source_port
            .filter(|_| written.source_tick == Some(written.tick));
        let reader = self
            .sharing(placing)
            .filter(|slot| {
                statement.governs(&slot.kind)
                    || prepares(&written.kind, &slot.kind).is_some()
                    || matches!(
                        slot.kind,
                        TrackEventKind::Meta(MetaMessage::MidiPort(next))
                            if port.is_some_and(|original| original != next)
                    )
            })
            .map(|slot| slot.rank)
            .filter(|rank| after.is_none_or(|already| *rank > already))
            .min();
        // 3. Where none follows, place at the end of the Tick.
        self.before_rank_or_at_end(placing, reader)
    }

    fn before_rank_or_at_end(&self, placing: usize, following: Option<i64>) -> i64 {
        let Some(following) = following else {
            return self.after_everything(placing);
        };
        // "Immediately before" is past everything the next event is already behind,
        // which is also what keeps several placed here in the order the Edit Set
        // asked for: each one becomes the last the next has to clear. A Rank is
        // free there because `RANK_SPACING` leaves room between any two.
        self.sharing(placing)
            .map(|slot| slot.rank)
            .filter(|rank| *rank < following)
            .max()
            .map_or(following - RANK_SPACING, |behind| behind + 1)
    }

    /// Refuse a track whose Ranks contradict the rule that placed them.
    ///
    /// A sibling to `stay_distinct`, and the same posture as `with_delta_times`
    /// reporting an event out of Tick order: a fault in `battuta` rather than a
    /// problem with anybody's Take. If `place_again` is right this can never
    /// fire, which is the point — every defect this project has shipped on
    /// Rank was found by rendering audio and comparing it sample by sample,
    /// which needs a Rig, needs CI to have a soundfont, and needs somebody to
    /// already suspect the answer. ADR-0008 made the alternative possible: the
    /// placement of every event this project writes is now decided by one
    /// rule, and a rule is a property of the finished track. See #27.
    ///
    /// Only what this Edit Set wrote. A Take carried in with a release behind
    /// a strike keeps it — ADR-0003 — so an event with no `written` is one this
    /// check has nothing to say about. The cross-track case is not here
    /// either: two tracks share no Rank, so there is nothing to compare. That
    /// one is `stay_rankable`, a sibling run over the same finished Take — this
    /// asserts the order the rule gave, that one refuses where the file gives
    /// none. See #26.
    ///
    /// Which rule each event answers to is read from the event, not from the
    /// `Placement` its caller named. `place_again` takes the caller's word on
    /// purpose, so that a kind arriving with no rule of its own cannot have one
    /// guessed for it (#24) — and a check that took the same word would agree
    /// with a wrong one. Asking the event is the second opinion: a release is a
    /// release whatever an Edit called it, and an Edit that moved one without
    /// placing it at all named no `Placement` to be checked against.
    pub(crate) fn stay_placed(
        &self,
        track: usize,
        paired_strike: impl Fn(usize) -> Option<usize>,
        conflict: &mut impl FnMut(Error) -> Result<()>,
    ) -> Result<()> {
        for (index, slot) in self.slots.iter().enumerate() {
            let Some(placed) = slot.placed.filter(|_| slot.alive) else {
                continue;
            };
            if let Some(address) = released(&slot.kind) {
                self.release_keeps_strike_order(track, index, slot, address, paired_strike(index))
                    .or_else(&mut *conflict)?;
            }
            if let Some(statement) = stated_by(&slot.kind) {
                self.state_precedes_its_readers(track, index, statement)
                    .or_else(&mut *conflict)?;
                self.states_keep_the_order_they_were_written_in(
                    track, index, slot, statement, placed,
                )
                .or_else(&mut *conflict)?;
            }
            if slot.source_tick != Some(slot.tick) {
                self.strike_does_not_meet_a_cut(track, index, slot)
                    .or_else(&mut *conflict)?;
            }
        }
        Ok(())
    }

    /// A moved release precedes every strike of its key at its Tick (#25).
    /// When its own strike shares the Tick, it follows that strike and
    /// precedes every later restrike of the key (#133).
    fn release_keeps_strike_order(
        &self,
        track: usize,
        index: usize,
        slot: &Slot<'a>,
        (channel, pitch): (u8, u8),
        paired_strike: Option<usize>,
    ) -> Result<()> {
        let strike_rank = paired_strike.map(|strike| self.slots[strike].rank);
        if strike_rank.is_some_and(|rank| slot.rank <= rank) {
            return Err(Error::Encode(format!(
                "on track {track}, at tick {}, a moved release on channel {channel}, \
                 pitch {pitch}, precedes its own strike",
                slot.tick
            )));
        }
        for peer in self.sharing(index) {
            if peer.rank < slot.rank
                && strike_rank.is_none_or(|rank| peer.rank > rank)
                && strikes(&peer.kind, channel)
                && key(&peer.kind) == Some(pitch)
            {
                return Err(Error::ReleaseBehindItsStrike {
                    track,
                    tick: slot.tick,
                    channel,
                    pitch,
                });
            }
        }
        Ok(())
    }

    /// A state this Edit Set placed precedes the events it governs at its Tick.
    ///
    /// It governs the strikes from the statement of its own address in front of
    /// it onwards. The strikes before *that* one belong to it, not to this: a
    /// Tick may state an address twice, and the first of them is what the
    /// strikes between them sound under.
    pub(crate) fn state_precedes_its_readers(
        &self,
        track: usize,
        index: usize,
        statement: Statement,
    ) -> Result<()> {
        let slot = &self.slots[index];
        let governs_from = self
            .sharing(index)
            .filter(|other| other.rank < slot.rank && statement.is_written_by(other, slot))
            .map(|other| other.rank)
            .max();
        for behind in self.sharing(index).filter(|behind| {
            behind.rank < slot.rank && governs_from.is_none_or(|from| behind.rank > from)
        }) {
            if let Some(pair) = prepares(&slot.kind, &behind.kind) {
                return Err(Error::PreparationBehindItsReader {
                    track,
                    tick: slot.tick,
                    channel: statement.channel,
                    pair,
                });
            }
            if statement.governs(&behind.kind) {
                return Err(Error::StateBehindItsStrikes {
                    track,
                    tick: slot.tick,
                    channel: statement.channel,
                    state: statement.state.named(),
                });
            }
        }
        Ok(())
    }

    /// Two channel-state events this Edit Set wrote at one position are in the
    /// order the Edit Set gave them.
    ///
    /// A strike can separate two placement positions. A preparation's own
    /// reader can also separate it from states placed later in the Tick.
    fn states_keep_the_order_they_were_written_in(
        &self,
        track: usize,
        index: usize,
        slot: &Slot<'a>,
        statement: Statement,
        written: usize,
    ) -> Result<()> {
        for (other, later) in self.slots.iter().enumerate() {
            if other == index || !later.alive || later.tick != slot.tick {
                continue;
            }
            let Some(order) = later.placed else { continue };
            let Some(other_statement) = stated_by(&later.kind) else {
                continue;
            };
            if other_statement.channel != statement.channel || order < written {
                continue;
            }
            if later.rank > slot.rank
                || prepares(&later.kind, &slot.kind).is_some()
                || self.has_reader_between(index, statement.channel, later, slot.rank)
            {
                continue;
            }
            return Err(Error::StatesOutOfOrder {
                track,
                tick: slot.tick,
                channel: statement.channel,
                first: statement.state.named(),
                second: other_statement.state.named(),
            });
        }
        Ok(())
    }

    /// A newly placed strike may not choose an order against a cut. #98.
    fn strike_does_not_meet_a_cut(
        &self,
        track: usize,
        index: usize,
        slot: &Slot<'a>,
    ) -> Result<()> {
        let TrackEventKind::Midi {
            channel,
            message: strike @ MidiMessage::NoteOn { key, .. },
        } = slot.kind
        else {
            return Ok(());
        };
        for other in self.sharing(index) {
            let TrackEventKind::Midi {
                channel: other_channel,
                message: cut @ MidiMessage::Controller { controller, .. },
            } = other.kind
            else {
                continue;
            };
            let pair =
                rank::ranked_pair((channel.as_int(), &strike), (other_channel.as_int(), &cut));
            if matches!(
                pair,
                Some(RankedPairKind::AllSoundOffAndStrike | RankedPairKind::AllNotesOffAndStrike)
            ) {
                return Err(Error::StrikeAtCut {
                    track,
                    tick: slot.tick,
                    channel: channel.as_int(),
                    pitch: key.as_int(),
                    controller: controller.as_int(),
                });
            }
        }
        Ok(())
    }

    fn has_reader_between(
        &self,
        placing: usize,
        channel: u8,
        placed: &Slot<'a>,
        high: i64,
    ) -> bool {
        self.sharing(placing).any(|slot| {
            placed.rank < slot.rank
                && slot.rank < high
                && (strikes(&slot.kind, channel) || prepares(&placed.kind, &slot.kind).is_some())
        })
    }

    /// The track as an event list again, in Tick order, with delta times.
    ///
    /// End-of-track is not sorted with the rest — it is where the track stops,
    /// so it is gathered up and re-appended after the last surviving event,
    /// wherever an Edit has left that.
    ///
    /// Return the written slot index for each event before End-of-Track.
    /// Apply reads back release ownership from those slots and derives the
    /// source trace from them (#133).
    pub(crate) fn finish(mut self) -> Result<(Vec<TrackEvent<'a>>, Vec<usize>)> {
        let mut end = 0u32;
        let mut slots: Vec<(usize, Slot<'a>)> = std::mem::take(&mut self.slots)
            .into_iter()
            .enumerate()
            .filter(|(_, slot)| {
                if !slot.alive {
                    return false;
                }
                if matches!(slot.kind, TrackEventKind::Meta(MetaMessage::EndOfTrack)) {
                    end = end.max(slot.tick);
                    return false;
                }
                true
            })
            .collect();
        slots.sort_by_key(|(_, slot)| (slot.tick, slot.rank));
        let end = end.max(slots.last().map_or(0, |(_, slot)| slot.tick));

        let indices = slots.iter().map(|&(index, _)| index).collect();
        let events = with_delta_times(
            slots
                .into_iter()
                .map(|(_, slot)| (slot.tick, slot.kind))
                .chain([(end, TrackEventKind::Meta(MetaMessage::EndOfTrack))]),
        )?;
        Ok((events, indices))
    }
}

/// What a channel-state event states: its channel and its address. `None` if the
/// event states nothing about a channel.
///
/// The inverse of `Statement::is_stated_by`, which asks whether one event states
/// one known address. This asks an event which address it states, because a
/// check reading the finished track has no address in hand to ask about.
pub(crate) fn stated_by(kind: &TrackEventKind) -> Option<Statement> {
    let TrackEventKind::Midi { channel, message } = kind else {
        return None;
    };
    let state = match message {
        MidiMessage::ProgramChange { .. } => ChannelState::Program,
        MidiMessage::Controller { controller, .. } => ChannelState::Controller(controller.as_int()),
        _ => return None,
    };
    Some(Statement {
        channel: channel.as_int(),
        state,
    })
}

/// What a channel-state event states the channel is on or holds: a program
/// number, or a Controller's value. `None` if the event states nothing about a
/// channel.
///
/// The value, and not only the address, because two tracks stating one channel
/// the *same* value at one Tick leave an order that decides nothing: both ways
/// round the channel ends up where the Take says. See #26.
pub(crate) fn valued(kind: &TrackEventKind) -> Option<u8> {
    let TrackEventKind::Midi { message, .. } = kind else {
        return None;
    };
    match message {
        MidiMessage::ProgramChange { program } => Some(program.as_int()),
        MidiMessage::Controller { value, .. } => Some(value.as_int()),
        _ => None,
    }
}

/// One channel-state event, seen from outside its own track. See `stated`.
pub(crate) struct Stated {
    pub(crate) tick: u32,
    pub(crate) statement: Statement,
    pub(crate) value: u8,
    /// Whether this Edit Set wrote it. A Take carried one in is the author's,
    /// and ADR-0003 keeps it.
    pub(crate) written: bool,
}

impl Stated {
    pub(crate) fn at(tick: u32, event: &TrackEventKind<'_>, written: bool) -> Option<Self> {
        Some(Self {
            tick,
            statement: stated_by(event)?,
            value: valued(event)?,
            written,
        })
    }
}

/// One strike, seen from outside its own track. See `struck_notes`.
pub(crate) struct Struck {
    pub(crate) tick: u32,
    pub(crate) channel: u8,
    pub(crate) source_tick: Option<u32>,
    pub(crate) written: bool,
}

/// The channel and key a release ends, whichever of the two spellings it uses:
/// a note-off, or a note-on at velocity zero. `None` if the event ends nothing.
fn released(kind: &TrackEventKind) -> Option<(u8, u8)> {
    match kind {
        TrackEventKind::Midi {
            channel,
            message: MidiMessage::NoteOff { key, .. },
        } => Some((channel.as_int(), key.as_int())),
        TrackEventKind::Midi {
            channel,
            message: MidiMessage::NoteOn { key, vel },
        } if vel.as_int() == 0 => Some((channel.as_int(), key.as_int())),
        _ => None,
    }
}

/// The key a note event names, whichever of the two spellings it uses. `None`
/// if the event does not carry a note.
fn key(kind: &TrackEventKind) -> Option<u8> {
    match kind {
        TrackEventKind::Midi {
            message: MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. },
            ..
        } => Some(key.as_int()),
        _ => None,
    }
}

/// The preparation dependency for two state statements of the same channel.
fn prepares(first: &TrackEventKind, second: &TrackEventKind) -> Option<RankedPairKind> {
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
    if channel != other_channel {
        return None;
    }
    rank::governs(&message, &other).filter(|pair| pair.is_preparation())
}

fn strikes(kind: &TrackEventKind, channel: u8) -> bool {
    striking_channel(kind) == Some(channel)
}

/// The channel a note-on above velocity zero strikes. A note-on at velocity
/// zero releases a note, so it does not count as a strike.
fn striking_channel(kind: &TrackEventKind) -> Option<u8> {
    match kind {
        TrackEventKind::Midi {
            channel,
            message: MidiMessage::NoteOn { vel, .. },
        } if vel.as_int() > 0 => Some(channel.as_int()),
        _ => None,
    }
}

/// Absolute Ticks in, delta times out: the one rule for placing events back
/// into a track the format can hold.
///
/// Both places that re-derive delta times come through here — the track `apply`
/// rewrote, and the passage `play --bars` cut — because it is one question, and
/// `u28` offers two answers to it. `u28::try_from` refuses a gap too large to
/// encode; `u28::new` masks it, writing a smaller gap with nothing left to say
/// it had been. Masking is the worse of the two failures by a distance: the
/// command succeeds, the file is valid MIDI, and the music is wrong. Having the
/// rule in one place is what stops the two callers from making that choice
/// separately, which is how they came to disagree.
///
/// Events arrive in ascending Tick order, by construction at both call sites:
/// one has just sorted its slots, the other builds its list while walking a
/// track it reads in order. A violation would be a fault in `battuta` rather
/// than in anybody's Take, so it is reported as one instead of underflowing.
pub(crate) fn with_delta_times<'a>(
    events: impl IntoIterator<Item = (u32, TrackEventKind<'a>)>,
) -> Result<Vec<TrackEvent<'a>>> {
    let mut previous = 0u32;
    events
        .into_iter()
        .map(|(tick, kind)| {
            let gap = tick.checked_sub(previous).ok_or_else(|| {
                Error::Encode(format!("an event at tick {tick} follows one at {previous}"))
            })?;
            previous = tick;
            Ok(TrackEvent {
                delta: u28::try_from(gap).ok_or(Error::GapUnwritable(gap))?,
                kind,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    //! This crate's tests are at the process boundary, in `tests/`, because that
    //! is where `mid`'s behaviour is observable. Two rules are the exception.
    //!
    //! The encoding rule, because the difference between refusing an unwritable
    //! gap and masking it into a smaller one shows up only in a Take sparse
    //! enough to need a delta of 268 million Ticks, and committing a fixture
    //! that strange — or generating one — to watch a single `u28` conversion
    //! would cost more than stating the property here does.
    //!
    //! `stay_placed`, because it can only fire when `place_again` is wrong: a
    //! test at the process boundary would have to ship a broken `mid` to watch
    //! it. Each defect it is shown catching below was also reintroduced in the
    //! real code and caught there, which is the evidence that it works; these
    //! are what stop the check itself from being quietly disabled later by an
    //! edit that inverts a comparison.

    use super::*;

    /// The largest delta time the format holds.
    const LARGEST: u32 = 268_435_455;

    /// An event with nothing to say about it. What is being encoded here is the
    /// distance between events, so which events they are does not matter.
    fn anything() -> TrackEventKind<'static> {
        TrackEventKind::Meta(MetaMessage::EndOfTrack)
    }

    #[test]
    fn absolute_ticks_become_the_gaps_between_them() {
        let events = with_delta_times([(0, anything()), (480, anything()), (500, anything())])
            .expect("ordinary Ticks are writable");
        let deltas: Vec<u32> = events.iter().map(|event| event.delta.as_int()).collect();
        assert_eq!(deltas, vec![0, 480, 20]);
    }

    #[test]
    fn the_largest_delta_the_format_holds_is_written() {
        let events = with_delta_times([(0, anything()), (LARGEST, anything())])
            .expect("the largest encodable gap is encodable");
        assert_eq!(events[1].delta.as_int(), LARGEST);
    }

    /// The defect this rule exists to make impossible. `u28::new` masks rather
    /// than refuses, so this gap would be written as 0 — an event moved to the
    /// front of the track, in a file that is valid MIDI and different music.
    #[test]
    fn a_gap_the_format_cannot_reach_is_refused_and_not_masked() {
        let too_far = LARGEST + 1;
        let refused = with_delta_times([(0, anything()), (too_far, anything())])
            .expect_err("a gap past the format's reach is not writable");
        match refused {
            Error::GapUnwritable(ticks) => assert_eq!(
                ticks, too_far,
                "the refusal named a gap other than the one asked for"
            ),
            other => panic!("refused for the wrong reason: {other}"),
        }
    }

    /// Ascending Tick order is this rule's one precondition, and both callers
    /// meet it. A caller that stopped meeting it is a fault in `battuta`, and is
    /// reported as one rather than underflowing into a nonsense gap.
    #[test]
    fn events_out_of_order_are_a_fault_and_not_an_underflow() {
        let refused = with_delta_times([(480, anything()), (0, anything())])
            .expect_err("events out of Tick order cannot be encoded");
        assert!(matches!(refused, Error::Encode(_)), "{refused}");
    }

    use midly::num::u4;

    /// One event, at a distance from the one before it.
    fn event(delta: u32, kind: TrackEventKind<'static>) -> TrackEvent<'static> {
        TrackEvent {
            delta: u28::new(delta),
            kind,
        }
    }

    /// A note-on above velocity zero, on channel 0.
    fn strike(pitch: u8) -> TrackEventKind<'static> {
        TrackEventKind::Midi {
            channel: u4::new(0),
            message: MidiMessage::NoteOn {
                key: u7::new(pitch),
                vel: u7::new(64),
            },
        }
    }

    /// A note-off, on channel 0.
    fn release(pitch: u8) -> TrackEventKind<'static> {
        TrackEventKind::Midi {
            channel: u4::new(0),
            message: MidiMessage::NoteOff {
                key: u7::new(pitch),
                vel: u7::new(0),
            },
        }
    }

    /// A control change, on channel 0.
    fn control(number: u8, value: u8) -> TrackEventKind<'static> {
        TrackEventKind::Midi {
            channel: u4::new(0),
            message: MidiMessage::Controller {
                controller: u7::new(number),
                value: u7::new(value),
            },
        }
    }

    /// The address a control change on channel 0 states.
    fn holding(number: u8) -> Placement {
        Placement::State(Statement::controller(0, number))
    }

    /// #25's defect, in the smallest shape that produces it: a release carried
    /// onto the Tick of a strike of its own pitch, and not placed again. A
    /// synthesiser would strike that note and stop it in the same instant.
    #[test]
    fn a_release_written_behind_its_own_strike_is_a_fault() {
        let events = vec![event(0, strike(60)), event(480, release(60))];
        let mut track = Rewrite::of(&events);
        track.set_tick(1, 0);
        let refused = track
            .stay_placed(0, |_| None, &mut Err)
            .expect_err("a release behind its own strike silences it");
        assert!(
            matches!(refused, Error::ReleaseBehindItsStrike { .. }),
            "{refused}"
        );
    }

    /// #20's defect: a channel-state event written after the note-ons already
    /// at its Tick. Named here as a `Strike` to place it, which is the mistake —
    /// and the check reads the event rather than the name it was placed under,
    /// so it catches a caller that named the wrong rule as readily as a rule
    /// that was implemented wrongly.
    #[test]
    fn a_state_written_behind_a_note_it_governs_is_a_fault() {
        let events = vec![event(0, strike(60))];
        let mut track = Rewrite::of(&events);
        track.push(0, control(64, 127), Placement::Strike);
        let refused = track
            .stay_placed(0, |_| None, &mut Err)
            .expect_err("a state behind the notes it governs does not reach them");
        assert!(
            matches!(refused, Error::StateBehindItsStrikes { .. }),
            "{refused}"
        );
    }

    /// Two statements an Edit Set placed at one position, come out reversed. The
    /// Edit Set asked for the second one last, so the second one is what the
    /// channel should hold; reversed, it holds the first.
    #[test]
    fn two_states_written_out_of_the_order_asked_for_are_a_fault() {
        let events = vec![event(0, strike(60))];
        let mut track = Rewrite::of(&events);
        let first = track.push(0, control(100, 1), holding(100));
        let second = track.push(0, control(101, 1), holding(101));
        track.slots[second].rank = track.slots[first].rank - 1;
        let refused = track
            .stay_placed(0, |_| None, &mut Err)
            .expect_err("two statements reversed leave the wrong one in force");
        assert!(
            matches!(refused, Error::StatesOutOfOrder { .. }),
            "{refused}"
        );
    }

    /// The other half of the rule, and the one that keeps this check honest: a
    /// Take that arrived with a release behind a strike of its own pitch keeps
    /// it. ADR-0003 — the order an event arrived in is the author's, and no Edit
    /// named these.
    #[test]
    fn a_release_that_arrived_behind_its_strike_is_left_where_it_was() {
        let events = vec![event(0, strike(60)), event(0, release(60))];
        let track = Rewrite::of(&events);
        track
            .stay_placed(0, |_| None, &mut Err)
            .expect("carried-in order is the author's, whatever it is");
    }
}
