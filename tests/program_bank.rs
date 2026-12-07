//! Which Bank a Program reads, and which Program a strike reads (#147).

mod common;

use midly::{MidiMessage, Smf, TrackEventKind};
use serde_json::{json, Value};
use std::path::Path;

const WELCOME: &str = "fixtures/external/anomaria-welcome-to-natsu-island.mid";

fn difference(before: &Path, after: &Path) -> Value {
    serde_json::from_str(&common::json_output(&[
        "diff",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
        "--json",
    ]))
    .unwrap()
}

fn tick_events<'a, 'data>(
    track: &'a mut [midly::TrackEvent<'data>],
    tick: u32,
) -> &'a mut [midly::TrackEvent<'data>] {
    let mut absolute = 0;
    track
        .chunk_by_mut(|_, next| next.delta.as_int() == 0)
        .find(|events| {
            absolute += events[0].delta.as_int();
            absolute == tick
        })
        .expect("the original states events at this Tick")
}

#[test]
fn the_native_chord_reads_the_program_overwritten_at_its_tick() {
    let dir = tempfile::tempdir().unwrap();
    let changed = dir.path().join("strings.mid");
    let bytes = std::fs::read(WELCOME).unwrap();
    let mut target = Smf::parse(&bytes).unwrap();
    let events = tick_events(&mut target.tracks[9], 624);
    let first_program = events
        .iter_mut()
        .find_map(|event| match &mut event.kind {
            TrackEventKind::Midi {
                channel,
                message: MidiMessage::ProgramChange { program },
            } if channel.as_int() == 7 && program.as_int() == 49 => Some(program),
            _ => None,
        })
        .expect("Program 49 for the native strings");
    *first_program = 48.into();
    target.save(&changed).unwrap();

    let report = difference(Path::new(WELCOME), &changed);
    assert_eq!(
        report["programs"],
        json!([]),
        "the continuing Program is 100"
    );
    let strikes: Vec<_> = report["program_strikes"]
        .as_array()
        .unwrap_or_else(|| panic!("strike Program readings are missing: {report}"))
        .iter()
        .map(|row| {
            (
                row["before_note"].as_str().unwrap(),
                row["before"]["program"].as_u64().unwrap(),
                row["after"]["program"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        strikes,
        vec![
            ("t9:c7:p48:s624:n0", 49, 48),
            ("t9:c7:p58:s624:n0", 49, 48),
            ("t9:c7:p62:s624:n0", 49, 48),
        ],
        "the fourth native strike already reads Program 100 on both sides"
    );
}

#[test]
fn the_native_program_reads_the_bank_before_it_in_written_order() {
    let dir = tempfile::tempdir().unwrap();
    let moved = dir.path().join("keys.mid");
    let bytes = std::fs::read(WELCOME).unwrap();
    let mut target = Smf::parse(&bytes).unwrap();
    let events = tick_events(&mut target.tracks[5], 1392);
    let msb = events
        .iter()
        .position(|event| matches!(event.kind,
            TrackEventKind::Midi { channel, message: MidiMessage::Controller { controller, value } }
                if channel.as_int() == 3 && controller.as_int() == 0 && value.as_int() == 8
        ))
        .expect("Bank MSB 8 written at Tick 1392");
    let program = events
        .iter()
        .position(|event| {
            matches!(event.kind,
                TrackEventKind::Midi { channel, message: MidiMessage::ProgramChange { program } }
                    if channel.as_int() == 3 && program.as_int() == 5
            )
        })
        .expect("Program 5 written at Tick 1392");
    assert!(msb < program);
    let bank_select = events[msb].kind;
    for index in msb..program {
        events[index].kind = events[index + 1].kind;
    }
    events[program].kind = bank_select;
    target.save(&moved).unwrap();

    let report = difference(Path::new(WELCOME), &moved);
    let changes = report["programs"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{report}");
    let change = &changes[0];
    assert_eq!(change["channel"], 3);
    assert_eq!(change["at"], 1392);
    assert_eq!(change["before"], 5);
    assert_eq!(change["after"], 5);
    assert_eq!(change["before_bank"], json!({"msb": 8, "lsb": 0}));
    assert_eq!(change["after_bank"], json!({"msb": 0, "lsb": 0}));
}

#[test]
fn a_passage_reports_the_bank_its_opening_program_read() {
    use common::{build_take_setting, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    for (extra_program_at, opening_msb, msb_source_at) in
        [(1909, 0, 0), (1919, 1, 1910), (1921, 0, 0)]
    {
        let take = build_take_setting(
            &dir.path().join(format!("{extra_program_at}.mid")),
            480,
            &[(0, 4, 4)],
            &[
                control_change(0, 0, 0),
                control_change(0, 32, 0),
                program_change(0, 0),
                control_change(1910, 0, 1),
                program_change(extra_program_at, 0),
                program_change(2400, 0),
            ],
            &[(1920, 240, 60), (2880, 240, 60)],
        );
        let args = ["inspect", take.to_str().unwrap(), "--bars", "2:2"];
        let json: Value = serde_json::from_str(&common::json_output(&[
            args[0], args[1], args[2], args[3], "--json",
        ]))
        .unwrap();
        let opening = &json["programs"][0];
        assert_eq!(opening["program"]["value"], 0);
        assert_eq!(opening["bank"]["msb"]["value"], opening_msb);
        assert_eq!(opening["bank"]["msb"]["sources"][0]["tick"], msb_source_at);
        assert_eq!(opening["bank"]["lsb"]["value"], 0);
        assert_eq!(opening["bank"]["lsb"]["sources"][0]["tick"], 0);
        let later = json["stated_programs"].as_array().unwrap().last().unwrap();
        assert_eq!(later["tick"], 2400);
        assert_eq!(later["bank"]["msb"]["value"], 1);
        assert_eq!(later["bank"]["msb"]["sources"][0]["track"], 1);
        assert_eq!(later["bank"]["msb"]["sources"][0]["tick"], 1910);

        let human = common::human_output(&args);
        let opening = human
            .lines()
            .find(|line| line.starts_with("channel 0"))
            .unwrap();
        assert!(
            opening.contains(&format!("Bank MSB {opening_msb} from track 1 at bar 1")),
            "{human}"
        );
        assert!(
            opening.contains("LSB 0 from track 1 at bar 1 beat 1"),
            "{human}"
        );
    }
}

fn welcome_with_one_strike_moved(dir: &Path, id: &str, name: &str) -> std::path::PathBuf {
    let moved = dir.join(format!("{name}.mid"));
    common::mid()
        .args(["apply", WELCOME])
        .arg(common::edit_set(
            dir,
            name,
            &format!(r#"{{ "kind": "move_note", "id": "{id}", "delta_ticks": 1 }}"#),
        ))
        .arg("-o")
        .arg(&moved)
        .assert()
        .success();
    moved
}

#[test]
fn a_moved_strike_reports_the_program_it_now_reads() {
    // #160: at Tick 2184 track 9 writes Program 65, D4, Program 67, D3.
    let dir = tempfile::tempdir().unwrap();
    let moved = welcome_with_one_strike_moved(dir.path(), "t9:c7:p62:s2184:n0", "d4");
    let args = [WELCOME, moved.to_str().unwrap(), "--tolerance", "1"];
    let report: Value = serde_json::from_str(&common::json_output(
        &[&["diff"], &args[..], &["--json"]].concat(),
    ))
    .unwrap();
    let row = &report["program_strikes"][0];
    assert_eq!(report["program_strikes"].as_array().unwrap().len(), 1);
    assert_eq!(row["before_note"], "t9:c7:p62:s2184:n0");
    assert_eq!(row["after_note"], "t9:c7:p62:s2185:n0");
    assert_eq!(row["before"]["program"], 65);
    assert_eq!(row["after"]["program"], 67);
    for side in ["before", "after"] {
        assert_eq!(row[side]["bank"], json!({ "msb": 0, "lsb": 0 }));
    }
    assert_eq!(report["unranked_program_strikes"], json!([]));
    let text = common::human_output(&[&["diff"], &args[..]].concat());
    assert!(
        text.contains("reads program 65 (GM alto sax), Bank MSB 0, LSB 0 -> program 67"),
        "{text}"
    );

    // D3 reads Program 67 before and after: its move is only a move.
    let moved = welcome_with_one_strike_moved(dir.path(), "t9:c7:p50:s2184:n0", "d3");
    let args = [WELCOME, moved.to_str().unwrap(), "--tolerance", "1"];
    let report: Value = serde_json::from_str(&common::json_output(
        &[&["diff"], &args[..], &["--json"]].concat(),
    ))
    .unwrap();
    assert_eq!(report["program_strikes"], json!([]), "{report}");
    assert_eq!(report["unranked_program_strikes"], json!([]), "{report}");
}

#[test]
fn a_strike_moved_across_a_program_statement_reports_the_program_it_now_reads() {
    // #160: olivia.mid's A4 strikes at Tick 0; Program 40 is stated at Tick 5.
    let dir = tempfile::tempdir().unwrap();
    let apply = |take: &str, name: &str, edits: &str| {
        let out = dir.path().join(format!("{name}.mid"));
        common::mid()
            .args(["apply", take])
            .arg(common::edit_set(dir.path(), name, edits))
            .arg("-o")
            .arg(&out)
            .assert()
            .success();
        out
    };
    let base = apply(
        "fixtures/olivia.mid",
        "base",
        r#"{ "kind": "set_program", "track": 1, "channel": 0, "tick": 5, "program": 40 }"#,
    );
    let moved_by = |name: &str, delta: i32| {
        apply(
            base.to_str().unwrap(),
            name,
            &format!(
                r#"{{ "kind": "move_note", "id": "t1:c0:p69:s0:n0", "delta_ticks": {delta} }}"#
            ),
        )
    };
    let diff = |after: &Path| -> Value {
        serde_json::from_str(&common::json_output(&[
            "diff",
            base.to_str().unwrap(),
            after.to_str().unwrap(),
            "--tolerance",
            "6",
            "--json",
        ]))
        .unwrap()
    };

    let crossed = diff(&moved_by("crossed", 6));
    let rows = crossed["program_strikes"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{crossed}");
    assert_eq!(rows[0]["before_note"], "t1:c0:p69:s0:n0");
    assert_eq!(rows[0]["after_note"], "t1:c0:p69:s6:n0");
    assert_eq!(rows[0]["before"]["program"], Value::Null, "unstated before");
    assert_eq!(rows[0]["after"]["program"], 40);

    // Moving short of the Program statement: the strike still reads no
    // Program, so only the move is reported.
    let before_program = diff(&moved_by("stays", 2));
    assert_eq!(
        before_program["program_strikes"],
        json!([]),
        "{before_program}"
    );
    assert_eq!(before_program["unranked_program_strikes"], json!([]));
}

#[test]
fn a_strike_and_an_ineffective_program_restatement_can_swap() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let restatement = program_change(100, 0);
    let play = strike(100, 60);
    let take = |name, programme, order: [_; 2]| {
        let mut events = vec![
            control_change(0, 0, 0),
            control_change(0, 32, 0),
            program_change(0, programme),
        ];
        events.extend(order);
        events.push(release(400, 60));
        build_state_tracks(&dir.path().join(name), &[events])
    };
    for initial in [0, 1] {
        let before = take("before.mid", initial, [restatement, play]);
        let after = take("after.mid", initial, [play, restatement]);
        for (a, b) in [(&before, &after), (&after, &before)] {
            let report = difference(a, b);
            if initial == 0 {
                assert_eq!(report["rank_disagreements"], json!([]), "{report}");
                assert_eq!(report["program_strikes"], json!([]), "{report}");
                assert_eq!(
                    common::human_output(&["diff", a.to_str().unwrap(), b.to_str().unwrap()]),
                    "no differences\n"
                );
            } else {
                assert_eq!(
                    report["rank_disagreements"][0]["pair"],
                    "program_before_strike"
                );
                assert_eq!(report["program_strikes"].as_array().unwrap().len(), 1);
            }
        }
    }
}

#[test]
fn an_unread_bank_select_does_not_change_the_diff() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, extra| {
        let mut state = vec![control_change(0, 0, 0), program_change(0, 5)];
        state.extend(extra);
        build_state_tracks(
            &dir.path().join(name),
            &[state, vec![strike(100, 60), release(400, 60)]],
        )
    };
    let unstated = take("no-pending.mid", None);
    let pending = take("pending.mid", Some(control_change(100, 0, 8)));
    let moved = take("moved.mid", Some(control_change(101, 32, 3)));
    for (a, b) in [
        (&unstated, &pending),
        (&pending, &unstated),
        (&pending, &moved),
    ] {
        assert_eq!(
            common::human_output(&["diff", a.to_str().unwrap(), b.to_str().unwrap()]),
            "no differences\n"
        );
    }
}

#[test]
fn a_decided_bank_pair_keeps_an_uncompared_message_at_the_same_tick() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let bank = control_change(100, 0, 8);
    let programme = program_change(100, 5);
    let cc84 = control_change(100, 84, 48);
    let play = strike(100, 60);
    let take = |name, order: [_; 4]| {
        let mut events = vec![control_change(0, 0, 0), control_change(0, 32, 0)];
        events.extend(order);
        events.push(release(400, 60));
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let before = take("before.mid", [bank, programme, cc84, play]);
    let moved_bank = take("bank.mid", [programme, bank, cc84, play]);
    let moved_cc84 = take("mixed.mid", [programme, bank, play, cc84]);
    assert_eq!(difference(&before, &moved_bank)["not_compared"], json!([]));
    assert_eq!(
        difference(&before, &moved_cc84)["not_compared"],
        json!([{"kind": "message_context", "before": 1, "after": 1,
            "locations": [{"track": 0, "before_track_names": [], "after_track_names": [], "tick": 100}]}])
    );
}

#[test]
fn an_ineffective_bank_restatement_can_swap_with_a_program() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let duplicate_bank = control_change(100, 0, 8);
    let program = program_change(100, 5);
    let take = |name, order: [_; 2]| {
        let mut events = vec![control_change(0, 0, 8), control_change(0, 32, 0)];
        events.extend(order);
        events.extend([strike(100, 60), release(400, 60)]);
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let before = take("before.mid", [duplicate_bank, program]);
    let after = take("after.mid", [program, duplicate_bank]);
    assert_eq!(
        common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]),
        "no differences\n"
    );
}

#[test]
fn a_bank_with_no_cross_track_order_stays_unranked_until_the_next_read() {
    use common::{build_state_tracks, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    let initial = [
        control_change(0, 0, 0),
        control_change(0, 32, 2),
        program_change(0, 5),
    ];
    let reads = [
        program_change(100, 5),
        control_change(150, 0, 0),
        program_change(200, 5),
    ];
    let mut ordered = initial.to_vec();
    ordered.push(control_change(90, 0, 8));
    ordered.extend(reads);
    let before = build_state_tracks(&dir.path().join("ordered.mid"), &[ordered, vec![]]);
    let after = build_state_tracks(
        &dir.path().join("unranked.mid"),
        &[
            initial.into_iter().chain(reads).collect(),
            vec![control_change(100, 0, 8)],
        ],
    );

    let report = difference(&before, &after);
    assert_eq!(report["programs"], json!([]), "{report}");
    let span = &report["unranked_program_banks"][0];
    assert_eq!(span["channel"], 0);
    assert_eq!(span["from"], 100);
    assert_eq!(span["until"], 200);
    assert_eq!(span["before"]["msb"]["value"], 8);
    assert_eq!(
        span["after"]["msb"],
        json!({
            "kind": "indeterminate",
            "candidates": [
                {"track": 0, "track_names": [], "tick": 0, "value": 0},
                {"track": 1, "track_names": [], "tick": 100, "value": 8}
            ],
            "may_be_unstated": false
        })
    );
    assert_eq!(span["after"]["lsb"]["value"], 2);
    assert!(
        report["not_compared"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                row["kind"] == "message_context"
                    && row["locations"][0]["track"] == 1
                    && row["locations"][0]["tick"] == 100
            }),
        "{report}"
    );
}

#[test]
fn a_bank_byte_can_differ_while_the_other_is_unranked() {
    use common::{build_state_tracks, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, bank| {
        build_state_tracks(
            &dir.path().join(name),
            &[
                vec![control_change(0, 0, bank), program_change(20, 5)],
                vec![control_change(10, 32, 1)],
                vec![control_change(10, 32, 2)],
            ],
        )
    };
    let before = take("before.mid", 0);
    let after = take("after.mid", 8);

    let report = difference(&before, &after);
    let span = &report["unranked_program_banks"][0];
    assert_eq!(span["definite"], true);
    assert_eq!(span["from"], 20);
    assert_eq!(span["before"]["msb"]["value"], 0);
    assert_eq!(span["after"]["msb"]["value"], 8);
    let fine = &span["before"]["lsb"];
    assert_eq!(fine["kind"], "indeterminate");
    assert_eq!(fine, &span["after"]["lsb"]);
    assert_eq!(
        difference(&after, &after)["unranked_program_banks"][0]["definite"],
        false
    );

    let human = common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]);
    assert!(human.contains("program bank differs"), "{human}");
    assert!(!human.contains("no determinate differences"), "{human}");
}

#[test]
fn broadcast_gm_ends_the_written_program_and_its_pending_bank_at_completion() {
    use common::{control_change, program_change, release, strike};
    use midly::{Format, Header, MetaMessage, Timing};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, bank, packets: &[(u32, TrackEventKind<'static>)]| {
        let path = dir.path().join(name);
        let mut events = vec![
            (
                0,
                TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
            ),
            control_change(0, 0, bank),
            control_change(0, 32, 0),
            program_change(0, 5),
        ];
        events.extend_from_slice(packets);
        events.extend([
            strike(1920, 60),
            release(2000, 60),
            program_change(2100, 5),
            control_change(2200, 32, 3),
            program_change(2200, 5),
            (2400, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ]);
        Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(480.into())),
            tracks: vec![events_at_ticks(events)],
        }
        .save(&path)
        .unwrap();
        path
    };
    let complete = [(1800, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x01, 0xf7]))];
    let split = [
        (1400, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09])),
        (1800, TrackEventKind::Escape(&[0x03, 0xf7])),
    ];
    for packets in [&complete[..], &split] {
        let before = take("before.mid", 0, packets);
        let after = take("after.mid", 8, packets);
        let report = difference(&before, &after);
        assert_eq!(
            report["programs"],
            json!([{
                "at": 0, "until": 1800, "channel": 0, "before": 5, "after": 5,
                "before_bank": {"msb": 0, "lsb": 0}, "after_bank": {"msb": 8, "lsb": 0},
            }])
        );

        let args = [
            "inspect",
            after.to_str().unwrap(),
            "--bars",
            "2:2",
            "--json",
        ];
        let opening: Value = serde_json::from_str(&common::json_output(&args)).unwrap();
        assert_eq!(
            opening["programs"][0]["program"],
            json!({"kind": "unstated"})
        );
        assert!(opening["programs"][0].get("bank").is_none());
        let stated = &opening["stated_programs"];
        assert!(stated[0].get("bank").is_none());
        assert_eq!(stated[1]["bank"]["msb"], json!({"kind": "unstated"}));
        assert_eq!(stated[1]["bank"]["lsb"]["value"], 3);
        assert_eq!(stated[1]["bank"]["lsb"]["sources"][0]["tick"], 2200);
    }

    let addressed = [(1800, TrackEventKind::SysEx(&[0x7e, 1, 0x09, 0x01, 0xf7]))];
    let unfinished = [(1800, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x01]))];
    for packets in [&addressed[..], &unfinished] {
        let before = take("before.mid", 0, packets);
        let after = take("after.mid", 8, packets);
        let report = difference(&before, &after);
        assert_eq!(report["programs"][0]["until"], 2200);
        assert_eq!(
            report["programs"][1]["after_bank"],
            json!({"msb": 8, "lsb": 3})
        );
    }
}

#[test]
fn a_program_at_the_tick_of_a_broadcast_on_another_track_is_unranked() {
    use common::{build_state_tracks, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    let take = build_state_tracks(
        &dir.path().join("unranked-reset.mid"),
        &[
            vec![
                control_change(0, 0, 8),
                program_change(0, 5),
                program_change(100, 7),
                program_change(200, 9),
            ],
            vec![(100, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x01, 0xf7]))],
        ],
    );
    let args = ["inspect", take.to_str().unwrap(), "--json"];
    let report: Value = serde_json::from_str(&common::json_output(&args)).unwrap();
    let programs = &report["stated_programs"];
    assert_eq!(programs[1]["bank"]["msb"]["kind"], "indeterminate");
    assert_eq!(programs[1]["bank"]["msb"]["may_be_unstated"], true);
    assert_eq!(programs[1]["bank"]["msb"]["candidates"][0]["value"], 8);
    assert!(programs[2].get("bank").is_none());

    let report = difference(&take, &take);
    assert_eq!(report["unranked_programs"][0]["from"], 100);
    assert_eq!(report["unranked_programs"][0]["until"], 200);
}

#[test]
fn a_strike_can_read_an_unranked_bank_even_when_its_tick_ends_determinate() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let take = build_state_tracks(
        &dir.path().join("unranked-at-the-strike.mid"),
        &[
            vec![
                control_change(0, 0, 0),
                control_change(0, 32, 0),
                program_change(100, 5),
                strike(100, 60),
                control_change(100, 0, 0),
                program_change(100, 5),
                release(400, 60),
            ],
            vec![control_change(0, 0, 8)],
        ],
    );
    let report = difference(&take, &take);
    assert_eq!(report["unranked_program_banks"], json!([]));
    let strikes = report["unranked_program_strikes"].as_array().unwrap();
    assert_eq!(strikes.len(), 1);
    let strike = &strikes[0];
    assert_eq!(strike["at"], 100);
    assert_eq!(strike["channel"], 0);
    assert_eq!(strike["before_note"], "t0:c0:p60:s100:n0");
    assert_eq!(strike["after_note"], strike["before_note"]);
    assert_eq!(strike["in_before"], true);
    assert_eq!(strike["in_after"], true);
    assert_eq!(strike["definite"], false);
    assert_eq!(strike["before"], strike["after"]);
    assert_eq!(strike["before"]["bank"]["msb"]["kind"], "indeterminate");
    let human = common::human_output(&["diff", take.to_str().unwrap(), take.to_str().unwrap()]);
    assert!(human.contains("no determinate differences"), "{human}");
    assert!(human.contains("t0:c0:p60:s100:n0"), "{human}");
}

#[test]
fn a_strike_reports_a_known_difference_inside_an_unranked_selection() {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, bank, programme| {
        build_state_tracks(
            &dir.path().join(name),
            &[
                vec![
                    control_change(0, 32, 1),
                    program_change(0, 5),
                    control_change(470, 0, bank),
                    program_change(480, programme),
                    strike(480, 60),
                    control_change(480, 0, 0),
                    control_change(480, 32, 2),
                    program_change(480, 20),
                    release(960, 60),
                ],
                vec![control_change(480, 32, 2)],
            ],
        )
    };
    let before = take("before.mid", 0, 5);
    let different_bank = take("different-bank.mid", 8, 5);
    let different_program = take("different-program.mid", 0, 6);
    for (after, bank, programme) in [(&different_bank, 8, 5), (&different_program, 0, 6)] {
        let report = difference(&before, after);
        assert_eq!(report["programs"], json!([]));
        let strike = &report["unranked_program_strikes"][0];
        assert_eq!(strike["at"], 480);
        assert_eq!(strike["definite"], true);
        assert_eq!(strike["before"]["program"], 5);
        assert_eq!(strike["after"]["program"], programme);
        assert_eq!(strike["before"]["bank"]["msb"]["value"], 0);
        assert_eq!(strike["after"]["bank"]["msb"]["value"], bank);
        let fine = &strike["after"]["bank"]["lsb"];
        assert_eq!(fine["kind"], "indeterminate");
        assert_eq!(fine["candidates"][0]["value"], 1);
        assert_eq!(fine["candidates"][1]["value"], 2);

        let human =
            common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]);
        assert!(human.contains("program strike differs"), "{human}");
        assert!(human.contains("LSB indeterminate"), "{human}");
        assert!(!human.contains("no determinate differences"), "{human}");
    }
}

fn events_at_ticks<'a>(
    written: impl IntoIterator<Item = (u32, TrackEventKind<'a>)>,
) -> Vec<midly::TrackEvent<'a>> {
    let mut previous = 0;
    written
        .into_iter()
        .map(|(tick, kind)| {
            let event = midly::TrackEvent {
                delta: (tick - previous).into(),
                kind,
            };
            previous = tick;
            event
        })
        .collect()
}

// #123's arrangement of restated.mid: the fixture supplies the notes and
// tracks. The probe replaces the opening Programs with the stated Bank case.
fn restated_with_bank(path: &Path, activates: bool) {
    use common::{control_change, program_change};

    let bytes = std::fs::read(common::RESTATED).unwrap();
    let mut take = Smf::parse(&bytes).unwrap();
    let mut events = vec![
        control_change(0, 0, 0),
        control_change(0, 32, 0),
        program_change(0, 25),
        control_change(720, 0, 8),
    ];
    if activates {
        events.push(program_change(960, 25));
    }
    let mut tick = 0;
    for event in &take.tracks[1] {
        tick += event.delta.as_int();
        if !matches!(
            event.kind,
            TrackEventKind::Midi {
                message: MidiMessage::ProgramChange { .. },
                ..
            }
        ) {
            events.push((tick, event.kind));
        }
    }
    events.sort_by_key(|&(tick, _)| tick);
    take.tracks[1] = events_at_ticks(events);
    take.save(path).unwrap();
}

#[test]
fn restated_activates_bank_eight_when_program_twenty_five_is_repeated() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("old-bank.mid");
    let after = dir.path().join("new-bank.mid");
    restated_with_bank(&before, false);
    restated_with_bank(&after, true);

    let report = difference(&before, &after);
    assert_eq!(
        report["programs"],
        json!([{
            "channel": 0, "at": 960, "until": null, "before": 25, "after": 25,
            "before_bank": {"msb": 0, "lsb": 0}, "after_bank": {"msb": 8, "lsb": 0}
        }])
    );
    assert_eq!(report["controllers"], json!([]));
}

#[test]
fn derive_replays_the_bank_activating_restatement_in_restated() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("old-bank.mid");
    let after = dir.path().join("new-bank.mid");
    let edits = dir.path().join("activate.json");
    let replay = dir.path().join("replay.mid");
    restated_with_bank(&before, false);
    restated_with_bank(&after, true);

    common::mid()
        .arg("derive")
        .arg(&before)
        .arg(&after)
        .arg("-o")
        .arg(&edits)
        .assert()
        .success();
    common::mid()
        .arg("apply")
        .arg(&before)
        .arg(&edits)
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(common::event_stream(&after), common::event_stream(&replay));
}

#[test]
fn a_cross_tick_restatement_selects_the_pending_bank_at_its_own_tick() {
    use common::{control_change, program_change, release, strike};
    use midly::{Format, Header, MetaMessage, Timing};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, activates| {
        let path = dir.path().join(name);
        let mut events = vec![
            control_change(0, 0, 0),
            control_change(0, 32, 0),
            program_change(0, 0),
            control_change(5, 0, 1),
        ];
        if activates {
            events.push(program_change(6, 0));
        }
        events.extend([
            strike(10, 60),
            release(20, 60),
            (20, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ]);
        Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(10.into())),
            tracks: vec![events_at_ticks(events)],
        }
        .save(&path)
        .unwrap();
        path
    };
    let before = take("pending.mid", false);
    let after = take("selected.mid", true);
    let report = difference(&before, &after);
    assert_eq!(
        report["programs"],
        json!([{
            "channel": 0, "at": 6, "until": null, "before": 0, "after": 0,
            "before_bank": {"msb": 0, "lsb": 0}, "after_bank": {"msb": 1, "lsb": 0}
        }])
    );
}

#[test]
fn independent_sequences_keep_written_programs_without_a_shared_bank_reading() {
    use common::{control_change, program_change};
    use midly::{Format, Header, MetaMessage, Timing};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sequences.mid");
    let track = |bank| {
        events_at_ticks([
            control_change(0, 0, bank),
            program_change(0, 5),
            (20, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ])
    };
    Smf {
        header: Header::new(Format::Sequential, Timing::Metrical(480.into())),
        tracks: vec![track(0), track(8)],
    }
    .save(&path)
    .unwrap();
    let report: Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
    assert_eq!(report["state_readings_omitted"], true);
    assert_eq!(report["programs"], json!([]));
    assert_eq!(
        report["stated_programs"],
        json!([
            {"track": 0, "track_names": [], "channel": 0, "tick": 0, "program": 5},
            {"track": 1, "track_names": [], "channel": 0, "tick": 0, "program": 5}
        ])
    );
}
