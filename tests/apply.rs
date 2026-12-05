mod common;

use common::{
    edit_set, empty_edit_set, event_stream, first_note_id, fixture_bytes, mid,
    set_velocity_edit_set, write, FIXTURE,
};
use std::path::Path;

// #77: drive the file-writing boundary; the source events are literal, and a
// refusal must protect both an absent output and an existing output.
fn refuses_captured_release(name: &str, events: &[(u32, u8, u8, u8)], edit: &str) {
    for release_status in [0x80, 0x90] {
        let dir = tempfile::tempdir().expect("temp dir");
        let events = events
            .iter()
            .map(|&(tick, status, pitch, vel)| {
                (
                    tick,
                    if status == 0x80 {
                        release_status
                    } else {
                        status
                    },
                    pitch,
                    vel,
                )
            })
            .collect::<Vec<_>>();
        let input = common::build_note_event_take(&dir.path().join("source.mid"), &[events]);
        let before = std::fs::read(&input).expect("input readable");
        let edits = edit_set(dir.path(), name, edit);
        for existing in [false, true] {
            let output = dir.path().join("output.mid");
            if existing {
                std::fs::write(&output, b"previous output").expect("writable");
            }
            mid()
                .arg("apply")
                .arg(&input)
                .arg(&edits)
                .arg("-o")
                .arg(&output)
                .assert()
                .failure()
                .stderr(predicates::str::contains("release"));
            assert_eq!(std::fs::read(&input).expect("input retained"), before);
            if existing {
                assert_eq!(
                    std::fs::read(&output).expect("output retained"),
                    b"previous output"
                );
            } else {
                assert!(!output.exists());
            }
        }
    }
}

#[test]
fn moving_across_an_unmatched_release_is_refused() {
    refuses_captured_release(
        "move",
        &[(480, 0x80, 60, 0), (960, 0x90, 60, 90), (1440, 0x80, 60, 0)],
        r#"{"kind":"move_note","id":"t0:c0:p60:s960:n0","delta_ticks":-720}"#,
    );
}

#[test]
fn adding_across_an_unmatched_release_is_refused() {
    refuses_captured_release(
        "add",
        &[(480, 0x80, 60, 0)],
        r#"{"kind":"add_note","track":0,"channel":0,"pitch":60,"start":240,"duration":480,"velocity":90}"#,
    );
}

#[test]
fn transposing_onto_an_unmatched_release_is_refused() {
    refuses_captured_release(
        "transpose",
        &[
            (960, 0x90, 61, 90),
            (1100, 0x80, 60, 0),
            (1440, 0x80, 61, 0),
        ],
        r#"{"kind":"transpose_note","id":"t0:c0:p61:s960:n0","semitones":-1}"#,
    );
}

#[test]
fn extending_across_an_unmatched_release_is_refused() {
    refuses_captured_release(
        "resize",
        &[(240, 0x90, 60, 90), (400, 0x80, 60, 0), (480, 0x80, 60, 0)],
        r#"{"kind":"resize_note","id":"t0:c0:p60:s240:n0","delta_ticks":320}"#,
    );
}

#[test]
fn moving_a_zero_duration_note_keeps_its_strike_and_release_in_written_order() {
    let dir = tempfile::tempdir().unwrap();
    let edits = edit_set(
        dir.path(),
        "move-zero-duration",
        r#"{"kind":"move_note","id":"t0:c0:p60:s0:n0","delta_ticks":120}"#,
    );
    for (status, velocity) in [(0x80, 64), (0x90, 0)] {
        let input = common::build_note_event_take(
            &dir.path().join("source.mid"),
            &[vec![(0, 0x90, 60, 90), (0, status, 60, velocity)]],
        );
        let expected = common::build_note_event_take(
            &dir.path().join("expected.mid"),
            &[vec![(120, 0x90, 60, 90), (120, status, 60, velocity)]],
        );
        let output = dir.path().join("output.mid");
        mid()
            .arg("apply")
            .args([&input, &edits])
            .arg("-o")
            .arg(&output)
            .assert()
            .success();
        assert_eq!(event_stream(&output), event_stream(&expected));
    }
}

#[test]
fn a_zero_duration_note_moves_after_carried_peers_and_before_a_later_restrike() {
    let dir = tempfile::tempdir().unwrap();
    let input = common::build_note_event_take(
        &dir.path().join("source.mid"),
        &[vec![
            (0, 0x90, 60, 90),
            (0, 0x80, 60, 64),
            (120, 0x90, 60, 70),
            (120, 0x80, 60, 17),
            (120, 0x90, 67, 85),
            (180, 0x90, 60, 100),
            (240, 0x80, 60, 33),
            (240, 0x80, 67, 51),
        ]],
    );
    let edits = edit_set(
        dir.path(),
        "move-with-peers",
        concat!(
            r#"{"kind":"move_note","id":"t0:c0:p60:s0:n0","delta_ticks":120},"#,
            r#"{"kind":"move_note","id":"t0:c0:p60:s180:n0","delta_ticks":-60}"#,
        ),
    );
    let expected = common::build_note_event_take(
        &dir.path().join("expected.mid"),
        &[vec![
            (120, 0x90, 60, 70),
            (120, 0x80, 60, 17),
            (120, 0x90, 67, 85),
            (120, 0x90, 60, 90),
            (120, 0x80, 60, 64),
            (120, 0x90, 60, 100),
            (180, 0x80, 60, 33),
            (240, 0x80, 67, 51),
        ]],
    );
    let output = dir.path().join("output.mid");
    mid()
        .arg("apply")
        .args([&input, &edits])
        .arg("-o")
        .arg(&output)
        .assert()
        .success();
    assert_eq!(event_stream(&output), event_stream(&expected));
}

#[test]
fn safe_note_moves_keep_unmatched_releases_and_requested_lengths() {
    // Target note is 240..720. The release is outside it, at its endpoint,
    // or inside it but at another address. Both release spellings survive.
    for release_status in [0x80, 0x90] {
        for (tick, channel, pitch, other_track) in [
            (120, 0, 60, false),
            (800, 0, 60, false),
            (240, 0, 60, false),
            (720, 0, 60, false),
            (480, 0, 61, false),
            (480, 1, 60, false),
            (480, 0, 60, true),
        ] {
            let dir = tempfile::tempdir().expect("temp dir");
            let orphan = (tick, release_status | channel, pitch, 0);
            let mut source = vec![(960, 0x90, 60, 90), (1440, release_status, 60, 0)];
            let mut expected = vec![(240, 0x90, 60, 90), (720, release_status, 60, 0)];
            let (source_tracks, expected_tracks) = if other_track {
                (vec![source, vec![orphan]], vec![expected, vec![orphan]])
            } else {
                source.push(orphan);
                expected.push(orphan);
                // A moved strike follows the carried release at Tick 240;
                // a moved release precedes the carried release at Tick 720.
                source.sort_by_key(|event| event.0);
                expected.sort_by_key(|event| (event.0, event.1 == 0x90 && event.3 > 0));
                (vec![source], vec![expected])
            };
            let input =
                common::build_note_event_take(&dir.path().join("input.mid"), &source_tracks);
            let wanted =
                common::build_note_event_take(&dir.path().join("wanted.mid"), &expected_tracks);
            let output = dir.path().join("output.mid");
            mid()
                .arg("apply")
                .arg(&input)
                .arg(edit_set(
                    dir.path(),
                    "move",
                    r#"{"kind":"move_note","id":"t0:c0:p60:s960:n0","delta_ticks":-720}"#,
                ))
                .arg("-o")
                .arg(&output)
                .assert()
                .success();
            assert_eq!(event_stream(&output), event_stream(&wanted));
        }
    }
}

#[test]
fn unmatched_releases_survive_empty_safe_and_finally_retracted_changes() {
    for release_status in [0x80, 0x90] {
        let dir = tempfile::tempdir().expect("temp dir");
        let original = vec![
            (240, 0x90, 60, 90),
            (400, release_status, 60, 0),
            (480, release_status, 60, 0),
        ];
        let input = common::build_note_event_take(
            &dir.path().join("input.mid"),
            std::slice::from_ref(&original),
        );
        for (name, edits, expected) in [
            ("empty", "", original.clone()),
            (
                "velocity",
                r#"{"kind":"set_velocity","id":"t0:c0:p60:s240:n0","velocity":70}"#,
                vec![
                    (240, 0x90, 60, 70),
                    (400, release_status, 60, 0),
                    (480, release_status, 60, 0),
                ],
            ),
            (
                "retracted",
                r#"{"kind":"resize_note","id":"t0:c0:p60:s240:n0","delta_ticks":320},
                {"kind":"resize_note","id":"t0:c0:p60:s240:n0","delta_ticks":-320}"#,
                original.clone(),
            ),
            (
                "deleted",
                r#"{"kind":"move_note","id":"t0:c0:p60:s240:n0","delta_ticks":120},
                {"kind":"delete_note","id":"t0:c0:p60:s240:n0"}"#,
                vec![(480, release_status, 60, 0)],
            ),
        ] {
            let output = dir.path().join(format!("{name}.mid"));
            let wanted = common::build_note_event_take(&dir.path().join("wanted.mid"), &[expected]);
            mid()
                .arg("apply")
                .arg(&input)
                .arg(edit_set(dir.path(), name, edits))
                .arg("-o")
                .arg(&output)
                .assert()
                .success();
            assert_eq!(event_stream(&output), event_stream(&wanted), "{name}");
        }
    }
}

#[test]
fn pairing_validation_keeps_zero_lengths_and_equal_tick_release_exchanges() {
    let dir = tempfile::tempdir().expect("temp dir");
    let events = vec![
        (0, 0x90, 60, 90),
        (0, 0x80, 60, 10),
        (240, 0x90, 60, 80),
        (360, 0x90, 60, 70),
        (720, 0x80, 60, 20),
        (720, 0x80, 60, 30),
        (800, 0x80, 60, 40),
    ];
    let input =
        common::build_note_event_take(&dir.path().join("input.mid"), std::slice::from_ref(&events));
    for (name, edits, expected) in [
        ("empty", "", events.clone()),
        (
            "exchange",
            r#"{"kind":"resize_note","id":"t0:c0:p60:s360:n0","delta_ticks":120},
            {"kind":"resize_note","id":"t0:c0:p60:s360:n0","delta_ticks":-120}"#,
            vec![
                (0, 0x90, 60, 90),
                (0, 0x80, 60, 10),
                (240, 0x90, 60, 80),
                (360, 0x90, 60, 70),
                (720, 0x80, 60, 30),
                (720, 0x80, 60, 20),
                (800, 0x80, 60, 40),
            ],
        ),
    ] {
        let output = dir.path().join(format!("{name}.mid"));
        let wanted = common::build_note_event_take(&dir.path().join("wanted.mid"), &[expected]);
        mid()
            .arg("apply")
            .arg(&input)
            .arg(edit_set(dir.path(), name, edits))
            .arg("-o")
            .arg(&output)
            .assert()
            .success();
        assert_eq!(event_stream(&output), event_stream(&wanted));
    }
}

/// The property, not a snapshot: two runs have to *agree*, which is a relation a
/// stored blob cannot express. See ADR-0003 for what "identical" means here.
#[test]
fn an_empty_edit_set_round_trips_the_take() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(empty_edit_set(dir.path()))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        event_stream(Path::new(FIXTURE)),
        event_stream(&out),
        "an empty Edit Set changed the Take"
    );
}

// #94: complete chunks containing malformed track ends must leave both paths alone.
fn refuses_malformed_track_end(end_indices: &[usize], tick: u32) {
    use midly::{MetaMessage, TrackEvent, TrackEventKind};

    let dir = tempfile::tempdir().unwrap();
    let input = common::build_note_event_take(
        &dir.path().join("track-end.mid"),
        &[
            vec![(0, 0x90, 60, 64), (60, 0x80, 60, 0)],
            vec![(0, 0x91, 48, 64), (60, 0x81, 48, 0)],
        ],
    );
    let bytes = std::fs::read(&input).unwrap();
    let mut take = midly::Smf::parse(&bytes).unwrap();
    take.tracks[1].pop().unwrap();
    for &index in end_indices {
        take.tracks[1].insert(
            index,
            TrackEvent {
                delta: 0.into(),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            },
        );
    }
    take.save(&input).unwrap();
    let original = std::fs::read(&input).unwrap();
    let edits = empty_edit_set(dir.path());
    let output = dir.path().join("output.mid");

    let apply = || {
        mid()
            .arg("apply")
            .arg(&input)
            .arg(&edits)
            .arg("-o")
            .arg(&output)
            .assert()
            .code(1)
            .stderr(predicates::str::contains(input.display().to_string()))
            .stderr(predicates::str::contains(format!("track 1, tick {tick}")))
            .stderr(predicates::str::contains(
                "each input track must have exactly one trailing End-of-Track event",
            ));
        assert_eq!(std::fs::read(&input).unwrap(), original);
    };

    apply();
    assert!(!output.exists());

    std::fs::write(&output, b"previous output").unwrap();
    apply();
    assert_eq!(std::fs::read(&output).unwrap(), b"previous output");
}

#[test]
fn apply_refuses_a_missing_track_end_before_writing() {
    refuses_malformed_track_end(&[], 60);
}

#[test]
fn apply_refuses_repeated_track_ends_before_writing() {
    refuses_malformed_track_end(&[2, 3], 60);
}

#[test]
fn apply_refuses_an_end_of_track_followed_by_events_before_writing() {
    // End-of-Track and NoteOn share Tick 0. NoteOff is at Tick 60.
    refuses_malformed_track_end(&[0], 0);
}

#[test]
fn the_round_trip_keeps_durations_exactly() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    mid()
        .args(["apply", FIXTURE])
        .arg(empty_edit_set(dir.path()))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let before = common::notes(&common::inspect_json(Path::new(FIXTURE)));
    let after = common::notes(&common::inspect_json(&out));
    let durations = |notes: &[serde_json::Value]| -> Vec<u64> {
        notes
            .iter()
            .map(|n| n["duration"].as_u64().expect("duration is a number"))
            .collect()
    };
    assert_eq!(durations(&before), durations(&after));
    assert!(durations(&after).contains(&475));
    assert!(durations(&after).contains(&955));
    assert!(durations(&after).contains(&1435));
}

/// Identity is content-derived, and velocity is not part of the content it is
/// derived from. So a `set_velocity` must leave *every* identity alone — the one
/// it names included.
#[test]
fn identities_survive_an_edit() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let target = first_note_id();

    mid()
        .args(["apply", FIXTURE])
        .arg(set_velocity_edit_set(dir.path(), &target, "40"))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let before = common::inspect_json(Path::new(FIXTURE));
    let after = common::inspect_json(&out);
    assert_eq!(common::note_ids(&before), common::note_ids(&after));

    let changed: Vec<_> = common::notes(&before)
        .iter()
        .zip(common::notes(&after))
        .filter(|(b, a)| b["velocity"] != a["velocity"])
        .map(|(b, _)| b["id"].as_str().expect("id is a string").to_string())
        .collect();
    assert_eq!(changed, vec![target], "exactly one note changed");
}

#[test]
fn an_unknown_identity_fails_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(set_velocity_edit_set(dir.path(), "t9:c9:p9:s9:n9", "40"))
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("t9:c9:p9:s9:n9"));

    assert!(
        !out.exists(),
        "a failed Edit Set left a partial Take behind"
    );
}

#[test]
fn an_unsupported_edit_fails_rather_than_being_skipped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let edits = dir.path().join("edits.json");
    write(
        &edits,
        r#"{ "edits": [ { "kind": "make_sadder", "id": "t1:c0:p69:s0:n0" } ] }"#,
    );

    mid()
        .args(["apply", FIXTURE])
        .arg(&edits)
        .arg("-o")
        .arg(&out)
        .assert()
        .failure();
    assert!(!out.exists());
}

#[test]
fn a_velocity_outside_midi_range_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let target = first_note_id();
    for velocity in ["0", "128", "-4"] {
        let out = dir.path().join(format!("take-{velocity}.mid"));
        mid()
            .args(["apply", FIXTURE])
            .arg(set_velocity_edit_set(dir.path(), &target, velocity))
            .arg("-o")
            .arg(&out)
            .assert()
            .failure();
        assert!(!out.exists(), "velocity {velocity} produced a Take");
    }
}

#[test]
fn output_is_required() {
    let dir = tempfile::tempdir().expect("temp dir");
    mid()
        .args(["apply", FIXTURE])
        .arg(empty_edit_set(dir.path()))
        .assert()
        .failure();
}

/// One file has as many names as something has given it, and every one of them
/// has to be refused.
///
/// A canonical pathname answers this for the same path twice, for a symlink and
/// for `..`, and gets a hard link wrong: two links to one Take are two different
/// canonical names and one inode, so a check comparing names lets `apply` write
/// the edited Take through one of them into the other. The input is asked for
/// its identity instead.
#[test]
fn apply_refuses_every_name_of_its_own_input() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = dir.path().join("take-01.mid");
    std::fs::write(&take, fixture_bytes()).expect("scratch Take is writable");
    std::fs::hard_link(&take, dir.path().join("hard-link.mid")).expect("hard link");
    std::os::unix::fs::symlink(&take, dir.path().join("symlink.mid")).expect("symlink");
    std::fs::create_dir(dir.path().join("sub")).expect("scratch dir is writable");

    let edits = set_velocity_edit_set(dir.path(), &first_note_id(), "40");
    let before = std::fs::read(&take).expect("scratch Take is readable");

    for alias in [
        take.clone(),
        dir.path().join("hard-link.mid"),
        dir.path().join("symlink.mid"),
        dir.path().join("sub/../take-01.mid"),
    ] {
        mid()
            .arg("apply")
            .arg(&take)
            .arg(&edits)
            .arg("-o")
            .arg(&alias)
            .assert()
            .failure();

        assert_eq!(
            before,
            std::fs::read(&take).expect("still readable"),
            "-o {alias:?} was allowed to write through the input"
        );
    }

    // The refusal is about identity and not about caution: a genuinely
    // different file, in the same directory, is still written.
    let elsewhere = dir.path().join("take-02.mid");
    mid()
        .arg("apply")
        .arg(&take)
        .arg(&edits)
        .arg("-o")
        .arg(&elsewhere)
        .assert()
        .success();
    assert_ne!(before, std::fs::read(&elsewhere).expect("written"));
}

#[test]
fn apply_keeps_the_edit_set_when_the_output_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let edits = empty_edit_set(dir.path());
    let original = std::fs::read(&edits).unwrap();
    std::fs::create_dir(dir.path().join("nested")).unwrap();
    let nested_alias = dir
        .path()
        .join("nested/..")
        .join(edits.file_name().unwrap());
    let hard_link = dir.path().join("same-edits.json");
    std::fs::hard_link(&edits, &hard_link).unwrap();

    for output in [&edits, &nested_alias, &hard_link] {
        mid()
            .args(["apply", FIXTURE])
            .arg(&edits)
            .arg("-o")
            .arg(output)
            .assert()
            .failure()
            .stderr(predicates::str::contains("names the Edit Set"))
            .stderr(predicates::str::contains(edits.to_str().unwrap()));
        assert_eq!(std::fs::read(output).unwrap(), original);
    }

    let output = dir.path().join("separate.mid");
    mid()
        .args(["apply", FIXTURE])
        .arg(&edits)
        .arg("-o")
        .arg(&output)
        .assert()
        .success();
    assert_eq!(event_stream(&output), event_stream(Path::new(FIXTURE)));
    assert_eq!(std::fs::read(edits).unwrap(), original);
}

/// `apply` replaces the file it was given a name for, and reaches through it
/// into nothing else.
///
/// The Take is written beside its destination and renamed onto it, so a
/// destination sharing an inode with another file — a hard link a backup tool
/// made, or a person did — loses only the name that was asked for. This is the
/// property the refusal above is a message about rather than the cause of: it
/// holds for files `apply` never reads and cannot check.
#[test]
fn apply_replaces_its_output_and_writes_through_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = dir.path().join("take-01.mid");
    std::fs::write(&take, fixture_bytes()).expect("scratch Take is writable");

    // Two names for one file, neither of them the input.
    let output = dir.path().join("take-02.mid");
    let other_name = dir.path().join("kept-elsewhere.mid");
    let older = b"an older Take".to_vec();
    std::fs::write(&output, &older).expect("scratch file is writable");
    std::fs::hard_link(&output, &other_name).expect("hard link");

    mid()
        .arg("apply")
        .arg(&take)
        .arg(set_velocity_edit_set(dir.path(), &first_note_id(), "40"))
        .arg("-o")
        .arg(&output)
        .assert()
        .success();

    assert_ne!(
        older,
        std::fs::read(&output).expect("readable"),
        "the output was never written"
    );
    assert_eq!(
        older,
        std::fs::read(&other_name).expect("readable"),
        "apply wrote through {output:?} into {other_name:?}"
    );
}

/// The reference Piece is a fixed input. Nothing this suite runs may edit it.
#[test]
fn the_fixture_is_never_written_to() {
    let before = fixture_bytes();
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    mid()
        .args(["apply", FIXTURE])
        .arg(set_velocity_edit_set(dir.path(), &first_note_id(), "40"))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();
    assert_eq!(before, fixture_bytes());
}

/// The wire format used to spell this key `op`. An Edit Set still written that
/// way must fail rather than parse into something empty — a stale Edit Set that
/// silently does nothing is the failure mode this whole format is shaped to
/// avoid.
#[test]
fn the_superseded_op_key_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let edits = dir.path().join("edits.json");
    write(
        &edits,
        r#"{ "edits": [ { "op": "set_velocity", "id": "t1:c0:p69:s0:n0", "velocity": 40 } ] }"#,
    );

    mid()
        .args(["apply", FIXTURE])
        .arg(&edits)
        .arg("-o")
        .arg(&out)
        .assert()
        .failure();
    assert!(!out.exists());
}

/// A note's key is on both of its events. An Edit that changed only the note-on
/// would leave a note struck and never released, and the Take would not be
/// readable at all — which is the cheapest demonstration that an Edit is not, in
/// general, one event.
#[test]
fn a_transposed_note_changes_pitch_and_nothing_else() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let target = first_note_id(); // t1:c0:p69:s0:n0 — 1435 ticks at velocity 50

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "transpose",
            &format!(r#"{{ "kind": "transpose_note", "id": "{target}", "semitones": -2 }}"#),
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    let moved = after
        .iter()
        .find(|note| note["id"] == "t1:c0:p67:s0:n0")
        .expect("the transposed note is two semitones down");
    assert_eq!(moved["start"], 0);
    assert_eq!(moved["duration"], 1435);
    assert_eq!(moved["velocity"], 50);

    // Every other identity is untouched, and the transposed one took the place
    // its own new content gives it.
    let expected: Vec<String> = common::note_ids(&common::inspect_json(Path::new(FIXTURE)))
        .into_iter()
        .map(|id| {
            if id == target {
                "t1:c0:p67:s0:n0".to_string()
            } else {
                id
            }
        })
        .collect();
    assert_eq!(common::note_ids(&common::inspect_json(&out)), expected);
}

// #112: compare events to the input and bytes to this writer's empty replay.
fn assert_zero_transpose_keeps_the_take(input: &Path, id: &str) {
    let dir = tempfile::tempdir().expect("temp dir");
    let output = dir.path().join("transposed.mid");
    let empty_replay = dir.path().join("empty-replay.mid");
    let transpose = edit_set(
        dir.path(),
        "zero-transpose",
        &format!(r#"{{"kind":"transpose_note","id":"{id}","semitones":0}}"#),
    );
    let empty = empty_edit_set(dir.path());

    for (edits, out) in [(&transpose, &output), (&empty, &empty_replay)] {
        mid()
            .arg("apply")
            .arg(input)
            .arg(edits)
            .arg("-o")
            .arg(out)
            .assert()
            .success();
    }
    assert!(
        event_stream(&output) == event_stream(input),
        "zero transpose of {id} changed the written events in {}",
        input.display()
    );
    assert!(
        std::fs::read(output).unwrap() == std::fs::read(empty_replay).unwrap(),
        "zero transpose of {id} encoded differently from an empty Edit Set"
    );
}

#[test]
fn zero_transpose_keeps_the_piano_release_after_the_damper() {
    assert_zero_transpose_keeps_the_take(
        Path::new("fixtures/external/cc0-midis-overture.mid"),
        "t8:c7:p86:s76320:n0",
    );
}

#[test]
fn zero_transpose_keeps_the_groove_strike_before_both_releases() {
    assert_zero_transpose_keeps_the_take(
        Path::new("fixtures/external/groove-drummer8-funk.mid"),
        "t0:c9:p38:s5722:n0",
    );
}

#[test]
fn zero_transpose_keeps_an_isolated_same_tick_note_paired() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = common::build_note_event_take(
        &dir.path().join("paired.mid"),
        &[vec![(120, 0x90, 60, 90), (120, 0x80, 60, 0)]],
    );
    assert_zero_transpose_keeps_the_take(&input, "t0:c0:p60:s120:n0");
}

fn assert_zero_transpose_refused(edits: &str, diagnostic: &str) {
    let dir = tempfile::tempdir().expect("temp dir");
    let output = dir.path().join("refused.mid");
    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(dir.path(), "bad-target", edits))
        .arg("-o")
        .arg(&output)
        .assert()
        .failure()
        .stderr(predicates::str::contains(diagnostic));
    assert!(!output.exists(), "an invalid target produced a Take");
}

#[test]
fn zero_transpose_refuses_a_missing_target() {
    assert_zero_transpose_refused(
        r#"{"kind":"transpose_note","id":"t1:c0:p68:s0:n0","semitones":0}"#,
        "no note in the input Take has the identity t1:c0:p68:s0:n0",
    );
}

#[test]
fn zero_transpose_refuses_a_deleted_target() {
    assert_zero_transpose_refused(
        r#"{"kind":"delete_note","id":"t1:c0:p69:s0:n0"},
           {"kind":"transpose_note","id":"t1:c0:p69:s0:n0","semitones":0}"#,
        "an earlier Edit in this Edit Set deleted t1:c0:p69:s0:n0",
    );
}

/// Moving a note changes when *both* of its events happen, which changes the
/// delta times of everything after them. The assertion that bites is not the
/// moved note's own start but that nothing else moved: a delta re-encoded
/// wrongly would drag the whole rest of the track with it.
#[test]
fn a_moved_note_leaves_its_neighbours_where_they_were() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let target = "t1:c0:p71:s1440:n0"; // 955 ticks at velocity 50

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "move",
            &format!(r#"{{ "kind": "move_note", "id": "{target}", "delta_ticks": -480 }}"#),
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    let moved = after
        .iter()
        .find(|note| note["id"] == "t1:c0:p71:s960:n0")
        .expect("the moved note starts 480 ticks earlier");
    assert_eq!(moved["duration"], 955, "a move does not resize");
    assert_eq!(moved["velocity"], 50);

    let elsewhere = |notes: &[serde_json::Value]| -> Vec<(String, u64)> {
        notes
            .iter()
            .filter(|note| note["id"] != target && note["id"] != "t1:c0:p71:s960:n0")
            .map(|note| {
                (
                    note["id"].as_str().expect("id is a string").to_string(),
                    note["start"].as_u64().expect("start is a number"),
                )
            })
            .collect()
    };
    let before = common::notes(&common::inspect_json(Path::new(FIXTURE)));
    assert_eq!(elsewhere(&before), elsewhere(&after), "a neighbour moved");
}

/// Resizing moves the note-off and nothing else. Identity is derived from track,
/// channel, pitch and start — a note's length is not part of it — so a resized
/// note answers to the name it always had.
#[test]
fn a_resized_note_keeps_its_start_and_its_identity() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let target = "t1:c0:p67:s2400:n0"; // 475 ticks

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "resize",
            &format!(r#"{{ "kind": "resize_note", "id": "{target}", "delta_ticks": 240 }}"#),
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    let resized = after
        .iter()
        .find(|note| note["id"] == target)
        .expect("a resized note answers to the name it always had");
    assert_eq!(resized["start"], 2400, "a resize does not move a note");
    assert_eq!(resized["duration"], 715);

    let before = common::notes(&common::inspect_json(Path::new(FIXTURE)));
    assert_eq!(
        common::note_ids(&common::inspect_json(Path::new(FIXTURE))),
        common::note_ids(&common::inspect_json(&out))
    );
    let others = |notes: &[serde_json::Value]| -> Vec<u64> {
        notes
            .iter()
            .filter(|note| note["id"] != target)
            .map(|note| note["duration"].as_u64().expect("duration is a number"))
            .collect()
    };
    assert_eq!(
        others(&before),
        others(&after),
        "another note's length changed"
    );
}

/// Deleting takes both of a note's events out. Removing them from the list
/// would renumber every event after them, and any later Edit in the same Edit
/// Set is already holding one of those numbers — so a deleted slot is marked
/// dead and left where it is.
#[test]
fn a_deleted_note_takes_both_its_events_and_leaves_the_rest_numbered() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    let target = "t1:c0:p71:s1440:n0";

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "delete",
            &format!(r#"{{ "kind": "delete_note", "id": "{target}" }}"#),
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let before = common::note_ids(&common::inspect_json(Path::new(FIXTURE)));
    let after = common::note_ids(&common::inspect_json(&out));
    let expected: Vec<String> = before.into_iter().filter(|id| id != target).collect();
    assert_eq!(after.len(), 35);
    assert_eq!(after, expected, "deleting one note disturbed another");
}

/// A `delete_note` earlier in the Edit Set must not renumber a later Edit's
/// target. This is the case ADR-0002 was tightened to close, and the one the
/// fixture cannot reach by accident: the two Edits name notes far apart in the
/// track, and the second is only correct if the first left its number alone.
#[test]
fn a_delete_does_not_renumber_a_later_edits_target() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "delete-then-edit",
            r#"{ "kind": "delete_note", "id": "t1:c0:p69:s0:n0" },
               { "kind": "set_velocity", "id": "t1:c0:p67:s2400:n0", "velocity": 100 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    let changed: Vec<(&str, u64)> = after
        .iter()
        .filter(|note| note["velocity"] != 50 && note["track"] == 1)
        .map(|note| {
            (
                note["id"].as_str().expect("id is a string"),
                note["velocity"].as_u64().expect("velocity is a number"),
            )
        })
        .collect();
    assert_eq!(
        changed,
        vec![("t1:c0:p67:s2400:n0", 100)],
        "the second Edit landed on a different note"
    );
}

/// Identities are resolved against the input Take, so a note an earlier Edit
/// deleted still resolves — it just has nowhere for a later effect to land. That
/// is refused rather than quietly done nothing about: an Edit Set that changes
/// less than it says is the failure mode the whole format is shaped to avoid.
#[test]
fn an_edit_naming_a_note_an_earlier_edit_deleted_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "delete-then-name",
            r#"{ "kind": "delete_note", "id": "t1:c0:p69:s0:n0" },
               { "kind": "set_velocity", "id": "t1:c0:p69:s0:n0", "velocity": 100 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("t1:c0:p69:s0:n0"));
    assert!(!out.exists());
}

/// `add_note` is the only kind that creates an identity rather than naming one,
/// so the note it makes has to be derived the same way as every other: on a
/// later `inspect` it is indistinguishable from one that was always there.
#[test]
fn an_added_note_is_indistinguishable_from_one_that_was_always_there() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "add",
            r#"{ "kind": "add_note", "track": 1, "channel": 0, "pitch": 62,
                 "start": 5760, "duration": 955, "velocity": 50 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    assert_eq!(after.len(), 37);
    let added = after
        .iter()
        .find(|note| note["id"] == "t1:c0:p62:s5760:n0")
        .expect("the added note is named the way every other note is");
    assert_eq!(added["track"], 1);
    assert_eq!(added["channel"], 0);
    assert_eq!(added["pitch"], 62);
    assert_eq!(added["start"], 5760);
    assert_eq!(added["duration"], 955);
    assert_eq!(added["velocity"], 50);

    for id in common::note_ids(&common::inspect_json(Path::new(FIXTURE))) {
        assert!(
            common::note_ids(&common::inspect_json(&out)).contains(&id),
            "adding a note renamed {id}"
        );
    }
}

/// The collision ADR-0002's occurrence index exists for, created on purpose —
/// the fixture has none, so this is the first time that path is taken at all.
///
/// The note that was already there keeps `n0`. If an added note-on could be
/// placed ahead of it, an untouched note would silently change its name, and
/// two of this ticket's acceptance criteria would contradict each other.
#[test]
fn a_note_added_on_top_of_another_takes_the_next_occurrence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    // t2:c1:p54:s480:n0 is already there, 955 ticks long at velocity 38.

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "stack",
            r#"{ "kind": "add_note", "track": 2, "channel": 1, "pitch": 54,
                 "start": 480, "duration": 955, "velocity": 90 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        stacked_at(&out, 2, 54, 480),
        vec![
            ("t2:c1:p54:s480:n0".to_string(), 955, 38),
            ("t2:c1:p54:s480:n1".to_string(), 955, 90),
        ],
        "the note that was already there did not keep its name and its length"
    );
}

/// The one overlap MIDI cannot survive. A note-off names a channel and a pitch,
/// not the note-on it ends, so a reader hands the first release to the earliest
/// note still sounding. Let one note of a channel and pitch finish *inside*
/// another and re-reading the Take gives each of them the other's length: an
/// `apply` that succeeded, a file that plays, and two lengths quietly swapped.
///
/// Worse, it cannot be undone. Deleting the added note afterwards would take the
/// release the reader gave to the *other* note, leaving the note that was always
/// there shorter than it started. Refused, therefore, rather than written.
#[test]
fn a_note_added_inside_another_of_the_same_pitch_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    // t2:c1:p54:s480:n0 sounds from tick 480 to tick 1435.

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "nested",
            r#"{ "kind": "add_note", "track": 2, "channel": 1, "pitch": 54,
                 "start": 720, "duration": 240, "velocity": 60 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("pitch 54"));
    assert!(!out.exists());
}

/// The refusal above is about notes finishing out of order, not about notes
/// sharing a pitch. A second note of the same pitch and channel that begins
/// after the first has finished is ordinary music and must go through.
#[test]
fn a_second_note_of_the_same_pitch_after_the_first_is_allowed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    // Between t2:c1:p54:s480:n0 ending at 1435 and t2:c1:p54:s1920:n0 beginning.

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "after",
            r#"{ "kind": "add_note", "track": 2, "channel": 1, "pitch": 54,
                 "start": 1440, "duration": 400, "velocity": 60 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    let added = after
        .iter()
        .find(|note| note["id"] == "t2:c1:p54:s1440:n0")
        .expect("the added note is there under its own name");
    assert_eq!(added["duration"], 400);
}

/// All six kinds in one Edit Set. Their effects are ordered; their targets were
/// all fixed against the input Take before the first of them ran.
///
/// The assertion is the whole of track 1, in order, and the whole of track 2
/// untouched: identity stability has to hold no matter which kinds an Edit Set
/// contains, and the only way to say that is to name every identity.
#[test]
fn every_kind_of_edit_can_be_combined_in_one_edit_set() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "all-six",
            r#"{ "kind": "delete_note",    "id": "t1:c0:p69:s0:n0" },
               { "kind": "move_note",      "id": "t1:c0:p71:s1440:n0", "delta_ticks": -480 },
               { "kind": "transpose_note", "id": "t1:c0:p67:s2400:n0", "semitones": 5 },
               { "kind": "resize_note",    "id": "t1:c0:p69:s2880:n0", "delta_ticks": -1000 },
               { "kind": "set_velocity",   "id": "t1:c0:p61:s9600:n0", "velocity": 90 },
               { "kind": "add_note", "track": 1, "channel": 0, "pitch": 74,
                 "start": 5760, "duration": 480, "velocity": 70 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::notes(&common::inspect_json(&out));
    let on_track = |notes: &[serde_json::Value], track: u64| -> Vec<String> {
        notes
            .iter()
            .filter(|note| note["track"] == track)
            .map(|note| note["id"].as_str().expect("id is a string").to_string())
            .collect()
    };
    assert_eq!(
        on_track(&after, 1),
        vec![
            "t1:c0:p71:s960:n0",  // moved 480 ticks earlier
            "t1:c0:p72:s2400:n0", // transposed up five semitones
            "t1:c0:p69:s2880:n0", // resized; a length is not part of an identity
            "t1:c0:p64:s4320:n0",
            "t1:c0:p62:s5280:n0",
            "t1:c0:p66:s5760:n0",
            "t1:c0:p74:s5760:n0", // added, and behind the note already at 5760
            "t1:c0:p64:s6720:n0",
            "t1:c0:p62:s7200:n0",
            "t1:c0:p64:s8640:n0",
            "t1:c0:p61:s9600:n0", // velocity changed; an identity does not carry it
            "t1:c0:p62:s10080:n0",
        ]
    );

    let before = common::notes(&common::inspect_json(Path::new(FIXTURE)));
    assert_eq!(
        on_track(&before, 2),
        on_track(&after, 2),
        "an Edit Set that never named track 2 renamed something on it"
    );

    let field = |id: &str, field: &str| -> u64 {
        after
            .iter()
            .find(|note| note["id"] == id)
            .unwrap_or_else(|| panic!("{id} is in the new Take"))[field]
            .as_u64()
            .expect("a number")
    };
    assert_eq!(
        field("t1:c0:p71:s960:n0", "duration"),
        955,
        "a move resized"
    );
    assert_eq!(field("t1:c0:p69:s2880:n0", "duration"), 435);
    assert_eq!(field("t1:c0:p61:s9600:n0", "velocity"), 90);
    assert_eq!(field("t1:c0:p74:s5760:n0", "duration"), 480);
    assert_eq!(field("t1:c0:p74:s5760:n0", "velocity"), 70);
}

/// Targets are resolved against the *input* Take, so a note an earlier
/// `add_note` created is not there to be found. Its identity is perfectly
/// well-formed and names nothing, which is exactly the case that must fail
/// rather than resolve — the cost ADR-0002 accepts for resolving up front.
#[test]
fn an_edit_naming_a_note_an_earlier_add_note_created_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "add-then-name",
            r#"{ "kind": "add_note", "track": 1, "channel": 0, "pitch": 74,
                 "start": 5760, "duration": 480, "velocity": 70 },
               { "kind": "set_velocity", "id": "t1:c0:p74:s5760:n0", "velocity": 90 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("t1:c0:p74:s5760:n0"));
    assert!(!out.exists());
}

/// Every number an Edit can carry that a Take cannot hold. Each is reported as
/// the number that was asked for — which is why the fields are `i64` and not
/// typed to MIDI's own range: a `pitch` typed `u8` would turn 128 into a JSON
/// parse failure that does not say which number was wrong.
#[test]
fn a_number_a_take_cannot_hold_fails_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cases = [
        (
            "transpose above the top of the keyboard",
            r#"{ "kind": "transpose_note", "id": "t1:c0:p71:s1440:n0", "semitones": 60 }"#,
            "131",
        ),
        (
            "transpose below the bottom",
            r#"{ "kind": "transpose_note", "id": "t1:c0:p71:s1440:n0", "semitones": -80 }"#,
            "-9",
        ),
        (
            "move before the start of the Take",
            r#"{ "kind": "move_note", "id": "t1:c0:p69:s0:n0", "delta_ticks": -1 }"#,
            "-1",
        ),
        (
            "resize to nothing",
            r#"{ "kind": "resize_note", "id": "t1:c0:p67:s2400:n0", "delta_ticks": -475 }"#,
            "0 ticks long",
        ),
        (
            "resize past nothing",
            r#"{ "kind": "resize_note", "id": "t1:c0:p67:s2400:n0", "delta_ticks": -500 }"#,
            "-25 ticks long",
        ),
        (
            "add to a track the Take does not have",
            r#"{ "kind": "add_note", "track": 9, "channel": 0, "pitch": 60,
                 "start": 0, "duration": 480, "velocity": 60 }"#,
            "track 9",
        ),
        (
            "add on a channel MIDI does not have",
            r#"{ "kind": "add_note", "track": 1, "channel": 16, "pitch": 60,
                 "start": 0, "duration": 480, "velocity": 60 }"#,
            "channel 16",
        ),
        (
            "add at a pitch MIDI does not have",
            r#"{ "kind": "add_note", "track": 1, "channel": 0, "pitch": 128,
                 "start": 0, "duration": 480, "velocity": 60 }"#,
            "pitch 128",
        ),
        (
            "add at velocity 0, which is how the format spells a note-off",
            r#"{ "kind": "add_note", "track": 1, "channel": 0, "pitch": 60,
                 "start": 0, "duration": 480, "velocity": 0 }"#,
            "velocity 0",
        ),
        (
            "add a note of no length",
            r#"{ "kind": "add_note", "track": 1, "channel": 0, "pitch": 60,
                 "start": 0, "duration": 0, "velocity": 60 }"#,
            "0 ticks",
        ),
        (
            "add a note before the start of the Take",
            r#"{ "kind": "add_note", "track": 1, "channel": 0, "pitch": 60,
                 "start": -1, "duration": 480, "velocity": 60 }"#,
            "tick -1",
        ),
    ];

    for (index, (what, edit, said)) in cases.iter().enumerate() {
        let out = dir.path().join(format!("take-{index}.mid"));
        mid()
            .args(["apply", FIXTURE])
            .arg(edit_set(dir.path(), &format!("case-{index}"), edit))
            .arg("-o")
            .arg(&out)
            .assert()
            .failure()
            .stderr(predicates::str::contains(*said));
        assert!(!out.exists(), "{what} produced a Take");
    }
}

/// The other half of "Edits apply in the order given". Their targets were fixed
/// against the input Take, but their *effects* compound: a second Edit on a note
/// an earlier one already changed starts from where that one left it, not from
/// where the note began.
#[test]
fn two_edits_on_one_note_compound() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "compound",
            r#"{ "kind": "move_note",      "id": "t1:c0:p71:s1440:n0", "delta_ticks": -480 },
               { "kind": "move_note",      "id": "t1:c0:p71:s1440:n0", "delta_ticks": -240 },
               { "kind": "transpose_note", "id": "t1:c0:p67:s2400:n0", "semitones": 2 },
               { "kind": "transpose_note", "id": "t1:c0:p67:s2400:n0", "semitones": 3 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let after = common::note_ids(&common::inspect_json(&out));
    assert!(
        after.contains(&"t1:c0:p71:s720:n0".to_string()),
        "two moves of -480 and -240 did not compound to -720: {after:?}"
    );
    assert!(
        after.contains(&"t1:c0:p72:s2400:n0".to_string()),
        "two transposes of 2 and 3 did not compound to 5: {after:?}"
    );
}

/// The placement rule is not `add_note`'s alone. A move changes a note's start
/// Tick, which is content an identity is derived from, so it can land a note on
/// top of another and renumber it. ADR-0002 says it must not, and this is the
/// collision issue #1 records as never having been exercised.
#[test]
fn a_note_moved_on_top_of_another_takes_the_next_occurrence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    // Both are 955 ticks long. The note that moves is the one written *earlier*
    // in the track, so without the rule its note-on would sort ahead of the one
    // already at tick 1920 and take that note's name.

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "move-onto",
            r#"{ "kind": "move_note",    "id": "t2:c1:p54:s480:n0", "delta_ticks": 1440 },
               { "kind": "set_velocity", "id": "t2:c1:p54:s480:n0", "velocity": 90 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        stacked_at(&out, 2, 54, 1920),
        vec![
            ("t2:c1:p54:s1920:n0".to_string(), 955, 38),
            ("t2:c1:p54:s1920:n1".to_string(), 955, 90),
        ],
        "the note already at tick 1920 lost its name to the one that moved on to it"
    );
}

/// And a transpose changes a note's pitch, which is the other half of what an
/// identity is derived from — so it can collide in exactly the same way.
#[test]
fn a_note_transposed_on_top_of_another_takes_the_next_occurrence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");
    // Both are 955 ticks long. Again the note that changes is written earlier in
    // the track than the one it lands on, so the rule is what decides this.

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "transpose-onto",
            r#"{ "kind": "transpose_note", "id": "t2:c1:p54:s480:n0", "semitones": 3 },
               { "kind": "set_velocity",   "id": "t2:c1:p54:s480:n0", "velocity": 90 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        stacked_at(&out, 2, 57, 480),
        vec![
            ("t2:c1:p57:s480:n0".to_string(), 955, 38),
            ("t2:c1:p57:s480:n1".to_string(), 955, 90),
        ],
        "the note already at pitch 57 lost its name to the one transposed on to it"
    );
}

/// The delta time between two events is not a `u32` in the file; the format
/// packs it into 28 bits. `midly` masks a larger one rather than refusing, which
/// would write a smaller gap than was asked for and say nothing about it.
#[test]
fn a_move_too_far_to_write_as_a_delta_time_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("take-02.mid");

    mid()
        .args(["apply", FIXTURE])
        .arg(edit_set(
            dir.path(),
            "far",
            r#"{ "kind": "move_note", "id": "t1:c0:p62:s10080:n0", "delta_ticks": 300000000 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("268435455"));
    assert!(!out.exists());
}

/// The notes stacked at one track, pitch and start, in the order `inspect`
/// reports them — which is the order their occurrence indices are counted in.
///
/// Velocity is reported alongside the length because the fixture's stacked notes
/// are otherwise identical: every one of them is 955 ticks at velocity 38, so
/// without something telling them apart an assertion about *which* of the two
/// took `n0` would hold however they were ordered.
fn stacked_at(take: &Path, track: u64, pitch: u64, start: u64) -> Vec<(String, u64, u64)> {
    common::notes(&common::inspect_json(take))
        .iter()
        .filter(|note| note["track"] == track && note["pitch"] == pitch && note["start"] == start)
        .map(|note| {
            (
                note["id"].as_str().expect("id is a string").to_string(),
                note["duration"].as_u64().expect("duration is a number"),
                note["velocity"].as_u64().expect("velocity is a number"),
            )
        })
        .collect()
}

/// A release landing exactly on the next strike of the same pitch is written
/// before it, and the reason is audible rather than arithmetic: a synthesiser
/// stops a pitch, not an identity, so a release placed after that strike would
/// silence the note the strike had just begun.
///
/// Read from the file, because nothing `mid` reports can tell the two orders
/// apart. A reader hands a release to the oldest note of that channel and pitch
/// still sounding, so both orders come back as the same two notes with the same
/// two durations — and only one of them sounds like the Take.
#[test]
fn a_release_landing_on_the_next_strike_is_written_before_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("two-notes.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 480, 60), (960, 480, 60)],
    );
    let out = dir.path().join("moved.mid");

    // The first note moves so that it now ends exactly where the second begins.
    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "move-onto-the-next-strike",
            r#"{ "kind": "move_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": 480 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        common::note_events(&out),
        vec![
            (480, "strikes", 60),
            (960, "releases", 60),
            (960, "strikes", 60),
            (1440, "releases", 60),
        ],
        "the release at Tick 960 was not written before the strike it lands on"
    );
}

/// The same rule reached through the other Edit that moves a release. A resize
/// changes no identity, so its *strike* is deliberately left where it sits — but
/// its release is under the audible rule above, not the identity one, and a
/// shrink is how a release most easily lands on a strike already written. See
/// #25.
#[test]
fn a_shrunk_note_releases_before_the_strike_it_lands_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("overlapping.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 1920, 60), (1440, 960, 60)],
    );
    let out = dir.path().join("shrunk.mid");

    // The first note shrinks so that it now ends exactly where the second began.
    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "shrink-onto-the-next-strike",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": -480 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        common::note_events(&out),
        vec![
            (0, "strikes", 60),
            (1440, "releases", 60),
            (1440, "strikes", 60),
            (2400, "releases", 60),
        ],
        "the shrunk release was written after the strike it lands on, which silences it"
    );
}

/// And in the other direction. A release extended onto a strike is the same
/// audible case, and it is written before it for the same reason — not because
/// it happened to have been written earlier in the file.
#[test]
fn an_extended_note_releases_before_the_strike_it_lands_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("spaced.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 480, 60), (1440, 960, 60)],
    );
    let out = dir.path().join("extended.mid");

    // The first note grows so that it now ends exactly where the second begins.
    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "extend-onto-the-next-strike",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": 960 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        common::note_events(&out),
        vec![
            (0, "strikes", 60),
            (1440, "releases", 60),
            (1440, "strikes", 60),
            (2400, "releases", 60),
        ],
        "the extended release was written after the strike it lands on, which silences it"
    );
}

/// What the resize still may not do. Occurrence indices are counted in note-on
/// order, so re-placing a *strike* would renumber the notes already at that Tick
/// — which is why only the release moves. Two notes identical in track, channel,
/// pitch and start, told apart by their lengths: resizing the first must leave
/// both answering to the names they had.
#[test]
fn a_resize_does_not_renumber_the_notes_stacked_with_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("stacked-pair.mid"),
        480,
        &[(0, 4, 4)],
        &[(1440, 480, 60), (1440, 960, 60)],
    );
    let out = dir.path().join("resized.mid");

    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "resize-one-of-a-stack",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s1440:n0", "delta_ticks": 240 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let named = |take: &Path| -> Vec<(String, u64)> {
        common::notes(&common::inspect_json(take))
            .iter()
            .map(|note| {
                (
                    note["id"].as_str().expect("id is a string").to_string(),
                    note["duration"].as_u64().expect("duration is a number"),
                )
            })
            .collect()
    };
    assert_eq!(
        named(&take),
        vec![
            ("t1:c0:p60:s1440:n0".to_string(), 480),
            ("t1:c0:p60:s1440:n1".to_string(), 960),
        ],
        "the built Take is not the stack this test is about"
    );
    assert_eq!(
        named(&out),
        vec![
            ("t1:c0:p60:s1440:n0".to_string(), 720),
            ("t1:c0:p60:s1440:n1".to_string(), 960),
        ],
        "a resize renumbered the notes stacked with the one it named"
    );
}

/// The two notes may end together when their release messages agree.
#[test]
fn a_release_shrunk_onto_another_release_keeps_both_lengths() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("two-releases.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 960, 60), (480, 960, 60)],
    );
    let out = dir.path().join("shrunk.mid");

    // The second note shrinks onto the Tick the first is already released on.
    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "shrink-onto-another-release",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s480:n0", "delta_ticks": -480 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let lengths: Vec<(u64, u64)> = common::notes(&common::inspect_json(&out))
        .iter()
        .map(|note| {
            (
                note["start"].as_u64().expect("start is a number"),
                note["duration"].as_u64().expect("duration is a number"),
            )
        })
        .collect();
    assert_eq!(
        lengths,
        vec![(0, 960), (480, 480)],
        "two releases at one Tick handed the notes each other's length"
    );
}

/// The other half of that. Where a resize *would* swap two lengths — by leaving
/// one note of a pitch finishing inside another — the Take is refused, exactly
/// as an `add_note` that nests is. A release only has to be heard in the right
/// place; it cannot buy its way out of `stay_distinct`.
#[test]
fn a_resize_that_would_nest_two_notes_of_a_pitch_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("two-notes.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 960, 60), (480, 960, 60)],
    );
    let out = dir.path().join("nested.mid");

    // The first note grows past the end of the second, which begins inside it.
    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "resize-into-a-nest",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": 960 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("pitch 60"));
    assert!(!out.exists());
}

/// The extend direction, reached the only way it can fail. A single extend
/// cannot exhibit #25: the release's new Tick is later than its old one, so any
/// strike it lands on was already written after it and already outranked it. Two
/// resizes on one note in one Edit Set are what put an extended release on a
/// strike it did not already follow — the note is first shortened past that
/// strike, then grown back onto it.
#[test]
fn a_release_extended_back_onto_a_strike_is_written_before_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("overlapping.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 2400, 60), (1440, 1440, 60)],
    );
    let out = dir.path().join("shrunk-then-grown.mid");

    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "shrink-past-then-grow-onto",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": -1920 },
               { "kind": "resize_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": 960 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        common::note_events(&out),
        vec![
            (0, "strikes", 60),
            (1440, "releases", 60),
            (1440, "strikes", 60),
            (2880, "releases", 60),
        ],
        "the release grown back onto the strike was written after it, which silences it"
    );
}

/// A resize of zero ticks re-places nothing. The release is placed again because
/// it arrived ranked for the Tick it left; one that goes nowhere never left, and
/// the order it was written in is the author's (ADR-0008). Here the Take states
/// the damper at the Tick the note is released on, in that order — pedal down,
/// then note-off, which is how a pedalled note is caught. Re-placing the release
/// would put it in front and the pedal would catch nothing.
#[test]
fn a_resize_of_no_ticks_leaves_the_order_the_take_arrived_in() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take_with_controllers(
        &dir.path().join("pedalled.mid"),
        480,
        &[(0, 4, 4)],
        &[(960, 64, 127)],
        &[(0, 960, 60)],
    );
    let out = dir.path().join("resized.mid");

    assert_eq!(
        common::events_of_track(&take, 1),
        vec![(0, "strikes"), (960, "controller"), (960, "releases")],
        "the built Take is not the pedalled release this test is about"
    );

    mid()
        .arg("apply")
        .arg(&take)
        .arg(edit_set(
            dir.path(),
            "resize-by-nothing",
            r#"{ "kind": "resize_note", "id": "t1:c0:p60:s0:n0", "delta_ticks": 0 }"#,
        ))
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        common::events_of_track(&out, 1),
        vec![(0, "strikes"), (960, "controller"), (960, "releases")],
        "a resize that moved nothing rearranged the events that arrived with it"
    );
}

/// The other half of #27's check, at the process boundary: it asserts nothing
/// about the order events arrived in.
///
/// This Take writes the first note's release *after* the strike that begins the
/// second — the shape a resize used to produce, here written by the author.
/// ADR-0003 keeps it, so the Edit Set below has to succeed, and the release it
/// does move has to be the only one the check looks at.
#[test]
fn a_release_the_take_arrived_with_behind_a_strike_is_left_alone() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take_setting(
        &dir.path().join("carried.mid"),
        480,
        &[(0, 3, 4)],
        &[
            common::strike(0, 60),
            common::strike(960, 60),
            common::release(960, 60),
            common::release(1440, 60),
        ],
        &[],
    );
    let out = dir.path().join("out.mid");
    let edits = common::edit_set(
        dir.path(),
        "shorten-the-second",
        r#"{"kind": "resize_note", "id": "t1:c0:p60:s960:n0", "delta_ticks": -240}"#,
    );
    common::mid()
        .arg("apply")
        .arg(&take)
        .arg(&edits)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert_eq!(
        common::events_of_track(&out, 1),
        vec![
            (0, "strikes"),
            (960, "strikes"),
            (960, "releases"),
            (1200, "releases"),
        ],
        "the release the Take arrived with was moved, or the Edit Set was refused"
    );
}

// #81: exercise the typed library refusal and the atomic file-writing boundary.
fn relative_range_cases(kind: &str, field: &str, cases: &[(i64, i128)]) {
    let dir = tempfile::tempdir().unwrap();
    let input = common::build_take_setting(
        &dir.path().join("relative.mid"),
        480,
        &[(0, 4, 4)],
        &[common::control_change(960, 11, 80)],
        &[(960, 480, 60)],
    );
    let before = std::fs::read(&input).unwrap();
    let take = battuta::Take::read(&input).unwrap();
    for &(delta, expected) in cases {
        let mut edit = if kind == "move_controller" {
            serde_json::json!({"kind":kind,"track":1,"channel":0,"controller":11,"tick":960})
        } else {
            serde_json::json!({"kind":kind,"id":"t1:c0:p60:s960:n0"})
        };
        edit[field] = delta.into();
        let set = serde_json::json!({"edits":[edit]});
        let typed: battuta::EditSet = serde_json::from_value(set.clone()).unwrap();
        let error = battuta::apply(&take, &typed).unwrap_err();
        let actual = match error {
            battuta::Error::TransposeOutOfRange {
                semitones, landed, ..
            } if kind == "transpose_note" => {
                assert_eq!(semitones, delta);
                landed
            }
            battuta::Error::MoveOutOfRange {
                delta_ticks,
                landed,
                ..
            } if kind == "move_note" => {
                assert_eq!(delta_ticks, delta);
                landed
            }
            battuta::Error::ResizeOutOfRange {
                delta_ticks,
                duration,
                ..
            } if kind == "resize_note" => {
                assert_eq!(delta_ticks, delta);
                duration
            }
            battuta::Error::ControllerMoveOutOfRange {
                from,
                delta_ticks,
                landed,
            } if kind == "move_controller" => {
                assert_eq!(from, 960);
                assert_eq!(delta_ticks, delta);
                landed
            }
            other => panic!("wrong error for {kind}: {other:?}"),
        };
        assert_eq!(actual, expected, "{kind} delta {delta}");
        let edits = dir.path().join("edits.json");
        std::fs::write(&edits, set.to_string()).unwrap();
        for existing in [false, true] {
            let output = dir
                .path()
                .join(if existing { "existing.mid" } else { "new.mid" });
            if existing {
                std::fs::write(&output, b"SENTINEL").unwrap();
            }
            let result = mid()
                .arg("apply")
                .arg(&input)
                .arg(&edits)
                .arg("-o")
                .arg(&output)
                .output()
                .unwrap();
            assert_eq!(
                result.status.code(),
                Some(1),
                "{kind} {delta}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            let error = String::from_utf8(result.stderr).unwrap();
            assert!(
                error.contains(&expected.to_string()),
                "{kind} {delta}: {error}"
            );
            assert!(
                !error.contains("panicked") && !error.contains("backtrace"),
                "{error}"
            );
            assert!(error.contains(&delta.to_string()), "{error}");
            if existing {
                assert_eq!(std::fs::read(output).unwrap(), b"SENTINEL");
            } else {
                assert!(!output.exists());
            }
            assert_eq!(std::fs::read(&input).unwrap(), before);
        }
    }
}

#[test]
fn relative_move_note_range_errors_are_exact() {
    relative_range_cases(
        "move_note",
        "delta_ticks",
        &[
            (i64::MAX, 9223372036854776767),
            (i64::MIN, -9223372036854774848),
            (-961, -1),
            (4294965856, 4294967296),
        ],
    );
}

#[test]
fn relative_transpose_range_errors_are_exact() {
    relative_range_cases(
        "transpose_note",
        "semitones",
        &[
            (i64::MAX, 9223372036854775867),
            (i64::MIN, -9223372036854775748),
            (-61, -1),
            (68, 128),
        ],
    );
}

#[test]
fn relative_resize_range_errors_are_exact() {
    relative_range_cases(
        "resize_note",
        "delta_ticks",
        &[
            (i64::MAX, 9223372036854776287),
            (i64::MIN, -9223372036854775328),
            (-480, 0),
            (4294965856, 4294966336),
        ],
    );
}

#[test]
fn relative_controller_range_errors_are_exact() {
    relative_range_cases(
        "move_controller",
        "delta_ticks",
        &[
            (i64::MAX, 9223372036854776767),
            (i64::MIN, -9223372036854774848),
            (-961, -1),
            (4294966336, 4294967296),
        ],
    );
}

#[test]
fn relative_edits_keep_valid_model_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let mut events = vec![common::control_change(960, 11, 80)];
    // Legal gap carriers let successful edits reach the final Tick without
    // confusing the absolute Tick boundary with the MIDI delta-time boundary.
    for gap in 1..=16u32 {
        events.push((
            gap * 0x0fff_ffff,
            midly::TrackEventKind::Meta(midly::MetaMessage::Text(b"")),
        ));
    }
    events.push((
        u32::MAX,
        midly::TrackEventKind::Meta(midly::MetaMessage::Text(b"")),
    ));
    let input = common::build_take_setting(
        &dir.path().join("boundaries.mid"),
        480,
        &[(0, 4, 4)],
        &events,
        &[(960, 480, 60)],
    );
    let before = std::fs::read(&input).unwrap();
    for (kind, field, delta, on, off, pitch, controller_tick) in [
        ("transpose_note", "semitones", -60i64, 960, 1440, 0u8, 960),
        ("transpose_note", "semitones", 67, 960, 1440, 127, 960),
        ("move_note", "delta_ticks", -960, 0, 480, 60, 960),
        (
            "move_note",
            "delta_ticks",
            4294965855,
            4294966815,
            4294967295,
            60,
            960,
        ),
        ("resize_note", "delta_ticks", -479, 960, 961, 60, 960),
        (
            "resize_note",
            "delta_ticks",
            4294965855,
            960,
            4294967295,
            60,
            960,
        ),
        ("move_controller", "delta_ticks", -960, 960, 1440, 60, 0),
        (
            "move_controller",
            "delta_ticks",
            4294966335,
            960,
            1440,
            60,
            4294967295,
        ),
    ] {
        let mut edit = if kind == "move_controller" {
            serde_json::json!({"kind":kind,"track":1,"channel":0,"controller":11,"tick":960})
        } else {
            serde_json::json!({"kind":kind,"id":"t1:c0:p60:s960:n0"})
        };
        edit[field] = delta.into();
        let edits = edit_set(dir.path(), "valid", &edit.to_string());
        let output = dir.path().join("output.mid");
        mid()
            .arg("apply")
            .arg(&input)
            .arg(&edits)
            .arg("-o")
            .arg(&output)
            .assert()
            .success();
        let bytes = std::fs::read(&output).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        let mut actual = Vec::new();
        let mut tick = 0;
        for event in &smf.tracks[1] {
            tick += event.delta.as_int();
            if let midly::TrackEventKind::Midi { channel, message } = event.kind {
                assert_eq!(channel.as_int(), 0);
                let value = match message {
                    midly::MidiMessage::NoteOn { key, vel } => {
                        (tick, 0x90, key.as_int(), vel.as_int())
                    }
                    midly::MidiMessage::NoteOff { key, vel } => {
                        (tick, 0x80, key.as_int(), vel.as_int())
                    }
                    midly::MidiMessage::Controller { controller, value } => {
                        (tick, 0xb0, controller.as_int(), value.as_int())
                    }
                    other => panic!("unexpected {other:?}"),
                };
                actual.push(value);
            }
        }
        actual.sort_unstable();
        let mut expected = vec![
            (on, 0x90, pitch, 64),
            (off, 0x80, pitch, 0),
            (controller_tick, 0xb0, 11, 80),
        ];
        expected.sort_unstable();
        assert_eq!(actual, expected, "{kind} {delta}");
        assert_eq!(std::fs::read(&input).unwrap(), before);
    }
}

#[test]
fn apply_still_reports_the_first_construction_conflict_in_traversal_order() {
    use common::build_state_tracks;

    let dir = tempfile::tempdir().unwrap();
    let take = build_state_tracks(&dir.path().join("base.mid"), &[vec![], vec![], vec![]]);
    let edits = edit_set(
        dir.path(),
        "unranked",
        r#"
            {"kind":"set_program","track":0,"tick":120,"channel":0,"program":40},
            {"kind":"set_program","track":1,"tick":0,"channel":0,"program":50},
            {"kind":"add_note","track":2,"start":0,"duration":60,"channel":0,"pitch":60,"velocity":64},
            {"kind":"add_note","track":2,"start":120,"duration":60,"channel":0,"pitch":62,"velocity":64}
        "#,
    );
    let output = dir.path().join("refused.mid");
    let failure = mid()
        .arg("apply")
        .args([&take, &edits])
        .arg("-o")
        .arg(&output)
        .assert()
        .code(1);
    let first_conflict = concat!(
        "mid: at tick 120, this Edit Set leaves a program change for channel 0 on track 0, ",
        "while track 2 strikes that channel at the same tick. A Rank orders events within one ",
        "track; these are on two, and the file states no order between them, so which one a ",
        "synthesiser meets first is not something your Take says. Those notes would sound under ",
        "either state depending on the player. Nothing has been written.\n\n",
        "State it on track 2, which carries those notes, or at a tick where channel 0 strikes ",
        "nothing. For a note Edit, move the strike to a tick without this cross-track statement. ",
        "If you know what you are doing here, name the site: --allow-unranked t0:c0:s120\n",
    );
    assert_eq!(
        std::str::from_utf8(&failure.get_output().stderr).unwrap(),
        first_conflict
    );
    assert!(!output.exists());
}

#[test]
fn deleting_the_held_note_can_expose_a_release_and_strike_across_tracks() {
    let dir = tempfile::tempdir().unwrap();
    for (pitch, repeat_velocity, refuses) in
        [(60, false, true), (60, true, true), (61, false, false)]
    {
        let input = common::build_note_event_take(
            &dir.path().join("history.mid"),
            &[
                vec![(0, 0x90, 60, 80), (15, 0x80, 60, 0)],
                vec![(10, 0x80, pitch, 17)],
                vec![(10, 0x90, 60, 90), (20, 0x80, 60, 99)],
            ],
        );
        let mut edits = vec![r#"{"kind":"delete_note","id":"t0:c0:p60:s0:n0"}"#];
        if repeat_velocity {
            edits.push(r#"{"kind":"set_velocity","id":"t2:c0:p60:s10:n0","velocity":90}"#);
        }
        let edits = edit_set(dir.path(), "delete", &edits.join(","));
        let output = dir.path().join("output.mid");
        let bytes = std::fs::read(&input).unwrap();
        let mut command = mid();
        command
            .arg("apply")
            .args([&input, &edits])
            .arg("-o")
            .arg(&output);
        if refuses {
            command
                .assert()
                .failure()
                .stderr(predicates::str::contains("tick 10"))
                .stderr(predicates::str::contains("tracks 1 and 2"))
                .stderr(predicates::str::contains(
                    "release and strike of the same key",
                ));
            assert!(!output.exists());
        } else {
            command.assert().success();
            let expected = common::build_note_event_take(
                &dir.path().join("expected.mid"),
                &[
                    vec![],
                    vec![(10, 0x80, 61, 17)],
                    vec![(10, 0x90, 60, 90), (20, 0x80, 60, 99)],
                ],
            );
            assert_eq!(event_stream(&output), event_stream(&expected));
        }
        assert_eq!(std::fs::read(&input).unwrap(), bytes);
    }
}

#[test]
fn newly_coincident_releases_across_tracks_cannot_change_messages_by_merge_order() {
    let dir = tempfile::tempdir().unwrap();
    for (pitch, release, refuses) in [(60, 99, true), (60, 17, false), (61, 99, false)] {
        let input = common::build_note_event_take(
            &dir.path().join("source.mid"),
            &[
                vec![(0, 0x90, 60, 80), (10, 0x80, 60, 17)],
                vec![(5, 0x90, pitch, 90), (15, 0x80, pitch, release)],
            ],
        );
        let edits = edit_set(
            dir.path(),
            "resize",
            r#"{"kind":"resize_note","id":"t0:c0:p60:s0:n0","delta_ticks":5}"#,
        );
        let output = dir.path().join("output.mid");
        let mut command = mid();
        command
            .arg("apply")
            .args([&input, &edits])
            .arg("-o")
            .arg(&output);
        if refuses {
            command
                .assert()
                .failure()
                .stderr(predicates::str::contains("t0:c0:p60:s0:n0"))
                .stderr(predicates::str::contains("t1:c0:p60:s5:n0"))
                .stderr(predicates::str::contains("tick 15"))
                .stderr(predicates::str::contains("different messages"));
            assert!(!output.exists());
        } else {
            command.assert().success();
            let expected = common::build_note_event_take(
                &dir.path().join("expected.mid"),
                &[
                    vec![(0, 0x90, 60, 80), (15, 0x80, 60, 17)],
                    vec![(5, 0x90, pitch, 90), (15, 0x80, pitch, release)],
                ],
            );
            assert_eq!(event_stream(&output), event_stream(&expected));
        }
    }
}

#[test]
fn either_coincident_release_site_can_be_left_unranked() {
    let dir = tempfile::tempdir().unwrap();
    let take = |name: &str, end| {
        common::build_note_event_take(
            &dir.path().join(name),
            &[
                vec![(0, 0x92, 60, 80), (end, 0x82, 60, 17)],
                vec![(5, 0x92, 60, 90), (15, 0x82, 60, 99)],
                vec![(5, 0x92, 62, 90), (15, 0x82, 62, 99)],
            ],
        )
    };
    let input = take("source.mid", 10);
    let expected = take("expected.mid", 15);
    let input_bytes = std::fs::read(&input).unwrap();
    let edits = edit_set(
        dir.path(),
        "resize",
        r#"{"kind":"resize_note","id":"t0:c2:p60:s0:n0","delta_ticks":5}"#,
    );
    let output = dir.path().join("output.mid");
    let apply = |site: &str| {
        let mut command = mid();
        command
            .arg("apply")
            .args([&input, &edits])
            .arg("-o")
            .arg(&output)
            .args(["--allow-unranked", site]);
        command
    };
    for site in ["t0:c2:s15", "t1:c2:s15"] {
        apply(site).assert().success();
        assert_eq!(event_stream(&output), event_stream(&expected));
    }
    let previous = b"previous output";
    std::fs::write(&output, previous).unwrap();
    for site in ["t0:c2:s10", "t0:c0:s15", "t2:c2:s15"] {
        apply(site)
            .assert()
            .failure()
            .stderr(predicates::str::contains("at tick 15"))
            .stderr(predicates::str::contains("different messages"));
        assert_eq!(std::fs::read(&output).unwrap(), previous);
    }
    assert_eq!(std::fs::read(&input).unwrap(), input_bytes);
}

#[test]
fn a_zero_controller_move_preserves_its_place_after_the_program() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let named = |name: &str| dir.path().join(format!("{name}.mid"));
    let tail = [strike(600, 60), release(720, 60)];
    let source = build_state_tracks(
        &named("source"),
        &[vec![program_change(480, 7), control_change(480, 0, 1)]
            .into_iter()
            .chain(tail)
            .collect()],
    );
    let moved = build_state_tracks(
        &named("moved"),
        &[vec![control_change(479, 0, 1), program_change(480, 7)]
            .into_iter()
            .chain(tail)
            .collect()],
    );
    for (delta, expected) in [(0, &source), (-1, &moved)] {
        let request = format!(
            r#"{{"kind":"move_controller","track":0,"channel":0,"controller":0,"tick":480,"delta_ticks":{delta}}}"#
        );
        let actual = common::apply_state_case(&source, &request, &[], true);
        assert_eq!(event_stream(&actual), event_stream(expected));
    }
}

#[test]
fn transposing_a_note_keeps_the_release_after_the_damper() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for pedal_tick in [479, 480] {
        let events = |pitch| {
            vec![
                strike(120, pitch),
                control_change(pedal_tick, 64, 122),
                release(480, pitch),
                strike(480, 57),
                release(600, 57),
                control_change(720, 64, 0),
            ]
        };
        let source = build_state_tracks(&dir.path().join("source.mid"), &[events(62)]);
        let expected = build_state_tracks(&dir.path().join("expected.mid"), &[events(63)]);
        let actual = common::apply_state_case(
            &source,
            r#"{"kind":"transpose_note","id":"t0:c0:p62:s120:n0","semitones":1}"#,
            &[],
            true,
        );
        assert_eq!(event_stream(&actual), event_stream(&expected));
    }
}

#[test]
fn setting_a_damper_value_keeps_its_place_before_the_release() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, value| {
        build_state_tracks(
            &dir.path().join(name),
            &[vec![
                strike(120, 60),
                control_change(480, 64, value),
                release(480, 60),
                control_change(1440, 64, 0),
            ]],
        )
    };
    let source = take("caught.mid", 127);
    let changed = take("caught-with-126.mid", 126);
    let set = |value| {
        format!(
            r#"{{"kind":"set_controller","track":0,"channel":0,"controller":64,"tick":480,"value":{value}}}"#
        )
    };
    for (edits, expected) in [
        (set(127), &source),
        (set(126), &changed),
        (format!("{}, {}", set(126), set(127)), &source),
    ] {
        let output = common::apply_state_case(&source, &edits, &[], true);
        assert_eq!(event_stream(&output), event_stream(expected), "{edits}");
    }
}

#[test]
fn setting_a_controller_crosses_a_gm_system_on_that_would_clear_it() {
    use common::{build_state_tracks, control_change, release, strike};
    use midly::TrackEventKind;

    let dir = tempfile::tempdir().unwrap();
    let strike = strike(480, 60);
    let release = release(720, 60);
    for payload in [
        &[0x7e, 0x7f, 0x09, 0x01, 0xf7][..],
        &[0x7e, 0x7f, 0x09, 0x03, 0xf7][..],
    ] {
        let reset = (480, TrackEventKind::SysEx(payload));
        for (number, original) in [(11, 80), (64, 127)] {
            let held = control_change(480, number, original);
            for (arrival, prefix) in [
                (vec![held, strike, reset, release], [strike, reset]),
                (vec![reset, strike, held, release], [reset, strike]),
            ] {
                let source = build_state_tracks(&dir.path().join("source.mid"), &[arrival]);
                for value in [original, original - 1] {
                    let expected = build_state_tracks(
                        &dir.path().join("expected.mid"),
                        &[vec![
                            prefix[0],
                            prefix[1],
                            control_change(480, number, value),
                            release,
                        ]],
                    );
                    let edit = format!(
                        r#"{{"kind":"set_controller","track":0,"channel":0,"controller":{number},"tick":480,"value":{value}}}"#
                    );
                    let output = common::apply_state_case(&source, &edit, &[], true);
                    assert_eq!(event_stream(&output), event_stream(&expected), "{edit}");
                }
            }
        }
    }
}

#[test]
fn a_controller_pair_already_in_the_source_survives_a_restatement() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let source = |first| {
        build_state_tracks(
            &dir.path().join("controllers.mid"),
            &[
                vec![control_change(240, 11, first)],
                vec![
                    control_change(240, 11, 90),
                    strike(480, 60),
                    release(600, 60),
                ],
            ],
        )
    };
    let set = |value| {
        format!(
            r#"{{"kind":"set_controller","track":0,"channel":0,"controller":11,"tick":240,"value":{value}}}"#
        )
    };
    let input = source(30);
    for edits in [set(30), format!("{}, {}", set(40), set(30))] {
        let output = common::apply_state_case(&input, &edits, &[], true);
        assert_eq!(event_stream(&output), event_stream(&input));
        std::fs::remove_file(output).unwrap();
    }
    common::apply_state_case(&input, &set(40), &[], false);
    let output = common::apply_state_case(&input, &set(90), &[], true);
    assert_eq!(event_stream(&output), event_stream(&source(90)));
    std::fs::remove_file(output).unwrap();
    common::apply_state_case(&source(90), &set(30), &[], false);
}

#[test]
fn a_strike_returning_to_its_tick_keeps_a_carried_bend_relation() {
    use common::{build_state_tracks, pitch_bend, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let source = |at| {
        build_state_tracks(
            &dir.path().join("bend.mid"),
            &[
                vec![pitch_bend(480, -4096)],
                vec![strike(at, 60), release(960, 60)],
            ],
        )
    };
    let moved = |at, delta| {
        format!(r#"{{"kind":"move_note","id":"t1:c0:p60:s{at}:n0","delta_ticks":{delta}}}"#)
    };
    let input = source(480);
    let edits = format!("{}, {}", moved(480, 1), moved(480, -1));
    let output = common::apply_state_case(&input, &edits, &[], true);
    assert_eq!(event_stream(&output), event_stream(&input));
    std::fs::remove_file(output).unwrap();
    common::apply_state_case(&source(479), &moved(479, 1), &[], false);
}

const GM_RESET_TICK: u32 = 960;

fn gm_reset_packets() -> impl Iterator<Item = Vec<(u32, midly::TrackEventKind<'static>)>> {
    use midly::TrackEventKind;

    [
        (&[0x7e, 0x7f, 0x09, 0x01, 0xf7][..], &[0x09, 0x01, 0xf7][..]),
        (&[0x7e, 0x7f, 0x09, 0x03, 0xf7][..], &[0x09, 0x03, 0xf7][..]),
    ]
    .into_iter()
    .flat_map(|(complete, continuation)| {
        let prefix = TrackEventKind::SysEx(&[0x7e, 0x7f]);
        let finish = (GM_RESET_TICK, TrackEventKind::Escape(continuation));
        [
            vec![(GM_RESET_TICK, TrackEventKind::SysEx(complete))],
            vec![(GM_RESET_TICK, prefix), finish],
            vec![(GM_RESET_TICK - 1, prefix), finish],
        ]
    })
}

fn refuses_gm_reset_meeting(source: &Path, edit: &str, participant: &str, site: &str) {
    let dir = source.parent().unwrap();
    let set = edit_set(dir, "gm-edit", edit);
    let output = dir.join("refused.mid");
    let wrong_sites = if site == "t0:c0:s960" {
        ["t1:c0:s960", "t0:c1:s960", "t0:c0:s959"]
    } else {
        ["t0:c0:s960", "t1:c1:s960", "t1:c0:s959"]
    };
    for allowed in [None].into_iter().chain(wrong_sites.map(Some)) {
        let mut command = mid();
        command
            .arg("apply")
            .arg(source)
            .arg(&set)
            .arg("-o")
            .arg(&output);
        if let Some(allowed) = allowed {
            command.arg("--allow-unranked").arg(allowed);
        }
        command
            .assert()
            .failure()
            .stderr(predicates::str::contains("General MIDI System On"))
            .stderr(predicates::str::contains(participant))
            .stderr(predicates::str::contains("track 0"))
            .stderr(predicates::str::contains("track 1"))
            .stderr(predicates::str::contains("channel 0"))
            .stderr(predicates::str::contains("tick 960"))
            .stderr(predicates::str::contains(format!(
                "--allow-unranked {site}"
            )));
        assert!(!output.exists());
    }
    common::apply_state_case(source, edit, &[], false);
}

#[test]
fn a_new_strike_cannot_land_across_tracks_from_a_gm_reset() {
    use common::{apply_state_case, build_state_tracks, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for reset in gm_reset_packets() {
        for track in [1, 0] {
            let example = |start| {
                let mut tracks = vec![reset.clone(), Vec::new()];
                tracks[track].extend([strike(start, 60), release(start + 480, 60)]);
                tracks
            };
            let source = build_state_tracks(&dir.path().join("gm.mid"), &example(1080));
            for start in [960, 959, 961] {
                if track == 0 && start < GM_RESET_TICK {
                    continue;
                }
                let delta = i64::from(start) - 1080;
                let request = format!(
                    r#"{{"kind":"move_note","id":"t{track}:c0:p60:s1080:n0","delta_ticks":{delta}}}"#
                );
                let allowance = if track == 1 && start == GM_RESET_TICK {
                    let site = "t0:c0:s960";
                    refuses_gm_reset_meeting(&source, &request, "strikes", site);
                    &["t0:c0:s960"][..]
                } else {
                    &[]
                };
                let output = apply_state_case(&source, &request, allowance, true);
                let expected =
                    build_state_tracks(&dir.path().join("expected.mid"), &example(start));
                assert_eq!(event_stream(&output), event_stream(&expected));
                std::fs::remove_file(output).unwrap();
            }
        }
    }
}

#[test]
fn a_new_program_cannot_land_across_tracks_from_a_gm_reset() {
    use common::{apply_state_case, build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for reset in gm_reset_packets() {
        let source_tracks = [reset, vec![strike(1080, 60), release(1440, 60)]];
        let source = build_state_tracks(&dir.path().join("gm.mid"), &source_tracks);
        for (track, tick) in [(1, 960), (1, 959), (1, 961), (0, 960)] {
            let request = format!(
                r#"{{"kind":"set_program","track":{track},"channel":0,"tick":{tick},"program":40}}"#
            );
            let allowance = if track == 1 && tick == GM_RESET_TICK {
                let site = "t1:c0:s960";
                refuses_gm_reset_meeting(&source, &request, "program change", site);
                &["t1:c0:s960"][..]
            } else {
                &[]
            };
            let output = apply_state_case(&source, &request, allowance, true);
            let mut expected_tracks = source_tracks.clone();
            let at = if track == 0 {
                expected_tracks[0].len()
            } else {
                0
            };
            expected_tracks[track].insert(at, program_change(tick, 40));
            let expected = build_state_tracks(&dir.path().join("expected.mid"), &expected_tracks);
            assert_eq!(event_stream(&output), event_stream(&expected));
            std::fs::remove_file(output).unwrap();
        }
    }
}

#[test]
fn a_carried_cross_track_gm_reset_meeting_stays_usable() {
    use common::{apply_state_case, build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for reset in gm_reset_packets() {
        let source = build_state_tracks(
            &dir.path().join("carried.mid"),
            &[
                reset.clone(),
                vec![
                    program_change(960, 40),
                    strike(960, 60),
                    release(1440, 60),
                    strike(1500, 62),
                    release(1560, 62),
                ],
            ],
        );
        let unrelated = r#"{"kind":"move_note","id":"t1:c0:p62:s1500:n0","delta_ticks":1}"#;
        let output = apply_state_case(&source, unrelated, &[], true);
        let expected = build_state_tracks(
            &dir.path().join("expected.mid"),
            &[
                reset.clone(),
                vec![
                    program_change(960, 40),
                    strike(960, 60),
                    release(1440, 60),
                    strike(1501, 62),
                    release(1561, 62),
                ],
            ],
        );
        assert_eq!(event_stream(&output), event_stream(&expected));

        let carried = concat!(
            r#"{"kind":"set_program","track":1,"channel":0,"tick":960,"program":41},"#,
            r#"{"kind":"move_note","id":"t1:c0:p60:s960:n0","delta_ticks":1},"#,
            r#"{"kind":"move_note","id":"t1:c0:p60:s960:n0","delta_ticks":-1}"#,
        );
        let output = apply_state_case(&source, carried, &[], true);
        let expected = build_state_tracks(
            &dir.path().join("expected.mid"),
            &[
                reset,
                vec![
                    program_change(960, 41),
                    strike(960, 60),
                    release(1440, 60),
                    strike(1500, 62),
                    release(1560, 62),
                ],
            ],
        );
        assert_eq!(event_stream(&output), event_stream(&expected));
    }
}

fn midi_port(tick: u32, port: u8) -> (u32, midly::TrackEventKind<'static>) {
    (
        tick,
        midly::TrackEventKind::Meta(midly::MetaMessage::MidiPort(midly::num::u7::new(port))),
    )
}

fn routed_gm_reset(
    packets: &[(u32, midly::TrackEventKind<'static>)],
    port: Option<u8>,
) -> Vec<(u32, midly::TrackEventKind<'static>)> {
    port.map(|port| midi_port(0, port))
        .into_iter()
        .chain(packets.iter().copied())
        .chain([midi_port(GM_RESET_TICK, 1)])
        .collect()
}

#[test]
fn a_new_program_uses_its_written_port_against_a_gm_reset() {
    use common::{apply_state_case, build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let request = r#"{"kind":"set_program","track":1,"channel":0,"tick":960,"program":40}"#;
    let voice = |program: bool| {
        let mut events = vec![midi_port(960, 1)];
        events.extend(program.then(|| program_change(960, 40)));
        events.extend([midi_port(1080, 2), strike(1080, 60), release(1440, 60)]);
        events
    };
    for packets in gm_reset_packets() {
        for reset_port in [Some(0), Some(1), None] {
            let reset = routed_gm_reset(&packets, reset_port);
            let source = build_state_tracks(
                &dir.path().join("source.mid"),
                &[reset.clone(), voice(false)],
            );
            let allowance = if reset_port == Some(0) {
                &[][..]
            } else {
                refuses_gm_reset_meeting(&source, request, "program change", "t1:c0:s960");
                &["t1:c0:s960"][..]
            };
            let actual = apply_state_case(&source, request, allowance, true);
            let expected =
                build_state_tracks(&dir.path().join("expected.mid"), &[reset, voice(true)]);
            assert_eq!(event_stream(&actual), event_stream(&expected));
            std::fs::remove_file(actual).unwrap();
        }
    }
}

#[test]
fn a_moved_strike_uses_its_destination_port_against_a_gm_reset() {
    use common::{apply_state_case, build_state_tracks, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let request = r#"{"kind":"move_note","id":"t1:c0:p60:s1080:n0","delta_ticks":-120}"#;
    let voice = |strike_tick, release_tick| {
        let mut events = vec![
            midi_port(960, 1),
            midi_port(1000, 2),
            strike(strike_tick, 60),
            release(release_tick, 60),
        ];
        events.sort_by_key(|&(tick, _)| tick);
        events
    };
    for packets in gm_reset_packets() {
        let ports = if packets.len() == 1 {
            &[Some(1)][..]
        } else {
            &[Some(0), Some(1), None][..]
        };
        for &reset_port in ports {
            let reset = routed_gm_reset(&packets, reset_port);
            let source = build_state_tracks(
                &dir.path().join("source.mid"),
                &[reset.clone(), voice(1080, 1110)],
            );
            let allowance = if reset_port == Some(0) {
                &[][..]
            } else {
                refuses_gm_reset_meeting(&source, request, "strikes", "t0:c0:s960");
                &["t0:c0:s960"][..]
            };
            let actual = apply_state_case(&source, request, allowance, true);
            let expected =
                build_state_tracks(&dir.path().join("expected.mid"), &[reset, voice(960, 990)]);
            assert_eq!(event_stream(&actual), event_stream(&expected));
            std::fs::remove_file(actual).unwrap();
        }
    }
}

#[test]
fn an_added_note_can_reassign_an_existing_release_message() {
    let dir = tempfile::tempdir().unwrap();
    let add = r#"{"kind":"add_note","track":0,"channel":0,"pitch":60,"start":5,"duration":15,"velocity":90}"#;
    let edits = edit_set(dir.path(), "add", add);
    for (status, velocity) in [(0x80, 17), (0x90, 0), (0x80, 0)] {
        let input = common::build_note_event_take(
            &dir.path().join("source.mid"),
            &[vec![(0, 0x90, 60, 80), (20, status, 60, velocity)]],
        );
        let expected = common::build_note_event_take(
            &dir.path().join("expected.mid"),
            &[vec![
                (0, 0x90, 60, 80),
                (5, 0x90, 60, 90),
                (20, 0x80, 60, 0),
                (20, status, 60, velocity),
            ]],
        );
        let output = dir.path().join("output.mid");
        mid()
            .arg("apply")
            .args([&input, &edits])
            .arg("-o")
            .arg(&output)
            .assert()
            .success();
        assert_eq!(event_stream(&output), event_stream(&expected));
    }
}

#[test]
fn transposing_onto_a_shared_key_keeps_the_releases_in_place() {
    use common::{build_state_tracks, control_change, strike};
    use midly::{
        num::{u4, u7},
        MidiMessage, TrackEventKind,
    };
    let dir = tempfile::tempdir().unwrap();
    let release = |pitch, velocity| {
        (
            480,
            TrackEventKind::Midi {
                channel: u4::new(0),
                message: MidiMessage::NoteOff {
                    key: u7::new(pitch),
                    vel: u7::new(velocity),
                },
            },
        )
    };
    let events = |pitch| {
        vec![
            strike(120, 87),
            strike(240, pitch),
            release(87, 17),
            control_change(480, 64, 127),
            release(pitch, 99),
        ]
    };
    let input = build_state_tracks(&dir.path().join("source.mid"), &[events(86)]);
    let expected = build_state_tracks(&dir.path().join("expected.mid"), &[events(87)]);
    let edits = edit_set(
        dir.path(),
        "transpose",
        r#"{"kind":"transpose_note","id":"t0:c0:p86:s240:n0","semitones":1}"#,
    );
    let output = dir.path().join("output.mid");
    mid()
        .arg("apply")
        .args([&input, &edits])
        .arg("-o")
        .arg(&output)
        .assert()
        .success();
    assert_eq!(event_stream(&output), event_stream(&expected));
}

#[test]
fn resizing_a_release_onto_a_carried_release_can_exchange_their_messages() {
    let dir = tempfile::tempdir().unwrap();
    let input = common::build_note_event_take(
        &dir.path().join("source.mid"),
        &[vec![
            (0, 0x90, 60, 80),
            (5, 0x90, 60, 90),
            (20, 0x80, 60, 17),
            (30, 0x80, 60, 99),
        ]],
    );
    let edits = edit_set(
        dir.path(),
        "resize",
        r#"{"kind":"resize_note","id":"t0:c0:p60:s5:n0","delta_ticks":-10}"#,
    );
    let output = dir.path().join("output.mid");
    mid()
        .arg("apply")
        .args([&input, &edits])
        .arg("-o")
        .arg(&output)
        .assert()
        .success();
    let expected = common::build_note_event_take(
        &dir.path().join("expected.mid"),
        &[vec![
            (0, 0x90, 60, 80),
            (5, 0x90, 60, 90),
            (20, 0x80, 60, 99),
            (20, 0x80, 60, 17),
        ]],
    );
    assert_eq!(event_stream(&output), event_stream(&expected));
}

#[test]
fn the_last_release_moved_to_a_shared_tick_is_placed_first() {
    let dir = tempfile::tempdir().unwrap();
    let input = common::build_note_event_take(
        &dir.path().join("source.mid"),
        &[vec![
            (0, 0x90, 60, 80),
            (5, 0x90, 60, 90),
            (20, 0x80, 60, 17),
            (30, 0x80, 60, 99),
        ]],
    );
    let early = r#"{"kind":"resize_note","id":"t0:c0:p60:s0:n0","delta_ticks":20}"#;
    let late = r#"{"kind":"resize_note","id":"t0:c0:p60:s5:n0","delta_ticks":10}"#;
    let output = dir.path().join("output.mid");
    for (first, second, first_release, second_release) in
        [(early, late, 99, 17), (late, early, 17, 99)]
    {
        let edits = edit_set(dir.path(), "move-releases", &format!("{first},{second}"));
        mid()
            .arg("apply")
            .args([&input, &edits])
            .arg("-o")
            .arg(&output)
            .assert()
            .success();
        let expected = common::build_note_event_take(
            &dir.path().join("expected.mid"),
            &[vec![
                (0, 0x90, 60, 80),
                (5, 0x90, 60, 90),
                (40, 0x80, 60, first_release),
                (40, 0x80, 60, second_release),
            ]],
        );
        assert_eq!(event_stream(&output), event_stream(&expected));
    }
}

#[test]
fn a_move_onto_the_tuning_of_its_key_requires_the_tuning_site_allowance() {
    use common::{apply_state_case, build_state_tracks, release, strike};
    use midly::TrackEventKind::SysEx;

    const E: &[u8] = &[
        0x7e, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 114, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    const C: &[u8] = &[
        0x7e, 0x7f, 8, 8, 0, 0, 1, 114, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    let dir = tempfile::tempdir().unwrap();
    let request = r#"{"kind":"move_note","id":"t1:c0:p76:s1020:n0","delta_ticks":-60}"#;
    for (tick, tuning, port, refuses) in [
        (960, E, 1, true),
        (928, E, 1, false),
        (960, C, 1, false),
        (960, E, 2, false),
    ] {
        let tuning = vec![midi_port(tick, port), (tick, SysEx(tuning))];
        let voice = vec![midi_port(0, 1), strike(1020, 76), release(1200, 76)];
        let source = build_state_tracks(&dir.path().join("source.mid"), &[tuning.clone(), voice]);
        let allowed: &[_] = if refuses {
            let edits = edit_set(dir.path(), "move", request);
            mid()
                .arg("apply")
                .args([&source, &edits])
                .arg("-o")
                .arg(dir.path().join("refused.mid"))
                .assert()
                .failure()
                .stderr(predicates::str::contains("non-real-time tuning and strike"))
                .stderr(predicates::str::contains("tracks 0 and 1"))
                .stderr(predicates::str::contains("t0:c0:s960"));
            &["t0:c0:s960"]
        } else {
            &[]
        };
        let actual = apply_state_case(&source, request, allowed, true);
        let expected = build_state_tracks(
            &dir.path().join("expected.mid"),
            &[
                tuning,
                vec![midi_port(0, 1), strike(960, 76), release(1140, 76)],
            ],
        );
        assert_eq!(event_stream(&actual), event_stream(&expected));
        std::fs::remove_file(actual).unwrap();
    }
}

#[test]
fn a_same_tick_raise_on_another_track_makes_a_zero_restore_causal() {
    use common::{apply_state_case, build_state_tracks, release, strike};
    use midly::TrackEventKind::SysEx;

    const RAISE: &[u8] = &[
        0x7f, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 114, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    const ZERO: &[u8] = &[
        0x7e, 0x7f, 8, 8, 0, 0, 1, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
    ];
    let dir = tempfile::tempdir().unwrap();
    let request = r#"{"kind":"move_note","id":"t2:c0:p76:s1020:n0","delta_ticks":-60}"#;
    let raise = vec![(960, SysEx(RAISE))];
    let restore = vec![(960, SysEx(ZERO))];
    let source = build_state_tracks(
        &dir.path().join("source.mid"),
        &[
            raise.clone(),
            restore.clone(),
            vec![strike(1020, 76), release(1200, 76)],
        ],
    );
    let edits = edit_set(dir.path(), "move", request);
    let out = dir.path().join("refused.mid");
    mid()
        .arg("apply")
        .args([&source, &edits])
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicates::str::contains("tracks 1 and 2"))
        .stderr(predicates::str::contains("t1:c0:s960"));
    assert!(!out.exists());
    let actual = apply_state_case(&source, request, &["t1:c0:s960"], true);
    let expected = build_state_tracks(
        &dir.path().join("expected.mid"),
        &[raise, restore, vec![strike(960, 76), release(1140, 76)]],
    );
    assert_eq!(event_stream(&actual), event_stream(&expected));
}
