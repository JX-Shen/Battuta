//! Derivation is checked by replaying the output in a separate process and
//! reading both Takes with midly, independently of the library's comparison.

mod common;

use common::{build_note_event_take, mid};
use serde_json::{json, Value};
use std::path::Path;

fn derive(before: &Path, after: &Path, edits: &Path) -> Value {
    mid()
        .arg("derive")
        .args([before, after])
        .arg("-o")
        .arg(edits)
        .assert()
        .success();
    serde_json::from_slice(&std::fs::read(edits).unwrap()).unwrap()
}

#[test]
fn an_identical_take_derives_to_an_empty_edit_set() {
    let dir = tempfile::tempdir().unwrap();
    let take = build_note_event_take(
        &dir.path().join("take.mid"),
        &[vec![(0, 0x90, 60, 72), (240, 0x80, 60, 0)]],
    );
    let edits = dir.path().join("derived.json");
    assert_eq!(derive(&take, &take, &edits), json!({"edits": []}));
}

#[test]
fn stacked_notes_keep_the_input_identities_through_replay() {
    let dir = tempfile::tempdir().unwrap();
    let before = build_note_event_take(
        &dir.path().join("before.mid"),
        &[vec![
            (0, 0x90, 60, 45),
            (0, 0x90, 60, 70),
            (0, 0x90, 60, 90),
            (120, 0x80, 60, 0),
            (240, 0x80, 60, 0),
            (360, 0x80, 60, 0),
        ]],
    );
    let after = build_note_event_take(
        &dir.path().join("after.mid"),
        &[vec![
            (0, 0x90, 60, 45),
            (0, 0x90, 60, 100),
            (120, 0x80, 60, 0),
            (360, 0x80, 60, 0),
            (480, 0x90, 62, 60),
            (600, 0x80, 62, 0),
        ]],
    );
    let edits = dir.path().join("derived.json");
    let derived = derive(&before, &after, &edits);
    let repeat = dir.path().join("repeat.json");
    derive(&before, &after, &repeat);
    assert_eq!(
        std::fs::read(&edits).unwrap(),
        std::fs::read(&repeat).unwrap()
    );

    let actual = derived["edits"].as_array().unwrap();
    let expected = [
        json!({"kind": "delete_note", "id": "t0:c0:p60:s0:n1"}),
        json!({"kind": "set_velocity", "id": "t0:c0:p60:s0:n2", "velocity": 100}),
        json!({"kind": "add_note", "track": 0, "channel": 0, "pitch": 62,
            "start": 480, "duration": 120, "velocity": 60}),
    ];
    assert_eq!(actual.len(), expected.len());
    for edit in expected {
        assert!(actual.contains(&edit), "missing {edit}");
    }

    let replay = dir.path().join("replay.mid");
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(common::event_stream(&replay), common::event_stream(&after));
}

#[test]
fn unreachable_differences_are_located_without_replacing_the_output() {
    use common::{build_state_tracks, pitch_bend, program_change, release, strike, tempo};
    use midly::{MetaMessage, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![
            program_change(0, 12),
            strike(0, 60),
            release(120, 60),
            tempo(240, 500_000),
        ]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![
            strike(0, 60),
            program_change(0, 12),
            release(120, 60),
            tempo(240, 510_000),
            pitch_bend(360, 100),
            (480, Meta(MetaMessage::Text(b"cantabile"))),
        ]],
    );
    let output = dir.path().join("edits.json");
    std::fs::write(&output, "previous contents").unwrap();
    let command = mid()
        .arg("derive")
        .args([&before, &after])
        .arg("--json")
        .arg("-o")
        .arg(&output)
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&command.get_output().stdout).unwrap();
    assert_eq!(report["output"], Value::Null);
    assert_eq!(report["refusal"].as_array().unwrap().len(), 3, "{report}");
    for (kind, tick) in [("event_order", 0), ("bend", 360), ("text", 480)] {
        assert!(
            report["refusal"]
                .as_array()
                .unwrap()
                .contains(&json!({"kind": kind, "track": 0, "tick": tick})),
            "{report}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&output).unwrap(),
        "previous contents"
    );
}

#[test]
fn an_added_note_with_a_nonzero_release_velocity_is_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let before = build_note_event_take(&dir.path().join("before.mid"), &[vec![]]);
    let after = build_note_event_take(
        &dir.path().join("after.mid"),
        &[vec![(0, 0x90, 60, 72), (240, 0x80, 60, 17)]],
    );
    let output = dir.path().join("edits.json");
    let command = mid()
        .arg("derive")
        .args([&before, &after])
        .arg("--json")
        .arg("-o")
        .arg(&output)
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&command.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "release_velocity", "track": 0, "tick": 240}])
    );
    assert!(!output.exists());
}

#[test]
fn refused_zero_duration_additions_do_not_hide_the_reachable_state_edits() {
    use common::{build_state_tracks, control_change, program_change, release, strike, tempo};

    let dir = tempfile::tempdir().unwrap();
    let carried = [strike(0, 61), release(0, 61)];
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[carried
            .into_iter()
            .chain([
                program_change(10, 40),
                program_change(20, 40),
                control_change(30, 11, 40),
                tempo(40, 500_000),
            ])
            .collect()],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[carried
            .into_iter()
            .chain([
                program_change(10, 41),
                control_change(30, 11, 60),
                tempo(40, 600_000),
                strike(90, 60),
                release(90, 60),
                strike(100, 62),
                release(100, 62),
            ])
            .collect()],
    );
    let output = dir.path().join("edits.json");
    let refusal = mid()
        .arg("derive")
        .args([&before, &after])
        .arg("--json")
        .arg("-o")
        .arg(&output)
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([
            {"kind": "note", "track": 0, "tick": 90},
            {"kind": "note", "track": 0, "tick": 100},
            {"kind": "program", "track": 0, "tick": 20}
        ])
    );
    assert!(!output.exists());
}

#[test]
fn a_refused_note_does_not_hide_state_edits_that_need_other_note_edits() {
    use common::{build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![], vec![strike(0, 60), release(60, 60)]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[
            vec![program_change(0, 40)],
            vec![strike(90, 62), release(90, 62)],
        ],
    );
    let output = dir.path().join("edits.json");
    let refusal = mid()
        .arg("derive")
        .args([&before, &after])
        .arg("--json")
        .arg("-o")
        .arg(&output)
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "note", "track": 1, "tick": 90}])
    );
    assert!(!output.exists());
}

#[test]
fn derive_refuses_an_output_naming_either_input() {
    let dir = tempfile::tempdir().unwrap();
    let before = build_note_event_take(&dir.path().join("before.mid"), &[vec![]]);
    let after = build_note_event_take(&dir.path().join("after.mid"), &[vec![]]);
    let alias = dir.path().join("alias.mid");
    std::fs::hard_link(&after, &alias).unwrap();
    let a = std::fs::read(&before).unwrap();
    let b = std::fs::read(&after).unwrap();
    for path in [&before, &alias] {
        mid()
            .arg("derive")
            .args([&before, &after])
            .arg("-o")
            .arg(path)
            .assert()
            .failure();
    }
    assert_eq!(std::fs::read(&before).unwrap(), a);
    assert_eq!(std::fs::read(&after).unwrap(), b);
}

#[test]
fn invalid_track_ends_in_either_input_are_refused_before_replay() {
    use midly::{MetaMessage, TrackEvent, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let valid = build_note_event_take(
        &dir.path().join("valid.mid"),
        &[
            vec![(0, 0x90, 60, 72), (240, 0x80, 60, 0)],
            vec![(0, 0x90, 62, 72), (360, 0x80, 62, 0)],
            vec![(0, 0x90, 64, 72), (480, 0x80, 64, 0)],
        ],
    );
    let bytes = std::fs::read(&valid).unwrap();
    let mut malformed = midly::Smf::parse(&bytes).unwrap();
    malformed.tracks[0].pop(); // Missing End-of-Track.
    malformed.tracks[1].insert(
        1,
        TrackEvent {
            delta: 0.into(),
            kind: Meta(MetaMessage::EndOfTrack),
        },
    ); // Duplicate End-of-Track.
    malformed.tracks[2].pop();
    malformed.tracks[2].insert(
        1,
        TrackEvent {
            delta: 60.into(),
            kind: Meta(MetaMessage::EndOfTrack),
        },
    ); // Events after the End-of-Track.
    let invalid = dir.path().join("invalid.mid");
    malformed.save(&invalid).unwrap();

    let missing = dir.path().join("missing-end.mid");
    let mut other = midly::Smf::parse(&bytes).unwrap();
    other.tracks[2].pop();
    other.save(&missing).unwrap();

    let invalid_locations = [(0, 240), (1, 0), (2, 60)];
    let missing_location = [(2, 480)];
    let output = dir.path().join("edits.json");
    for (before, after, source, target) in [
        (&valid, &invalid, &[][..], &invalid_locations[..]),
        (&invalid, &valid, &invalid_locations[..], &[][..]),
        (
            &invalid,
            &invalid,
            &invalid_locations[..],
            &invalid_locations[..],
        ),
        (
            &invalid,
            &missing,
            &invalid_locations[..],
            &missing_location[..],
        ),
    ] {
        let run = |json| {
            let mut command = mid();
            command
                .arg("derive")
                .args([before, after])
                .arg("-o")
                .arg(&output);
            if json {
                command.arg("--json");
            }
            command.output().unwrap()
        };
        let machine = run(true);
        let human = run(false);
        assert_eq!(machine.status.code(), Some(1));
        assert_eq!(human.status.code(), Some(1));
        assert!(human.stdout.is_empty());
        assert_eq!(machine.stderr, human.stderr);
        let report: Value = serde_json::from_slice(&machine.stdout).unwrap();
        let mut locations = Vec::new();
        for (side, path, issues) in [("source", before, source), ("target", after, target)] {
            for &(track, tick) in issues {
                locations.push(json!({"side": side, "path": path, "track": track, "tick": tick}));
                let detail = format!(
                    "{side} {}: track end on track {track} at Tick {tick}",
                    path.display()
                );
                let stderr = std::str::from_utf8(&human.stderr).unwrap();
                assert!(stderr.contains(&detail), "{stderr}");
            }
        }
        assert_eq!(report["track_end_problems"], json!(locations));
        let mut old_locations: Vec<_> = source.iter().chain(target).copied().collect();
        old_locations.sort_unstable();
        old_locations.dedup();
        assert_eq!(
            report["refusal"],
            json!(old_locations
                .iter()
                .map(|(track, tick)| json!({"kind": "track_end", "track": track, "tick": tick}))
                .collect::<Vec<_>>())
        );
        assert!(!output.exists());
    }

    let success = mid()
        .args(["derive", "--json"])
        .args([&valid, &valid])
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(success.status.success(), "{success:?}");
    let report: Value = serde_json::from_slice(&success.stdout).unwrap();
    assert_eq!(report["replay"]["kind"], "event_for_event");
    assert!(report.get("track_end_problems").is_none());
}

#[test]
fn derive_reports_independent_note_release_conflicts_found_on_reread() {
    use common::{build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![release(30, 60), release(90, 62)], vec![]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[
            vec![
                strike(0, 60),
                release(60, 60),
                strike(80, 62),
                release(100, 62),
            ],
            vec![program_change(0, 40)],
        ],
    );
    let output = dir.path().join("refused.json");

    let refusal = mid()
        .arg("derive")
        .args([&before, &after])
        .arg("-o")
        .arg(&output)
        .arg("--json")
        .assert()
        .code(1);
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([
            {"kind": "release_velocity", "track": 0, "tick": 30},
            {"kind": "release_velocity", "track": 0, "tick": 90},
            {"kind": "unranked", "track": 1, "tick": 0},
            {"kind": "note", "track": 0, "tick": 60},
            {"kind": "note", "track": 0, "tick": 100},
        ])
    );
    assert!(!output.exists());
}

#[test]
fn derive_checks_the_strike_against_the_completed_broadcast_order() {
    use common::{build_state_tracks, release, strike};
    use midly::TrackEventKind::{Escape, SysEx};

    let dir = tempfile::tempdir().unwrap();
    for (packets, reversed) in [
        (vec![(480, SysEx(&[0x7e, 0x7f, 9, 1, 0xf7]))], true),
        (
            vec![(480, SysEx(&[0x7e, 0x7f, 9])), (480, Escape(&[1, 0xf7]))],
            true,
        ),
        (
            vec![(479, SysEx(&[0x7e, 0x7f, 9])), (480, Escape(&[1, 0xf7]))],
            true,
        ),
        (vec![(480, SysEx(&[0x7e, 0x7f, 9, 1]))], false),
        (vec![(481, SysEx(&[0x7e, 0x7f, 9, 1, 0xf7]))], false),
    ] {
        let first = packets.iter().copied().chain([strike(480, 60)]);
        let last = [strike(480, 60)].into_iter().chain(packets.iter().copied());
        let make = |name, events: Vec<_>| {
            let mut events = events;
            events.sort_by_key(|(tick, _)| *tick);
            events.push(release(720, 60));
            build_state_tracks(&dir.path().join(name), &[events])
        };
        let before = make("before.mid", first.collect());
        let after = make("after.mid", last.collect());
        let file = dir.path().join("edits.json");
        if reversed {
            let run = mid()
                .arg("derive")
                .args([&before, &after])
                .arg("-o")
                .arg(&file)
                .arg("--json")
                .assert()
                .code(1);
            let report: Value = serde_json::from_slice(&run.get_output().stdout).unwrap();
            assert_eq!(
                report["refusal"],
                json!([{"kind":"sysex_order", "track":0, "tick":480}])
            );
            assert!(!file.exists());
        } else {
            assert_eq!(derive(&before, &after, &file), json!({"edits":[]}));
            std::fs::remove_file(file).unwrap();
        }
    }
}

#[test]
fn broadcast_and_strike_on_distinct_outputs_need_no_same_track_order() {
    use common::{build_state_tracks, release, strike};
    use midly::{
        MetaMessage::MidiPort,
        TrackEventKind::{Meta, SysEx},
    };

    let dir = tempfile::tempdir().unwrap();
    let reset = [
        (480, Meta(MidiPort(0.into()))),
        (480, SysEx(&[0x7e, 0x7f, 9, 1, 0xf7])),
    ];
    let key = [(480, Meta(MidiPort(1.into()))), strike(480, 60)];
    let build = |name, first: &[_], last: &[_], port| {
        let events = first
            .iter()
            .chain(last)
            .copied()
            .chain([(481, Meta(MidiPort(port))), release(720, 60)])
            .collect();
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let before = build("reset-first.mid", &reset, &key, 1.into());
    let after = build("strike-first.mid", &key, &reset, 1.into());
    let output = dir.path().join("edits.json");
    assert_eq!(derive(&before, &after, &output), json!({"edits":[]}));
}

#[test]
fn derive_refuses_a_tuning_and_strike_in_the_wrong_order() {
    use common::{build_state_tracks, release, strike};
    use midly::TrackEventKind::SysEx;

    const E: &[u8] = &[
        0x7e, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 114, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    const C: &[u8] = &[
        0x7e, 0x7f, 8, 8, 0, 0, 1, 114, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    let dir = tempfile::tempdir().unwrap();
    for (tuning, affects_strike) in [(E, true), (C, false)] {
        let tuning = (480, SysEx(tuning));
        let note = strike(480, 76);
        let release = release(938, 76);
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[vec![tuning, note, release]],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[vec![note, tuning, release]],
        );
        let output = dir.path().join("edits.json");
        if affects_strike {
            let run = mid()
                .arg("derive")
                .args([&before, &after])
                .arg("-o")
                .arg(&output)
                .arg("--json")
                .assert()
                .code(1);
            let report: Value = serde_json::from_slice(&run.get_output().stdout).unwrap();
            assert_eq!(
                report["refusal"],
                json!([{"kind":"sysex", "track":0, "tick":480}])
            );
            assert!(!output.exists());
        } else {
            assert_eq!(derive(&before, &after, &output), json!({"edits":[]}));
        }
    }
}
