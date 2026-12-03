use super::NoteSelection;
use crate::bars::TickSpan;
use crate::note::Note;
use crate::rank::{pedal_action, PedalAction};
use midly::{MidiMessage, TrackEvent, TrackEventKind};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Action {
    Strike,
    Release,
    Pedal(PedalAction),
}

#[derive(Clone, Copy)]
struct Event {
    tick: u32,
    track: usize,
    index: usize,
    action: Action,
    key: Option<u8>,
}

impl Event {
    fn place(&self) -> (u32, usize, usize) {
        (self.tick, self.track, self.index)
    }
}

pub(super) fn sounding_end(
    tracks: &[Vec<TrackEvent<'_>>],
    notes: &[&Note],
    selection: &[NoteSelection],
    span: TickSpan,
    take_end: u32,
) -> (Option<u32>, bool) {
    let mut used = [false; 16];
    for note in notes {
        used[usize::from(note.channel)] = true;
    }
    let mut engaged = [false; 16];
    let mut timeline: [Vec<Event>; 16] = std::array::from_fn(|_| Vec::new());
    for (track, events) in tracks.iter().enumerate() {
        let mut tick = 0;
        for (index, event) in events.iter().enumerate() {
            tick += event.delta.as_int();
            let TrackEventKind::Midi { channel, message } = event.kind else {
                continue;
            };
            let channel = usize::from(channel.as_int());
            if !used[channel] {
                continue;
            }
            let (action, key) = match message {
                MidiMessage::Controller { controller, value } => {
                    let Some(action) = pedal_action(controller.as_int(), value.as_int()) else {
                        continue;
                    };
                    (Action::Pedal(action), None)
                }
                MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. }
                    if !crate::rank::is_strike(&message)
                        && selection[track].keeps_unpaired_release(index, tick, span) =>
                {
                    (Action::Release, Some(key.as_int()))
                }
                _ => continue,
            };
            engaged[channel] |= matches!(
                action,
                Action::Pedal(PedalAction::Damper(true) | PedalAction::Sostenuto(true))
            );
            timeline[channel].push(Event {
                tick,
                track,
                index,
                action,
                key,
            });
        }
    }

    for (events, engaged) in timeline.iter_mut().zip(engaged) {
        if engaged {
            events.sort_unstable_by_key(Event::place);
        }
    }
    let mut closing = None;
    for note in notes {
        let release = note.start + note.duration;
        let channel = usize::from(note.channel);
        let end = if engaged[channel] {
            let Some(end) = note_end(note, release, &timeline[channel]) else {
                return (Some(take_end), true);
            };
            end.max(release)
        } else {
            release
        };
        closing = closing.max(Some(end));
    }
    (closing, false)
}

fn note_end(note: &Note, release: u32, timeline: &[Event]) -> Option<u32> {
    let mut channel = timeline
        .iter()
        .copied()
        .filter(|event| event.key.is_none_or(|key| key == note.pitch))
        .peekable();
    let mut own = [
        Event {
            tick: note.start,
            track: note.track,
            index: note.on_event,
            action: Action::Strike,
            key: None,
        },
        Event {
            tick: release,
            track: note.track,
            index: note.off_event,
            action: Action::Release,
            key: None,
        },
    ]
    .into_iter()
    .peekable();
    let mut events = std::iter::from_fn(|| {
        if own.peek().is_some_and(|note_event| {
            channel
                .peek()
                .is_none_or(|event| note_event.place() < event.place())
        }) {
            own.next()
        } else {
            channel.next()
        }
    })
    .peekable();

    let mut states = HashSet::from([State::default()]);
    let mut batch = Vec::new();
    while let Some(event) = events.next() {
        let tick = event.tick;
        batch.push(event);
        while let Some(other) = events.next_if(|event| event.tick == tick) {
            batch.push(other);
        }
        states = at_tick(states, &batch);
        states.retain(|state| state.voice != Voice::Stopped);
        if states.is_empty() {
            return Some(tick);
        }
        batch.clear();
    }
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Voice {
    #[default]
    NotStruck,
    Held {
        sostenuto: bool,
    },
    Released {
        damper: bool,
        sostenuto: bool,
    },
    Stopped,
}

impl Voice {
    fn release(damper: bool, sostenuto: bool) -> Self {
        if damper || sostenuto {
            Voice::Released { damper, sostenuto }
        } else {
            Voice::Stopped
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct State {
    damper: bool,
    sostenuto: bool,
    voice: Voice,
}

impl State {
    fn receive(mut self, action: Action) -> Self {
        match action {
            Action::Strike if self.voice == Voice::NotStruck => {
                self.voice = Voice::Held { sostenuto: false };
            }
            Action::Strike => {}
            Action::Release | Action::Pedal(PedalAction::ReleaseKeys) => {
                if let Voice::Held { sostenuto } = self.voice {
                    self.voice = Voice::release(self.damper, sostenuto);
                }
            }
            Action::Pedal(PedalAction::Damper(down)) => {
                self.damper = down;
                if let Voice::Released { sostenuto, .. } = self.voice {
                    if !down {
                        self.voice = Voice::release(false, sostenuto);
                    }
                }
            }
            Action::Pedal(PedalAction::Sostenuto(down)) => {
                self.voice = match self.voice {
                    Voice::Held { .. } if !self.sostenuto || !down => {
                        Voice::Held { sostenuto: down }
                    }
                    Voice::Released { damper, .. } if !down => Voice::release(damper, false),
                    voice => voice,
                };
                self.sostenuto = down;
            }
            Action::Pedal(PedalAction::Reset) => {
                self = self.receive(Action::Pedal(PedalAction::Damper(false)));
                self = self.receive(Action::Pedal(PedalAction::Sostenuto(false)));
            }
            Action::Pedal(PedalAction::Cut) => {
                if self.voice != Voice::NotStruck {
                    self.voice = Voice::Stopped;
                }
            }
        }
        self
    }
}

fn at_tick(states: HashSet<State>, events: &[Event]) -> HashSet<State> {
    let written = |state| {
        events
            .iter()
            .fold(state, |state: State, event| state.receive(event.action))
    };
    if events[0].track == events[events.len() - 1].track {
        return states.into_iter().map(written).collect();
    }

    let distinct: HashSet<_> = events.iter().map(|event| event.action).collect();
    if distinct.len() == 1 {
        return states.into_iter().map(written).collect();
    }

    // The closure only proves when cross-track pairs commute. It cannot
    // supply outcomes because it can also reorder events within a track.
    let mut unranked = Vec::new();
    let mut next = HashSet::new();
    for state in states {
        if has_unranked_pair(events, &reachable_states(state, &distinct)) {
            unranked.push(state);
        } else {
            next.insert(written(state));
        }
    }
    if !unranked.is_empty() {
        interleave_tracks(unranked, events, &mut next);
    }
    next
}

fn interleave_tracks(initial: Vec<State>, events: &[Event], outcomes: &mut HashSet<State>) {
    // Intern equal suffixes so tracks with the same remaining actions are
    // interchangeable. Suffix zero is empty and is omitted from the frontier.
    let mut suffixes = Vec::new();
    let mut ids = HashMap::new();
    let mut tracks = Vec::new();
    for track in events.chunk_by(|a, b| a.track == b.track) {
        let mut rest = 0;
        for event in track.iter().rev() {
            let suffix = (event.action, rest);
            rest = *ids.entry(suffix).or_insert_with(|| {
                suffixes.push(suffix);
                suffixes.len()
            });
        }
        tracks.push(rest);
    }
    tracks.sort_unstable();

    // Advance only the next event of a track (#124, ADR-0008). Merge paths
    // that reach the same voice/pedal state with the same remaining events.
    let mut frontier: HashSet<_> = initial
        .into_iter()
        .map(|state| (state, tracks.clone()))
        .collect();
    while !frontier.is_empty() {
        let mut next = HashSet::new();
        for (state, tracks) in frontier {
            for (index, &id) in tracks.iter().enumerate() {
                if index > 0 && tracks[index - 1] == id {
                    continue;
                }
                let (action, rest) = suffixes[id - 1];
                let state = state.receive(action);
                if state.voice == Voice::Stopped {
                    continue;
                }

                let mut remaining = tracks.clone();
                remaining.remove(index);
                if rest != 0 {
                    let index = remaining.partition_point(|&id| id < rest);
                    remaining.insert(index, rest);
                }
                if remaining.is_empty() {
                    outcomes.insert(state);
                } else {
                    next.insert((state, remaining));
                }
            }
        }
        frontier = next;
    }
}

fn reachable_states(initial: State, actions: &HashSet<Action>) -> HashSet<State> {
    let mut found = HashSet::from([initial]);
    let mut pending = vec![initial];
    while let Some(state) = pending.pop() {
        for &action in actions {
            let next = state.receive(action);
            if found.insert(next) {
                pending.push(next);
            }
        }
    }
    found
}

fn has_unranked_pair(events: &[Event], states: &HashSet<State>) -> bool {
    // Keep one representative track per action, and whether others also write it.
    let mut locations: Vec<(Action, usize, bool)> = Vec::new();
    for event in events {
        if let Some((_, track, several)) = locations
            .iter_mut()
            .find(|(action, _, _)| *action == event.action)
        {
            *several |= event.track != *track;
        } else {
            locations.push((event.action, event.track, false));
        }
    }
    locations
        .iter()
        .enumerate()
        .any(|(index, &(first, track, several))| {
            locations[index + 1..].iter().any(|&(second, other, many)| {
                (track != other || several || many)
                    && states.iter().any(|state| {
                        state.receive(first).receive(second) != state.receive(second).receive(first)
                    })
            })
        })
}
