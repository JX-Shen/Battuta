//! The SMF header and chunk lengths state what a Take should contain (#97).

mod common;

use common::mid;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

// Format 1, two tracks, 480 PPQ. Each track strikes a note at Tick 0
// and releases it at Tick 480, then ends. The variants below remove bytes
// without changing the declarations being tested.
const TWO_TRACKS: &[u8] = b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0\
    MTrk\0\0\0\x0d\0\x90\x3c\x50\x83\x60\x80\x3c\x40\0\xff\x2f\0\
    MTrk\0\0\0\x0d\0\x91\x30\x50\x83\x60\x81\x30\x40\0\xff\x2f\0";
const TRACK_ONE_END: usize = 35;

fn take(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

struct Case {
    path: PathBuf,
    tracks: usize,
    notes: usize,
    truncated: Value,
    why: Option<&'static str>,
}

fn cases(dir: &Path) -> [Case; 5] {
    let mut one_track = TWO_TRACKS[..TRACK_ONE_END].to_vec();
    one_track[11] = 1;
    [
        Case {
            path: take(dir, "one.mid", &one_track),
            tracks: 1,
            notes: 1,
            truncated: Value::Null,
            why: None,
        },
        Case {
            path: take(dir, "two.mid", TWO_TRACKS),
            tracks: 2,
            notes: 2,
            truncated: Value::Null,
            why: None,
        },
        Case {
            path: take(dir, "missing.mid", &TWO_TRACKS[..TRACK_ONE_END]),
            tracks: 1,
            notes: 1,
            truncated: json!({"missing_tracks": {"first": 1, "last": 1}}),
            why: Some("missing track 1"),
        },
        Case {
            path: take(dir, "cut-between-events.mid", &TWO_TRACKS[..52]),
            tracks: 2,
            notes: 2,
            truncated: json!({"truncated_track": {"track": 1, "byte": 52, "declared_end": 56}}),
            why: Some("track 1 is truncated at byte 52 (declared end 56)"),
        },
        Case {
            path: take(dir, "cut-inside-event.mid", &TWO_TRACKS[..51]),
            tracks: 2,
            notes: 1,
            truncated: json!({
                "truncated_track": {"track": 1, "byte": 51, "declared_end": 56},
                "unreleased_strikes": [{"track": 1, "channel": 1, "pitch": 48, "tick": 0}]
            }),
            why: Some("track 1 is truncated at byte 51 (declared end 56)"),
        },
    ]
}

fn short_header(dir: &Path) -> Case {
    Case {
        path: take(dir, "short-mthd.mid", b"MThd\0\0\0\x07\0\x01\0\x01\x01\xe0"),
        tracks: 0,
        notes: 0,
        truncated: json!({"missing_tracks": {"first": 0, "last": 0}}),
        why: Some("missing track 0"),
    }
}

fn reading(command: &str, case: &Case) -> Value {
    let path = &case.path;
    let output = mid().args([command, "--json"]).arg(path).output().unwrap();
    assert!(output.status.success(), "{command} {path:?}: {output:?}");
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value.get("truncated"),
        Some(&case.truncated),
        "{command} {path:?}"
    );
    let human = mid().arg(command).arg(path).output().unwrap();
    assert!(human.status.success(), "{command} {path:?}: {human:?}");
    if let Some(reason) = case.why {
        let stdout = std::str::from_utf8(&human.stdout).unwrap();
        let first = stdout.lines().next().unwrap();
        assert!(first.starts_with("incomplete Take"), "{first}");
        assert!(first.contains(reason), "{first}");
    }
    value
}

#[test]
fn info_reports_the_tracks_it_reads_and_the_truncation() {
    let dir = tempfile::tempdir().unwrap();
    for case in cases(dir.path()) {
        let info = reading("info", &case);
        assert_eq!(info["tracks"], case.tracks);
    }
}

#[test]
fn info_reports_a_missing_track_after_a_short_header() {
    let dir = tempfile::tempdir().unwrap();
    let case = short_header(dir.path());
    assert_eq!(reading("info", &case)["tracks"], case.tracks);
}

#[test]
fn inspect_keeps_the_known_notes_and_reports_unreleased_strikes() {
    let dir = tempfile::tempdir().unwrap();
    for case in cases(dir.path()) {
        let listing = reading("inspect", &case);
        let notes = listing["notes"].as_array().unwrap();
        assert_eq!(notes.len(), case.notes);
        assert_eq!(notes[0]["pitch"], 60);
        assert_eq!(notes[0]["duration"], 480);
        if case.notes == 2 {
            assert_eq!(notes[1]["pitch"], 48);
            assert_eq!(notes[1]["duration"], 480);
        }
    }
}

fn refuses(output: std::process::Output, path: &Path, reason: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(stderr.contains(&*path.to_string_lossy()), "{stderr}");
    assert!(stderr.contains(reason), "{stderr}");
}

#[test]
fn a_complete_track_with_an_unreadable_event_is_refused_where_it_fails() {
    let dir = tempfile::tempdir().unwrap();
    // Track 0 contains a marker at Tick 600 after the release at Tick 480.
    let mut complete = TWO_TRACKS.to_vec();
    complete[21] += 5;
    complete.splice(31..31, [0x78, 0xff, 0x06, 1, b'M']);
    let healthy = take(dir.path(), "marker.mid", &complete);

    // The same one-byte payload cannot carry a Key Signature.
    complete[33] = 0x59;
    let broken = take(dir.path(), "short-key-signature.mid", &complete);
    for name in ["info", "inspect", "diff"] {
        let mut command = mid();
        command.args([name, "--json"]).arg(&healthy);
        if name == "diff" {
            command.arg(&healthy);
        }
        command.assert().success();

        let mut command = mid();
        command.args([name, "--json"]).arg(&broken);
        if name == "diff" {
            command.arg(&healthy);
        }
        refuses(
            command.output().unwrap(),
            &broken,
            "track 0, byte 31, tick 600",
        );
    }
}

#[test]
fn diff_refuses_truncation_in_either_input() {
    let dir = tempfile::tempdir().unwrap();
    let cases = cases(dir.path());
    let healthy = &cases[1].path;
    for case in &cases {
        let path = &case.path;
        if let Some(reason) = case.why {
            for inputs in [[path, healthy], [healthy, path]] {
                let output = mid()
                    .args(["diff", "--json"])
                    .args(inputs)
                    .output()
                    .unwrap();
                refuses(output, path, reason);
            }
        } else {
            mid()
                .args(["diff", "--json"])
                .args([path, path])
                .assert()
                .success();
        }
    }
}

#[test]
fn apply_refuses_truncation_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let edits = common::empty_edit_set(dir.path());
    let result = dir.path().join("applied.mid");
    for case in cases(dir.path()) {
        let output = mid()
            .arg("apply")
            .arg(&case.path)
            .arg(&edits)
            .arg("-o")
            .arg(&result)
            .output()
            .unwrap();
        if let Some(reason) = case.why {
            refuses(output, &case.path, reason);
            assert!(!result.exists());
        } else {
            assert!(output.status.success(), "{output:?}");
            let original = std::fs::read(&case.path).unwrap();
            let applied = std::fs::read(&result).unwrap();
            assert_eq!(
                midly::Smf::parse(&original).unwrap(),
                midly::Smf::parse(&applied).unwrap()
            );
            std::fs::remove_file(&result).unwrap();
        }
    }
}

#[test]
fn derive_refuses_truncation_in_either_input_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let cases = cases(dir.path());
    let healthy = &cases[1].path;
    let result = dir.path().join("derived.json");
    for case in &cases {
        let path = &case.path;
        if let Some(reason) = case.why {
            for inputs in [[path, healthy], [healthy, path]] {
                let output = mid()
                    .args(["derive", "--json"])
                    .args(inputs)
                    .arg("-o")
                    .arg(&result)
                    .output()
                    .unwrap();
                refuses(output, path, reason);
                assert!(!result.exists());
            }
        } else {
            mid()
                .args(["derive", "--json"])
                .args([path, path])
                .arg("-o")
                .arg(&result)
                .assert()
                .success();
            let edits: Value = serde_json::from_slice(&std::fs::read(&result).unwrap()).unwrap();
            assert_eq!(edits, json!({"edits": []}));
            std::fs::remove_file(&result).unwrap();
        }
    }
}

#[test]
fn combine_refuses_an_incomplete_alternative_even_when_the_readable_events_match() {
    let dir = tempfile::tempdir().unwrap();
    let cases = cases(dir.path());
    let common = battuta::Take::read(&cases[0].path).unwrap();
    let incomplete = &cases[2].path;
    let edits = battuta::EditSet::read(&common::empty_edit_set(dir.path())).unwrap();
    let clean = (common.clone(), edits.clone());
    let broken = (battuta::Take::read(incomplete).unwrap(), edits);
    let control = battuta::combine(&common, &[clean.clone(), clean.clone()]).unwrap();
    assert!(control.unchanged);

    for sides in [[broken.clone(), clean.clone()], [clean, broken]] {
        match battuta::combine(&common, &sides).unwrap_err() {
            battuta::Error::TruncatedTake { path, truncated } => {
                assert_eq!(&path, incomplete);
                let missing = truncated.missing_tracks.unwrap();
                assert_eq!((missing.first, missing.last), (1, 1));
            }
            error => panic!("expected a missing track, got {error}"),
        }
    }
}

#[test]
fn passage_requires_the_complete_source() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = std::fs::read("fixtures/orchestrated.mid").unwrap();
    let incomplete = take(dir.path(), "missing-track.mid", &bytes[..149]);
    let bars = "2:2".parse().unwrap();
    let control = battuta::Take::read(Path::new("fixtures/orchestrated.mid")).unwrap();
    assert!(!control.passage(bars).unwrap().notes().unwrap().is_empty());

    let partial = battuta::Take::read(&incomplete).unwrap();
    match partial.passage(bars).unwrap_err() {
        battuta::Error::TruncatedTake { path, truncated } => {
            assert_eq!(path, incomplete);
            let missing = truncated.missing_tracks.unwrap();
            assert_eq!((missing.first, missing.last), (3, 3));
        }
        error => panic!("expected a missing track, got {error}"),
    }
}

#[test]
fn combine_reports_truncation_as_an_input_read_failure() {
    let dir = tempfile::tempdir().unwrap();
    let cases = cases(dir.path());
    let healthy = &cases[1].path;
    let edits = dir.path().join("empty.json");
    std::fs::write(&edits, br#"{"edits":[]}"#).unwrap();
    let result = dir.path().join("combined.mid");

    let short_header = short_header(dir.path());
    for case in cases
        .iter()
        .filter(|case| case.why.is_some())
        .chain([&short_header])
    {
        let path = &case.path;
        assert!(path.is_absolute());
        for [common, first, second] in [
            [path, healthy, healthy],
            [healthy, path, healthy],
            [healthy, healthy, path],
        ] {
            let out = mid()
                .args(["combine", "--json"])
                .arg(common)
                .arg("--side")
                .args([first, &edits])
                .arg("--side")
                .args([second, &edits])
                .arg("-o")
                .arg(&result)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1));
            let stderr = String::from_utf8(out.stderr).unwrap();
            let reason = format!("incomplete Take — {}", case.why.unwrap());
            assert!(
                stderr.starts_with(&format!("mid: {} is an {reason}", path.display())),
                "{stderr}"
            );
            let document: Value = serde_json::from_slice(&out.stdout).expect("one JSON receipt");
            assert_eq!(document["output"], Value::Null);
            assert_eq!(document["refusal"]["kind"], "input_read_failed");
            assert_eq!(document["refusal"]["path"], json!(path));
            let detail = document["refusal"]["detail"].as_str().expect("reason");
            assert!(detail.starts_with(&reason), "{detail}");
            assert_eq!(document["sides"][0]["verified"], Value::Null);
            assert_eq!(document["sides"][1]["verified"], Value::Null);
            assert!(!result.exists());
        }
    }
}

#[test]
fn unknown_chunks_are_skipped_and_extra_tracks_do_not_mean_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = TWO_TRACKS.to_vec();
    bytes.splice(
        TRACK_ONE_END..TRACK_ONE_END,
        b"JUNK\0\0\0\x04MTrk".iter().copied(),
    );
    bytes[11] = 1;
    let case = Case {
        path: take(dir.path(), "extra-track-with-unknown-chunk.mid", &bytes),
        tracks: 2,
        notes: 2,
        truncated: Value::Null,
        why: None,
    };
    let info = reading("info", &case);
    assert_eq!(info["tracks"], 2);

    bytes.truncate(TRACK_ONE_END + 12);
    bytes[11] = 2;
    let case = Case {
        path: take(dir.path(), "missing-track-with-unknown-chunk.mid", &bytes),
        tracks: 1,
        notes: 1,
        truncated: json!({"missing_tracks": {"first": 1, "last": 1}}),
        why: Some("missing track 1"),
    };
    let info = reading("info", &case);
    assert_eq!(info["tracks"], 1);
}

#[test]
fn cut_and_missing_tracks_are_both_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = TWO_TRACKS[..52].to_vec();
    bytes[11] = 4;
    let case = Case {
        path: take(dir.path(), "cut-and-missing.mid", &bytes),
        tracks: 2,
        notes: 2,
        truncated: json!({
            "missing_tracks": {"first": 2, "last": 3},
            "truncated_track": {"track": 1, "byte": 52, "declared_end": 56}
        }),
        why: Some("missing tracks 2–3, track 1 is truncated at byte 52"),
    };
    reading("info", &case);
}

#[test]
fn inspect_still_refuses_an_unreleased_note_on_an_uncut_track() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = TWO_TRACKS[..51].to_vec();
    bytes[29] = 59; // Track 0 releases a different pitch from the one it strikes.
    let path = take(dir.path(), "unreleased-on-uncut-track.mid", &bytes);
    let output = mid()
        .args(["inspect", "--json"])
        .arg(path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(
        stderr.contains("track 0 has a note on channel 0, pitch 60, that is never released"),
        "{stderr}"
    );
}

#[test]
fn complete_takes_report_the_earliest_written_pending_strike() {
    let dir = tempfile::tempdir().unwrap();
    let complete_events = vec![
        (0, 0x93, 67, 80),
        (60, 0x90, 60, 80),
        (90, 0x91, 55, 80),
        (120, 0x81, 55, 0),
        (150, 0x83, 67, 0),
        (180, 0x80, 60, 0),
    ];
    let complete = common::build_note_event_take(
        &dir.path().join("complete.mid"),
        std::slice::from_ref(&complete_events),
    );
    let consecutive = common::build_note_event_take(
        &dir.path().join("two-pending.mid"),
        &[complete_events[..4].to_vec()],
    );
    let one_pending = common::build_note_event_take(
        &dir.path().join("one-pending.mid"),
        &[complete_events[..5].to_vec()],
    );

    for (path, channel, pitch, runs) in [(&consecutive, 3, 67, 32), (&one_pending, 0, 60, 1)] {
        for _ in 0..runs {
            for (command, json) in [
                ("inspect", false),
                ("inspect", true),
                ("diff", false),
                ("diff", true),
            ] {
                let mut process = mid();
                process.arg(command).arg(path);
                if command == "diff" {
                    process.arg(&complete);
                }
                if json {
                    process.arg("--json");
                }
                let result = process.output().unwrap();
                assert_eq!(result.status.code(), Some(1));
                assert!(result.stdout.is_empty());
                let stderr = std::str::from_utf8(&result.stderr).unwrap();
                assert!(
                    stderr.contains(&format!(
                        "track 0 has a note on channel {channel}, pitch {pitch}, that is never released"
                    )),
                    "{stderr}"
                );
            }
        }
    }

    mid().arg("inspect").arg(&complete).assert().success();
    mid()
        .arg("diff")
        .args([&complete, &complete])
        .assert()
        .success();
    let mut cut = std::fs::read(consecutive).unwrap();
    cut.pop();
    let cut = take(dir.path(), "cut-with-pending.mid", &cut);
    let result = mid().args(["inspect", "--json"]).arg(cut).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(
        report["truncated"]["unreleased_strikes"],
        json!([
            {"track": 0, "channel": 3, "pitch": 67, "tick": 0},
            {"track": 0, "channel": 0, "pitch": 60, "tick": 60},
        ])
    );
}

/// Format 1, 480 PPQ: track 0 strikes C4 on channel 0 at Tick 0; track 1 holds
/// `second` (delta-time-first event bytes), and track 0 also holds `first_tail`
/// after the strike.
fn two_track_take(first_tail: &[u8], second: &[u8]) -> Vec<u8> {
    let mut bytes = b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0".to_vec();
    for events in [
        [&[0, 0x90, 0x3c, 0x50][..], first_tail].concat(),
        second.to_vec(),
    ] {
        let body = [&events[..], &[0, 0xff, 0x2f, 0]].concat();
        bytes.extend_from_slice(b"MTrk");
        bytes.extend_from_slice(&(body.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&body);
    }
    bytes
}

fn refusal_of(command: &[&str], bytes: &[u8], name: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = take(dir.path(), name, bytes);
    let own = take(
        dir.path(),
        "own.mid",
        &two_track_take(&[0x64, 0x80, 0x3c, 0x40], &[]),
    );
    let mut args: Vec<std::ffi::OsString> = command.iter().map(Into::into).collect();
    match command[0] {
        "diff" => args.extend([path.into(), own.into()]),
        "derive" => args.extend([
            "-o".into(),
            dir.path().join("out.mid").into(),
            own.into(),
            path.into(),
        ]),
        _ => args.push(path.into()),
    }
    let output = mid().args(args).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn a_release_on_another_track_is_stated_where_it_is() {
    // Released on track 1 at Tick 180, by a note-off.
    let off = two_track_take(&[], &[0x81, 0x34, 0x80, 0x3c, 0x40]);
    // The same release written as a note-on with velocity 0.
    let zero = two_track_take(&[], &[0x81, 0x34, 0x90, 0x3c, 0x00]);
    for bytes in [&off, &zero] {
        for command in [
            &["inspect"][..],
            &["inspect", "--json"],
            &["diff"],
            &["diff", "--json"],
            &["derive"],
            &["derive", "--json"],
        ] {
            let stderr = refusal_of(command, bytes, "elsewhere.mid");
            assert!(
                stderr.contains(
                    "track 0 has a note on channel 0, pitch 60, that is released on track 1 at tick 180"
                ),
                "{command:?}: {stderr}"
            );
            assert!(!stderr.contains("never released"), "{stderr}");
        }
    }
}

#[test]
fn a_release_of_another_channel_or_pitch_on_another_track_is_not_this_strike_s() {
    for release in [
        [0x81, 0x34, 0x81, 0x3c, 0x40],
        [0x81, 0x34, 0x80, 0x3d, 0x40],
    ] {
        let stderr = refusal_of(
            &["inspect"],
            &two_track_take(&[], &release),
            "elsewhere-other.mid",
        );
        assert!(
            stderr.contains("track 0 has a note on channel 0, pitch 60, that is never released"),
            "{stderr}"
        );
    }
}

#[test]
fn a_note_released_on_its_own_track_is_not_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = take(
        dir.path(),
        "own.mid",
        &two_track_take(&[0x64, 0x80, 0x3c, 0x40], &[]),
    );
    let output = mid().arg("inspect").arg(path).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}
