//! The pending Bank is read at a Program's written position (#147).

use super::{Bank, BankByte, ProgramSelection, StatedProgram};
use crate::note::Note;
use crate::reading::{Candidate, Reading, Timeline};
use midly::{Format, MidiMessage, Smf, TrackEventKind};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Event {
    Bank {
        byte: usize,
        value: u8,
    },
    Program {
        program: u8,
        statement: usize,
        source: usize,
    },
    Strike(usize),
    SystemOn,
}

// The outer Option is absent wherever the Take settles no selection (#42).
type Selected = Option<Option<ProgramSelection>>;

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) enum Active {
    #[default]
    Unstated,
    Stated {
        program: u8,
        bank: Bank,
    },
    Unranked,
}

impl Active {
    fn agree(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unstated, Self::Unstated) => Self::Unstated,
            (
                Self::Stated { program, bank },
                Self::Stated {
                    program: other,
                    bank: alternate,
                },
            ) if program == other => Self::Stated {
                program,
                bank: Bank {
                    msb: merge_bytes(bank.msb, alternate.msb),
                    lsb: merge_bytes(bank.lsb, alternate.lsb),
                },
            },
            _ => Self::Unranked,
        }
    }

    pub(crate) fn selection(&self) -> Selected {
        match self {
            Self::Unstated => Some(None),
            Self::Stated { program, bank } => Some(Some(ProgramSelection {
                program: *program,
                bank: bank.value()?,
            })),
            Self::Unranked => None,
        }
    }

    pub(crate) fn stated(&self) -> Option<(u8, &Bank)> {
        match self {
            Self::Stated { program, bank } => Some((*program, bank)),
            _ => None,
        }
    }

    pub(crate) fn definitely_differs(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Stated { program, bank },
                Self::Stated {
                    program: other,
                    bank: alternate,
                },
            ) => program != other || bank.definitely_differs(alternate),
            (Self::Stated { .. }, Self::Unstated) | (Self::Unstated, Self::Stated { .. }) => true,
            _ => false,
        }
    }
}

pub(crate) struct ProgramHistory {
    pub(crate) stated: Vec<StatedProgram>,
    continuing: [Vec<Moment>; 16],
    programme_reads: BTreeMap<(usize, usize), ProgramSelection>,
    strikes: BTreeMap<(usize, usize), Active>,
}

struct Moment {
    tick: u32,
    active: Active,
    candidates: Vec<Candidate<u8>>,
}

impl ProgramHistory {
    pub(crate) fn read(smf: &Smf<'_>, read_strikes: bool) -> Self {
        let names: Vec<_> = smf
            .tracks
            .iter()
            .map(|events| crate::take::track_names(events))
            .collect();
        let shared = smf.header.format != Format::Sequential;
        let mut stated = Vec::new();
        let mut ticks = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let events = events.iter().scan(0, |tick, event| {
                *tick += event.delta.as_int();
                Some((*tick, event.kind))
            });
            let mut broadcasts =
                crate::uncompared::broadcast_gm_system_on(events.clone()).peekable();
            for (index, (tick, event)) in events.enumerate() {
                if shared && broadcasts.next_if_eq(&index).is_some() {
                    for channel in 0..16 {
                        ticks
                            .entry((tick, channel))
                            .or_default()
                            .entry(track)
                            .or_default()
                            .push(Event::SystemOn);
                    }
                }
                let TrackEventKind::Midi { channel, message } = event else {
                    continue;
                };
                let channel = channel.as_int();
                let event = match message {
                    MidiMessage::ProgramChange { program } => {
                        let program = program.as_int();
                        let statement = stated.len();
                        stated.push(StatedProgram {
                            track,
                            track_names: names[track].clone(),
                            channel,
                            tick,
                            program,
                            bank: None,
                        });
                        Event::Program {
                            program,
                            statement,
                            source: index,
                        }
                    }
                    MidiMessage::Controller { controller, value } => {
                        let Some(byte) = bank_byte(controller.as_int()) else {
                            continue;
                        };
                        Event::Bank {
                            byte,
                            value: value.as_int(),
                        }
                    }
                    MidiMessage::NoteOn { vel, .. } if read_strikes && vel.as_int() > 0 => {
                        Event::Strike(index)
                    }
                    _ => continue,
                };
                if shared {
                    ticks
                        .entry((tick, channel))
                        .or_default()
                        .entry(track)
                        .or_default()
                        .push(event);
                }
            }
        }

        let mut pending = std::array::from_fn::<_, 16, _>(|_| Bank::UNSTATED);
        let mut continuing = std::array::from_fn::<_, 16, _>(|_| Vec::<Moment>::new());
        let mut programme_reads = BTreeMap::new();
        let mut strikes = BTreeMap::new();
        for ((tick, channel), tracks) in ticks {
            let pending = &mut pending[usize::from(channel)];
            let site = ChannelTick {
                tick,
                tracks: &tracks,
                names: &names,
                pending,
            };
            if tracks
                .values()
                .any(|events| selections(events).next().is_some())
            {
                let moments = &mut continuing[usize::from(channel)];
                let earlier = moments
                    .last()
                    .map_or(&Active::Unstated, |moment| &moment.active);
                for (&track, events) in &tracks {
                    for (index, &event) in events.iter().enumerate() {
                        let position = Position { track, index };
                        match event {
                            Event::Program {
                                statement,
                                program,
                                source,
                            } => {
                                let bank = site.bank_before(position, ProgramUse::Statement);
                                if read_strikes {
                                    if let Some(bank) = bank.value() {
                                        programme_reads.insert(
                                            (track, source),
                                            ProgramSelection { program, bank },
                                        );
                                    }
                                }
                                if !bank.is_unstated() {
                                    stated[statement].bank = Some(bank);
                                }
                            }
                            Event::Strike(index) => {
                                let reading = site.active(ProgramUse::Strike(position), earlier);
                                strikes.insert((track, index), reading);
                            }
                            Event::Bank { .. } | Event::SystemOn => {}
                        }
                    }
                }
                let active = site.active(ProgramUse::Continuing, earlier);
                let candidates = if matches!(active, Active::Unranked) {
                    site.continuing_program_candidates()
                } else {
                    Vec::new()
                };
                moments.push(Moment {
                    tick,
                    active,
                    candidates,
                });
            }
            if tracks
                .values()
                .flatten()
                .any(|event| matches!(event, Event::Bank { .. } | Event::SystemOn))
            {
                *pending = site.bank(|_, events| (events.len(), events.len()));
            }
        }
        // Stable listing order preserves written order within a track.
        stated.sort_by_key(|statement| statement.tick);
        Self {
            stated,
            continuing,
            programme_reads,
            strikes,
        }
    }

    pub(crate) fn active_at(&self, channel: u8, tick: u32) -> &Active {
        let moments = &self.continuing[usize::from(channel)];
        let index = moments.partition_point(|moment| moment.tick <= tick);
        index
            .checked_sub(1)
            .map_or(&Active::Unstated, |index| &moments[index].active)
    }

    pub(crate) fn timeline(&self, channel: u8) -> Timeline<u8> {
        let moments = self.continuing[usize::from(channel)]
            .iter()
            .map(|moment| {
                let reading = match moment.active {
                    Active::Unstated => Reading::Unstated,
                    Active::Stated { program, .. } => Reading::Determinate { value: program },
                    Active::Unranked => Reading::Indeterminate {
                        candidates: moment.candidates.clone(),
                    },
                };
                (moment.tick, reading)
            })
            .collect();
        Timeline { moments }
    }

    pub(crate) fn at_program(&self, track: usize, event: usize) -> Option<ProgramSelection> {
        self.programme_reads.get(&(track, event)).copied()
    }

    pub(crate) fn bank_at(&self, channel: u8, tick: u32) -> Option<&Bank> {
        match self.active_at(channel, tick) {
            Active::Stated { bank, .. } if !bank.is_unstated() => Some(bank),
            _ => None,
        }
    }

    pub(crate) fn at_strike(&self, note: &Note) -> &Active {
        self.strike_state(note.track, note.on_event, note.channel, note.start)
    }

    pub(crate) fn read_strike(
        &self,
        track: usize,
        event: usize,
        channel: u8,
        tick: u32,
    ) -> Selected {
        self.strike_state(track, event, channel, tick).selection()
    }

    fn strike_state(&self, track: usize, event: usize, channel: u8, tick: u32) -> &Active {
        self.strikes
            .get(&(track, event))
            .unwrap_or_else(|| self.active_at(channel, tick))
    }

    pub(crate) fn unranked_bank_sources(&self, sites: &mut BTreeSet<(usize, u32, u8, u8)>) {
        for statement in &self.stated {
            let Some(bank) = &statement.bank else {
                continue;
            };
            for (controller, byte) in [(0, &bank.msb), (32, &bank.lsb)] {
                if let BankByte::Indeterminate { candidates, .. } = byte {
                    sites.extend(
                        candidates.iter().map(|source| {
                            (source.track, source.tick, statement.channel, controller)
                        }),
                    );
                }
            }
        }
    }
}

pub(crate) fn bank_byte(controller: u8) -> Option<usize> {
    match controller {
        0 => Some(0),
        32 => Some(1),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Position {
    track: usize,
    index: usize,
}

#[derive(Clone, Copy)]
enum ProgramUse {
    Statement,
    Strike(Position),
    Continuing,
}

struct ChannelTick<'a> {
    tick: u32,
    tracks: &'a BTreeMap<usize, Vec<Event>>,
    names: &'a [Arc<[String]>],
    pending: &'a Bank,
}

impl ChannelTick<'_> {
    fn active(&self, use_at: ProgramUse, earlier: &Active) -> Active {
        let mut possible = match use_at {
            ProgramUse::Strike(strike)
                if last_selection(&self.tracks[&strike.track][..strike.index]).is_none() =>
            {
                Some(earlier.clone())
            }
            _ => None,
        };
        for (&track, events) in self.tracks {
            let mut statements = match use_at {
                ProgramUse::Strike(strike) if track == strike.track => {
                    selections(&events[..strike.index])
                }
                _ => selections(events),
            };
            let mut add = |(index, program)| {
                let value = match program {
                    Some(program) => Active::Stated {
                        program,
                        bank: self.bank_before(Position { track, index }, use_at),
                    },
                    None => Active::Unstated,
                };
                possible = Some(match possible.take() {
                    Some(reading) => reading.agree(value),
                    None => value,
                });
            };
            match use_at {
                ProgramUse::Strike(strike) if track != strike.track => statements.for_each(add),
                _ => statements.next_back().into_iter().for_each(&mut add),
            }
        }
        possible.unwrap_or_else(|| earlier.clone())
    }

    fn continuing_program_candidates(&self) -> Vec<Candidate<u8>> {
        self.tracks
            .iter()
            .filter_map(|(&track, events)| {
                let (_, programme) = last_selection(events)?;
                Some(Candidate {
                    track,
                    track_names: self.names[track].clone(),
                    tick: self.tick,
                    value: programme?,
                })
            })
            .collect()
    }

    /// The prefix of each track that could precede this Program. For a strike
    /// or the continuing state, any other Program already required at that
    /// observation must precede the candidate Program selected there (#42).
    fn bank_before(&self, position: Position, use_at: ProgramUse) -> Bank {
        self.bank(|track, events| {
            if track == position.track {
                return (position.index, position.index);
            }
            match use_at {
                ProgramUse::Continuing => (after_last_selection(events), events.len()),
                ProgramUse::Strike(strike) if strike.track == track => {
                    (after_last_selection(&events[..strike.index]), strike.index)
                }
                _ => (0, events.len()),
            }
        })
    }

    fn bank(&self, prefix: impl Fn(usize, &[Event]) -> (usize, usize)) -> Bank {
        let [msb, lsb] = std::array::from_fn(|byte| {
            let mut carry_earlier = true;
            let mut may_be_unstated = false;
            let mut sources = Vec::new();
            for (&track, events) in self.tracks {
                let (minimum, maximum) = prefix(track, events);
                let required = events[..minimum]
                    .iter()
                    .rposition(|event| written_byte(*event, byte).is_some());
                carry_earlier &= required.is_none();
                for &event in &events[required.unwrap_or(minimum)..maximum] {
                    match written_byte(event, byte) {
                        Some(Some(value)) => sources.push(Candidate {
                            track,
                            track_names: self.names[track].clone(),
                            tick: self.tick,
                            value,
                        }),
                        Some(None) => may_be_unstated = true,
                        None => {}
                    }
                }
            }
            let earlier = if byte == 0 {
                &self.pending.msb
            } else {
                &self.pending.lsb
            };
            if carry_earlier {
                let (candidates, unstated) = earlier.possibilities();
                sources.extend_from_slice(candidates);
                may_be_unstated |= unstated;
            }
            bank_byte_reading(sources, may_be_unstated)
        });
        Bank { msb, lsb }
    }
}

fn selections(events: &[Event]) -> impl DoubleEndedIterator<Item = (usize, Option<u8>)> + '_ {
    events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| match *event {
            Event::Program { program, .. } => Some((index, Some(program))),
            Event::SystemOn => Some((index, None)),
            _ => None,
        })
}

fn last_selection(events: &[Event]) -> Option<(usize, Option<u8>)> {
    selections(events).next_back()
}

fn after_last_selection(events: &[Event]) -> usize {
    last_selection(events).map_or(0, |(index, _)| index + 1)
}

fn written_byte(event: Event, byte: usize) -> Option<Option<u8>> {
    match event {
        Event::Bank { byte: which, value } if which == byte => Some(Some(value)),
        Event::SystemOn => Some(None),
        _ => None,
    }
}

fn bank_byte_reading(mut sources: Vec<Candidate<u8>>, may_be_unstated: bool) -> BankByte {
    sources.sort_by_key(|source| (source.tick, source.track, source.value));
    sources.dedup();
    let Some(first) = sources.first() else {
        return BankByte::Unstated;
    };
    if !may_be_unstated && sources.iter().all(|source| source.value == first.value) {
        BankByte::Determinate {
            value: first.value,
            sources,
        }
    } else {
        BankByte::Indeterminate {
            candidates: sources,
            may_be_unstated,
        }
    }
}

fn merge_bytes(first: BankByte, second: BankByte) -> BankByte {
    let (before, before_unstated) = first.possibilities();
    let (after, after_unstated) = second.possibilities();
    bank_byte_reading(
        before.iter().chain(after).cloned().collect(),
        before_unstated || after_unstated,
    )
}
