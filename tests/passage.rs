//! Preparing a passage keeps the orders the Take stated, or refuses — #34.
//!
//! Inheriting is a collapse. Everything the Take had already set arrives at the
//! passage's first Tick, from however many Ticks away, and two events the Take
//! ordered by *time* end up sharing an instant. Within one track a Rank still
//! orders them and orders them as they were. Across two tracks nothing does:
//! ADR-0008's rule runs within one track, so the passage would state no order
//! where the Take stated one, and the audition would be one of two things
//! depending on the player.
//!
//! That is the one thing `mid` will not do here. A site the *author* left open
//! is theirs (ADR-0003) and `inspect` reports it rather than refusing it; a site
//! `mid` would create, out of one that was closed, while preparing something
//! somebody is about to listen to and form an opinion from, is refused —
//! *refuse rather than answer plausibly*.

mod common;

use common::{fake_fluidsynth, mid};
use midly::{MetaMessage, MidiMessage, TrackEventKind};

/// One track's events in file order, program changes included.
///
/// `common::events_of_track` is silent about a program change, and a program
/// change is the whole of what this file is about: where it falls among the
/// events sharing its Tick is the fact under test.
fn order_of_track(bytes: &[u8], track: usize) -> Vec<(u32, &'static str)> {
    let smf = midly::Smf::parse(bytes).expect("Take parses");
    let mut found = Vec::new();
    let mut tick = 0u32;
    for event in &smf.tracks[track] {
        tick += event.delta.as_int();
        found.push((
            tick,
            match event.kind {
                midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack) => "end of track",
                midly::TrackEventKind::Meta(_) => "meta",
                midly::TrackEventKind::Midi { message, .. } => match message {
                    midly::MidiMessage::ProgramChange { .. } => "program",
                    midly::MidiMessage::Controller { .. } => "controller",
                    midly::MidiMessage::NoteOn { vel, .. } if vel.as_int() > 0 => "strikes",
                    midly::MidiMessage::NoteOff { .. } | midly::MidiMessage::NoteOn { .. } => {
                        "releases"
                    }
                    _ => "other",
                },
                _ => "other",
            },
        ));
    }
    found
}

/// Two Bars of 2/4 at 480 PPQ, so that Bar 2 begins at Tick 960 and a passage
/// can be asked for by Bar without arithmetic in every test.
const PPQ: u16 = 480;
const BAR_2: u32 = 960;

/// A passage whose inherited Program is on the same track as the notes it
/// governs keeps the order the Take gave them.
///
/// The Program is stated in Bar 1 and the passage begins at Bar 2, so it is
/// inherited to the passage's first Tick — where the first note of Bar 2 also
/// lands. Both are on the voice track, so a Rank orders them, and it orders
/// them as the Take did: the Program first, and the note sounds on the
/// instrument the Take names.
#[test]
fn an_inherited_program_on_the_notes_own_track_keeps_its_order() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take_setting(
        &dir.path().join("together.mid"),
        PPQ,
        &[(0, 2, 4)],
        &[
            common::program_change(0, 40),
            common::strike(0, 69),
            common::release(480, 69),
            common::strike(BAR_2, 71),
            common::release(BAR_2 + 480, 71),
        ],
        &[],
    );

    assert_eq!(
        order_of_track(&cut_passage(&take, "2:2"), 1),
        vec![
            (0, "program"),
            (0, "strikes"),
            (480, "releases"),
            (960, "end of track"),
        ],
        "the Program is met before the note it governs, as it was in the Take"
    );
}

/// A passage that would put an inherited Program and the notes it governs on
/// two tracks at one Tick is refused.
///
/// `build_take_stating_apart` writes the notes on track 1 and the Program on
/// track 2. In the Take they are ordered by Tick — the Program at 0, the note
/// at 960 — and nothing has to rank them. The passage would put both at its
/// first Tick, on two tracks, and a Rank does not run between tracks. That is
/// an order the Take stated and the passage would not.
#[test]
fn a_passage_that_would_lose_an_order_the_take_stated_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = fake_fluidsynth(dir.path());
    let soundfont = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let take = common::build_take_stating_apart(
        &dir.path().join("apart.mid"),
        PPQ,
        &[(0, 2, 4)],
        &[common::program_change(0, 40)],
        &[(0, 480, 69), (BAR_2, 480, 71)],
    );
    let before = std::fs::read(&take).expect("the Take is readable");

    let output = mid()
        .args(["play"])
        .arg(&take)
        .args(["--bars", "2:2", "--rig"])
        .arg(&soundfont)
        .env("PATH", &fake.dir)
        .output()
        .expect("mid runs");
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");

    assert_eq!(
        output.status.code(),
        Some(1),
        "an ordering-safety refusal is a refusal, not an audition: {stderr}"
    );
    for expected in [
        "program change",
        "channel 0",
        "track 2",
        "track 1",
        "would state no order between them",
        "Nothing has been written",
    ] {
        assert!(
            stderr.contains(expected),
            "the refusal does not say {expected:?}: {stderr}"
        );
    }
    assert!(
        !stderr.contains("panicked"),
        "the refusal is a typed error, not a panic: {stderr}"
    );

    assert!(
        !fake.handed.exists(),
        "the refusal handed a passage to the synthesiser anyway"
    );
    assert!(
        !fake.log.exists(),
        "the refusal started the synthesiser anyway"
    );
    assert_eq!(
        std::fs::read(&take).expect("the Take is readable"),
        before,
        "the source Take was written to"
    );
    assert_eq!(
        std::fs::read_dir(dir.path())
            .expect("the scratch directory is readable")
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().is_some_and(|kind| kind == "mid"))
            .count(),
        1,
        "the refusal left a partial Take behind"
    );
}

/// A refusal names an ordering problem in words a parse failure never uses.
///
/// #29 asks that a caller be able to tell one from the other. Both exit 1 —
/// which is this repository's whole vocabulary of exit codes, and says *a
/// refusal rather than an answer* — so the sentence is what separates them.
#[test]
fn an_ordering_refusal_does_not_read_like_a_parse_failure() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = fake_fluidsynth(dir.path());
    let soundfont = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let take = common::build_take_stating_apart(
        &dir.path().join("apart.mid"),
        PPQ,
        &[(0, 2, 4)],
        &[common::program_change(0, 40)],
        &[(0, 480, 69), (BAR_2, 480, 71)],
    );

    let output = mid()
        .args(["play"])
        .arg(&take)
        .args(["--bars", "2:2", "--rig"])
        .arg(&soundfont)
        .env("PATH", &fake.dir)
        .output()
        .expect("mid runs");
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");

    for absent in ["is not a MIDI file", "cannot read", "cannot write"] {
        assert!(
            !stderr.contains(absent),
            "the refusal reads like an I/O or parse failure: {stderr}"
        );
    }
}

/// A pair the Take already left unranked is carried, not refused.
///
/// Here the Program and the note it governs share Tick 960 in the Take itself,
/// on two tracks. The file states no order between them and never did; the
/// passage takes nothing away, and what a Take arrived with is the author's
/// (ADR-0003). `mid inspect` is where that site is reported, and refusing to
/// play it would be `mid` declining to read an imperfect Take — which is the
/// one thing the reading side is for.
#[test]
fn a_site_the_take_already_left_open_is_played_rather_than_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = fake_fluidsynth(dir.path());
    let soundfont = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let take = common::build_take_stating_apart(
        &dir.path().join("open.mid"),
        PPQ,
        &[(0, 2, 4)],
        &[common::program_change(BAR_2, 40)],
        &[(0, 480, 69), (BAR_2, 480, 71)],
    );

    let output = mid()
        .args(["play"])
        .arg(&take)
        .args(["--bars", "2:2", "--rig"])
        .arg(&soundfont)
        .env("PATH", &fake.dir)
        .output()
        .expect("mid runs");
    assert!(
        output.status.success(),
        "a site the Take already left open was refused: {output:?}"
    );
}

/// A whole-Take audition is never refused, because nothing is prepared.
///
/// The refusal is a property of the preparation, not of the Take. `play` with
/// no `--bars` hands the file itself to the synthesiser, so a Take whose Bar 2
/// cannot be cut out safely still plays from the beginning.
#[test]
fn a_take_played_whole_is_not_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = fake_fluidsynth(dir.path());
    let soundfont = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let take = common::build_take_stating_apart(
        &dir.path().join("apart.mid"),
        PPQ,
        &[(0, 2, 4)],
        &[common::program_change(0, 40)],
        &[(0, 480, 69), (BAR_2, 480, 71)],
    );

    let output = mid()
        .args(["play"])
        .arg(&take)
        .args(["--rig"])
        .arg(&soundfont)
        .env("PATH", &fake.dir)
        .output()
        .expect("mid runs");
    assert!(output.status.success(), "play failed: {output:?}");
}

/// A Program on another track that governs a channel the passage's first Tick
/// does not strike is not a hazard.
///
/// The pair needs both halves. Track 2 states a Program for channel 1 and no
/// note of channel 1 lands at the passage's first Tick, so there is no order
/// to lose and nothing to refuse — the refusal is narrow enough to leave the
/// ordinary case alone.
#[test]
fn a_state_for_a_channel_the_first_tick_does_not_strike_is_not_a_hazard() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = fake_fluidsynth(dir.path());
    let soundfont = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let take = common::build_take_stating_apart(
        &dir.path().join("other-channel.mid"),
        PPQ,
        &[(0, 2, 4)],
        &[(
            0,
            midly::TrackEventKind::Midi {
                channel: midly::num::u4::new(1),
                message: midly::MidiMessage::ProgramChange {
                    program: midly::num::u7::new(40),
                },
            },
        )],
        &[(0, 480, 69), (BAR_2, 480, 71)],
    );

    let output = mid()
        .args(["play"])
        .arg(&take)
        .args(["--bars", "2:2", "--rig"])
        .arg(&soundfont)
        .env("PATH", &fake.dir)
        .output()
        .expect("mid runs");
    assert!(
        output.status.success(),
        "a Program for a channel the first Tick does not strike was refused: {output:?}"
    );
}

type Event = (u32, TrackEventKind<'static>);

fn state(tick: u32, channel: u8, which: &str, value: u32) -> Event {
    let message = match which {
        "program" => MidiMessage::ProgramChange {
            program: (value as u8).into(),
        },
        "controller" => MidiMessage::Controller {
            controller: 11.into(),
            value: (value as u8).into(),
        },
        "bend" => MidiMessage::PitchBend {
            bend: midly::PitchBend::from_int(value as i16),
        },
        "pressure" => MidiMessage::ChannelAftertouch {
            vel: (value as u8).into(),
        },
        "tempo" => return common::tempo(tick, value),
        _ => panic!("unknown test state"),
    };
    (
        tick,
        TrackEventKind::Midi {
            channel: channel.into(),
            message,
        },
    )
}

/// The conductor states only the meter, so tempo cases have no hidden default.
fn passage_case(path: &std::path::Path, tracks: &[Vec<Event>]) -> std::path::PathBuf {
    let mut all = vec![vec![(
        0,
        TrackEventKind::Meta(MetaMessage::TimeSignature(2, 2, 24, 8)),
    )]];
    all.extend_from_slice(tracks);
    let all = all
        .into_iter()
        .map(|mut events| {
            let end = events.iter().map(|&(tick, _)| tick).max().unwrap_or(0);
            events.push((
                end.max(2 * BAR_2),
                TrackEventKind::Meta(MetaMessage::EndOfTrack),
            ));
            events.sort_by_key(|(tick, _)| *tick);
            events
        })
        .collect();
    write_source(path, PPQ, all)
}

fn write_source(path: &std::path::Path, ppq: u16, tracks: Vec<Vec<Event>>) -> std::path::PathBuf {
    let format = if tracks.len() == 1 {
        midly::Format::SingleTrack
    } else {
        midly::Format::Parallel
    };
    let tracks = tracks
        .into_iter()
        .map(|events| {
            let mut previous = 0;
            events
                .into_iter()
                .map(|(tick, kind)| {
                    let delta =
                        midly::num::u28::try_from(tick - previous).expect("writable input delta");
                    previous = tick;
                    midly::TrackEvent { delta, kind }
                })
                .collect()
        })
        .collect();
    midly::Smf {
        header: midly::Header::new(format, midly::Timing::Metrical(ppq.into())),
        tracks,
    }
    .save(path)
    .expect("write test Take");
    path.to_path_buf()
}

/// #100 keeps the channel cut at the closing Tick in either written order
/// with the unselected strike, a causal pair under #98. No new meeting is
/// created. The tempo on another track and the event exactly at the last
/// kept release travel too, while the following event stays in the Take.
#[test]
fn a_passage_carries_the_events_through_its_last_kept_release() {
    let marker = |text| TrackEventKind::Meta(MetaMessage::Marker(text));
    let end = TrackEventKind::Meta(MetaMessage::EndOfTrack);
    let cut = common::control_change(1920, 120, 0);
    let omitted = common::strike(1920, 66);

    for closing in [[cut, omitted], [omitted, cut]] {
        let dir = tempfile::tempdir().unwrap();
        let take = passage_case(
            &dir.path().join("tail.mid"),
            &[
                vec![
                    common::tempo(0, 500_000),
                    common::tempo(1920, 1_000_000),
                    (2160, marker(b"at the kept release")),
                    (2161, marker(b"past the kept release")),
                ],
                [
                    vec![common::strike(1680, 60)],
                    closing.to_vec(),
                    vec![common::release(2160, 60), common::release(2400, 66)],
                ]
                .concat(),
            ],
        );
        let bytes = cut_passage(&take, "2:2");
        let passage = midly::Smf::parse(&bytes).unwrap();
        let events = |track: usize| {
            let mut tick = 0;
            passage.tracks[track]
                .iter()
                .map(|event| {
                    tick += event.delta.as_int();
                    (tick, event.kind)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            events(1),
            vec![
                common::tempo(0, 500_000),
                common::tempo(960, 1_000_000),
                (1200, marker(b"at the kept release")),
                (1200, end),
            ],
        );
        assert_eq!(
            events(2),
            vec![
                common::strike(720, 60),
                common::control_change(960, 120, 0),
                common::release(1200, 60),
                (1200, end),
            ],
        );
    }
}

fn assert_refused_before_output(take: &std::path::Path, dir: &std::path::Path, named: &str) {
    let original = std::fs::read(take).unwrap();
    let result = battuta::Take::read(take)
        .unwrap()
        .passage("2:2".parse().unwrap());
    assert!(result.is_err(), "{named}: unsafe passage succeeded");
    assert!(matches!(
        result.unwrap_err(),
        battuta::Error::PassageWouldLoseAnOrder { .. }
            | battuta::Error::PassageWouldLoseStateOrder { .. }
    ));
    let fake = fake_fluidsynth(dir);
    let rig = common::fake_soundfont(&dir.join("rig.sf2"));
    // A file cannot hold a temporary Take. The safety error must win over this
    // failure, proving preparation is refused before temporary-file creation.
    let blocked_temp = dir.join("not-a-directory");
    std::fs::write(&blocked_temp, b"sentinel").unwrap();
    let output = mid()
        .arg("play")
        .arg(take)
        .args(["--bars", "2:2", "--rig"])
        .arg(rig)
        .env("PATH", &fake.dir)
        .env("TMPDIR", &blocked_temp)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{named}: {stderr}");
    assert!(stderr.contains(named), "{named}: {stderr}");
    assert!(
        stderr.contains("would state no order between them"),
        "{stderr}"
    );
    assert!(stderr.contains("Nothing has been written"), "{stderr}");
    assert!(
        !fake.log.exists() && !fake.handed.exists(),
        "synth was invoked"
    );
    assert_eq!(std::fs::read(take).unwrap(), original);
    assert_eq!(std::fs::read(blocked_temp).unwrap(), b"sentinel");
}

#[test]
fn inherited_conflicting_states_are_refused_even_without_a_boundary_note() {
    for which in ["program", "controller", "bend", "tempo"] {
        for later_tick in [480, BAR_2] {
            for reverse_tracks in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let mut tracks = vec![
                    vec![state(0, 0, which, 40)],
                    vec![
                        state(later_tick, 0, which, 80),
                        common::strike(BAR_2 + 1, 60),
                        common::release(BAR_2 + 240, 60),
                    ],
                ];
                if reverse_tracks {
                    tracks.reverse();
                }
                let take = passage_case(&dir.path().join("conflict.mid"), &tracks);
                assert_refused_before_output(&take, dir.path(), which);
            }
        }
    }
}

#[test]
fn inherited_bend_and_general_controller_cannot_collide_with_a_strike() {
    for which in ["bend", "controller"] {
        let dir = tempfile::tempdir().unwrap();
        let take = passage_case(
            &dir.path().join("strike.mid"),
            &[
                vec![state(480, 0, which, 40)],
                vec![common::strike(BAR_2, 60), common::release(BAR_2 + 240, 60)],
            ],
        );
        assert_refused_before_output(&take, dir.path(), which);
    }
}

#[test]
fn safe_state_landings_remain_playable() {
    for which in ["program", "controller", "bend", "tempo"] {
        for shape in [
            "same value",
            "same track",
            "already unranked",
            "later statement",
            "different channel",
        ] {
            if which == "tempo" && shape == "different channel" {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let (first_tick, second_tick, second_channel, second_value) = match shape {
                "same value" => (0, 480, 0, 40),
                "already unranked" => (480, 480, 0, 80),
                "later statement" => (0, BAR_2 + 1, 0, 80),
                "different channel" => (0, 480, 1, 80),
                _ => (0, 480, 0, 80),
            };
            let first = state(first_tick, 0, which, 40);
            let second = state(second_tick, second_channel, which, second_value);
            let notes = vec![
                common::strike(BAR_2 + 2, 60),
                common::release(BAR_2 + 240, 60),
            ];
            let tracks = if shape == "same track" {
                vec![vec![first, second], notes]
            } else {
                vec![vec![first], vec![second], notes]
            };
            let take = passage_case(&dir.path().join("safe.mid"), &tracks);
            let fake = fake_fluidsynth(dir.path());
            let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
            let output = mid()
                .arg("play")
                .arg(&take)
                .args(["--bars", "2:2", "--rig"])
                .arg(rig)
                .env("PATH", &fake.dir)
                .output()
                .unwrap();
            assert!(output.status.success(), "{which}, {shape}: {output:?}");
            assert!(fake.log.exists() && fake.handed.exists());
            let bytes = cut_passage(&take, "2:2");
            let smf = midly::Smf::parse(&bytes).unwrap();
            // Check duplicate values and order on each track of the passage.
            assert_eq!(smf.tracks.len(), tracks.len() + 1);
            for (source, output) in tracks.iter().zip(&smf.tracks[1..]) {
                let mut tick = 0;
                let actual: Vec<_> = output
                    .iter()
                    .filter_map(|event| {
                        tick += event.delta.as_int();
                        (!matches!(event.kind, TrackEventKind::Meta(MetaMessage::EndOfTrack)))
                            .then_some((tick, event.kind))
                    })
                    .collect();
                let expected: Vec<_> = source
                    .iter()
                    .map(|(tick, kind)| (tick.saturating_sub(BAR_2), *kind))
                    .collect();
                assert_eq!(actual, expected, "{which}, {shape}");
            }
        }
    }
}

#[test]
fn channel_states_keep_their_safe_relations_with_boundary_notes() {
    for which in ["program", "controller", "bend"] {
        for shape in ["same track", "different channel", "already unranked"] {
            let dir = tempfile::tempdir().unwrap();
            let channel = u8::from(shape == "different channel");
            let tick = if shape == "already unranked" {
                BAR_2
            } else {
                480
            };
            let statement = state(tick, channel, which, 40);
            let notes = vec![common::strike(BAR_2, 60), common::release(BAR_2 + 240, 60)];
            let tracks = if shape == "same track" {
                vec![[vec![statement], notes].concat()]
            } else {
                vec![vec![statement], notes]
            };
            let take = passage_case(&dir.path().join("safe.mid"), &tracks);
            let fake = fake_fluidsynth(dir.path());
            let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
            let output = mid()
                .arg("play")
                .arg(take)
                .args(["--bars", "2:2", "--rig"])
                .arg(rig)
                .env("PATH", &fake.dir)
                .output()
                .unwrap();
            assert!(output.status.success(), "{which}, {shape}: {output:?}");
            assert!(fake.log.exists() && fake.handed.exists());
        }
    }
}

#[test]
fn distinct_state_addresses_do_not_conflict_and_the_temp_failure_probe_is_live() {
    let dir = tempfile::tempdir().unwrap();
    let take = passage_case(
        &dir.path().join("safe.mid"),
        &[
            vec![common::control_change(0, 11, 40), common::tempo(0, 500_000)],
            vec![
                common::control_change(480, 7, 80),
                common::program_change(480, 60),
                common::strike(BAR_2 + 1, 60),
                common::release(BAR_2 + 240, 60),
            ],
        ],
    );
    battuta::Take::read(&take)
        .unwrap()
        .passage("2:2".parse().unwrap())
        .expect("different Controller numbers, Program and Tempo are different addresses");
    let fake = fake_fluidsynth(dir.path());
    let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let blocked_temp = dir.path().join("not-a-directory");
    std::fs::write(&blocked_temp, b"sentinel").unwrap();
    let output = mid()
        .arg("play")
        .arg(take)
        .args(["--bars", "2:2", "--rig"])
        .arg(rig)
        .env("PATH", &fake.dir)
        .env("TMPDIR", &blocked_temp)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("the passage could not be written to a temporary file"),
        "{stderr}"
    );
    assert!(!fake.log.exists());
}

fn events_at_ticks<'a>(track: &[midly::TrackEvent<'a>]) -> Vec<(u32, TrackEventKind<'a>)> {
    let mut tick = 0;
    track
        .iter()
        .map(|event| {
            tick += event.delta.as_int();
            (tick, event.kind)
        })
        .collect()
}

/// Observe the passage's tracks before the Rig combines them (#145).
fn cut_passage(path: &std::path::Path, bars: &str) -> Vec<u8> {
    let passage = battuta::Take::read(path)
        .unwrap()
        .passage(bars.parse().unwrap())
        .unwrap();
    let output = path.with_file_name("selected.mid");
    passage.write(&output).unwrap();
    std::fs::read(output).unwrap()
}

fn play_passage(path: &std::path::Path, bars: &str, dir: &std::path::Path) -> Vec<u8> {
    let fake = fake_fluidsynth(dir);
    let rig = common::fake_soundfont(&dir.join("rig.sf2"));
    let output = mid()
        .arg("play")
        .arg(path)
        .args(["--json", "--bars", bars, "--rig"])
        .arg(rig)
        .env("PATH", &fake.dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let audition: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(audition["bars"], bars);
    std::fs::read(&fake.handed).unwrap()
}

#[test]
fn the_end_of_the_take_keeps_its_controllers_in_written_order() {
    for tick in [1919, 1920] {
        let dir = tempfile::tempdir().unwrap();
        let take = passage_case(
            &dir.path().join("end.mid"),
            &[vec![
                common::strike(960, 60),
                common::control_change(1200, 64, 127),
                common::release(1440, 60),
                common::control_change(tick, 64, 0),
                common::control_change(tick, 11, 0),
            ]],
        );
        let bytes = cut_passage(&take, "2:2");
        let passage = midly::Smf::parse(&bytes).unwrap();
        assert_eq!(
            events_at_ticks(&passage.tracks[1]),
            vec![
                common::strike(0, 60),
                common::control_change(240, 64, 127),
                common::release(480, 60),
                common::control_change(tick - 960, 64, 0),
                common::control_change(tick - 960, 11, 0),
                (960, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
            ]
        );
    }
}

#[test]
fn an_unpaired_release_keeps_its_written_track_order_and_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let note = |tick, message| {
        (
            tick,
            TrackEventKind::Midi {
                channel: 7.into(),
                message,
            },
        )
    };
    let real_off = note(
        1000,
        MidiMessage::NoteOff {
            key: 50.into(),
            vel: 42.into(),
        },
    );
    let zero_on = note(
        1000,
        MidiMessage::NoteOn {
            key: 51.into(),
            vel: 0.into(),
        },
    );
    let marker = (1000, TrackEventKind::Meta(MetaMessage::Marker(b"cut")));
    let take = passage_case(
        &dir.path().join("release.mid"),
        &[
            vec![
                common::strike(900, 52),
                real_off,
                marker,
                zero_on,
                common::release(1100, 52),
            ],
            vec![
                note(
                    960,
                    MidiMessage::NoteOn {
                        key: 50.into(),
                        vel: 64.into(),
                    },
                ),
                note(
                    1120,
                    MidiMessage::NoteOff {
                        key: 50.into(),
                        vel: 0.into(),
                    },
                ),
            ],
        ],
    );
    let bytes = cut_passage(&take, "2:2");
    let passage = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        events_at_ticks(&passage.tracks[1]),
        vec![
            (40, real_off.1),
            (40, marker.1),
            (40, zero_on.1),
            (960, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ]
    );
    assert_eq!(events_at_ticks(&passage.tracks[2])[1].0, 160);
}

#[test]
fn an_unpaired_release_travels_in_the_tail_and_can_end_a_kept_voice() {
    let dir = tempfile::tempdir().unwrap();
    let voice = vec![
        common::control_change(1600, 64, 127),
        common::strike(1680, 60),
        common::control_change(2250, 64, 0),
        common::control_change(2300, 64, 127),
        common::release(2400, 60),
        common::tempo(2480, 1_000_000),
    ];
    let independent = (
        2100,
        TrackEventKind::Midi {
            channel: 0.into(),
            message: MidiMessage::NoteOff {
                key: 60.into(),
                vel: 17.into(),
            },
        },
    );
    let take = passage_case(
        &dir.path().join("tail-release.mid"),
        &[voice, vec![independent]],
    );
    let bytes = cut_passage(&take, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(events_at_ticks(&smf.tracks[2])[0], (1140, independent.1));
    assert_eq!(events_at_ticks(&smf.tracks[1]).last().unwrap().0, 1440);
    assert!(!events_at_ticks(&smf.tracks[1]).contains(&common::tempo(1520, 1_000_000)));
}

#[test]
fn the_release_of_an_earlier_note_keeps_its_track_and_rank_in_the_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("earlier-release-in-tail.mid");
    let voice = vec![
        common::control_change(1600, 64, 127),
        common::strike(1680, 60),
        common::control_change(2250, 64, 0),
        common::control_change(2300, 64, 127),
        common::release(2400, 60),
        common::tempo(2480, 1_000_000),
    ];
    let release = TrackEventKind::Midi {
        channel: 0.into(),
        message: MidiMessage::NoteOn {
            key: 60.into(),
            vel: 0.into(),
        },
    };
    let before = TrackEventKind::Meta(MetaMessage::Marker(b"before"));
    let after = TrackEventKind::Meta(MetaMessage::Marker(b"after"));
    let take = passage_case(
        &path,
        &[
            voice,
            vec![
                common::strike(720, 60),
                (2100, before),
                (2100, release),
                (2100, after),
            ],
        ],
    );
    let bytes = cut_passage(&take, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        events_at_ticks(&smf.tracks[2]),
        [
            (1140, before),
            (1140, release),
            (1140, after),
            (1140, END_OF_TRACK)
        ]
    );
    let voice = events_at_ticks(&smf.tracks[1]);
    assert!(voice.contains(&common::control_change(1290, 64, 0)));
    assert!(voice.contains(&common::release(1440, 60)));
    assert_eq!(voice.last(), Some(&(1440, END_OF_TRACK)));
}

#[test]
fn a_definite_key_cut_keeps_a_later_omitted_notes_release_out_of_the_passage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("earlier-release-after-a-cut.mid");
    let voice = vec![common::strike(1080, 60), common::release(1440, 60)];
    let omitted_on = common::strike(720, 60);
    let omitted_off = common::release(1200, 60);
    let cut = common::control_change(1200, 120, 0);
    let earlier_off = vec![common::release(1140, 60)];
    for (tracks, carried, rebased_others) in [
        (
            vec![vec![omitted_on, cut, omitted_off]],
            false,
            vec![(240, cut.1)],
        ),
        (
            vec![vec![omitted_on, omitted_off, cut]],
            true,
            vec![(240, cut.1)],
        ),
        (vec![vec![omitted_on, omitted_off], vec![cut]], true, vec![]),
        (
            vec![vec![omitted_on, omitted_off], earlier_off],
            false,
            vec![],
        ),
    ] {
        let take = passage_case(&path, &[tracks, vec![voice.clone()]].concat());
        let bytes = cut_passage(&take, "2:2");
        let smf = midly::Smf::parse(&bytes).unwrap();
        let source_track = events_at_ticks(&smf.tracks[1]);
        assert_eq!(source_track.contains(&(240, omitted_off.1)), carried);
        for event in rebased_others {
            assert!(source_track.contains(&event));
        }
    }
}

#[test]
fn overwritten_tempo_and_controller_statements_keep_their_order_without_competing() {
    for (kind, old, settled) in [("tempo", 500_000, 750_000), ("controller", 20, 80)] {
        let dir = tempfile::tempdir().unwrap();
        let first = vec![state(120, 0, kind, old), state(480, 0, kind, settled)];
        let second = vec![state(720, 0, kind, settled)];
        let voice = vec![common::strike(1080, 60), common::release(1440, 60)];
        let path = dir.path().join(format!("settled-{kind}.mid"));
        let take = passage_case(&path, &[first.clone(), second.clone(), voice.clone()]);
        let bytes = cut_passage(&take, "2:2");
        let smf = midly::Smf::parse(&bytes).unwrap();
        assert_eq!(
            &events_at_ticks(&smf.tracks[1])[..2],
            &[(0, first[0].1), (0, first[1].1)]
        );
        assert_eq!(events_at_ticks(&smf.tracks[2])[0], (0, second[0].1));

        passage_case(&path, &[first, vec![state(720, 0, kind, old)], voice]);
        assert!(matches!(
            battuta::Take::read(&path).unwrap().passage("2:2".parse().unwrap()),
            Err(battuta::Error::PassageWouldLoseStateOrder {
                first_tick: 480, second_tick: 720, first_value, second_value, ..
            }) if first_value == settled as i32 && second_value == old as i32
        ));
    }
}

#[test]
fn a_passage_refuses_conflicting_inherited_channel_pressure_per_channel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pressure.mid");
    let first = state(240, 0, "pressure", 20);
    let second = state(480, 0, "pressure", 100);
    let voice = vec![common::strike(1080, 60), common::release(1440, 60)];
    passage_case(&path, &[vec![first], vec![second], voice.clone()]);
    assert!(matches!(
        battuta::Take::read(&path).unwrap().passage("2:2".parse().unwrap()),
        Err(battuta::Error::PassageWouldLoseStateOrder {
            state, first_track: 1, first_tick: 240, first_value: 20,
            second_track: 2, second_tick: 480, second_value: 100,
        }) if state == "channel pressure on channel 0"
    ));
    for (tracks, pressure) in [
        (
            vec![vec![first, second], voice.clone()],
            vec![(0, first.1), (0, second.1)],
        ),
        (vec![vec![second], voice.clone()], vec![(0, second.1)]),
        (
            vec![vec![first], vec![state(480, 1, "pressure", 100)], voice],
            vec![(0, first.1)],
        ),
    ] {
        passage_case(&path, &tracks);
        let bytes = cut_passage(&path, "2:2");
        let smf = midly::Smf::parse(&bytes).unwrap();
        assert_eq!(&events_at_ticks(&smf.tracks[1])[..pressure.len()], pressure);
    }
}

#[test]
fn earlier_voice_cuts_stay_behind_but_cuts_in_the_passage_and_tail_travel() {
    for mode in [120, 123] {
        let dir = tempfile::tempdir().unwrap();
        let take = passage_case(
            &dir.path().join("cut.mid"),
            &[
                vec![
                    common::control_change(480, mode, 0),
                    common::control_change(1440, mode, 0),
                    common::control_change(2040, mode, 0),
                ],
                vec![common::strike(960, 60), common::release(2160, 60)],
            ],
        );
        let bytes = cut_passage(&take, "2:2");
        let smf = midly::Smf::parse(&bytes).unwrap();
        assert_eq!(
            &events_at_ticks(&smf.tracks[1])[..2],
            &[
                common::control_change(480, mode, 0),
                common::control_change(1080, mode, 0),
            ]
        );
    }
}

#[test]
fn omitting_an_earlier_strike_can_create_an_unranked_release_and_strike() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("key-history.mid");
    let held = vec![common::strike(720, 60), common::release(1080, 60)];
    let kept = vec![common::strike(960, 60), common::release(1440, 60)];
    let independent = vec![common::release(960, 60)];
    passage_case(&path, &[held.clone(), kept.clone(), independent.clone()]);
    let fake = fake_fluidsynth(dir.path());
    let run = || {
        mid()
            .arg("play")
            .arg(&path)
            .args(["--bars", "2:2", "--rig"])
            .arg(common::fake_soundfont(&dir.path().join("rig.sf2")))
            .env("PATH", &fake.dir)
            .output()
            .unwrap()
    };
    let output = run();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    for phrase in [
        "release",
        "strike",
        "track 2",
        "track 3",
        "tick 960",
        "channel 0",
    ] {
        assert!(stderr.contains(phrase), "{stderr}");
    }
    assert!(!fake.handed.exists());

    for tracks in [
        vec![vec![], kept.clone(), independent],
        vec![held.clone(), kept.clone(), vec![common::release(960, 59)]],
        vec![held, [vec![common::release(960, 60)], kept].concat()],
    ] {
        passage_case(&path, &tracks);
        let output = run();
        assert!(output.status.success(), "{output:?}");
    }
}

#[test]
fn a_passage_does_not_reactivate_an_expired_channel_prefix_for_an_instrument_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("expired-prefix.mid");
    let prefix = TrackEventKind::Meta(MetaMessage::MidiChannel(1.into()));
    let viola = TrackEventKind::Meta(MetaMessage::InstrumentName(b"Viola"));
    let flute = TrackEventKind::Meta(MetaMessage::InstrumentName(b"Flute"));
    let voice = vec![
        (0, prefix),
        (0, viola),
        common::strike(120, 60),
        common::release(360, 60),
        (960, flute),
        common::strike(1080, 67),
        common::release(1200, 67),
    ];
    passage_case(&path, std::slice::from_ref(&voice));
    let take = battuta::Take::read(&path).unwrap();
    let error = take
        .passage("2:2".parse().unwrap())
        .unwrap_err()
        .to_string();
    for phrase in [
        "Channel Prefix",
        "Instrument Name",
        "track 1",
        "tick 0",
        "tick 960",
    ] {
        assert!(error.contains(phrase), "{error}");
    }
    let whole = cut_passage(&path, "1:2");
    let smf = midly::Smf::parse(&whole).unwrap();
    assert_eq!(&events_at_ticks(&smf.tracks[1])[..voice.len()], voice);

    let continuous: Vec<_> = voice
        .into_iter()
        .filter(|(tick, _)| !matches!(tick, 120 | 360))
        .collect();
    passage_case(&path, &[continuous]);
    let bytes = cut_passage(&path, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        &events_at_ticks(&smf.tracks[1])[..3],
        &[(0, prefix), (0, viola), (0, flute)]
    );
}

#[test]
fn only_final_program_statements_compete_without_a_bank_select_or_reader() {
    let dir = tempfile::tempdir().unwrap();
    let programs = vec![state(0, 0, "program", 40), state(720, 0, "program", 60)];
    let notes = vec![common::strike(1000, 60), common::release(1440, 60)];
    let mut restatement = vec![state(840, 0, "program", 60)];
    let path = dir.path().join("program.mid");
    let take = passage_case(
        &path,
        &[programs.clone(), restatement.clone(), notes.clone()],
    );
    let bytes = cut_passage(&take, "2:2");
    let passage = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        &events_at_ticks(&passage.tracks[1])[..2],
        &[state(0, 0, "program", 40), state(0, 0, "program", 60)]
    );

    restatement[0] = state(840, 0, "program", 61);
    let take = passage_case(
        &path,
        &[programs.clone(), restatement.clone(), notes.clone()],
    );
    assert!(matches!(
        battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap()),
        Err(battuta::Error::PassageWouldLoseStateOrder {
            first_value: 60,
            second_value: 61,
            ..
        })
    ));

    restatement[0] = state(840, 0, "program", 60);
    for guarded in [common::control_change(720, 0, 3), common::strike(960, 60)] {
        let mut guarded_track = programs.clone();
        guarded_track.push(guarded);
        if guarded.0 == 960 {
            guarded_track.push(common::release(1440, 60));
        }
        let take = passage_case(&path, &[guarded_track, restatement.clone()]);
        assert!(battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .is_err());
    }
}

const TUNING_START: TrackEventKind<'static> = TrackEventKind::SysEx(&[0x7f, 0x7f, 8, 8, 0]);
const TUNING_MIDDLE: TrackEventKind<'static> = TrackEventKind::Escape(&[0, 1, 64, 64, 64, 64]);
const TUNING_END: TrackEventKind<'static> =
    TrackEventKind::Escape(&[14, 64, 64, 64, 64, 64, 64, 64, 0xf7]);

#[test]
fn a_passage_keeps_each_packet_of_a_complete_sysex_message() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("tuning.mid");
    let output = dir.path().join("passage.mid");
    let standalone_escape = TrackEventKind::Escape(&[0xf8]);
    for (source, expected) in [
        ([1000, 1040, 1080], [40, 80, 120]),
        ([400, 400, 400], [0, 0, 0]),
    ] {
        let take = passage_case(
            &input,
            &[
                vec![
                    (source[0], TUNING_START),
                    (source[1], TUNING_MIDDLE),
                    (source[2], TUNING_END),
                ],
                vec![(600, standalone_escape), (1200, standalone_escape)],
            ],
        );
        battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .unwrap()
            .write(&output)
            .unwrap();
        let bytes = std::fs::read(&output).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        let end = (960, TrackEventKind::Meta(MetaMessage::EndOfTrack));
        assert_eq!(
            events_at_ticks(&smf.tracks[1]),
            vec![
                (expected[0], TUNING_START),
                (expected[1], TUNING_MIDDLE),
                (expected[2], TUNING_END),
                end,
            ]
        );
        assert_eq!(
            events_at_ticks(&smf.tracks[2]),
            vec![(240, standalone_escape), end]
        );
    }
}

#[test]
fn a_passage_refuses_to_drop_or_retime_sysex_packets() {
    let dir = tempfile::tempdir().unwrap();
    for (packets, named_tick) in [
        (
            vec![
                (400, TUNING_START),
                (800, TUNING_MIDDLE),
                (1200, TUNING_END),
            ],
            800,
        ),
        (vec![(400, TUNING_START), (800, TUNING_END)], 800),
        (vec![(1800, TUNING_START), (2000, TUNING_END)], 2000),
        (vec![(1800, TUNING_START)], 1800),
    ] {
        let take = passage_case(&dir.path().join("uncarryable.mid"), &[packets]);
        let error = battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("SysEx") && error.contains("track 1"),
            "{error}"
        );
        assert!(error.contains(&format!("tick {named_tick}")), "{error}");
    }
}

#[test]
fn a_passage_refuses_to_collapse_sysex_order_across_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ordered.mid");
    let gm1_on = (240, TrackEventKind::SysEx(&[0x7e, 0x7f, 9, 1, 0xf7]));
    let gm2_on = (240, TrackEventKind::SysEx(&[0x7e, 0x7f, 9, 3, 0xf7]));
    let cc = common::control_change(960, 7, 0);
    let down = TrackEventKind::SysEx(&[
        0x7f, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 14, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ]);
    let up = TrackEventKind::SysEx(&[
        0x7f, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 114, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ]);
    for (first, second) in [
        (gm1_on, cc),
        (gm2_on, cc),
        ((240, down), (480, up)),
        ((240, up), (480, down)),
    ] {
        for tracks in [
            vec![vec![first], vec![second]],
            vec![vec![second], vec![first]],
        ] {
            let take = passage_case(&path, &tracks);
            let fake = fake_fluidsynth(dir.path());
            let output = mid()
                .arg("play")
                .arg(take)
                .args(["--bars", "2:2"])
                .env("PATH", &fake.dir)
                .env_remove("BATTUTA_SOUNDFONT")
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let error = String::from_utf8(output.stderr).unwrap();
            for phrase in ["SysEx", "track 1", "track 2", "tick 240"] {
                assert!(error.contains(phrase), "{error}");
            }
            assert!(error.contains(&format!("tick {}", second.0)), "{error}");
            assert!(!fake.handed.exists());
        }

        let take = passage_case(&path, &[vec![first, second]]);
        let bytes = cut_passage(&take, "2:2");
        let passage = midly::Smf::parse(&bytes).unwrap();
        assert_eq!(
            &events_at_ticks(&passage.tracks[1])[..2],
            &[(0, first.1), (0, second.1)]
        );
        let take = passage_case(&path, &[vec![first], vec![(first.0, second.1)]]);
        assert!(battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .is_ok());
    }
}

const MAXIMUM_VOLUME: TrackEventKind<'static> =
    TrackEventKind::SysEx(&[0x7f, 0x7f, 0x04, 0x01, 0x7f, 0x7f, 0xf7]);
const MUTE: TrackEventKind<'static> =
    TrackEventKind::SysEx(&[0x7f, 0x7f, 0x04, 0x01, 0x00, 0x00, 0xf7]);
const VOLUME_EXTRACT_STRIKE: TrackEventKind<'static> = TrackEventKind::Midi {
    channel: midly::num::u4::new(7),
    message: MidiMessage::NoteOn {
        key: midly::num::u7::new(62),
        vel: midly::num::u7::new(110),
    },
};

/// The two-Bar extract used in #156.
fn master_volume_take(
    path: &std::path::Path,
    volume_tracks: &[Vec<Event>],
    voice_port: Option<u8>,
) {
    let mut tracks = vec![vec![
        FOUR_FOUR,
        common::tempo(0, 600_000),
        (384, END_OF_TRACK),
    ]];
    tracks.extend(volume_tracks.iter().cloned().map(|mut events| {
        events.push((events.last().unwrap().0, END_OF_TRACK));
        events
    }));
    tracks.push(
        voice_port
            .map(|port| midi_port(240, port))
            .into_iter()
            .chain([
                state(240, 7, "program", 65),
                (240, VOLUME_EXTRACT_STRIKE),
                common::release_on(7, 252, 62),
                (252, END_OF_TRACK),
            ])
            .collect(),
    );
    write_source(path, 48, tracks);
}

fn midi_port(tick: u32, port: u8) -> Event {
    (
        tick,
        TrackEventKind::Meta(MetaMessage::MidiPort(midly::num::u7::new(port))),
    )
}

fn run_passage(
    command: &str,
    bars: &str,
    take: &std::path::Path,
    dir: &std::path::Path,
) -> (
    std::process::Output,
    common::FakeFluidsynth,
    std::path::PathBuf,
) {
    let fake = fake_fluidsynth(dir);
    std::fs::write(&fake.renders, common::wave(&[0; 4])).unwrap();
    let rig = common::fake_soundfont(&dir.join("rig.sf2"));
    let wav = dir.join("excerpt.wav");
    let mut run = mid();
    run.arg(command)
        .arg(take)
        .args(["--bars", bars, "--rig"])
        .arg(rig)
        .env("PATH", &fake.dir);
    if command == "render" {
        run.arg("-o").arg(&wav);
    }
    (run.output().unwrap(), fake, wav)
}

#[test]
fn play_and_render_refuse_a_new_tie_between_broadcast_master_volume_writes() {
    let dir = tempfile::tempdir().unwrap();
    let take = dir.path().join("master-volume.mid");
    let routed = |event: Event, port: Option<u8>| {
        port.map(|port| midi_port(event.0, port))
            .into_iter()
            .chain([event])
            .collect::<Vec<_>>()
    };
    for (maximum_port, mute_port) in [(None, None), (Some(0), None), (Some(1), Some(1))] {
        let maximum = routed((17, MAXIMUM_VOLUME), maximum_port);
        let mute = routed((144, MUTE), mute_port);
        for (tracks, [first, second]) in [
            ([maximum.clone(), mute.clone()], [17, 144]),
            ([mute, maximum], [144, 17]),
        ] {
            master_volume_take(&take, &tracks, None);
            for command in ["play", "render"] {
                let (output, fake, wav) = run_passage(command, "2:2", &take, dir.path());
                assert_eq!(output.status.code(), Some(1), "{command}: {output:?}");
                let error = String::from_utf8(output.stderr).unwrap();
                for phrase in [
                    "Master Volume".to_string(),
                    format!("tick {first} on track 1"),
                    format!("tick {second} on track 2"),
                ] {
                    assert!(error.contains(&phrase), "{command}: {error}");
                }
                assert!(!fake.log.exists(), "{command} started the Rig");
                assert!(!wav.exists(), "{command} published a WAV");
            }
        }
    }
}

#[test]
fn play_and_render_keep_the_written_master_volume_in_safe_passages() {
    let maximum = (17, MAXIMUM_VOLUME);
    let mute = (144, MUTE);
    let cases = [
        (
            "both Bars, maximum track first",
            vec![vec![maximum], vec![mute]],
            "1:2",
            [maximum, mute],
            240,
        ),
        (
            "both Bars, mute track first",
            vec![vec![mute], vec![maximum]],
            "1:2",
            [maximum, mute],
            240,
        ),
        (
            "one volume track",
            vec![vec![maximum, mute]],
            "2:2",
            [(0, MAXIMUM_VOLUME), (0, MUTE)],
            48,
        ),
        (
            "equal volumes",
            vec![vec![maximum], vec![(144, MAXIMUM_VOLUME)]],
            "2:2",
            [(0, MAXIMUM_VOLUME), (0, MAXIMUM_VOLUME)],
            48,
        ),
        (
            "the same source Tick",
            vec![vec![(17, MUTE)], vec![maximum]],
            "2:2",
            [(0, MUTE), (0, MAXIMUM_VOLUME)],
            48,
        ),
    ];
    for (case, tracks, bars, [first, second], onset) in cases {
        let dir = tempfile::tempdir().unwrap();
        let take = dir.path().join("master-volume.mid");
        master_volume_take(&take, &tracks, None);
        for command in ["play", "render"] {
            let (output, fake, wav) = run_passage(command, bars, &take, dir.path());
            assert!(output.status.success(), "{command}, {case}: {output:?}");
            let bytes = std::fs::read(&fake.handed).unwrap();
            let handed = midly::Smf::parse(&bytes).unwrap();
            assert_eq!(handed.header.format, midly::Format::SingleTrack);
            let events: Vec<_> = events_at_ticks(&handed.tracks[0])
                .into_iter()
                .filter(|(_, kind)| {
                    matches!(kind, TrackEventKind::SysEx(_) | TrackEventKind::Midi { .. })
                })
                .collect();
            assert_eq!(
                events,
                [
                    first,
                    second,
                    state(onset, 7, "program", 65),
                    (onset, VOLUME_EXTRACT_STRIKE),
                    common::release_on(7, onset + 12, 62),
                ],
                "{command}, {case}"
            );
            if command == "render" {
                assert!(wav.exists(), "{case}: render published no WAV");
            }
            std::fs::remove_file(&fake.handed).unwrap();
        }
    }
}

#[test]
fn play_and_render_keep_master_volume_writes_on_distinct_ports() {
    let maximum = vec![
        midi_port(0, 1),
        midi_port(17, 0),
        (17, MAXIMUM_VOLUME),
        midi_port(17, 1),
    ];
    let mute = vec![midi_port(144, 1), (144, MUTE)];
    for (tracks, expected) in [
        (
            [maximum.clone(), mute.clone()],
            [(0, Some(0), MAXIMUM_VOLUME), (0, Some(1), MUTE)],
        ),
        (
            [mute, maximum],
            [(0, Some(1), MUTE), (0, Some(0), MAXIMUM_VOLUME)],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let take = dir.path().join("master-volume.mid");
        master_volume_take(&take, &tracks, Some(1));
        for command in ["play", "render"] {
            let (output, fake, wav) = run_passage(command, "2:2", &take, dir.path());
            assert!(output.status.success(), "{command}: {output:?}");
            let bytes = std::fs::read(&fake.handed).unwrap();
            let handed = midly::Smf::parse(&bytes).unwrap();
            assert_eq!(handed.header.format, midly::Format::SingleTrack);
            let mut port = None;
            let received: Vec<_> = events_at_ticks(&handed.tracks[0])
                .into_iter()
                .filter_map(|(tick, event)| match event {
                    TrackEventKind::Meta(MetaMessage::MidiPort(value)) => {
                        port = Some(value.as_int());
                        None
                    }
                    TrackEventKind::SysEx(_) | TrackEventKind::Midi { .. } => {
                        Some((tick, port, event))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                received,
                [
                    expected[0],
                    expected[1],
                    (48, Some(1), state(48, 7, "program", 65).1),
                    (48, Some(1), VOLUME_EXTRACT_STRIKE),
                    (60, Some(1), common::release_on(7, 60, 62).1),
                ],
                "{command}"
            );
            assert_eq!(wav.exists(), command == "render");
        }
    }
}

#[test]
fn a_broadcast_gm_reset_ends_a_pedal_tail() {
    const GM1: TrackEventKind<'static> = TrackEventKind::SysEx(&[0x7e, 0x7f, 9, 1, 0xf7]);
    const GM2: TrackEventKind<'static> = TrackEventKind::SysEx(&[0x7e, 0x7f, 9, 3, 0xf7]);
    const TARGETED: TrackEventKind<'static> = TrackEventKind::SysEx(&[0x7e, 0x10, 9, 1, 0xf7]);
    const SPLIT_START: TrackEventKind<'static> = TrackEventKind::SysEx(&[0x7e, 0x7f, 9]);
    const SPLIT_END: TrackEventKind<'static> = TrackEventKind::Escape(&[1, 0xf7]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gm-pedal.mid");
    let output = dir.path().join("passage.mid");
    let voice = [
        common::control_change(1500, 64, 127),
        common::strike(1600, 60),
        common::release(1750, 60),
    ];
    let later_tempo = common::tempo(2520, 1_000_000);
    for (messages, ends_at) in [
        (vec![(2080, GM1)], 2080),
        (vec![(2080, GM2)], 2080),
        (vec![(2080, TARGETED)], 3000),
        (vec![], 3000),
        (vec![(2040, SPLIT_START), (2080, SPLIT_END)], 2080),
    ] {
        passage_case(
            &path,
            &[
                voice.to_vec(),
                [
                    messages.clone(),
                    vec![
                        later_tempo,
                        (3000, TrackEventKind::Meta(MetaMessage::Marker(b"end"))),
                    ],
                ]
                .concat(),
            ],
        );
        battuta::Take::read(&path)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .unwrap()
            .write(&output)
            .unwrap();
        let bytes = std::fs::read(&output).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        let events = events_at_ticks(&smf.tracks[2]);
        assert_eq!(events.last().unwrap().0, ends_at - 960);
        for (from, message) in messages {
            assert!(events.contains(&(from - 960, message)), "{events:?}");
        }
        assert_eq!(events.contains(&(1560, later_tempo.1)), ends_at == 3000);
    }
}

#[test]
fn the_opening_keeps_non_realtime_tuning_in_order_with_the_strike_that_reads_it() {
    const ALTERED: [u8; 20] = [
        0x7e, 0x7f, 8, 8, 0, 0, 1, 114, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    const NEUTRAL: [u8; 20] = {
        let mut bytes = ALTERED;
        bytes[7] = 64;
        bytes
    };
    const OTHER_CHANNEL: [u8; 20] = {
        let mut bytes = ALTERED;
        bytes[6] = 2;
        bytes
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("non-realtime-tuning.mid");
    let tuning = (480, TrackEventKind::SysEx(&ALTERED));
    let voice = vec![common::strike(960, 60), common::release(1440, 60)];
    for tracks in [
        vec![vec![tuning], voice.clone()],
        vec![voice.clone(), vec![tuning]],
    ] {
        let take = passage_case(&path, &tracks);
        let error = battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .unwrap_err();
        assert!(matches!(error, battuta::Error::PassageWouldLoseSysExOrder {
            sysex_tick: 480, other_tick: 960, sysex_track, other_track, ..
        } if sysex_track + other_track == 3 && sysex_track != other_track));
    }
    for bytes in [&NEUTRAL, &OTHER_CHANNEL] {
        let take = passage_case(
            &path,
            &[vec![(480, TrackEventKind::SysEx(bytes))], voice.clone()],
        );
        let source = battuta::Take::read(&take).unwrap();
        assert!(source.passage("2:2".parse().unwrap()).is_ok());
    }
    passage_case(&path, &[[vec![tuning], voice.clone()].concat()]);
    let bytes = cut_passage(&path, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        &events_at_ticks(&smf.tracks[1])[..2],
        &[(0, tuning.1), common::strike(0, 60)]
    );
}

#[test]
fn a_passage_refuses_conflicting_octave_and_single_note_tuning_on_the_shared_default() {
    const SCALE: TrackEventKind<'static> = TrackEventKind::SysEx(&[
        0x7f, 0x7f, 8, 8, 0, 0, 1, 84, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ]);
    const SINGLE: TrackEventKind<'static> =
        TrackEventKind::SysEx(&[0x7f, 0x7f, 8, 2, 0, 1, 60, 60, 96, 0, 0xf7]);
    const SAME: TrackEventKind<'static> =
        TrackEventKind::SysEx(&[0x7f, 0x7f, 8, 2, 0, 1, 61, 61, 0, 0, 0xf7]);
    const OTHER_PROGRAM: TrackEventKind<'static> =
        TrackEventKind::SysEx(&[0x7f, 0x7f, 8, 2, 1, 1, 60, 60, 96, 0, 0xf7]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed-tuning.mid");
    let voice = vec![common::strike(1080, 60), common::release(1440, 60)];
    for tracks in [
        vec![vec![(240, SCALE)], vec![(480, SINGLE)]],
        vec![vec![(480, SINGLE)], vec![(240, SCALE)]],
    ] {
        passage_case(&path, &[tracks, vec![voice.clone()]].concat());
        let error = battuta::Take::read(&path)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .unwrap_err();
        assert!(matches!(error, battuta::Error::PassageWouldLoseSysExOrder {
            sysex_track: 1, other_track: 2, sysex_tick, other_tick, against: battuta::SysExOrderAgainst::Tuning,
        } if sysex_tick != other_tick && sysex_tick + other_tick == 720));
    }
    for other in [SAME, OTHER_PROGRAM] {
        passage_case(
            &path,
            &[vec![(240, SCALE)], vec![(480, other)], voice.clone()],
        );
        assert!(battuta::Take::read(&path)
            .unwrap()
            .passage("2:2".parse().unwrap())
            .is_ok());
    }
    passage_case(&path, &[vec![(240, SCALE), (480, SINGLE)], voice]);
    let bytes = cut_passage(&path, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        &events_at_ticks(&smf.tracks[1])[..2],
        &[(0, SCALE), (0, SINGLE)]
    );
}

#[test]
fn both_audition_commands_explain_padding_and_trailing_silence() {
    for command in ["play", "render"] {
        let help = common::human_output(&[command, "--help"]);
        assert!(help.contains("padded to the end of the bar"), "{help}");
        assert!(help.contains("trailing silence"), "{help}");
        assert!(help.contains("whole Take to compare"), "{help}");
    }
}

const FOUR_FOUR: Event = (
    0,
    TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
);
const END_OF_TRACK: TrackEventKind<'static> = TrackEventKind::Meta(MetaMessage::EndOfTrack);

#[test]
fn a_strike_at_tick_zero_still_needs_one_opening_time_signature() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opening-and-end.mid");
    let opening = vec![FOUR_FOUR, (0, END_OF_TRACK)];
    let voice = vec![
        common::strike(0, 60),
        common::release(0, 60),
        (0, END_OF_TRACK),
    ];
    write_source(&path, PPQ, vec![opening.clone(), voice.clone()]);
    let info = common::info_json(&path);
    assert_eq!(info["length_ticks"], 0);
    assert_eq!(info["length_bars"], 1);
    let selected =
        common::human_output(&["inspect", path.to_str().unwrap(), "--bars", "1:1", "--json"]);
    let selected: serde_json::Value = serde_json::from_str(&selected).unwrap();
    assert_eq!(selected["notes"].as_array().unwrap().len(), 1);
    assert_eq!(selected["notes"][0]["start"], 0);

    let conflicting = vec![
        (
            0,
            TrackEventKind::Meta(MetaMessage::TimeSignature(3, 2, 24, 8)),
        ),
        (0, END_OF_TRACK),
    ];
    write_source(&path, PPQ, vec![opening, conflicting, voice]);
    let info = common::info_json(&path);
    assert_eq!(info["length_ticks"], 0);
    assert!(info["time_signature"].is_null());
    assert!(info["length_bars"].is_null());
    mid()
        .arg("inspect")
        .arg(&path)
        .args(["--bars", "1:1"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("at tick 0"));
}

#[test]
fn a_strike_at_the_written_end_makes_its_bar_selectable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("strike-at-the-end.mid");
    let opening = [
        FOUR_FOUR,
        common::strike(240, 60),
        common::release(720, 60),
        common::control_change(1920, 11, 80),
    ];
    write_source(
        &path,
        PPQ,
        vec![[&opening[..], &[(1920, END_OF_TRACK)]].concat()],
    );
    assert_eq!(common::info_json(&path)["length_bars"], 1);
    mid()
        .arg("inspect")
        .arg(&path)
        .args(["--bars", "2:2"])
        .assert()
        .failure();

    let last_events = [common::strike(1920, 64), common::release(1920, 64)];
    write_source(
        &path,
        PPQ,
        vec![[&opening[..], &last_events[..], &[(1920, END_OF_TRACK)]].concat()],
    );
    let info = common::info_json(&path);
    assert_eq!(info["length_ticks"], 1920);
    assert_eq!(info["length_bars"], 2);

    for (bars, tick, pitch) in [("1:1", 240, 60), ("2:2", 1920, 64)] {
        let listing =
            common::human_output(&["inspect", path.to_str().unwrap(), "--bars", bars, "--json"]);
        let listing: serde_json::Value = serde_json::from_str(&listing).unwrap();
        let notes = listing["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["start"], tick);
        assert_eq!(notes[0]["pitch"], pitch);
    }

    let bytes = play_passage(&path, "2:2", dir.path());
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        events_at_ticks(&smf.tracks[0]),
        [
            FOUR_FOUR,
            common::control_change(0, 11, 80),
            common::strike(0, 64),
            common::release(0, 64),
            (1920, END_OF_TRACK),
        ]
    );
}

#[test]
fn the_last_tick_is_selected_inside_its_bar_and_the_handoff_keeps_the_whole_bar() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("last-tick.mid");
    let mut events = vec![FOUR_FOUR];
    for gap in 1..=16 {
        events.push((
            gap * 0x0fff_ffff,
            TrackEventKind::Meta(MetaMessage::Text(b"")),
        ));
    }
    events.extend([
        common::control_change(u32::MAX, 11, 80),
        common::strike(u32::MAX, 60),
        common::release(u32::MAX, 60),
        (u32::MAX, END_OF_TRACK),
    ]);
    let take = write_source(&path, PPQ, vec![events]);
    assert_eq!(common::info_json(&take)["length_bars"], 2_236_963);
    let output = mid()
        .arg("inspect")
        .arg(&take)
        .args(["--bars", "2236963:2236963", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let listing: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(listing["notes"].as_array().unwrap().len(), 1);
    assert_eq!(listing["notes"][0]["start"], u32::MAX);
    assert_eq!(listing["stated_controllers"][0]["tick"], u32::MAX);

    let bytes = play_passage(&take, "2236963:2236963", dir.path());
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        events_at_ticks(&smf.tracks[0]),
        [
            FOUR_FOUR,
            (240, TrackEventKind::Meta(MetaMessage::Text(b""))),
            common::control_change(255, 11, 80),
            common::strike(255, 60),
            common::release(255, 60),
            (1920, END_OF_TRACK),
        ]
    );
}

#[test]
fn the_largest_tick_can_start_bar_4294967296() {
    const LAST_BAR: &str = "4294967296:4294967296";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one-tick-bars.mid");
    let signature = (
        0,
        TrackEventKind::Meta(MetaMessage::TimeSignature(1, 2, 24, 8)),
    );
    let mut events = vec![signature];
    for gap in 1..=16 {
        events.push((
            gap * 0x0fff_ffff,
            TrackEventKind::Meta(MetaMessage::Text(b"")),
        ));
    }
    events.push(common::control_change(u32::MAX, 11, 80));
    write_source(
        &path,
        1,
        vec![[&events[..], &[(u32::MAX, END_OF_TRACK)]].concat()],
    );
    let report = common::info_json(&path);
    assert_eq!(report["length_bars"], u32::MAX);
    assert!(report.get("exact_length_bars").is_none());
    mid()
        .arg("inspect")
        .arg(&path)
        .args(["--bars", LAST_BAR])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "4294967295 Bars long, so there is no Bar 4294967296 to select",
        ));

    events.extend([
        common::strike(u32::MAX, 60),
        common::release(u32::MAX, 60),
        (u32::MAX, END_OF_TRACK),
    ]);
    write_source(&path, 1, vec![events]);
    let report = common::info_json(&path);
    assert_eq!(report["length_ticks"], u32::MAX);
    assert!(report["length_bars"].is_null());
    assert_eq!(report["exact_length_bars"], 4_294_967_296u64);
    let name = path.to_str().unwrap();
    let summary = common::human_output(&["info", name]);
    assert!(
        summary.contains("4294967295 ticks (4294967296 bars)"),
        "{summary}"
    );
    let listing = common::human_output(&["inspect", name, "--bars", LAST_BAR, "--json"]);
    let listing: serde_json::Value = serde_json::from_str(&listing).unwrap();
    assert_eq!(listing["notes"].as_array().unwrap().len(), 1);
    assert_eq!(listing["notes"][0]["start"], u32::MAX);
    assert_eq!(listing["stated_controllers"][0]["tick"], u32::MAX);

    let bytes = play_passage(&path, LAST_BAR, dir.path());
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        events_at_ticks(&smf.tracks[0]),
        [
            signature,
            common::control_change(0, 11, 80),
            common::strike(0, 60),
            common::release(0, 60),
            (1, END_OF_TRACK),
        ]
    );
}

#[test]
fn an_empty_track_keeps_its_short_end_in_a_long_passage() {
    let dir = tempfile::tempdir().unwrap();
    let end = 268_435_456;
    let voice = vec![
        FOUR_FOUR,
        common::strike(0, 60),
        common::release(8_192_000, 60),
        (end, END_OF_TRACK),
    ];
    let take = write_source(
        &dir.path().join("short-track.mid"),
        16384,
        vec![voice.clone(), vec![(0, END_OF_TRACK)]],
    );
    let bytes = cut_passage(&take, "1:4096");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(events_at_ticks(&smf.tracks[0]), voice);
    assert_eq!(events_at_ticks(&smf.tracks[1]), [(0, END_OF_TRACK)]);
}

#[test]
fn padding_does_not_extend_a_voice_the_take_ends() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("open-damper.mid");
    let mut events = vec![
        FOUR_FOUR,
        common::strike(120, 60),
        common::control_change(240, 64, 127),
        common::release(480, 60),
    ];
    write_source(
        &path,
        PPQ,
        vec![[events.clone(), vec![(960, END_OF_TRACK)]].concat()],
    );
    let error = battuta::Take::read(&path)
        .unwrap()
        .passage("1:1".parse().unwrap())
        .unwrap_err()
        .to_string();
    for phrase in ["padding", "pedal", "track 0", "tick 120", "tick 960"] {
        assert!(error.contains(phrase), "{error}");
    }
    events.extend([common::control_change(720, 64, 0), (960, END_OF_TRACK)]);
    write_source(&path, PPQ, vec![events.clone()]);
    let bytes = play_passage(&path, "1:1", dir.path());
    let smf = midly::Smf::parse(&bytes).unwrap();
    *events.last_mut().unwrap() = (1920, END_OF_TRACK);
    assert_eq!(events_at_ticks(&smf.tracks[0]), events);
}

#[test]
fn play_and_render_carry_the_release_and_disclose_the_omitted_restrike() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("omitted.mid");
    let fake = fake_fluidsynth(dir.path());
    std::fs::write(&fake.renders, common::wave(&[0; 4])).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let written_release = TrackEventKind::Midi {
        channel: 0.into(),
        message: MidiMessage::NoteOff {
            key: 60.into(),
            vel: 17.into(),
        },
    };
    let release = vec![
        vec![common::strike(720, 60), (1120, written_release)],
        vec![common::strike(1050, 60), common::release(1440, 60)],
    ];
    let restrike = vec![vec![
        common::strike(1600, 60),
        common::strike(2160, 60),
        common::release(3000, 60),
        common::release(3240, 60),
    ]];
    let other_pitch = vec![
        vec![common::strike(720, 59), common::release(1120, 59)],
        release[1].clone(),
    ];
    let before_strike = vec![
        vec![common::strike(720, 60), common::release(990, 60)],
        release[1].clone(),
    ];
    let other_channel = vec![vec![
        common::strike(1600, 60),
        common::strike_on(1, 2160, 60),
        common::release(3000, 60),
        common::release_on(1, 3240, 60),
    ]];
    let bar_two_notes = vec![common::strike(90, 60), common::release(480, 60)];
    let bar_two_tail = vec![common::strike(640, 60), common::release(2040, 60)];
    for (tracks, overlap, events) in [
        (
            release,
            None,
            vec![bar_two_notes[0], (160, written_release), bar_two_notes[1]],
        ),
        (
            restrike,
            Some((2160, "t1:c0:p60:s1600:n0", "t1:c0:p60:s2160:n0")),
            bar_two_tail.clone(),
        ),
        (other_pitch, None, bar_two_notes.clone()),
        (before_strike, None, bar_two_notes),
        (other_channel, None, bar_two_tail),
    ] {
        passage_case(&path, &tracks);
        for command in ["play", "render"] {
            let mut run = mid();
            run.arg(command)
                .arg(&path)
                .args(["--bars", "2:2", "--rig"])
                .arg(&rig)
                .arg("--json")
                .env("PATH", &fake.dir);
            if command == "render" {
                run.arg("-o").arg(dir.path().join("excerpt.wav"));
            }
            let output = run.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            let bytes = std::fs::read(&fake.handed).unwrap();
            let handed = midly::Smf::parse(&bytes).unwrap();
            let notes: Vec<_> = events_at_ticks(&handed.tracks[0])
                .into_iter()
                .filter(|(_, kind)| {
                    matches!(
                        kind,
                        TrackEventKind::Midi {
                            message: MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. },
                            ..
                        }
                    )
                })
                .collect();
            assert_eq!(notes, events);
            if let Some((tick, kept, omitted)) = overlap {
                assert_eq!(
                    json["passage_note_overlaps"],
                    serde_json::json!([{
                        "event": "strike", "tick": tick, "kept_note": kept, "omitted_note": omitted,
                    }])
                );
                assert!(
                    stderr.contains(&format!("omits the strike at tick {tick}")),
                    "{stderr}"
                );
            } else {
                assert!(json.get("passage_note_overlaps").is_none());
                assert!(!stderr.contains("omits the"), "{stderr}");
            }
        }
    }
}

/// #162: a key the damper still sustains is a held key for a restrike (#136).
#[test]
fn an_omitted_restrike_of_a_key_a_pedal_sustains_is_disclosed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pedal.mid");
    let fake = fake_fluidsynth(dir.path());
    std::fs::write(&fake.renders, common::wave(&[0; 4])).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let first = [common::strike(100, 60), common::release(400, 60)];
    let pedal = |down, up| {
        [
            common::control_change(down, 64, 127),
            common::control_change(up, 64, 0),
        ]
    };
    let restrike = |channel| {
        [
            common::strike_on(channel, 1200, 60),
            common::release_on(channel, 1400, 60),
        ]
    };
    let overlap = serde_json::json!([{
        "event": "strike", "tick": 1200,
        "kept_note": "t1:c0:p60:s100:n0", "omitted_note": "t1:c0:p60:s1200:n0",
    }]);
    let lift = |tick| common::control_change(tick, 64, 0);
    let down = common::control_change(50, 64, 127);
    for (tracks, expected) in [
        (
            vec![[&first[..], &pedal(50, 1500)[..], &restrike(0)[..]].concat()],
            Some(overlap.clone()),
        ),
        // The pedal is up before the restrike.
        (
            vec![[&first[..], &pedal(50, 1100)[..], &restrike(0)[..]].concat()],
            None,
        ),
        // No pedal.
        (vec![[&first[..], &restrike(0)[..]].concat()], None),
        // Another channel.
        (
            vec![[&first[..], &pedal(50, 1500)[..], &restrike(1)[..]].concat()],
            None,
        ),
        // One track, one Tick: the lift written first has ended the voice.
        (
            vec![[&first[..], &[down, lift(1200)][..], &restrike(0)[..]].concat()],
            None,
        ),
        // The lift written after the restrike has not.
        (
            vec![[&first[..], &[down][..], &restrike(0)[..], &[lift(1200)][..]].concat()],
            Some(overlap.clone()),
        ),
        // Another track's lift at that Tick is unranked against the restrike.
        (
            vec![
                [&first[..], &restrike(0)[..]].concat(),
                vec![down, lift(1200)],
            ],
            Some(overlap),
        ),
        // The same layout, the restrike one Tick later.
        (
            vec![
                [
                    &first[..],
                    &[common::strike(1201, 60), common::release(1400, 60)][..],
                ]
                .concat(),
                vec![down, lift(1200)],
            ],
            None,
        ),
    ] {
        passage_case(&path, &tracks);
        let output = mid()
            .args(["render"])
            .arg(&path)
            .args(["--bars", "1:1", "--rig"])
            .arg(&rig)
            .arg("--json")
            .arg("-o")
            .arg(dir.path().join("excerpt.wav"))
            .env("PATH", &fake.dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        match expected {
            Some(expected) => assert_eq!(json["passage_note_overlaps"], expected),
            None => assert!(json.get("passage_note_overlaps").is_none(), "{json}"),
        }
    }
}

#[test]
fn a_passage_checks_tuning_values_only_where_targets_overlap() {
    const FLAT: [u8; 20] = [
        0x7f, 0x7f, 8, 8, 0, 0, 1, 14, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    const SHARP_OTHER_CHANNEL: [u8; 20] = {
        let mut tuning = FLAT;
        tuning[6] = 2;
        tuning[7] = 114;
        tuning
    };
    const FLAT_HIGH_RESOLUTION: [u8; 32] = [
        0x7f, 0x7f, 8, 9, 0, 0, 1, 32, 0, 64, 0, 64, 0, 64, 0, 64, 0, 64, 0, 64, 0, 64, 0, 64, 0,
        64, 0, 64, 0, 64, 0, 0xf7,
    ];
    const SHARP_HIGH_RESOLUTION: [u8; 32] = {
        let mut tuning = FLAT_HIGH_RESOLUTION;
        tuning[7] = 96;
        tuning
    };
    let dir = tempfile::tempdir().unwrap();
    for (other, safe) in [
        (SHARP_OTHER_CHANNEL.as_slice(), true),
        (FLAT_HIGH_RESOLUTION.as_slice(), true),
        (SHARP_HIGH_RESOLUTION.as_slice(), false),
    ] {
        let take = passage_case(
            &dir.path().join("tuning-address.mid"),
            &[
                vec![(240, TrackEventKind::SysEx(&FLAT))],
                vec![(480, TrackEventKind::SysEx(other))],
                vec![common::strike(960, 60), common::release(1440, 60)],
            ],
        );
        let result = battuta::Take::read(&take)
            .unwrap()
            .passage("2:2".parse().unwrap());
        assert_eq!(result.is_ok(), safe, "{result:?}");
    }
}

#[test]
fn a_passage_carries_tempo_and_state_until_the_kept_notes_stop_sounding() {
    let dir = tempfile::tempdir().unwrap();
    let take = passage_case(
        &dir.path().join("damper-tail.mid"),
        &[
            vec![
                common::tempo(2040, 250_000),
                common::tempo(2160, 1_000_000),
                common::tempo(2161, 500_000),
            ],
            vec![
                common::control_change(1760, 64, 127),
                common::control_change(2100, 64, 64),
                common::control_change(2160, 64, 5),
            ],
            vec![
                common::strike(1680, 60),
                common::release(1920, 60),
                common::strike(1920, 62),
                common::release(2280, 62),
            ],
        ],
    );
    let bytes = cut_passage(&take, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    let end = (1200, TrackEventKind::Meta(MetaMessage::EndOfTrack));
    assert_eq!(
        events_at_ticks(&smf.tracks[1]),
        vec![
            common::tempo(1080, 250_000),
            common::tempo(1200, 1_000_000),
            end
        ],
    );
    assert_eq!(
        events_at_ticks(&smf.tracks[2]),
        vec![
            common::control_change(800, 64, 127),
            common::control_change(1140, 64, 64),
            common::control_change(1200, 64, 5),
            end,
        ],
    );
    assert_eq!(
        events_at_ticks(&smf.tracks[3]),
        vec![
            common::strike(720, 60),
            common::release(960, 60),
            (960, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ],
    );
}

#[test]
fn a_pedal_that_never_lifts_carries_the_take_to_its_written_end() {
    let dir = tempfile::tempdir().unwrap();
    let take = passage_case(
        &dir.path().join("no-lift.mid"),
        &[
            vec![
                common::strike(1600, 60),
                common::control_change(1680, 64, 127),
                common::release(1750, 60),
            ],
            vec![common::strike(2100, 72), common::release(3000, 72)],
        ],
    );
    let bytes = cut_passage(&take, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(
        events_at_ticks(&smf.tracks[2]),
        vec![(2040, TrackEventKind::Meta(MetaMessage::EndOfTrack))],
    );
}

#[test]
fn a_cut_ends_held_sound_and_all_notes_off_obeys_the_pedals() {
    let dir = tempfile::tempdir().unwrap();
    for pedal in [64, 66] {
        for (mode, end) in [(120, 2040), (121, 2040), (123, 2160), (127, 2160)] {
            let path = passage_case(
                &dir.path().join("pedal-mode.mid"),
                &[vec![
                    common::strike(1600, 60),
                    common::control_change(1680, pedal, 127),
                    common::release(1750, 60),
                    common::control_change(2040, mode, 0),
                    common::control_change(2160, pedal, 0),
                ]],
            );
            let bytes = cut_passage(&path, "2:2");
            let smf = midly::Smf::parse(&bytes).unwrap();
            let events = events_at_ticks(&smf.tracks[1]);
            assert_eq!(
                events[events.len() - 2],
                if end == 2040 {
                    common::control_change(1080, mode, 0)
                } else {
                    common::control_change(1200, pedal, 0)
                },
                "pedal {pedal}; mode {mode}",
            );
            assert_eq!(events.last().unwrap().0, end - 960);
        }
    }
}

#[test]
fn a_sostenuto_pedal_latches_only_notes_held_when_it_goes_down() {
    let dir = tempfile::tempdir().unwrap();
    let path = passage_case(
        &dir.path().join("sostenuto-already-down.mid"),
        &[vec![
            common::control_change(1600, 66, 127),
            common::strike(1680, 60),
            common::control_change(1720, 66, 127),
            common::release(1750, 60),
            common::control_change(2160, 66, 0),
        ]],
    );
    let bytes = cut_passage(&path, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    let events = events_at_ticks(&smf.tracks[1]);
    assert_eq!(events[events.len() - 2], common::release(790, 60));
    assert_eq!(events.last().unwrap().0, 960);
}

#[test]
fn a_source_pedal_release_collision_keeps_the_possible_held_tail() {
    let dir = tempfile::tempdir().unwrap();
    let pedals = vec![
        common::control_change(1750, 64, 127),
        common::control_change(2160, 64, 0),
    ];
    let notes = vec![common::strike(1680, 60), common::release(1750, 60)];
    for tracks in [
        vec![notes.clone(), pedals.clone()],
        vec![pedals.clone(), notes.clone()],
    ] {
        let path = passage_case(&dir.path().join("unranked-pedal.mid"), &tracks);
        let bytes = cut_passage(&path, "2:2");
        let smf = midly::Smf::parse(&bytes).unwrap();
        assert_eq!(
            smf.tracks
                .iter()
                .map(|track| events_at_ticks(track).last().unwrap().0)
                .max(),
            Some(1200),
        );
    }

    let path = passage_case(
        &dir.path().join("ranked-pedal.mid"),
        &[notes.into_iter().chain(pedals).collect()],
    );
    let bytes = cut_passage(&path, "2:2");
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(events_at_ticks(&smf.tracks[1]).last().unwrap().0, 960);
}

#[test]
fn an_unranked_pedal_lift_does_not_reorder_the_notes_own_track() {
    let dir = tempfile::tempdir().unwrap();
    let notes = vec![
        common::strike(1680, 60),
        common::release(2100, 60),
        common::control_change(2100, 64, 127),
        common::tempo(2200, 1_000_000),
        (2600, TrackEventKind::Meta(MetaMessage::Marker(b"Take end"))),
    ];
    let lift = vec![common::control_change(2100, 64, 0)];
    // The pedal starts up, and the only pedal-down follows the release by
    // Rank. The other track can lift it anywhere without catching the note.
    for tracks in [vec![notes.clone(), lift.clone()], vec![lift, notes]] {
        let path = passage_case(&dir.path().join("ranked-release.mid"), &tracks);
        let bytes = cut_passage(&path, "2:2");
        let smf = midly::Smf::parse(&bytes).unwrap();
        let events: Vec<_> = smf
            .tracks
            .iter()
            .flat_map(|track| events_at_ticks(track))
            .collect();
        assert_eq!(events.iter().map(|&(tick, _)| tick).max(), Some(1140));
        assert!(!events
            .iter()
            .any(|(_, kind)| matches!(kind, TrackEventKind::Meta(MetaMessage::Tempo(_)))));
    }
}

#[test]
fn the_opening_keeps_single_note_tuning_with_the_strike_on_its_selected_table() {
    const TABLE_3: TrackEventKind<'static> =
        TrackEventKind::SysEx(&[0x7e, 0x7f, 8, 7, 2, 3, 1, 75, 75, 64, 0, 0xf7]);
    const TABLE_4: TrackEventKind<'static> =
        TrackEventKind::SysEx(&[0x7e, 0x7f, 8, 7, 2, 4, 1, 75, 75, 64, 0, 0xf7]);
    let mut voice = vec![midi_port(0, 1)];
    let cc = common::control_change;
    voice.extend([
        cc(0, 101, 0),
        cc(0, 100, 4),
        cc(0, 6, 2),
        cc(1, 100, 3),
        cc(1, 6, 3),
        common::strike(BAR_2, 75),
        common::release(BAR_2 + 120, 75),
    ]);

    for (table, port, same_track, refuses) in [
        (TABLE_3, 1, false, true),
        (TABLE_4, 1, false, false),
        (TABLE_3, 2, false, false),
        (TABLE_3, 1, true, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let take = dir.path().join("table.mid");
        let write = (BAR_2 - 120, table);
        let tracks = if same_track {
            vec![[voice.clone(), vec![write]].concat()]
        } else {
            vec![voice.clone(), vec![midi_port(0, port), write]]
        };
        passage_case(&take, &tracks);
        for command in ["play", "render"] {
            let run = tempfile::tempdir().unwrap();
            let (output, fake, wav) = run_passage(command, "2:2", &take, run.path());
            if refuses {
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(!output.status.success(), "{command}: {output:?}");
                assert!(
                    stderr.contains(&format!("tick {} on track 2", BAR_2 - 120)),
                    "{stderr}"
                );
                assert!(
                    stderr.contains(&format!("tick {BAR_2} on track 1")),
                    "{stderr}"
                );
                assert!(!fake.handed.exists() && !wav.exists());
            } else {
                assert!(output.status.success(), "{command}: {output:?}");
                let bytes = std::fs::read(&fake.handed).unwrap();
                let smf = midly::Smf::parse(&bytes).unwrap();
                let events = events_at_ticks(&smf.tracks[0]);
                assert!(events.contains(&(0, table)));
                assert!(events.contains(&common::strike(0, 75)));
            }
        }
    }
}

#[test]
fn the_opening_refuses_both_cross_track_orders_of_a_non_realtime_return_to_zero() {
    const BASE: [u8; 20] = [
        0x7e, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    const RAISE: [u8; 20] = {
        let mut bytes = BASE;
        bytes[0] = 0x7f;
        bytes[7 + 3] = 114;
        bytes
    };
    const REALTIME: [u8; 20] = {
        let mut bytes = BASE;
        bytes[0] = 0x7f;
        bytes
    };
    let voice = vec![common::strike(BAR_2, 75), common::release(BAR_2 + 120, 75)];
    for (raise, restore, refuses) in [
        (true, &BASE, true),
        (true, &REALTIME, false),
        (false, &BASE, false),
    ] {
        let restore = TrackEventKind::SysEx(restore);
        let mut writes = vec![(BAR_2 - 120, restore)];
        if raise {
            writes.insert(0, (BAR_2 - 240, TrackEventKind::SysEx(&RAISE)));
        }
        for tuning_first in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let take = dir.path().join("restore.mid");
            let mut tracks = [writes.clone(), voice.clone()];
            if !tuning_first {
                tracks.swap(0, 1);
            }
            passage_case(&take, &tracks);
            let (output, fake, _) = run_passage("play", "2:2", &take, dir.path());
            if refuses {
                let (writer, strike) = if tuning_first { (1, 2) } else { (2, 1) };
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(!output.status.success(), "{output:?}");
                assert!(
                    stderr.contains(&format!("tick {} on track {writer}", BAR_2 - 120)),
                    "{stderr}"
                );
                assert!(
                    stderr.contains(&format!("tick {BAR_2} on track {strike}")),
                    "{stderr}"
                );
                assert!(!fake.handed.exists());
            } else {
                assert!(output.status.success(), "{output:?}");
                let bytes = std::fs::read(&fake.handed).unwrap();
                let smf = midly::Smf::parse(&bytes).unwrap();
                let events = events_at_ticks(&smf.tracks[0]);
                assert!(events.contains(&(0, restore)));
                assert!(events.contains(&common::strike(0, 75)));
            }
        }
    }
}
