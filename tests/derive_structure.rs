//! #83 refuses an observable permutation of the tracks.

mod common;

use common::{build_note_event_take, mid};
use serde_json::{json, Value};

#[test]
fn exchanging_whole_tracks_refuses_without_an_edit_set() {
    let dir = tempfile::tempdir().unwrap();
    let first = vec![(0, 0x90, 60, 64), (60, 0x80, 60, 0)];
    let second = vec![(0, 0x90, 65, 64), (60, 0x80, 65, 0)];
    let source = build_note_event_take(
        &dir.path().join("source.mid"),
        &[first.clone(), second.clone()],
    );
    let target = build_note_event_take(&dir.path().join("target.mid"), &[second, first]);
    let edits = dir.path().join("derived.json");
    let report = mid()
        .arg("derive")
        .arg(&source)
        .arg(&target)
        .arg("-o")
        .arg(&edits)
        .arg("--json")
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&report.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([
            {"kind": "track_structure", "track": 0, "tick": null},
            {"kind": "track_structure", "track": 1, "tick": null},
        ])
    );
    assert!(!edits.exists());
}

#[test]
fn an_edit_on_another_track_does_not_hide_a_permutation() {
    let dir = tempfile::tempdir().unwrap();
    let note = |pitch, velocity| vec![(0, 0x90, pitch, velocity), (60, 0x80, pitch, 0)];
    let first = note(60, 64);
    let second = note(65, 64);
    let source = build_note_event_take(
        &dir.path().join("source.mid"),
        &[first.clone(), second.clone(), note(67, 64)],
    );
    let swapped = build_note_event_take(
        &dir.path().join("swapped.mid"),
        &[second.clone(), first.clone(), note(67, 72)],
    );
    let edited = build_note_event_take(
        &dir.path().join("edited.mid"),
        &[first, second, note(67, 72)],
    );
    let edits = dir.path().join("derived.json");
    for tolerance in ["0", "1"] {
        let result = mid()
            .args(["derive", "--json", "--tolerance", tolerance])
            .args([&source, &swapped])
            .arg("-o")
            .arg(&edits)
            .output()
            .unwrap();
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
    }
    let result = mid()
        .args(["derive", "--json"])
        .args([&source, &edited])
        .arg("-o")
        .arg(&edits)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["replay"]["kind"], "event_for_event");
}
