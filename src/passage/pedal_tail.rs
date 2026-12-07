use super::{NoteSelection, PreparedPassage};
use crate::bars::HeldVoices;
use crate::error::Result;
use crate::note::{Note, NoteId};
use crate::rank::{pedal_action, PedalAction};
use midly::{Format, MidiMessage, Smf, TrackEvent, TrackEventKind};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Action {
    Strike,
    Release,
    Pedal(PedalAction),
    SystemReset,
}

#[derive(Clone, Copy)]
struct Event {
    tick: u32,
    track: usize,
    index: usize,
    action: Action,
    key: Option<u8>,
    controller_value: Option<u8>,
}

impl Event {
    fn place(&self) -> (u32, usize, usize) {
        (self.tick, self.track, self.index)
    }
}

/// A release of an omitted note can travel when a kept key may still be held
/// at its Rank (#136). At one Tick, only events on its track have a written order.
pub(super) fn releases_to_carry(
    tracks: &[Vec<TrackEvent<'_>>],
    notes: &[&Note],
    selection: &[NoteSelection],
    earlier_releases: &HashSet<(usize, usize)>,
) -> HashSet<(usize, usize)> {
    let mut carried = HashSet::new();
    if notes.is_empty() || earlier_releases.is_empty() {
        return carried;
    }
    // Any candidate later than the last kept written release finds its key up.
    let through = notes.iter().map(|note| note.start + note.duration).max();
    let timelines = voice_timelines(
        tracks,
        notes.iter().map(|note| note.channel),
        through,
        |track, index, _| {
            selection[track].is_unpaired_release(index)
                || earlier_releases.contains(&(track, index))
        },
    );
    for note in notes {
        let timeline = &timelines[usize::from(note.channel)];
        let start = timeline
            .events
            .partition_point(|event| event.tick < note.start);
        let mut first_cut = None;
        let mut cutting_tracks = HashSet::new();
        for cut in voice_events(note, timeline.events[start..].iter().copied()).filter(|event| {
            matches!(
                event.action,
                Action::Release
                    | Action::Pedal(PedalAction::Cut | PedalAction::ReleaseKeys)
                    | Action::SystemReset
            )
        }) {
            if first_cut.is_some_and(|tick| cut.tick > tick) {
                break;
            }
            let same_track = cut.track == note.track;
            if same_track && cut.index < note.on_event {
                continue;
            }
            let address = (cut.track, cut.index);
            if earlier_releases.contains(&address) && !cutting_tracks.contains(&cut.track) {
                carried.insert(address);
            }
            if cut.tick > note.start || same_track {
                first_cut = Some(cut.tick);
                cutting_tracks.insert(cut.track);
            }
        }
    }
    carried
}

pub(super) fn sounding_end<'note>(
    tracks: &[Vec<TrackEvent<'_>>],
    notes: &[&'note Note],
    selection: &[NoteSelection],
    start: u32,
    take_end: u32,
) -> (Option<u32>, Option<&'note Note>) {
    let voices = kept_voices(tracks, notes, selection, start);
    let mut closing = None;
    for &note in notes {
        let Some(end) = voices.end(note) else {
            return (Some(take_end), Some(note));
        };
        closing = closing.max(Some(end));
    }
    (closing, None)
}

/// The voices of the kept notes, read through the Take's whole length.
pub(super) struct KeptVoices([ChannelTimeline; 16]);

pub(super) fn kept_voices(
    tracks: &[Vec<TrackEvent<'_>>],
    notes: &[&Note],
    selection: &[NoteSelection],
    start: u32,
) -> KeptVoices {
    KeptVoices(voice_timelines(
        tracks,
        notes.iter().map(|note| note.channel),
        None,
        // An independent release can determine the end of the tail that carries it (#136).
        |track, index, tick| tick >= start && selection[track].is_unpaired_release(index),
    ))
}

impl KeptVoices {
    /// Where the voice stops, `None` where nothing in the Take stops it.
    fn end(&self, note: &Note) -> Option<u32> {
        let channel = &self.0[usize::from(note.channel)];
        if channel.engaged {
            replay_voice(note, channel.events.iter().copied(), None)
                .stopped_at
                .map(|end| end.max(note.start + note.duration))
        } else {
            Some(note.start + note.duration)
        }
    }

    /// Whether a pedal reaches this channel, so that a voice outlasts its release.
    pub(super) fn engaged(&self, channel: u8) -> bool {
        self.0[usize::from(channel)].engaged
    }

    /// Whether the voice can still sound at a strike's place (#162).
    pub(super) fn sounds_at(&self, note: &Note, strike: Place) -> bool {
        could_sound_at(note, &self.0[usize::from(note.channel)].events, strike)
    }
}

/// Where an event sits: its Tick, its track, and its index within the track.
pub(super) type Place = (u32, usize, usize);

/// Whether a voice can still sound at a place, reading only what must come
/// before it: earlier Ticks, and earlier events on the place's own track
/// (ADR-0008). Another track's events at that Tick are unranked against it.
fn could_sound_at(note: &Note, events: &[Event], (tick, track, index): Place) -> bool {
    let before = |event_tick: u32, event_track: usize, event_index: usize| {
        event_tick < tick || (event_tick == tick && event_track == track && event_index < index)
    };
    before(note.start, note.track, note.on_event)
        && replay_events(
            voice_events(note, events.iter().copied())
                .filter(|event| before(event.tick, event.track, event.index)),
            None,
        )
        .stopped_at
        .is_none()
}

/// Read earlier strikes at the passage boundary with the same voice model (#137).
///
/// A voice struck on a key another voice holds is listed, not counted (#162).
pub(crate) fn sounding_at(tracks: &[Vec<TrackEvent<'_>>], notes: &[Note], tick: u32) -> HeldVoices {
    let earlier = notes.iter().filter(|note| note.start < tick);
    let releases = paired_releases(notes);
    let timelines = voice_timelines(
        tracks,
        earlier.clone().map(|note| note.channel),
        Some(tick),
        |track, index, _| !releases.contains(&(track, index)),
    );
    let mut keys: BTreeMap<(u8, u8), Vec<&Note>> = BTreeMap::new();
    for note in notes.iter().filter(|note| note.start <= tick) {
        keys.entry((note.channel, note.pitch))
            .or_default()
            .push(note);
    }
    let mut held = HeldVoices::default();
    for note in earlier {
        let events = &timelines[usize::from(note.channel)].events;
        let voice = replay_voice(note, events.iter().copied(), Some(tick));
        if voice.stopped_at.is_some() {
            continue;
        }
        let restruck = keys[&(note.channel, note.pitch)]
            .iter()
            .any(|&other| other.id != note.id && restruck(note, other, events));
        if voice.could_have_stopped || restruck {
            held.indeterminate.push(note.id.clone());
        } else {
            held.sounding += 1;
        }
    }
    held
}

/// Whether one of two notes on a key was struck where the other can still
/// sound. `open` has not stopped by the opening, so it sounds at any strike
/// after its own; whether `other` does is read at `open`'s strike.
fn restruck(open: &Note, other: &Note, events: &[Event]) -> bool {
    let after_open = if open.track == other.track {
        open.on_event < other.on_event
    } else {
        open.start <= other.start
    };
    after_open || could_sound_at(other, events, (open.start, open.track, open.on_event))
}

/// The pedal whose same-Tick lift ended a note (#134, #163).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LiftedPedal {
    Damper,
    Sostenuto,
}

/// Notes whose sustain is ended by a damper or sostenuto lift followed by a
/// re-press on the same track and Tick (#134, #163). The Controller timeline
/// reads the re-press.
pub(crate) fn damper_lifts(
    smf: &Smf<'_>,
    notes: &[Note],
) -> BTreeMap<(LiftedPedal, usize, u32, u8), Vec<NoteId>> {
    let releases = paired_releases(notes);
    let timelines = voice_timelines(
        &smf.tracks,
        notes.iter().map(|note| note.channel),
        None,
        |track, index, _| !releases.contains(&(track, index)),
    );
    let sites = timelines.each_ref().map(|timeline| {
        let mut by_tick = BTreeMap::<_, Vec<_>>::new();
        for events in timeline
            .events
            .chunk_by(|a, b| a.tick == b.tick && a.track == b.track)
        {
            for pedal in [PedalAction::Damper, PedalAction::Sostenuto] {
                let mut written = events.iter().rev().filter_map(|event| match event.action {
                    Action::Pedal(action) if action == pedal(true) => Some(true),
                    Action::Pedal(action) if action == pedal(false) => Some(false),
                    _ => None,
                });
                if written.next() == Some(true) && written.any(|down| !down) {
                    by_tick
                        .entry(events[0].tick)
                        .or_default()
                        .push((events[0].track, Action::Pedal(pedal(false))));
                }
            }
        }
        by_tick
    });
    let independent = smf.header.format == Format::Sequential;
    let mut lifts = BTreeMap::<_, Vec<_>>::new();
    for note in notes {
        let channel = usize::from(note.channel);
        let Some((&last_tick, _)) = sites[channel].last_key_value() else {
            continue;
        };
        if note.start >= last_tick {
            continue;
        }
        let timeline = || {
            timelines[channel]
                .events
                .iter()
                .copied()
                .filter(|event| !independent || event.track == note.track)
        };
        let Some(tick) = replay_voice(note, timeline(), Some(last_tick)).stopped_at else {
            continue;
        };
        for &(track, lift) in sites[channel].get(&tick).into_iter().flatten() {
            let pedal = match lift {
                Action::Pedal(PedalAction::Sostenuto(_)) => LiftedPedal::Sostenuto,
                _ => LiftedPedal::Damper,
            };
            if independent && track != note.track {
                continue;
            }
            // Taking away this lift must leave the voice sounding. The same
            // model accounts for held keys, either pedal and cross-track cuts.
            let kept = timeline()
                .filter(|event| (event.track, event.tick, event.action) != (track, tick, lift));
            if !replay_voice(note, kept, Some(tick)).could_have_stopped {
                lifts
                    .entry((pedal, track, tick, note.channel))
                    .or_default()
                    .push(note.id.clone());
            }
        }
    }
    lifts
}

/// A carried CC66 event and the pitches it meets in the passage (#145).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SostenutoSite {
    pub kind: SostenutoSiteKind,
    /// The track and Tick in the passage, before its tracks are combined for the Rig.
    pub track: usize,
    pub tick: u32,
    pub channel: u8,
    pub pitches: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SostenutoSiteKind {
    SostenutoLiftUnderDamper,
    SostenutoRestatementWhileKeyHeld,
}

pub(crate) fn sostenuto_sites(passage: &PreparedPassage) -> Result<Vec<SostenutoSite>> {
    let smf = passage.take.smf()?;
    if !smf.tracks.iter().flatten().any(|event| {
        matches!(event.kind, TrackEventKind::Midi {
            message: MidiMessage::Controller { controller, value }, ..
        } if matches!(pedal_action(controller.as_int(), value.as_int()), Some(PedalAction::Sostenuto(_))))
    }) {
        return Ok(Vec::new());
    }
    let notes = passage.take.notes()?;
    let releases = paired_releases(&notes);
    let timelines = voice_timelines(
        &smf.tracks,
        notes.iter().map(|note| note.channel),
        None,
        |track, index, _| !releases.contains(&(track, index)),
    );
    let mut sites = BTreeMap::<_, BTreeSet<_>>::new();
    for note in &notes {
        let timeline = &timelines[usize::from(note.channel)];
        if !timeline.engaged {
            continue;
        }
        let mut state = State::default();
        let mut sostenuto_value = None;
        // Follow the same tie order as the Rig handoff (#145).
        for event in voice_events(note, timeline.events.iter().copied()) {
            let kind = match event.action {
                Action::Pedal(PedalAction::Sostenuto(down)) => {
                    let same_value = event.controller_value == sostenuto_value;
                    sostenuto_value = event.controller_value;
                    match state.voice {
                        Voice::Held { .. } if down && same_value => {
                            Some(SostenutoSiteKind::SostenutoRestatementWhileKeyHeld)
                        }
                        Voice::Released {
                            damper: true,
                            sostenuto: true,
                        } if !down && event.tick >= passage.selection_end => {
                            Some(SostenutoSiteKind::SostenutoLiftUnderDamper)
                        }
                        _ => None,
                    }
                }
                Action::Pedal(PedalAction::Reset) | Action::SystemReset => {
                    sostenuto_value = None;
                    None
                }
                _ => None,
            };
            if let Some(kind) = kind {
                sites
                    .entry((event.place(), note.channel, kind))
                    .or_default()
                    .insert(note.pitch);
            }
            state = state.receive(event.action);
            if state.voice == Voice::Stopped {
                break;
            }
        }
    }
    Ok(sites
        .into_iter()
        .map(
            |(((tick, track, _), channel, kind), pitches)| SostenutoSite {
                kind,
                track,
                tick,
                channel,
                pitches: pitches.into_iter().collect(),
            },
        )
        .collect())
}

fn paired_releases(notes: &[Note]) -> HashSet<(usize, usize)> {
    notes
        .iter()
        .map(|note| (note.track, note.off_event))
        .collect()
}

#[derive(Default)]
struct ChannelTimeline {
    events: Vec<Event>,
    engaged: bool,
}

fn voice_timelines(
    tracks: &[Vec<TrackEvent<'_>>],
    channels: impl Iterator<Item = u8>,
    through: Option<u32>,
    unpaired: impl Fn(usize, usize, u32) -> bool,
) -> [ChannelTimeline; 16] {
    let mut used = [false; 16];
    for channel in channels {
        used[usize::from(channel)] = true;
    }
    let mut timelines: [ChannelTimeline; 16] = std::array::from_fn(|_| ChannelTimeline::default());
    for (track, events) in tracks.iter().enumerate() {
        let sysex = crate::uncompared::complete_sysex(
            events
                .iter()
                .enumerate()
                .scan(0, |tick, (index, event)| {
                    *tick += event.delta.as_int();
                    Some(((*tick, index), event.kind))
                })
                .take_while(|&((tick, _), _)| through.is_none_or(|through| tick <= through)),
        );
        for (_, (tick, index), payload) in sysex {
            if crate::rank::gm_system_on(&payload) && payload[1] == 0x7f {
                for (channel, timeline) in timelines.iter_mut().enumerate() {
                    if used[channel] {
                        timeline.events.push(Event {
                            tick,
                            track,
                            index,
                            action: Action::SystemReset,
                            key: None,
                            controller_value: None,
                        });
                    }
                }
            }
        }
        let mut tick = 0;
        for (index, event) in events.iter().enumerate() {
            tick += event.delta.as_int();
            if through.is_some_and(|through| tick > through) {
                break;
            }
            let TrackEventKind::Midi { channel, message } = event.kind else {
                continue;
            };
            let channel = usize::from(channel.as_int());
            if !used[channel] {
                continue;
            }
            let (action, key, controller_value) = match message {
                MidiMessage::Controller { controller, value } => {
                    let Some(action) = pedal_action(controller.as_int(), value.as_int()) else {
                        continue;
                    };
                    (Action::Pedal(action), None, Some(value.as_int()))
                }
                MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. }
                    if !crate::rank::is_strike(&message) && unpaired(track, index, tick) =>
                {
                    (Action::Release, Some(key.as_int()), None)
                }
                _ => continue,
            };
            let timeline = &mut timelines[channel];
            timeline.engaged |= matches!(
                action,
                Action::Pedal(PedalAction::Damper(true) | PedalAction::Sostenuto(true))
            );
            timeline.events.push(Event {
                tick,
                track,
                index,
                action,
                key,
                controller_value,
            });
        }
    }

    for timeline in &mut timelines {
        if through.is_some() || timeline.engaged {
            timeline.events.sort_unstable_by_key(Event::place);
        }
    }
    timelines
}

fn voice_events(note: &Note, timeline: impl Iterator<Item = Event>) -> impl Iterator<Item = Event> {
    let pitch = note.pitch;
    let mut channel = timeline
        .filter(move |event| event.key.is_none_or(|key| key == pitch))
        .peekable();
    let mut own = [
        Event {
            tick: note.start,
            track: note.track,
            index: note.on_event,
            action: Action::Strike,
            key: None,
            controller_value: None,
        },
        Event {
            tick: note.start + note.duration,
            track: note.track,
            index: note.off_event,
            action: Action::Release,
            key: None,
            controller_value: None,
        },
    ]
    .into_iter()
    .peekable();
    std::iter::from_fn(move || {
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
}

struct VoiceHistory {
    stopped_at: Option<u32>,
    could_have_stopped: bool,
}

fn replay_voice(
    note: &Note,
    timeline: impl Iterator<Item = Event>,
    through: Option<u32>,
) -> VoiceHistory {
    replay_events(voice_events(note, timeline), through)
}

fn replay_events(events: impl Iterator<Item = Event>, through: Option<u32>) -> VoiceHistory {
    let mut events = events.peekable();
    let mut states = HashSet::from([State::default()]);
    let mut batch = Vec::new();
    let mut could_have_stopped = false;
    while let Some(event) = events.next() {
        let tick = event.tick;
        if through.is_some_and(|through| tick > through) {
            break;
        }
        batch.push(event);
        while let Some(other) = events.next_if(|event| event.tick == tick) {
            batch.push(other);
        }
        states = at_tick(states, &batch);
        let outcomes = states.len();
        states.retain(|state| state.voice != Voice::Stopped);
        could_have_stopped |= states.len() < outcomes;
        if states.is_empty() {
            return VoiceHistory {
                stopped_at: Some(tick),
                could_have_stopped,
            };
        }
        batch.clear();
    }
    VoiceHistory {
        stopped_at: None,
        could_have_stopped,
    }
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
            Action::SystemReset => {
                self = self.receive(Action::Pedal(PedalAction::Cut));
                self.damper = false;
                self.sostenuto = false;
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
    let mut stopped = false;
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
                    stopped = true;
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
    if stopped {
        outcomes.insert(State {
            voice: Voice::Stopped,
            ..State::default()
        });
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
