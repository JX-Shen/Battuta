mod common;

use common::{build_note_event_take, mid};
use serde_json::{json, Value};
use std::path::Path;

#[test]
fn reordering_different_pitches_at_the_same_tick_derives_no_edits() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mid");
    let b = dir.path().join("b.mid");
    let edits = dir.path().join("derived.json");
    let notes = [
        (0, 0x90, 60, 60),
        (0, 0x90, 64, 64),
        (10, 0x80, 60, 0),
        (10, 0x80, 64, 0),
    ];
    build_note_event_take(&a, &[notes.to_vec()]);
    build_note_event_take(&b, &[vec![notes[1], notes[0], notes[2], notes[3]]]);
    derive(&a, &b, &edits).success();
    assert_eq!(read_edits(&edits), json!({"edits": []}));
}

fn derive(a: &Path, b: &Path, edits: &Path) -> assert_cmd::assert::Assert {
    mid()
        .arg("derive")
        .arg(a)
        .arg(b)
        .arg("-o")
        .arg(edits)
        .arg("--json")
        .assert()
}

fn read_edits(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn contextual_readers_with_the_same_effect_derive_an_empty_rank_equivalent_set() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let tuning = vec![
        control_change(0, 101, 0),
        control_change(0, 100, 2),
        control_change(0, 6, 64),
    ];
    let cases = [
        (
            vec![
                control_change(0, 0, 0),
                control_change(0, 32, 0),
                program_change(0, 5),
            ],
            program_change(10, 5),
            strike(10, 60),
            vec![release(20, 60)],
        ),
        (
            vec![control_change(0, 0, 0), control_change(0, 32, 0)],
            control_change(10, 0, 0),
            program_change(10, 5),
            vec![strike(20, 60), release(30, 60)],
        ),
        (
            tuning.clone(),
            control_change(10, 100, 2),
            control_change(10, 6, 76),
            vec![strike(20, 60), release(30, 60)],
        ),
        (
            tuning,
            control_change(10, 100, 2),
            control_change(10, 96, 0),
            vec![strike(20, 60), release(30, 60)],
        ),
        (
            vec![control_change(0, 101, 127), control_change(0, 100, 127)],
            control_change(10, 121, 0),
            control_change(10, 6, 76),
            vec![strike(20, 60), release(30, 60)],
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (head, first, second, tail) in cases {
        let take = |name, pair: [_; 2]| {
            let events = head
                .iter()
                .copied()
                .chain(pair)
                .chain(tail.iter().copied())
                .collect();
            build_state_tracks(&dir.path().join(name), &[events])
        };
        let before = take("before.mid", [first, second]);
        let after = take("after.mid", [second, first]);
        for (a, b) in [(&before, &after), (&after, &before)] {
            let edits = dir.path().join("edits.json");
            let result = derive(a, b, &edits).success();
            let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
            assert_eq!(read_edits(&edits), json!({"edits": []}));
            assert_eq!(
                report["replay"],
                json!({
                    "kind": "rank_equivalent", "first_difference": {"track": 0, "tick": 10}
                })
            );
        }
    }
}

#[test]
fn an_equivalent_parameter_order_does_not_add_edits_to_a_velocity_change() {
    use common::{build_state_tracks, control_change};
    use midly::{MidiMessage, TrackEventKind};

    let dir = tempfile::tempdir().unwrap();
    let note = |message| TrackEventKind::Midi {
        channel: 1.into(),
        message,
    };
    let take = |name, order: [_; 2], velocity: u8| {
        let events = [
            control_change(0, 101, 0),
            control_change(0, 100, 2),
            control_change(0, 6, 64),
        ]
        .into_iter()
        .chain(order)
        .chain([
            (
                40,
                note(MidiMessage::NoteOn {
                    key: 60.into(),
                    vel: velocity.into(),
                }),
            ),
            (
                100,
                note(MidiMessage::NoteOff {
                    key: 60.into(),
                    vel: 0.into(),
                }),
            ),
        ])
        .collect();
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let select = control_change(40, 100, 2);
    let data = control_change(40, 6, 76);
    let before = take("before.mid", [select, data], 80);
    let after = take("after.mid", [data, select], 100);
    for (a, b, velocity) in [(&before, &after, 100), (&after, &before, 80)] {
        let edits = dir.path().join("edits.json");
        let result = derive(a, b, &edits).success();
        let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            read_edits(&edits),
            json!({"edits": [{"kind": "set_velocity", "id": "t0:c1:p60:s40:n0", "velocity": velocity}]})
        );
        assert_eq!(
            report["replay"],
            json!({"kind": "rank_equivalent", "first_difference": {"track": 0, "tick": 40}})
        );
    }
}

fn derive_and_replay_exactly(before: &Path, target: &Path, dir: &Path) -> Value {
    let edits = dir.join("edits.json");
    let replay = dir.join("replay.mid");
    let result = derive(before, target, &edits).success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(report["replay"], json!({"kind": "event_for_event"}));
    mid()
        .arg("apply")
        .args([before, edits.as_path()])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(common::event_stream(&replay), common::event_stream(target));
    read_edits(&edits)
}

fn moved_controllers(witness: &Value) -> Vec<u64> {
    witness["edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|edit| edit["kind"] == "move_controller")
        .map(|edit| edit["controller"].as_u64().unwrap())
        .collect()
}

#[test]
fn correcting_program_order_restates_the_program() {
    use common::{build_state_tracks, event_stream, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let strike = strike(0, 60);
    let program = program_change(0, 40);
    let release = release(10, 60);
    let a = build_state_tracks(&dir.path().join("a.mid"), &[vec![strike, program, release]]);
    let b = build_state_tracks(&dir.path().join("b.mid"), &[vec![program, strike, release]]);
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    derive(&a, &b, &edits).success();
    assert_eq!(
        read_edits(&edits),
        json!({"edits": [
            {"kind": "set_program", "track": 0, "channel": 0, "tick": 0, "program": 40}
        ]}),
    );
    mid()
        .arg("apply")
        .arg(&a)
        .arg(&edits)
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));

    derive(&b, &a, &edits)
        .failure()
        .stdout(predicates::str::contains("event_order"));
    derive(&a, &a, &edits).success();
    assert_eq!(read_edits(&edits), json!({"edits": []}));
}

#[test]
fn refuse_a_new_counter_rule_damper_order_even_if_the_edit_could_replay_it() {
    use common::{build_state_tracks, control_change, event_stream, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let a = build_state_tracks(
        &dir.path().join("a.mid"),
        &[vec![
            strike(0, 60),
            strike(10, 64),
            release(10, 60),
            release(20, 64),
        ]],
    );
    let b = build_state_tracks(
        &dir.path().join("b.mid"),
        &[vec![
            strike(0, 60),
            control_change(10, 64, 127),
            strike(10, 64),
            release(10, 60),
            release(20, 64),
        ]],
    );
    let authored = dir.path().join("authored.json");
    std::fs::write(&authored, br#"{"edits":[{"kind":"set_controller","track":0,"tick":10,"channel":0,"controller":64,"value":127}]}"#).unwrap();
    let replay = dir.path().join("replay.mid");
    mid()
        .arg("apply")
        .arg(&a)
        .arg(&authored)
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));

    let edits = dir.path().join("derived.json");
    let refusal = derive(&a, &b, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "event_order", "track": 0, "tick": 10}])
    );
    assert!(!edits.exists());
}

#[test]
fn a_damper_can_move_behind_an_unpaired_release() {
    use common::{build_state_tracks, control_change, event_stream, release};

    let dir = tempfile::tempdir().unwrap();
    let earlier = control_change(479, 64, 0);
    let damper = control_change(480, 64, 127);
    let release = release(480, 60);
    let later = control_change(481, 64, 0);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![earlier, damper, release, later]],
    );
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    for value in [127, 126] {
        let target = build_state_tracks(
            &dir.path().join("target.mid"),
            &[vec![
                earlier,
                release,
                control_change(480, 64, value),
                later,
            ]],
        );
        derive(&before, &target, &edits)
            .success()
            .stdout(predicates::str::contains("event_for_event"));
        let witness = read_edits(&edits);
        let written_values: Vec<_> = witness["edits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|edit| edit["kind"] == "set_controller")
            .map(|edit| edit["value"].clone())
            .collect();
        let expected_values = if value == 127 {
            vec![]
        } else {
            vec![json!(126)]
        };
        assert_eq!(written_values, expected_values);
        mid()
            .arg("apply")
            .args([&before, &edits])
            .arg("-o")
            .arg(&replay)
            .assert()
            .success();
        assert_eq!(event_stream(&replay), event_stream(&target));
    }
}

#[test]
fn a_duplicate_damper_cannot_move_behind_an_unpaired_release() {
    use common::control_change;
    use midly::{
        Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    };

    let dir = tempfile::tempdir().unwrap();
    let up = control_change(480, 64, 0).1;
    let down = control_change(480, 64, 127).1;
    let release = TrackEventKind::Midi {
        channel: 0.into(),
        message: MidiMessage::NoteOff {
            key: 60.into(),
            vel: 17.into(),
        },
    };
    let take = |name, second, third| {
        let path = dir.path().join(name);
        let end = TrackEventKind::Meta(MetaMessage::EndOfTrack);
        Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(480u16.into())),
            tracks: vec![[up, second, third, end]
                .into_iter()
                .zip([480u32, 0, 0, 0])
                .map(|(kind, delta)| TrackEvent {
                    delta: delta.into(),
                    kind,
                })
                .collect()],
        }
        .save(&path)
        .unwrap();
        path
    };
    let before = take("before.mid", down, release);
    let target = take("target.mid", release, down);
    let edits = dir.path().join("edits.json");
    let previous = b"previous output";
    for existing in [false, true] {
        if existing {
            std::fs::write(&edits, previous).unwrap();
        }
        let refusal = derive(&before, &target, &edits).failure();
        let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
        assert_eq!(
            report["refusal"],
            json!([{"kind": "event_order", "track": 0, "tick": 480}])
        );
        if existing {
            assert_eq!(std::fs::read(&edits).unwrap(), previous);
        } else {
            assert!(!edits.exists());
        }
    }
}

#[test]
fn a_changed_portamento_or_sostenuto_can_move_ahead_of_a_strike() {
    use common::{build_state_tracks, control_change, event_stream, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let held = strike(240, 60);
    let struck = strike(480, 67);
    let ends = [release(720, 60), release(960, 67)];
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    for number in [65, 66] {
        let off = control_change(0, number, 0);
        for (original, wanted) in [(127, 126), (0, 127)] {
            let before = build_state_tracks(
                &dir.path().join("before.mid"),
                &[
                    vec![off, held, struck, control_change(480, number, original)]
                        .into_iter()
                        .chain(ends)
                        .collect(),
                ],
            );
            let target = build_state_tracks(
                &dir.path().join("target.mid"),
                &[vec![off, held, control_change(480, number, wanted), struck]
                    .into_iter()
                    .chain(ends)
                    .collect()],
            );
            derive(&before, &target, &edits)
                .success()
                .stdout(predicates::str::contains("event_for_event"));
            mid()
                .arg("apply")
                .args([&before, &edits])
                .arg("-o")
                .arg(&replay)
                .assert()
                .success();
            assert_eq!(event_stream(&replay), event_stream(&target));
        }
    }
}

#[test]
fn a_changed_controller_can_follow_a_release_cut_or_increment() {
    use common::{build_state_tracks, control_change, event_stream, strike};
    use midly::{MidiMessage, TrackEventKind};

    let dir = tempfile::tempdir().unwrap();
    let struck = strike(0, 60);
    let release = |tick| {
        (
            tick,
            TrackEventKind::Midi {
                channel: 0.into(),
                message: MidiMessage::NoteOff {
                    key: 60.into(),
                    vel: 17.into(),
                },
            },
        )
    };
    let cut = control_change(480, 123, 0);
    let selected = vec![control_change(0, 101, 0), control_change(0, 100, 0)];
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    for (controller, original, wanted, head, crossed, tail) in [
        (66, 127, 126, vec![struck], release(480), vec![]),
        (64, 127, 126, vec![struck], cut, vec![release(960)]),
        (66, 127, 126, vec![struck], cut, vec![release(960)]),
        (6, 4, 5, selected, control_change(480, 96, 0), vec![]),
    ] {
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[[
                &head[..],
                &[control_change(480, controller, original), crossed],
                &tail,
            ]
            .concat()],
        );
        let target = build_state_tracks(
            &dir.path().join("target.mid"),
            &[[
                &head[..],
                &[crossed, control_change(480, controller, wanted)],
                &tail,
            ]
            .concat()],
        );
        derive(&before, &target, &edits)
            .success()
            .stdout(predicates::str::contains("event_for_event"));
        let witness = read_edits(&edits);
        let distance = witness["edits"][0]["delta_ticks"].as_i64().unwrap();
        assert_ne!(distance, 0);
        assert_eq!(
            witness,
            json!({"edits": [
                {"kind":"move_controller", "track":0, "channel":0, "controller":controller, "tick":480, "delta_ticks":distance},
                {"kind":"move_controller", "track":0, "channel":0, "controller":controller, "tick":480, "delta_ticks":-distance},
                {"kind":"set_controller", "track":0, "channel":0, "controller":controller, "tick":480, "value":wanted}
            ]}),
        );
        mid()
            .arg("apply")
            .args([&before, &edits])
            .arg("-o")
            .arg(&replay)
            .assert()
            .success();
        assert_eq!(event_stream(&replay), event_stream(&target));
    }
}

#[test]
fn a_changed_sostenuto_keeps_its_carried_cross_track_release_relation() {
    use common::{build_state_tracks, control_change, event_stream, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let other = vec![strike(240, 67), release(480, 67)];
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[
            vec![
                strike(240, 60),
                control_change(480, 66, 127),
                release(480, 60),
            ],
            other.clone(),
        ],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[
            vec![
                strike(240, 60),
                release(480, 60),
                control_change(480, 66, 126),
            ],
            other,
        ],
    );
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    derive(&before, &target, &edits)
        .success()
        .stdout(predicates::str::contains("event_for_event"));
    let witness = read_edits(&edits);
    let kinds: Vec<_> = witness["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| edit["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["move_controller", "move_controller", "set_controller"]
    );
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&target));
}

#[test]
fn changed_parameter_data_can_return_in_target_order() {
    use common::{build_state_tracks, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name: &str, bank: Option<u8>, data: [(u8, u8); 3]| {
        let mut events = vec![control_change(0, 101, 0), control_change(0, 100, 0)];
        if let Some(bank) = bank {
            events.extend([program_change(480, 40), control_change(480, 0, bank)]);
        }
        events.extend(data.map(|(number, value)| control_change(480, number, value)));
        build_state_tracks(&dir.path().join(name), &[events])
    };
    for increment in [0, 1] {
        for (initial_bank, wanted_bank) in [(None, None), (Some(10), Some(11))] {
            let before = take("before.mid", initial_bank, [(6, 4), (96, 0), (38, 17)]);
            let target = take(
                "target.mid",
                wanted_bank,
                [(96, increment), (6, 5), (38, 18)],
            );
            let witness = derive_and_replay_exactly(&before, &target, dir.path());
            let moved = moved_controllers(&witness);
            assert!(!moved.contains(&0));
            if increment == 0 {
                assert_eq!(moved, [6, 6, 38, 38]);
            }
        }
    }
}

#[test]
fn changing_a_selector_after_its_reader_can_keep_its_position() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let cc = |number, value| control_change(480, number, value);
    let initial = [control_change(0, 101, 0), control_change(0, 100, 0)];
    let take = |name: &str, events| {
        build_state_tracks(
            &dir.path().join(name),
            &[initial.into_iter().chain(events).collect()],
        )
    };
    let increment = cc(96, 0);
    let target = take("target.mid", [increment, cc(100, 2), cc(6, 5)]);
    for [first, second] in [[cc(6, 4), increment], [increment, cc(6, 4)]] {
        let before = take("before.mid", [first, second, cc(100, 1)]);
        let witness = derive_and_replay_exactly(&before, &target, dir.path());
        assert_eq!(moved_controllers(&witness), [6, 6]);
    }
}

#[test]
fn changed_bank_statements_can_replay_a_target_read_by_an_unchanged_program() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let program = program_change(480, 40);
    let tail = [strike(600, 60), release(960, 60)];
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![
            program,
            control_change(480, 0, 8),
            control_change(480, 32, 1),
        ]
        .into_iter()
        .chain(tail)
        .collect()],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[vec![
            control_change(480, 0, 16),
            control_change(480, 32, 2),
            program,
        ]
        .into_iter()
        .chain(tail)
        .collect()],
    );
    derive_and_replay_exactly(&before, &target, dir.path());
}

#[test]
fn portamento_can_move_across_a_strike_with_an_expression_write() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let initial = [control_change(0, 65, 0), strike(240, 60)];
    let reader = strike(480, 67);
    let tail = [release(720, 60), release(960, 67)];
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[[
            &initial[..],
            &[
                control_change(480, 11, 100),
                reader,
                control_change(480, 65, 127),
            ],
            &tail,
        ]
        .concat()],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[[
            &initial[..],
            &[
                control_change(480, 11, 96),
                control_change(480, 65, 126),
                reader,
            ],
            &tail,
        ]
        .concat()],
    );
    let witness = derive_and_replay_exactly(&before, &target, dir.path());
    assert_eq!(moved_controllers(&witness), [65, 65]);
}

#[test]
fn program_writes_can_accompany_controller_round_trips() {
    use common::{build_state_tracks, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    let cc = |number, value| control_change(480, number, value);
    let program = |number| program_change(480, number);
    let selector = [control_change(0, 101, 0), control_change(0, 100, 0)];
    for (initial, before, target) in [
        (
            &[][..],
            [program(40), cc(0, 8), program(41)],
            [cc(0, 16), program(40), program(42)],
        ),
        (
            &selector[..],
            [cc(6, 4), cc(96, 0), program(40)],
            [cc(96, 0), cc(6, 5), program(41)],
        ),
    ] {
        let take = |name: &str, events| {
            build_state_tracks(
                &dir.path().join(name),
                &[initial.iter().copied().chain(events).collect()],
            )
        };
        derive_and_replay_exactly(
            &take("before.mid", before),
            &take("target.mid", target),
            dir.path(),
        );
    }
}

#[test]
fn a_shadowed_portamento_cannot_borrow_an_earlier_statement() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let initial = [
        control_change(0, 65, 0),
        strike(240, 60),
        control_change(480, 65, 0),
    ];
    let reader = strike(480, 67);
    let portamento = control_change(480, 65, 127);
    let tail = [release(720, 60), release(960, 67)];
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[[&initial[..], &[reader, portamento], &tail].concat()],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[[&initial[..], &[portamento, reader], &tail].concat()],
    );
    let edits = dir.path().join("edits.json");
    let refusal = derive(&before, &target, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "event_order", "track": 0, "tick": 480}]),
    );
    assert!(!edits.exists());
}

#[test]
fn derive_refuses_to_replace_a_damper_to_create_a_new_counter_rule_order() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let edits = dir.path().join("edits.json");
    let previous = b"previous output";
    std::fs::write(&edits, previous).unwrap();
    let struck = strike(0, 60);
    let later_strike = strike(480, 64);
    let later_release = release(960, 64);
    let release = release(480, 60);
    let damper = control_change(480, 64, 127);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![struck, later_strike, release, damper, later_release]],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[vec![
            struck,
            control_change(480, 64, 126),
            later_strike,
            release,
            later_release,
        ]],
    );
    let refusal = derive(&before, &target, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "event_order", "track": 0, "tick": 480}])
    );
    assert_eq!(std::fs::read(&edits).unwrap(), previous);
}

#[test]
fn stacked_strikes_keep_their_note_identities() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mid");
    let b = dir.path().join("b.mid");
    let edits = dir.path().join("derived.json");
    let notes = [
        (0, 0x90, 60, 40),
        (0, 0x90, 60, 60),
        (10, 0x80, 60, 0),
        (20, 0x80, 60, 0),
    ];
    build_note_event_take(&a, &[notes.to_vec()]);
    build_note_event_take(&b, &[vec![notes[1], notes[0], notes[2], notes[3]]]);
    derive(&a, &b, &edits).success();
    assert_eq!(
        read_edits(&edits),
        json!({"edits": [
            {"kind": "set_velocity", "id": "t0:c0:p60:s0:n0", "velocity": 60},
            {"kind": "set_velocity", "id": "t0:c0:p60:s0:n1", "velocity": 40}
        ]}),
    );
}

#[test]
fn existing_releases_can_change_order_without_changing_the_written_velocities() {
    use common::event_stream;

    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mid");
    let b = dir.path().join("b.mid");
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    let notes = [
        (0, 0x90, 60, 40),
        (5, 0x90, 60, 60),
        (10, 0x80, 60, 20),
        (10, 0x80, 60, 30),
    ];
    build_note_event_take(&a, &[notes.to_vec()]);
    build_note_event_take(&b, &[vec![notes[0], notes[1], notes[3], notes[2]]]);
    derive(&a, &b, &edits).success();
    mid()
        .arg("apply")
        .args([&a, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));
}

#[test]
fn a_resize_can_derive_a_same_track_release_message_handoff() {
    use common::event_stream;

    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("before.mid");
    let b = dir.path().join("target.mid");
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    let strikes = [(0, 0x90, 60, 40), (5, 0x90, 60, 60)];
    build_note_event_take(
        &a,
        &[vec![
            strikes[0],
            strikes[1],
            (20, 0x80, 60, 17),
            (30, 0x80, 60, 99),
        ]],
    );
    build_note_event_take(
        &b,
        &[vec![
            strikes[0],
            strikes[1],
            (20, 0x80, 60, 99),
            (20, 0x80, 60, 17),
        ]],
    );
    derive(&a, &b, &edits).success();
    mid()
        .arg("apply")
        .args([&a, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));
}

#[test]
fn a_move_and_transposition_of_a_zero_duration_note_can_be_derived() {
    use common::event_stream;

    let dir = tempfile::tempdir().unwrap();
    let before = build_note_event_take(
        &dir.path().join("before.mid"),
        &[vec![(0, 0x90, 60, 82), (0, 0x80, 60, 37)]],
    );
    let target = build_note_event_take(
        &dir.path().join("target.mid"),
        &[vec![(120, 0x90, 61, 82), (120, 0x80, 61, 37)]],
    );
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    mid()
        .arg("derive")
        .args([&before, &target])
        .args(["--tolerance", "120", "-o"])
        .arg(&edits)
        .assert()
        .success();
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&target));
}

#[test]
fn existing_releases_can_change_order_when_independent_strikes_commute() {
    use common::event_stream;

    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mid");
    let b = dir.path().join("b.mid");
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    let notes = [
        (0, 0x90, 60, 40),
        (5, 0x90, 60, 60),
        (10, 0x80, 60, 20),
        (10, 0x90, 72, 70),
        (10, 0x90, 74, 80),
        (10, 0x80, 60, 30),
        (20, 0x80, 72, 0),
        (20, 0x80, 74, 0),
    ];
    build_note_event_take(&a, &[notes.to_vec()]);
    build_note_event_take(
        &b,
        &[vec![
            notes[0], notes[1], notes[5], notes[2], notes[4], notes[3], notes[6], notes[7],
        ]],
    );

    derive(&a, &b, &edits).success();
    mid()
        .arg("apply")
        .args([&a, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();

    let expected = build_note_event_take(
        &dir.path().join("expected.mid"),
        &[vec![
            notes[0], notes[1], notes[5], notes[2], notes[3], notes[4], notes[6], notes[7],
        ]],
    );
    assert_eq!(event_stream(&replay), event_stream(&expected));
}

#[test]
fn an_unwritten_release_velocity_stays_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mid");
    let b = dir.path().join("b.mid");
    let edits = dir.path().join("derived.json");
    let mut notes = [
        (0, 0x90, 60, 40),
        (5, 0x90, 60, 60),
        (10, 0x80, 60, 20),
        (10, 0x80, 60, 30),
    ];
    build_note_event_take(&a, &[notes.to_vec()]);
    notes[3].3 = 31;
    build_note_event_take(&b, &[notes.to_vec()]);
    let refusal = derive(&a, &b, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "release_velocity", "track": 0, "tick": 10}])
    );
}

#[test]
fn swapping_tempo_statements_changes_the_final_tempo() {
    use common::{build_state_tracks, tempo};

    let dir = tempfile::tempdir().unwrap();
    let slower = tempo(0, 600_000);
    let faster = tempo(0, 500_000);
    let a = build_state_tracks(&dir.path().join("a.mid"), &[vec![slower, faster]]);
    let b = build_state_tracks(&dir.path().join("b.mid"), &[vec![faster, slower]]);
    let edits = dir.path().join("derived.json");
    let refusal = derive(&a, &b, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "tempo", "track": 0, "tick": 0}])
    );
}

#[test]
fn swapping_volume_and_reset_derives_no_edits_in_either_direction() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let reset = control_change(0, 121, 0);
    let volume = control_change(0, 7, 90);
    let a = build_state_tracks(&dir.path().join("a.mid"), &[vec![volume, reset]]);
    let b = build_state_tracks(&dir.path().join("b.mid"), &[vec![reset, volume]]);
    let edits = dir.path().join("derived.json");

    for (before, after) in [(&a, &b), (&b, &a)] {
        derive(before, after, &edits).success();
        assert_eq!(read_edits(&edits), json!({"edits": []}));
    }
}

#[test]
fn controller_reset_order_changes_the_value_in_force() {
    use common::{build_state_tracks, control_change, event_stream};

    let dir = tempfile::tempdir().unwrap();
    let reset = control_change(0, 121, 0);
    let expression = control_change(0, 11, 60);
    let a = build_state_tracks(&dir.path().join("a.mid"), &[vec![expression, reset]]);
    let b = build_state_tracks(&dir.path().join("b.mid"), &[vec![reset, expression]]);
    let edits = dir.path().join("derived.json");

    let refusal = derive(&b, &a, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "controller", "track": 0, "tick": 0}])
    );
    assert!(!edits.exists());

    let replay = dir.path().join("replay.mid");
    derive(&a, &b, &edits).success();
    assert_eq!(
        read_edits(&edits),
        json!({"edits": [
            {"kind": "set_controller", "track": 0, "tick": 0, "channel": 0,
             "controller": 11, "value": 60}
        ]})
    );
    mid()
        .arg("apply")
        .args([&a, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));
}

#[test]
fn changing_velocity_keeps_a_carried_program_order() {
    use common::{build_state_tracks, event_stream, program_change, release};
    use midly::{
        num::{u4, u7},
        MidiMessage::NoteOn,
        TrackEventKind,
    };

    let dir = tempfile::tempdir().unwrap();
    let with_velocity = |velocity| {
        vec![
            (
                0,
                TrackEventKind::Midi {
                    channel: u4::new(0),
                    message: NoteOn {
                        key: u7::new(60),
                        vel: u7::new(velocity),
                    },
                },
            ),
            program_change(0, 40),
            release(10, 60),
        ]
    };
    let a = build_state_tracks(&dir.path().join("a.mid"), &[with_velocity(40)]);
    let b = build_state_tracks(&dir.path().join("b.mid"), &[with_velocity(60)]);
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");

    derive(&a, &b, &edits).success();
    assert_eq!(
        read_edits(&edits),
        json!({"edits": [
            {"kind": "set_velocity", "id": "t0:c0:p60:s0:n0", "velocity": 60}
        ]}),
    );
    mid()
        .arg("apply")
        .arg(&a)
        .arg(&edits)
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));
}

#[test]
fn derive_reports_both_independent_unranked_ticks_in_tick_order() {
    use common::{build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let a = build_state_tracks(&dir.path().join("a.mid"), &[vec![], vec![], vec![]]);
    let b = build_state_tracks(
        &dir.path().join("b.mid"),
        &[
            vec![program_change(120, 40)],
            vec![program_change(0, 50)],
            vec![
                strike(0, 60),
                release(60, 60),
                strike(120, 62),
                release(180, 62),
            ],
        ],
    );
    let edits = dir.path().join("derived.json");
    std::fs::write(&edits, "existing output").unwrap();

    let refusal = derive(&a, &b, &edits).code(1);
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([
            {"kind": "unranked", "track": 1, "tick": 0},
            {"kind": "unranked", "track": 0, "tick": 120},
        ])
    );
    assert_eq!(std::fs::read_to_string(edits).unwrap(), "existing output");
}

#[test]
fn derive_reports_release_velocity_and_conflicts_on_two_channels_at_one_tick() {
    use common::{build_state_tracks, program_change, release, strike};
    use midly::{
        num::{u4, u7},
        MidiMessage, TrackEventKind,
    };

    let dir = tempfile::tempdir().unwrap();
    let a = build_state_tracks(&dir.path().join("a.mid"), &[vec![], vec![], vec![]]);
    let channel_one = |(tick, event)| {
        let TrackEventKind::Midi { message, .. } = event else {
            unreachable!("this fixture supplies a MIDI message");
        };
        (
            tick,
            TrackEventKind::Midi {
                channel: u4::new(1),
                message,
            },
        )
    };
    let release_with_velocity = TrackEventKind::Midi {
        channel: u4::new(0),
        message: MidiMessage::NoteOff {
            key: u7::new(65),
            vel: u7::new(70),
        },
    };
    let b = build_state_tracks(
        &dir.path().join("b.mid"),
        &[
            vec![
                program_change(120, 40),
                channel_one(program_change(120, 42)),
            ],
            vec![
                strike(120, 60),
                channel_one(strike(120, 62)),
                release(180, 60),
                channel_one(release(180, 62)),
            ],
            vec![strike(10, 65), (30, release_with_velocity)],
        ],
    );
    let output = dir.path().join("derived.json");

    let refusal = derive(&a, &b, &output).code(1);
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([
            {"kind": "release_velocity", "track": 2, "tick": 30},
            {"kind": "unranked", "track": 0, "tick": 120},
            {"kind": "unranked", "track": 0, "tick": 120},
        ])
    );
    assert!(!output.exists());
}

#[test]
fn deleting_a_stacked_strike_can_leave_the_later_strikes_release() {
    use common::event_stream;

    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("before.mid");
    let after = dir.path().join("after.mid");
    let changed = dir.path().join("changed.mid");
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    let strike = (0, 0x90, 38, 80);
    build_note_event_take(
        &before,
        &[vec![strike, strike, (10, 0x80, 38, 0), (10, 0x80, 38, 64)]],
    );
    build_note_event_take(&after, &[vec![strike, (10, 0x80, 38, 64)]]);
    build_note_event_take(&changed, &[vec![strike, (10, 0x80, 38, 65)]]);

    derive(&before, &after, &edits).success();
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&after));
    derive(&before, &changed, &edits)
        .failure()
        .stdout(predicates::str::contains("release_velocity"));
}

#[test]
fn a_transposed_strike_can_keep_its_written_order_against_a_program() {
    use common::{build_state_tracks, event_stream, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let program = program_change(0, 73);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![strike(0, 76), program, release(10, 76)]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![strike(0, 78), program, release(10, 78)]],
    );
    let conventional = build_state_tracks(
        &dir.path().join("conventional.mid"),
        &[vec![program, strike(0, 76), release(10, 76)]],
    );
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    let derive_transposition = |from: &Path| {
        mid()
            .arg("derive")
            .args([from, &after])
            .args(["--tolerance", "1", "--json"])
            .arg("-o")
            .arg(&edits)
            .assert()
    };
    derive_transposition(&before).success();
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&after));
    derive_transposition(&conventional)
        .failure()
        .stdout(predicates::str::contains("event_order"));
}

#[test]
fn a_release_can_move_ahead_of_repeated_damper_statements() {
    use common::{build_state_tracks, control_change, event_stream, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let pedal = control_change(10, 64, 122);
    let lift = release(10, 74);
    let first = strike(0, 74);
    let second = strike(10, 69);
    let end = release(20, 69);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![first, pedal, lift, second, pedal, end]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![first, lift, pedal, second, pedal, end]],
    );
    let edits = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");

    derive(&before, &after, &edits).success();
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&after));
    derive(&after, &before, &edits)
        .failure()
        .stdout(predicates::str::contains("event_order"));
}

#[test]
fn derive_cannot_verify_new_cross_track_release_messages_that_depend_on_order() {
    let dir = tempfile::tempdir().unwrap();
    let source = |end| {
        [
            vec![(0, 0x90, 60, 80), (end, 0x80, 60, 17)],
            vec![(5, 0x90, 60, 90), (15, 0x80, 60, 99)],
        ]
    };
    let before = build_note_event_take(&dir.path().join("before.mid"), &source(10));
    let target = build_note_event_take(&dir.path().join("target.mid"), &source(15));
    let edits = dir.path().join("edits.json");
    let outcome = derive(&before, &target, &edits)
        .failure()
        .stderr(predicates::str::contains("different messages"));
    let report: Value = serde_json::from_slice(&outcome.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind":"unranked","track":0,"tick":15}])
    );
    assert!(!edits.exists());
}

#[test]
fn a_release_and_strike_are_verified_against_both_takes_key_histories() {
    use common::{build_state_tracks, control_change, event_stream, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let earlier = strike(0, 60);
    let off = release(480, 60);
    let all_notes_off = control_change(480, 123, 0);
    let on = strike(480, 60);
    let later = release(960, 60);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![earlier, all_notes_off, on, off, later]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![earlier, off, all_notes_off, on, later]],
    );
    let edits = dir.path().join("edits.json");
    let result = mid()
        .arg("derive")
        .args([&before, &after])
        .arg("-o")
        .arg(&edits)
        .arg("--json")
        .output()
        .unwrap();

    if result.status.success() {
        let replay = dir.path().join("replay.mid");
        mid()
            .arg("apply")
            .args([&before, &edits])
            .arg("-o")
            .arg(&replay)
            .assert()
            .success();
        assert_eq!(event_stream(&replay), event_stream(&after));
    } else {
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            report["refusal"],
            json!([{"kind":"event_order","track":0,"tick":480}])
        );
        assert!(!edits.exists());
    }
}

#[test]
fn derive_verifies_the_written_order_of_a_held_keys_release_and_strike() {
    let dir = tempfile::tempdir().unwrap();
    let release = (10, 0x80, 60, 17);
    let strike = (10, 0x90, 60, 90);
    let take = |name: &str, first, second| {
        build_note_event_take(
            &dir.path().join(name),
            &[vec![(0, 0x90, 60, 75), first, second, (20, 0x80, 60, 99)]],
        )
    };
    let release_first = take("release-first.mid", release, strike);
    let strike_first = take("strike-first.mid", strike, release);
    let edits = dir.path().join("edits.json");
    let refusal = derive(&release_first, &strike_first, &edits).failure();
    let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "event_order", "track": 0, "tick": 10}])
    );
    assert!(!edits.exists());
    derive(&strike_first, &strike_first, &edits).success();
    assert_eq!(read_edits(&edits), json!({"edits": []}));

    let replay = dir.path().join("replay.mid");
    let result = derive(&strike_first, &release_first, &edits).success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(report["replay"]["kind"], "event_for_event");
    mid()
        .arg("apply")
        .args([&strike_first, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(
        common::event_stream(&replay),
        common::event_stream(&release_first)
    );
}

#[test]
fn derive_finds_a_release_round_trip_behind_an_independent_strike() {
    let dir = tempfile::tempdir().unwrap();
    let source = [
        (0, 0x90, 60, 40),
        (5, 0x90, 60, 60),
        (10, 0x90, 72, 80),
        (10, 0x80, 60, 20),
        (10, 0x80, 60, 30),
        (20, 0x80, 72, 0),
    ];
    let target = [
        source[0], source[1], source[2], source[4], source[3], source[5],
    ];
    let before = build_note_event_take(&dir.path().join("before.mid"), &[source.to_vec()]);
    let after = build_note_event_take(&dir.path().join("after.mid"), &[target.to_vec()]);
    let replay = dir.path().join("replay.mid");
    let edits = dir.path().join("edits.json");
    let result = derive(&before, &after, &edits).success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        report["replay"],
        json!({"kind":"rank_equivalent", "first_difference":{"track":0, "tick":10}})
    );
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    let expected = build_note_event_take(
        &dir.path().join("expected.mid"),
        &[vec![
            source[0], source[1], source[4], source[2], source[3], source[5],
        ]],
    );
    assert_eq!(
        common::event_stream(&replay),
        common::event_stream(&expected)
    );
}

#[test]
fn a_release_on_the_last_tick_can_be_reordered_by_moving_the_note() {
    use midly::{
        num::u28, Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    };

    let dir = tempfile::tempdir().unwrap();
    let mut track = vec![
        TrackEvent {
            delta: u28::max_value(),
            kind: TrackEventKind::Meta(MetaMessage::Marker(b"")),
        };
        16
    ];
    let midi = |delta, message| TrackEvent {
        delta: u28::new(delta),
        kind: TrackEventKind::Midi {
            channel: 0.into(),
            message,
        },
    };
    track.push(midi(
        14,
        MidiMessage::NoteOn {
            key: 60.into(),
            vel: 80.into(),
        },
    ));
    let pedal = MidiMessage::Controller {
        controller: 64.into(),
        value: 127.into(),
    };
    let release = MidiMessage::NoteOff {
        key: 60.into(),
        vel: 17.into(),
    };
    let write = |name: &str, first, second| {
        let path = dir.path().join(format!("{name}.mid"));
        let mut track = track.clone();
        track.extend([
            midi(1, first),
            midi(0, second),
            midi(0, pedal),
            TrackEvent {
                delta: 0.into(),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            },
        ]);
        Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(480.into())),
            tracks: vec![track],
        }
        .save(&path)
        .unwrap();
        path
    };
    let before = write("before", pedal, release);
    let target = write("target", release, pedal);
    let replay = dir.path().join("replay.mid");
    let edits = dir.path().join("edits.json");
    let result = derive(&before, &target, &edits).success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(report["replay"]["kind"], "event_for_event");
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(common::event_stream(&replay), common::event_stream(&target));
}

#[test]
fn derive_can_replace_an_explicit_release_with_velocity_zero() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str, velocity| {
        build_note_event_take(
            &dir.path().join(format!("{name}.mid")),
            &[vec![(120, 0x90, 60, 80), (240, 0x80, 60, velocity)]],
        )
    };
    let before = make("before", 17);
    let target = make("zero", 0);
    let impossible = make("nonzero", 18);
    let replay = dir.path().join("replay.mid");
    let edits = dir.path().join("edits.json");
    derive(&before, &impossible, &edits)
        .failure()
        .stdout(predicates::str::contains("release_velocity"));
    let result = derive(&before, &target, &edits).success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(report["replay"]["kind"], "event_for_event");
    mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(common::event_stream(&replay), common::event_stream(&target));
}

#[test]
fn a_refusal_keeps_only_the_differences_left_after_a_successful_repair() {
    use common::{build_state_tracks, control_change, release, strike};
    use midly::{MetaMessage, TrackEventKind};

    let dir = tempfile::tempdir().unwrap();
    let first = strike(0, 74);
    let pedal = control_change(10, 64, 122);
    let lift = release(10, 74);
    let second = strike(10, 69);
    let end = release(20, 69);
    let key_signature = (5, TrackEventKind::Meta(MetaMessage::KeySignature(1, false)));
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![first, pedal, lift, second, pedal, end]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![first, key_signature, lift, pedal, second, pedal, end]],
    );
    let edits = dir.path().join("edits.json");
    std::fs::write(&edits, b"existing output").unwrap();
    let result = derive(&before, &after, &edits).failure();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind": "key_signature", "track":0, "tick":5}])
    );
    assert_eq!(std::fs::read(&edits).unwrap(), b"existing output");
}

#[test]
fn derive_names_the_shared_correspondence_when_a_sostenuto_exchange_is_held() {
    use common::{build_state_tracks, control_change, release};
    use midly::{MidiMessage, TrackEventKind};

    let dir = tempfile::tempdir().unwrap();
    let strike = |pitch: u8, velocity: u8| {
        (
            10,
            TrackEventKind::Midi {
                channel: 0.into(),
                message: MidiMessage::NoteOn {
                    key: pitch.into(),
                    vel: velocity.into(),
                },
            },
        )
    };
    let pedal = control_change(10, 66, 127);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![
            strike(60, 80),
            pedal,
            strike(62, 90),
            release(20, 60),
            release(20, 62),
        ]],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[vec![
            strike(62, 80),
            pedal,
            strike(60, 90),
            release(20, 62),
            release(20, 60),
        ]],
    );
    let edits = dir.path().join("edits.json");
    let result = mid()
        .args(["derive", "--json", "--tolerance", "1"])
        .args([&before, &target])
        .arg("-o")
        .arg(&edits)
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "the shared note correspondence keeps these strike pitches",
        ));
    let report: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        report["refusal"],
        json!([{"kind":"event_order","track":0,"tick":10}])
    );
    assert!(!edits.exists());
}
