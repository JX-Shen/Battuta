//! The channel parameter each Data Entry reads and the value it leaves (#148).

use crate::controller::RESET_ALL_CONTROLLERS;
use midly::{Format, MidiMessage, Smf, TrackEventKind};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

/// The family and two numbers selected by an RPN or NRPN message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[non_exhaustive] // #146
pub struct Parameter {
    pub kind: ParameterKind,
    pub msb: u8,
    pub lsb: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive] // #146
pub enum ParameterKind {
    Rpn,
    Nrpn,
}

/// The parameter addressed at the Data Entry's own place in the written order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive] // #146
pub enum ParameterTarget {
    Selected { parameter: Parameter },
    Disabled,
    Undeterminable,
}

/// The bytes of the selected parameter that the Take establishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ParameterValue {
    pub msb: Option<u8>,
    pub lsb: Option<u8>,
}

/// The value of one parameter in force after an inspection's opening Tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ParameterAt {
    pub channel: u8,
    pub parameter: Parameter,
    pub tick: u32,
    #[serde(flatten)]
    pub reading: ParameterReading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive] // #146
pub enum ParameterReading {
    Unstated,
    Determinate { value: ParameterValue },
    Undeterminable { known: ParameterValue },
}

/// A span with a known change in at least one byte of a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive] // #146
pub struct ParameterDifference {
    pub channel: u8,
    pub parameter: Parameter,
    pub from: u32,
    pub until: Option<u32>,
    #[serde(serialize_with = "serialize_difference_side")]
    pub before: ParameterReading,
    #[serde(serialize_with = "serialize_difference_side")]
    pub after: ParameterReading,
}

fn serialize_difference_side<S: Serializer>(
    reading: &ParameterReading,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match reading {
        ParameterReading::Unstated => serializer.serialize_none(),
        ParameterReading::Determinate { value } => value.serialize(serializer),
        ParameterReading::Undeterminable { .. } => reading.serialize(serializer),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Byte {
    #[default]
    Unstated,
    Known(u8),
    Undeterminable,
    /// The parameter was selected again and a Data Entry wrote the other
    /// byte. What the receiver keeps in this one is its own (#161).
    NotRestated,
}

impl Byte {
    fn known(self) -> Option<u8> {
        match self {
            Self::Known(value) => Some(value),
            Self::Unstated | Self::Undeterminable | Self::NotRestated => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Value([Byte; 2]);

impl Value {
    fn definitely_differs(self, other: Self) -> bool {
        self.0.into_iter().zip(other.0).any(|(before, after)| {
            before != after && before != Byte::Undeterminable && after != Byte::Undeterminable
        })
    }

    fn known(self) -> ParameterValue {
        let [msb, lsb] = self.0.map(Byte::known);
        ParameterValue { msb, lsb }
    }

    fn reading(self) -> ParameterReading {
        if self.0.contains(&Byte::Undeterminable) || self.0.contains(&Byte::NotRestated) {
            ParameterReading::Undeterminable {
                known: self.known(),
            }
        } else if self == Self::default() {
            ParameterReading::Unstated
        } else {
            ParameterReading::Determinate {
                value: self.known(),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Select {
        kind: ParameterKind,
        part: usize,
        value: u8,
    },
    Entry {
        part: usize,
        value: u8,
    },
    Adjust {
        step: i16,
    },
    ResetSelection,
    SystemOn,
}

impl Operation {
    pub(crate) fn read(controller: u8, value: u8) -> Option<Self> {
        Some(match controller {
            98..=101 => Self::Select {
                kind: if controller < 100 {
                    ParameterKind::Nrpn
                } else {
                    ParameterKind::Rpn
                },
                part: usize::from(controller % 2 == 0),
                value,
            },
            6 | 38 => Self::Entry {
                part: usize::from(controller == 38),
                value,
            },
            96 => Self::Adjust { step: 1 },
            97 => Self::Adjust { step: -1 },
            RESET_ALL_CONTROLLERS => Self::ResetSelection,
            _ => return None,
        })
    }

    fn is_data(self) -> bool {
        matches!(self, Self::Entry { .. } | Self::Adjust { .. })
    }

    fn selector_byte(self, family: ParameterKind, index: usize) -> Option<u8> {
        match self {
            Self::Select { kind, part, value } if kind == family && part == index => Some(value),
            Self::ResetSelection | Self::SystemOn => Some(127),
            _ => None,
        }
    }
}

pub(crate) fn is_parameter_controller(controller: u8) -> bool {
    matches!(Operation::read(controller, 0), Some(operation) if operation != Operation::ResetSelection)
}

const TUNING_PROGRAM: Parameter = Parameter {
    kind: ParameterKind::Rpn,
    msb: 0,
    lsb: 3,
};
const TUNING_BANK: Parameter = Parameter {
    kind: ParameterKind::Rpn,
    msb: 0,
    lsb: 4,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Active {
    #[default]
    Unspecified,
    Unranked,
    Disabled,
    Family(ParameterKind),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    current: Active,
    numbers: [[Byte; 2]; 2],
}

impl Selection {
    /// Known starting selector bytes for Rank's witnesses.
    pub(crate) fn with_numbers([msb, lsb]: [u8; 2], kind: ParameterKind) -> Self {
        Self {
            current: Active::Family(kind),
            numbers: [[Byte::Known(msb), Byte::Known(lsb)]; 2],
        }
    }

    fn numbers(self, kind: ParameterKind) -> [Byte; 2] {
        self.numbers[kind as usize]
    }

    pub(crate) fn select(&mut self, kind: ParameterKind, part: usize, value: u8) {
        self.numbers[kind as usize][part] = Byte::Known(value);
        self.current = self.family(kind);
    }

    fn family(self, kind: ParameterKind) -> Active {
        if self.numbers(kind) == [Byte::Known(127); 2] {
            Active::Disabled
        } else {
            Active::Family(kind)
        }
    }

    pub(crate) fn reset(&mut self) {
        // RP-015 nulls both selectors and leaves parameter values in force.
        self.numbers = [[Byte::Known(127); 2]; 2];
        self.current = Active::Disabled;
    }

    pub(crate) fn target(self) -> ParameterTarget {
        match self.current {
            Active::Disabled => ParameterTarget::Disabled,
            Active::Family(kind) => match self.numbers(kind).map(Byte::known) {
                [Some(msb), Some(lsb)] => ParameterTarget::Selected {
                    parameter: Parameter { kind, msb, lsb },
                },
                _ => ParameterTarget::Undeterminable,
            },
            Active::Unspecified | Active::Unranked => ParameterTarget::Undeterminable,
        }
    }

    fn target_is_unranked(self) -> bool {
        match self.current {
            Active::Unranked => true,
            Active::Family(kind) => self.numbers(kind).contains(&Byte::Undeterminable),
            Active::Unspecified | Active::Disabled => false,
        }
    }

    fn could_select(self, parameter: Parameter) -> bool {
        (matches!(self.current, Active::Unspecified | Active::Unranked)
            || self.current == Active::Family(parameter.kind))
            && self
                .numbers(parameter.kind)
                .into_iter()
                .zip([parameter.msb, parameter.lsb])
                .all(|(byte, number)| byte.known().is_none_or(|known| known == number))
    }
}

impl Parameter {
    /// Channel Coarse Tuning (RPN 0,2) is signed about MSB 64.
    pub fn coarse_tuning_semitones(self, value: ParameterValue) -> Option<i16> {
        if self.kind == ParameterKind::Rpn && [self.msb, self.lsb] == [0, 2] {
            value.msb.map(|msb| i16::from(msb) - 64)
        } else {
            None
        }
    }

    pub(crate) fn msb_only(self) -> bool {
        self.kind == ParameterKind::Rpn && self.msb == 0 && matches!(self.lsb, 2..=4)
    }

    /// RP-018 with a completely known input, as in a Rank witness.
    pub(crate) fn step(self, bytes: [u8; 2], step: i16) -> Option<[u8; 2]> {
        let mut value = Value(bytes.map(Byte::Known));
        adjust(self, &mut value, step).then(|| value.0.map(|byte| byte.known().unwrap()))
    }
}

/// RP-018. The value byte of the relative message does not count. The
/// affected component and amount of an NRPN step depend on the receiver.
fn adjust(parameter: Parameter, value: &mut Value, step: i16) -> bool {
    if parameter.msb_only() {
        let result = value.0[0]
            .known()
            .and_then(|msb| u8::try_from(i16::from(msb) + step).ok())
            .filter(|&msb| msb < 128);
        value.0[0] = result.map_or(Byte::Undeterminable, Byte::Known);
        return result.is_some();
    }
    if parameter.kind == ParameterKind::Rpn && parameter.msb == 0 && parameter.lsb <= 1 {
        let base = if parameter.lsb == 0 { 100 } else { 128 };
        if let Some(lsb) = value.0[1].known().filter(|&lsb| u16::from(lsb) < base) {
            let lsb = i16::from(lsb) + step;
            if (0..base as i16).contains(&lsb) {
                value.0[1] = Byte::Known(lsb as u8);
                return true;
            }
            if let Some(msb) = value.0[0]
                .known()
                .and_then(|msb| u8::try_from(i16::from(msb) + lsb.div_euclid(base as i16)).ok())
                .filter(|&msb| msb < 128)
            {
                *value = Value([
                    Byte::Known(msb),
                    Byte::Known(lsb.rem_euclid(base as i16) as u8),
                ]);
                return true;
            }
        }
    }
    value.0 = [Byte::Undeterminable; 2];
    false
}

#[derive(Clone, Default)]
struct Channel {
    selection: Selection,
    values: BTreeMap<Parameter, Value>,
    /// A selection has been written since the last Data Entry to a selected
    /// parameter (#161).
    reselected: bool,
    /// The tuning bank changed since the last tuning Program Data Entry (#161).
    bank_changed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Disabled,
    Entry(Parameter),
    Adjusted(Parameter, ParameterValue),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Outcome {
    target: ParameterTarget,
    covered: bool,
    /// Not covered only until the entry's companion byte is stated (#161).
    partial: bool,
    unranked: bool,
    effect: Option<Effect>,
}

impl Outcome {
    fn unresolved(target: ParameterTarget, unranked: bool) -> Self {
        Self {
            target,
            covered: false,
            partial: false,
            unranked,
            effect: None,
        }
    }
}

impl Channel {
    /// Absolute entries with a common target and agreeing writes to each byte (#148).
    fn independent_entries(&self, events: &[Event]) -> bool {
        let ParameterTarget::Selected { parameter } = self.selection.target() else {
            return false;
        };
        let mut bytes = [None; 2];
        events.iter().all(|event| match event.operation {
            Operation::Entry { part: 1, .. } if parameter.msb_only() => true,
            Operation::Entry { part, value } => *bytes[part].get_or_insert(value) == value,
            _ => false,
        })
    }

    fn receive(&mut self, operation: Operation) -> Option<Outcome> {
        match operation {
            Operation::Select { kind, part, value } => {
                self.selection.select(kind, part, value);
                self.reselected = true;
                return None;
            }
            Operation::ResetSelection => {
                self.selection.reset();
                self.reselected = true;
                return None;
            }
            Operation::SystemOn => {
                self.selection.reset();
                self.end_written_values();
                self.reselected = true;
                self.bank_changed = false;
                return None;
            }
            _ => {}
        }
        let target = self.selection.target();
        let mut partial = false;
        let (covered, effect) = match target {
            ParameterTarget::Selected { parameter } => {
                let reselected = std::mem::take(&mut self.reselected);
                let current = self.values.entry(parameter).or_default();
                match operation {
                    Operation::Entry { part, value } => {
                        let mut covered = true;
                        if parameter.msb_only() {
                            if part == 0 {
                                if parameter == TUNING_BANK && current.0[0] != Byte::Known(value) {
                                    self.bank_changed = true;
                                }
                                current.0[0] = Byte::Known(value);
                                if parameter == TUNING_PROGRAM {
                                    covered = !std::mem::take(&mut self.bank_changed);
                                }
                            }
                        } else {
                            if reselected {
                                for byte in &mut current.0 {
                                    if matches!(*byte, Byte::Known(_)) {
                                        *byte = Byte::NotRestated;
                                    }
                                }
                            }
                            current.0[part] = Byte::Known(value);
                            partial = current.0.contains(&Byte::NotRestated);
                            covered = !partial;
                        }
                        (covered, Some(Effect::Entry(parameter)))
                    }
                    Operation::Adjust { step } => {
                        let covered = adjust(parameter, current, step);
                        let effect = match current.reading() {
                            ParameterReading::Determinate { value } if covered => {
                                Some(Effect::Adjusted(parameter, value))
                            }
                            _ => None,
                        };
                        (covered, effect)
                    }
                    _ => unreachable!("only data reaches the selected parameter"),
                }
            }
            ParameterTarget::Disabled => (true, Some(Effect::Disabled)),
            ParameterTarget::Undeterminable => {
                for (&parameter, value) in &mut self.values {
                    if self.selection.could_select(parameter) {
                        match operation {
                            Operation::Entry { part, .. } if part == 0 || !parameter.msb_only() => {
                                value.0[part] = Byte::Undeterminable;
                            }
                            Operation::Adjust { .. } => value.0 = [Byte::Undeterminable; 2],
                            _ => {}
                        }
                    }
                }
                (false, None)
            }
        };
        Some(Outcome {
            target,
            covered,
            partial,
            unranked: self.selection.target_is_unranked(),
            effect,
        })
    }

    fn end_written_values(&mut self) {
        for value in self.values.values_mut() {
            *value = Value::default();
        }
    }

    /// With no data reader at this Tick, each byte stands on the last writer
    /// of each track (#42). Agreed bytes and the agreed active family survive.
    fn read_selectors(&mut self, events: &[Event]) {
        let tracks: Vec<_> = events.chunk_by(|a, b| a.source.0 == b.source.0).collect();
        for family in [ParameterKind::Rpn, ParameterKind::Nrpn] {
            for (index, number) in self.selection.numbers[family as usize]
                .iter_mut()
                .enumerate()
            {
                let mut last_writes = tracks.iter().filter_map(|track| {
                    track
                        .iter()
                        .rev()
                        .find_map(|event| event.operation.selector_byte(family, index))
                });
                if let Some(first) = last_writes.next() {
                    *number = if last_writes.all(|value| value == first) {
                        Byte::Known(first)
                    } else {
                        Byte::Undeterminable
                    };
                }
            }
        }
        let mut active = tracks
            .iter()
            .map(|track| match track.last().unwrap().operation {
                Operation::Select { kind, .. } => self.selection.family(kind),
                Operation::ResetSelection | Operation::SystemOn => Active::Disabled,
                _ => unreachable!("no parameter data shares this Tick"),
            });
        let first = active.next().unwrap();
        self.selection.current = if active.all(|family| family == first) {
            first
        } else {
            Active::Unranked
        };
        if events
            .iter()
            .any(|event| event.operation == Operation::SystemOn)
        {
            self.end_written_values();
        }
    }

    fn meet(&mut self, other: &Self, conflicts: &mut BTreeSet<Parameter>) {
        self.reselected |= other.reselected;
        self.bank_changed |= other.bank_changed;
        if self.selection.current != other.selection.current {
            self.selection.current = Active::Unranked;
        }
        for (ours, theirs) in self
            .selection
            .numbers
            .iter_mut()
            .zip(other.selection.numbers)
        {
            for (our, their) in ours.iter_mut().zip(theirs) {
                if *our != their {
                    *our = Byte::Undeterminable;
                }
            }
        }
        let keys: BTreeSet<_> = self
            .values
            .keys()
            .chain(other.values.keys())
            .copied()
            .collect();
        for parameter in keys {
            let value = self.values.entry(parameter).or_default();
            let other = other.values.get(&parameter).copied().unwrap_or_default();
            for (ours, theirs) in value.0.iter_mut().zip(other.0) {
                if *ours != theirs {
                    *ours = Byte::Undeterminable;
                    conflicts.insert(parameter);
                }
            }
        }
    }
}

type Address = (u8, Parameter);
type Source = (usize, usize);

#[derive(Clone, Copy)]
struct Event {
    source: Source,
    operation: Operation,
}

#[derive(Default)]
struct Orders {
    end: Option<Channel>,
    outcomes: BTreeMap<Source, Outcome>,
    conflicts: BTreeSet<Parameter>,
}

impl Orders {
    /// Follow the possible track interleavings at this Tick, preserving each
    /// track's own sequence. Keep only facts common to every order (#42).
    fn read(initial: &Channel, events: &[Event]) -> Option<Self> {
        // A dense simultaneous group can have factorially many orders. A
        // reading stopped there still discloses its unranked messages.
        const MAX_EVENTS: usize = 64;
        const MAX_STEPS: usize = 4_096;
        if events.len() > MAX_EVENTS {
            return None;
        }
        let mut orders = Self::default();
        let mut tracks = events
            .chunk_by(|a, b| a.source.0 == b.source.0)
            .collect::<Vec<_>>();
        let mut remaining = MAX_STEPS;
        orders.visit(initial, &mut tracks, &mut remaining)?;
        Some(orders)
    }

    fn visit(
        &mut self,
        state: &Channel,
        tracks: &mut [&[Event]],
        remaining: &mut usize,
    ) -> Option<()> {
        *remaining = remaining.checked_sub(1)?;
        if tracks.iter().all(|track| track.is_empty()) {
            if let Some(end) = &mut self.end {
                end.meet(state, &mut self.conflicts);
            } else {
                self.end = Some(state.clone());
            }
            return Some(());
        }

        for track in 0..tracks.len() {
            let Some((&event, tail)) = tracks[track].split_first() else {
                continue;
            };
            let mut next = state.clone();
            if let Some(outcome) = next.receive(event.operation) {
                let prior = self.outcomes.entry(event.source).or_insert(outcome);
                if prior.target != outcome.target {
                    prior.target = ParameterTarget::Undeterminable;
                    prior.covered = false;
                    prior.unranked = true;
                }
                prior.covered &= outcome.covered;
                prior.partial |= outcome.partial;
                prior.unranked |= outcome.unranked;
                if prior.effect != outcome.effect {
                    prior.effect = None;
                }
            }
            let previous = std::mem::replace(&mut tracks[track], tail);
            self.visit(&next, tracks, remaining)?;
            tracks[track] = previous;
        }
        Some(())
    }
}

#[derive(Default)]
pub(crate) struct Analysis {
    values: BTreeMap<Address, Vec<(u32, Value)>>,
    outcomes: BTreeMap<Source, Outcome>,
    covered: BTreeSet<Source>,
    /// Entries uncovered until the companion byte of their parameter is stated.
    awaiting: BTreeMap<Address, Vec<Source>>,
    unranked: BTreeSet<Source>,
    unresolved_channels: BTreeSet<u8>,
}

impl Analysis {
    pub(crate) fn read(smf: &Smf<'_>, through: Option<u32>) -> Self {
        let analysis = Self::scan(smf, through, &[]);
        if analysis.unresolved_channels.is_empty() {
            return analysis;
        }
        let addresses = analysis.values.keys().copied().collect::<Vec<_>>();
        analysis.watch_addresses(smf, through, addresses)
    }

    pub(crate) fn read_pair(takes: [&Smf<'_>; 2]) -> [Self; 2] {
        let [before, after] = takes.map(|smf| Self::scan(smf, None, &[]));
        if before.unresolved_channels.is_empty() && after.unresolved_channels.is_empty() {
            return [before, after];
        }
        let addresses: BTreeSet<_> = before
            .values
            .keys()
            .chain(after.values.keys())
            .copied()
            .collect();
        let [mine, theirs] = takes;
        [
            before.watch_addresses(mine, None, addresses.iter().copied()),
            after.watch_addresses(theirs, None, addresses),
        ]
    }

    /// Unresolved data can reach an address before either Take states it (#148).
    fn watch_addresses(
        self,
        smf: &Smf<'_>,
        through: Option<u32>,
        addresses: impl IntoIterator<Item = Address>,
    ) -> Self {
        let watched: Vec<_> = addresses
            .into_iter()
            .filter(|(channel, _)| self.unresolved_channels.contains(channel))
            .collect();
        if watched.is_empty() {
            self
        } else {
            Self::scan(smf, through, &watched)
        }
    }

    fn scan(smf: &Smf<'_>, through: Option<u32>, watched: &[Address]) -> Self {
        let mut analysis = Self::default();
        let mut moments = BTreeMap::<(u32, u8), Vec<Event>>::new();
        for (track, events) in smf.tracks.iter().enumerate() {
            let events = events
                .iter()
                .scan(0, |tick, event| {
                    *tick += event.delta.as_int();
                    Some((*tick, event.kind))
                })
                .take_while(|&(tick, _)| through.is_none_or(|end| tick <= end));
            let mut broadcasts =
                crate::uncompared::broadcast_gm_system_on(events.clone()).peekable();
            for (index, (tick, event)) in events.enumerate() {
                let source = (track, index);
                if broadcasts.next_if_eq(&index).is_some()
                    && smf.header.format != Format::Sequential
                {
                    for channel in 0..16 {
                        moments.entry((tick, channel)).or_default().push(Event {
                            source,
                            operation: Operation::SystemOn,
                        });
                    }
                }
                let TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::Controller { controller, value },
                } = event
                else {
                    continue;
                };
                let Some(operation) = Operation::read(controller.as_int(), value.as_int()) else {
                    continue;
                };
                if smf.header.format == Format::Sequential {
                    if operation.is_data() {
                        analysis.record_outcome(
                            channel.as_int(),
                            source,
                            Outcome::unresolved(ParameterTarget::Undeterminable, false),
                        );
                    }
                } else {
                    moments
                        .entry((tick, channel.as_int()))
                        .or_default()
                        .push(Event { source, operation });
                }
            }
        }

        let mut channels: [Channel; 16] = std::array::from_fn(|_| Channel::default());
        for &(channel, parameter) in watched {
            channels[usize::from(channel)]
                .values
                .entry(parameter)
                .or_default();
        }
        for ((tick, channel), events) in moments {
            let state = &mut channels[usize::from(channel)];
            analysis.receive_tick(channel, state, &events);
            for (&parameter, &value) in &state.values {
                let address = (channel, parameter);
                if value == Value::default() && !analysis.values.contains_key(&address) {
                    continue;
                }
                let timeline = analysis.values.entry(address).or_default();
                if timeline
                    .last()
                    .is_none_or(|&(_, previous)| previous != value)
                {
                    timeline.push((tick, value));
                }
            }
        }
        analysis
    }

    fn receive_tick(&mut self, channel: u8, state: &mut Channel, events: &[Event]) {
        let one_track = events
            .first()
            .zip(events.last())
            .is_some_and(|(a, b)| a.source.0 == b.source.0);
        if !one_track && events.iter().all(|event| !event.operation.is_data()) {
            state.read_selectors(events);
        } else if one_track
            || events
                .iter()
                .all(|event| event.operation == events[0].operation)
            || state.independent_entries(events)
        {
            for &Event { source, operation } in events {
                if let Some(outcome) = state.receive(operation) {
                    self.record_outcome(channel, source, outcome);
                }
            }
        } else if let Some(orders) = Orders::read(state, events) {
            *state = orders.end.expect("there is a written order on each track");
            for (source, mut outcome) in orders.outcomes {
                if let ParameterTarget::Selected { parameter } = outcome.target {
                    outcome.unranked |= orders.conflicts.contains(&parameter);
                }
                self.record_outcome(channel, source, outcome);
            }
        } else {
            self.unresolved_tick(channel, state, events);
            return;
        }
        for event in events {
            if let Operation::Select { kind, .. } = event.operation {
                if state
                    .selection
                    .numbers(kind)
                    .map(Byte::known)
                    .iter()
                    .all(Option::is_some)
                {
                    self.covered.insert(event.source);
                }
            }
        }
    }

    fn record_outcome(&mut self, channel: u8, source: Source, outcome: Outcome) {
        self.outcomes.insert(source, outcome);
        if outcome.target == ParameterTarget::Undeterminable {
            self.unresolved_channels.insert(channel);
        }
        if outcome.unranked {
            self.unranked.insert(source);
        } else if outcome.covered {
            self.covered.insert(source);
        }
        if let ParameterTarget::Selected { parameter } = outcome.target {
            let address = (channel, parameter);
            if outcome.partial {
                self.awaiting.entry(address).or_default().push(source);
            } else if outcome.covered {
                for source in self.awaiting.remove(&address).into_iter().flatten() {
                    if !self.unranked.contains(&source) {
                        self.covered.insert(source);
                    }
                }
            }
        }
    }

    fn unresolved_tick(&mut self, channel: u8, state: &mut Channel, events: &[Event]) {
        self.unresolved_channels.insert(channel);
        if events.iter().any(|event| !event.operation.is_data()) {
            state.selection = Selection {
                current: Active::Unranked,
                numbers: [[Byte::Undeterminable; 2]; 2],
            };
        }
        let system_on = events
            .iter()
            .any(|event| event.operation == Operation::SystemOn);
        if events.iter().any(|event| event.operation.is_data()) {
            for (&parameter, value) in &mut state.values {
                if state.selection.could_select(parameter) {
                    value.0 = [Byte::Undeterminable; 2];
                }
            }
        } else if system_on {
            state.end_written_values();
        }
        for event in events.iter().filter(|event| event.operation.is_data()) {
            self.record_outcome(
                channel,
                event.source,
                Outcome::unresolved(state.selection.target(), true),
            );
        }
    }

    pub(crate) fn target(&self, track: usize, event: usize) -> Option<ParameterTarget> {
        self.outcomes
            .get(&(track, event))
            .map(|outcome| outcome.target)
    }

    pub(crate) fn effect(&self, track: usize, event: usize) -> Option<Effect> {
        self.outcomes
            .get(&(track, event))
            .filter(|_| self.covered(track, event))?
            .effect
    }

    pub(crate) fn covered(&self, track: usize, event: usize) -> bool {
        self.covered.contains(&(track, event))
    }

    pub(crate) fn unranked(&self) -> &BTreeSet<Source> {
        &self.unranked
    }

    pub(crate) fn opening(&self, tick: u32, until: Option<u32>) -> Vec<ParameterAt> {
        self.values
            .iter()
            .filter(|(_, moments)| until.is_none_or(|end| moments[0].0 < end))
            .map(|(&(channel, parameter), moments)| ParameterAt {
                channel,
                parameter,
                tick,
                reading: at(moments, tick).reading(),
            })
            .collect()
    }
}

fn at(timeline: &[(u32, Value)], tick: u32) -> Value {
    let end = timeline.partition_point(|&(at, _)| at <= tick);
    end.checked_sub(1)
        .map_or_else(Value::default, |i| timeline[i].1)
}

pub(crate) fn differences(before: &Analysis, after: &Analysis) -> Vec<ParameterDifference> {
    let mut differences = Vec::<ParameterDifference>::new();
    let addresses: BTreeSet<_> = before.values.keys().chain(after.values.keys()).collect();
    for &(channel, parameter) in addresses {
        let address = (channel, parameter);
        let [mine, theirs] =
            [before, after].map(|side| side.values.get(&address).map_or(&[][..], Vec::as_slice));
        let ticks: BTreeSet<_> = mine.iter().chain(theirs).map(|&(tick, _)| tick).collect();
        let mut ticks = ticks.into_iter().peekable();
        while let Some(from) = ticks.next() {
            let until = ticks.peek().copied();
            let (before, after) = (at(mine, from), at(theirs, from));
            if !before.definitely_differs(after) {
                continue;
            }
            let [before, after] = [before, after].map(Value::reading);
            if let Some(last) = differences.last_mut().filter(|last| {
                last.parameter == parameter
                    && last.channel == channel
                    && last.until == Some(from)
                    && last.before == before
                    && last.after == after
            }) {
                last.until = until;
            } else {
                differences.push(ParameterDifference {
                    channel,
                    parameter,
                    from,
                    until,
                    before,
                    after,
                });
            }
        }
    }
    differences
}
