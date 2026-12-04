//! The pending Bank is read at a Program's written position (#147).

use super::{Bank, BankByte, ProgramSelection, StatedProgram};
use crate::note::Note;
use crate::reading::Candidate;
use midly::{Format, MidiMessage, Smf, TrackEventKind};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Event {
    Bank { byte: usize, value: u8 },
    Program { program: u8, statement: usize },
    Strike(usize),
}

// The outer Option is absent wherever the Take settles no selection (#42).
type Selected = Option<Option<ProgramSelection>>;

#[derive(Clone, Default)]
enum Active {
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

    fn selection(&self) -> Selected {
        match self {
            Self::Unstated => Some(None),
            Self::Stated { program, bank } => Some(Some(ProgramSelection {
                program: *program,
                bank: bank.value()?,
            })),
            Self::Unranked => None,
        }
    }
}

pub(crate) struct ProgramHistory {
    pub(crate) stated: Vec<StatedProgram>,
    continuing: [Vec<(u32, Active)>; 16],
    strikes: BTreeMap<(usize, usize), Selected>,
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
            let mut tick = 0;
            for (index, event) in events.iter().enumerate() {
                tick += event.delta.as_int();
                let TrackEventKind::Midi { channel, message } = event.kind else {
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
                        Event::Program { program, statement }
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

        let empty_bank = Bank {
            msb: BankByte::Unstated,
            lsb: BankByte::Unstated,
        };
        let mut pending = std::array::from_fn::<_, 16, _>(|_| empty_bank.clone());
        let mut continuing = std::array::from_fn::<_, 16, _>(|_| Vec::<(u32, Active)>::new());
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
                .any(|events| programs(events).next().is_some())
            {
                let moments = &mut continuing[usize::from(channel)];
                let earlier = moments.last().map_or(&Active::Unstated, |(_, value)| value);
                for (&track, events) in &tracks {
                    for (index, &event) in events.iter().enumerate() {
                        let position = Position { track, index };
                        match event {
                            Event::Program { statement, .. } => {
                                let bank = site.bank_before(position, ProgramUse::Statement);
                                if !bank.is_unstated() {
                                    stated[statement].bank = Some(bank);
                                }
                            }
                            Event::Strike(index) => {
                                let reading = site.active(ProgramUse::Strike(position), earlier);
                                strikes.insert((track, index), reading.selection());
                            }
                            Event::Bank { .. } => {}
                        }
                    }
                }
                moments.push((tick, site.active(ProgramUse::Continuing, earlier)));
            }
            if tracks
                .values()
                .flatten()
                .any(|event| matches!(event, Event::Bank { .. }))
            {
                *pending = site.bank(|_, events| (events.len(), events.len()));
            }
        }
        // Stable listing order preserves written order within a track.
        stated.sort_by_key(|statement| statement.tick);
        Self {
            stated,
            continuing,
            strikes,
        }
    }

    fn active_at(&self, channel: u8, tick: u32) -> &Active {
        let moments = &self.continuing[usize::from(channel)];
        let index = moments.partition_point(|(at, _)| *at <= tick);
        index
            .checked_sub(1)
            .map_or(&Active::Unstated, |index| &moments[index].1)
    }

    pub(crate) fn at(&self, channel: u8, tick: u32) -> Selected {
        self.active_at(channel, tick).selection()
    }

    pub(crate) fn bank_at(&self, channel: u8, tick: u32) -> Option<&Bank> {
        match self.active_at(channel, tick) {
            Active::Stated { bank, .. } if !bank.is_unstated() => Some(bank),
            _ => None,
        }
    }

    pub(crate) fn at_strike(&self, note: &Note) -> Selected {
        self.strikes
            .get(&(note.track, note.on_event))
            .copied()
            .unwrap_or_else(|| self.at(note.channel, note.start))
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
                if last_program(&self.tracks[&strike.track][..strike.index]).is_none() =>
            {
                Some(earlier.clone())
            }
            _ => None,
        };
        for (&track, events) in self.tracks {
            let mut statements = match use_at {
                ProgramUse::Strike(strike) if track == strike.track => {
                    programs(&events[..strike.index])
                }
                _ => programs(events),
            };
            let mut add = |(index, program)| {
                let bank = self.bank_before(Position { track, index }, use_at);
                let value = Active::Stated { program, bank };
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

    /// The prefix of each track that could precede this Program. For a strike
    /// or the continuing state, any other Program already required at that
    /// observation must precede the candidate Program selected there (#42).
    fn bank_before(&self, position: Position, use_at: ProgramUse) -> Bank {
        self.bank(|track, events| {
            if track == position.track {
                return (position.index, position.index);
            }
            match use_at {
                ProgramUse::Continuing => (after_last_program(events), events.len()),
                ProgramUse::Strike(strike) if strike.track == track => {
                    (after_last_program(&events[..strike.index]), strike.index)
                }
                _ => (0, events.len()),
            }
        })
    }

    fn bank(&self, prefix: impl Fn(usize, &[Event]) -> (usize, usize)) -> Bank {
        let [msb, lsb] = std::array::from_fn(|byte| {
            let mut carry_earlier = true;
            let mut sources = Vec::new();
            for (&track, events) in self.tracks {
                let (minimum, maximum) = prefix(track, events);
                let required = events[..minimum]
                    .iter()
                    .rposition(|event| written_byte(*event, byte).is_some());
                carry_earlier &= required.is_none();
                for &event in &events[required.unwrap_or(minimum)..maximum] {
                    if let Some(value) = written_byte(event, byte) {
                        sources.push(Candidate {
                            track,
                            track_names: self.names[track].clone(),
                            tick: self.tick,
                            value,
                        });
                    }
                }
            }
            let earlier = if byte == 0 {
                &self.pending.msb
            } else {
                &self.pending.lsb
            };
            let may_be_unstated = if carry_earlier {
                let (candidates, unstated) = possibilities(earlier);
                sources.extend_from_slice(candidates);
                unstated
            } else {
                false
            };
            bank_byte_reading(sources, may_be_unstated)
        });
        Bank { msb, lsb }
    }
}

fn programs(events: &[Event]) -> impl DoubleEndedIterator<Item = (usize, u8)> + '_ {
    events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| match *event {
            Event::Program { program, .. } => Some((index, program)),
            _ => None,
        })
}

fn last_program(events: &[Event]) -> Option<(usize, u8)> {
    programs(events).next_back()
}

fn after_last_program(events: &[Event]) -> usize {
    last_program(events).map_or(0, |(index, _)| index + 1)
}

fn written_byte(event: Event, byte: usize) -> Option<u8> {
    match event {
        Event::Bank { byte: which, value } if which == byte => Some(value),
        _ => None,
    }
}

fn possibilities(reading: &BankByte) -> (&[Candidate<u8>], bool) {
    match reading {
        BankByte::Unstated => (&[], true),
        BankByte::Determinate { sources, .. } => (sources, false),
        BankByte::Indeterminate {
            candidates,
            may_be_unstated,
        } => (candidates, *may_be_unstated),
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
    let (before, before_unstated) = possibilities(&first);
    let (after, after_unstated) = possibilities(&second);
    bank_byte_reading(
        before.iter().chain(after).cloned().collect(),
        before_unstated || after_unstated,
    )
}
