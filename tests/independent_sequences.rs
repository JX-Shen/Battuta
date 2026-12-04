//! Format 2 has one local timeline per track (#138).

mod common;

use battuta::{Error, Take};
use common::{event_stream, mid, program_change, tempo};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

type Event = (u32, TrackEventKind<'static>);

fn write_take(path: PathBuf, format: Format, tracks: &[&[Event]]) -> PathBuf {
    Smf {
        header: Header::new(format, Timing::Metrical(480.into())),
        tracks: tracks
            .iter()
            .map(|events| {
                let mut previous = 0;
                events
                    .iter()
                    .map(|&(tick, kind)| {
                        let delta = (tick - previous).into();
                        previous = tick;
                        TrackEvent { delta, kind }
                    })
                    .collect()
            })
            .collect(),
    }
    .save(&path)
    .unwrap();
    path
}

fn meta(tick: u32, message: MetaMessage<'static>) -> Event {
    (tick, TrackEventKind::Meta(message))
}

fn midi(tick: u32, message: MidiMessage) -> Event {
    (
        tick,
        TrackEventKind::Midi {
            channel: 0.into(),
            message,
        },
    )
}

fn strike(tick: u32, pitch: u8, velocity: u8) -> Event {
    midi(
        tick,
        MidiMessage::NoteOn {
            key: pitch.into(),
            vel: velocity.into(),
        },
    )
}

fn release(tick: u32, pitch: u8) -> Event {
    midi(
        tick,
        MidiMessage::NoteOff {
            key: pitch.into(),
            vel: 0.into(),
        },
    )
}

fn inspect_bars(path: &Path) -> std::process::Output {
    mid()
        .arg("inspect")
        .arg(path)
        .args(["--bars", "2:2", "--json"])
        .output()
        .unwrap()
}

#[test]
fn bars_require_a_shared_timeline_even_when_sequences_state_the_same_signature() {
    let dir = tempfile::tempdir().unwrap();
    let bar_two = |pitch| {
        [
            meta(0, MetaMessage::TimeSignature(4, 2, 24, 8)),
            strike(1920, pitch, 90),
            release(2040, pitch),
            meta(2050, MetaMessage::EndOfTrack),
        ]
    };
    let first = bar_two(60);
    let second = bar_two(64);
    let path = write_take(
        dir.path().join("independent.mid"),
        Format::Sequential,
        &[&first, &second],
    );
    let bars = "2:2".parse().unwrap();
    let take = Take::read(&path).unwrap();
    assert!(matches!(
        take.tick_span(bars),
        Err(Error::NoSharedTimeline { .. })
    ));
    assert!(matches!(
        take.passage(bars),
        Err(Error::NoSharedTimeline { .. })
    ));
    assert!(take.bar_lines().is_none());
    let output = inspect_bars(&path);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("without a shared timeline"));

    for (format, tracks) in [
        (Format::Parallel, vec![first.as_slice(), second.as_slice()]),
        (Format::SingleTrack, vec![first.as_slice()]),
    ] {
        let path = write_take(dir.path().join("shared.mid"), format, &tracks);
        let take = Take::read(&path).unwrap();
        let span = take.tick_span(bars).unwrap();
        assert_eq!((span.start, span.end), (1920, 3840), "{format:?}");
        assert!(take.passage(bars).is_ok(), "{format:?}");
        let output = inspect_bars(&path);
        assert!(output.status.success(), "{output:?}");
        let listing: Value = serde_json::from_slice(&output.stdout).unwrap();
        let ids: Vec<_> = listing["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| note["id"].clone())
            .collect();
        let expected = if format == Format::Parallel {
            vec![json!("t0:c0:p60:s1920:n0"), json!("t1:c0:p64:s1920:n0")]
        } else {
            vec![json!("t0:c0:p60:s1920:n0")]
        };
        assert_eq!(ids, expected, "{format:?}");
    }
}

fn apply_edit(before: &Path, edits: &Path, output: &Path) -> std::process::Output {
    mid()
        .arg("apply")
        .args([before, edits])
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

fn derive_edit(before: &Path, after: &Path, output: &Path) -> std::process::Output {
    mid()
        .arg("derive")
        .args([before, after])
        .arg("-o")
        .arg(output)
        .arg("--json")
        .output()
        .unwrap()
}

fn assert_replays(before: &Path, after: &Path, edits: &Path, scratch: &Path) {
    let applied = scratch.join("applied.mid");
    let output = apply_edit(before, edits, &applied);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(event_stream(&applied), event_stream(after));
    assert_derived_replays(before, after, scratch);
}

fn assert_derived_replays(before: &Path, after: &Path, scratch: &Path) {
    let derived = scratch.join("derived.json");
    let result = derive_edit(before, after, &derived);
    assert!(result.status.success(), "{result:?}");
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(receipt["replay"]["kind"], "event_for_event");
    let replayed = scratch.join("replayed.mid");
    let output = apply_edit(before, &derived, &replayed);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(event_stream(&replayed), event_stream(after));
}

#[test]
fn changing_one_sequences_tempo_does_not_conflict_with_another() {
    let dir = tempfile::tempdir().unwrap();
    let edits = common::edit_set(
        dir.path(),
        "tempo",
        r#"{"kind":"set_tempo","track":0,"tick":0,"micros_per_quarter":400000}"#,
    );
    let end = meta(120, MetaMessage::EndOfTrack);
    let original = [tempo(0, 500_000), end];
    let changed = [tempo(0, 400_000), end];
    for format in [Format::Sequential, Format::Parallel, Format::SingleTrack] {
        let folder = dir.path().join(format!("{format:?}"));
        std::fs::create_dir(&folder).unwrap();
        let tracks = |first| {
            let mut tracks: Vec<&[Event]> = vec![first];
            if format != Format::SingleTrack {
                tracks.push(&original);
            }
            tracks
        };
        let before = write_take(folder.join("before.mid"), format, &tracks(&original));
        let after = write_take(folder.join("after.mid"), format, &tracks(&changed));

        if format == Format::Parallel {
            let applied = folder.join("applied.mid");
            let result = apply_edit(&before, &edits, &applied);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            assert!(String::from_utf8_lossy(&result.stderr).contains("conflicting tempo"));
            assert!(!applied.exists());
            let derived = folder.join("derived.json");
            let result = derive_edit(&before, &after, &derived);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            let report: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(report["refusal"][0]["kind"], "unranked");
            assert!(!derived.exists());
        } else {
            assert_replays(&before, &after, &edits, &folder);
        }
    }
}

#[test]
fn a_program_in_another_sequence_cannot_block_an_edit_to_a_strike() {
    let dir = tempfile::tempdir().unwrap();
    let program = [program_change(10, 7), meta(120, MetaMessage::EndOfTrack)];
    let voice = |tick, velocity| {
        [
            strike(tick, 60, velocity),
            release(tick + 60, 60),
            meta(120, MetaMessage::EndOfTrack),
        ]
    };
    let original = voice(10, 90);
    let changed = voice(10, 72);
    let earlier = voice(9, 90);

    for format in [Format::Sequential, Format::Parallel, Format::SingleTrack] {
        let folder = dir.path().join(format!("{format:?}"));
        std::fs::create_dir(&folder).unwrap();
        let track = usize::from(format != Format::SingleTrack);
        let tracks = |voice| {
            if format == Format::SingleTrack {
                vec![voice]
            } else {
                vec![program.as_slice(), voice]
            }
        };
        let before = write_take(folder.join("before.mid"), format, &tracks(&original));
        let after = write_take(folder.join("after.mid"), format, &tracks(&changed));
        let set = folder.join("velocity.json");
        std::fs::write(
            &set,
            json!({"edits":[{
                "kind":"set_velocity", "id":format!("t{track}:c0:p60:s10:n0"), "velocity":72,
            }]})
            .to_string(),
        )
        .unwrap();
        assert_replays(&before, &after, &set, &folder);

        let before = write_take(folder.join("earlier.mid"), format, &tracks(&earlier));
        std::fs::write(
            &set,
            json!({"edits":[{
                "kind":"move_note", "id":format!("t{track}:c0:p60:s9:n0"), "delta_ticks":1,
            }]})
            .to_string(),
        )
        .unwrap();
        let out = folder.join("moved.mid");
        let result = apply_edit(&before, &set, &out);
        if format == Format::Parallel {
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            assert!(String::from_utf8_lossy(&result.stderr).contains("leaves a program"));
            assert!(!out.exists());
        } else {
            assert!(result.status.success(), "{result:?}");
            let expected = write_take(
                folder.join("moved-expected.mid"),
                format,
                &tracks(&original),
            );
            assert_eq!(event_stream(&out), event_stream(&expected));
        }
    }
}

#[test]
fn derive_refuses_to_exchange_independent_sequences_that_differ_only_in_tempo() {
    let dir = tempfile::tempdir().unwrap();
    let sequence = |tick| {
        [
            tempo(0, 500_000),
            tempo(tick, 400_000),
            strike(50, 60, 90),
            release(70, 60),
            meta(120, MetaMessage::EndOfTrack),
        ]
    };
    let first = sequence(10);
    let second = sequence(20);
    for format in [Format::Sequential, Format::Parallel, Format::SingleTrack] {
        let folder = dir.path().join(format!("{format:?}"));
        std::fs::create_dir(&folder).unwrap();
        let tracks = |first, second| {
            if format == Format::SingleTrack {
                vec![first]
            } else {
                vec![first, second]
            }
        };
        let before = write_take(
            folder.join("before.mid"),
            format,
            &tracks(first.as_slice(), second.as_slice()),
        );
        let after = write_take(
            folder.join("after.mid"),
            format,
            &tracks(second.as_slice(), first.as_slice()),
        );
        if format == Format::Sequential {
            let edits = folder.join("refused.json");
            let result = derive_edit(&before, &after, &edits);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            let report: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(
                report["refusal"],
                json!([
                    {"kind":"track_structure", "track":0, "tick":null},
                    {"kind":"track_structure", "track":1, "tick":null},
                ])
            );
            assert!(!edits.exists());
        } else {
            assert_derived_replays(&before, &after, &folder);
        }
    }
}
