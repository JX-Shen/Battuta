//! #148 through `mid`, beginning with the authored tuning in a GS Take.

mod common;

use common::mid;
use midly::num::{u28, u4, u7};
use midly::{MidiMessage, Smf, TrackEvent, TrackEventKind};
use serde_json::{json, Value};
use std::path::Path;

const WELCOME: &str = "fixtures/external/anomaria-welcome-to-natsu-island.mid";
const BEETHOVEN: &str = "fixtures/external/mutopia-beethoven-op61.mid";

fn fixture_track(
    path: &Path,
    fixture: &str,
    track: usize,
    change: impl FnOnce(&mut Vec<(u32, TrackEventKind<'_>)>),
) {
    let bytes = std::fs::read(fixture).unwrap();
    let mut smf = Smf::parse(&bytes).unwrap();
    let mut tick = 0;
    let mut events: Vec<_> = smf.tracks[track]
        .iter()
        .map(|event| {
            tick += event.delta.as_int();
            (tick, event.kind)
        })
        .collect();
    change(&mut events);
    events.sort_by_key(|(tick, _)| *tick);
    let mut previous = 0;
    smf.tracks[track] = events
        .into_iter()
        .map(|(tick, kind)| {
            let delta = u28::new(tick - previous);
            previous = tick;
            TrackEvent { delta, kind }
        })
        .collect();
    smf.save(path).unwrap();
}

fn welcome_tuning(path: &Path, coarse_tick: u32) {
    fixture_track(path, WELCOME, 1, |events| {
        for (tick, kind) in events {
            if let TrackEventKind::Midi {
                channel,
                message: MidiMessage::Controller { controller, value },
            } = kind
            {
                if channel.as_int() == 5 && controller.as_int() == 6 && matches!(*tick, 5 | 23) {
                    assert_eq!(*value, u7::new(64));
                    *value = u7::new(65);
                    if *tick == 23 {
                        *tick = coarse_tick;
                    }
                }
            }
        }
    });
}

fn diff(before: &Path, after: &Path) -> Value {
    let comparison = mid()
        .args(["diff", "--json", "--tolerance", "0"])
        .args([before, after])
        .output()
        .unwrap();
    assert!(comparison.status.success(), "{:?}", comparison.stderr);
    serde_json::from_slice(&comparison.stdout).unwrap()
}

#[test]
fn welcome_data_moved_across_selection_changes_coarse_tuning() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("coarse.mid");
    let after = dir.path().join("fine.mid");
    welcome_tuning(&before, 23);
    welcome_tuning(&after, 22);

    let comparison = diff(&before, &after);
    let differences = comparison["parameters"].as_array().unwrap_or_else(|| {
        panic!("the authored coarse tuning has no parameter comparison: {comparison}")
    });
    assert_eq!(differences.len(), 1);
    let change = &differences[0];
    assert_eq!(change["channel"], 5);
    assert_eq!(
        change["parameter"],
        json!({"kind": "rpn", "msb": 0, "lsb": 2})
    );
    assert_eq!(change["from"], 23);
    assert_eq!(change["before"], json!({"msb": 65, "lsb": null}));
    assert_eq!(change["after"], Value::Null);
    assert_eq!(comparison["controllers"], json!([]));
    assert_eq!(comparison["not_compared"], json!([]));
}

#[test]
fn welcome_labels_its_written_data_entries() {
    let output = mid()
        .args(["inspect", WELCOME, "--json"])
        .assert()
        .success();
    let report: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    for (tick, parameter, value) in [(5, 1, 64), (23, 2, 64), (128, 0, 12)] {
        let entry = report["stated_controllers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|event| {
                event["track"] == 1
                    && event["channel"] == 5
                    && event["tick"] == tick
                    && event["controller"] == 6
            })
            .unwrap();
        assert_eq!(entry["value"], value);
        assert_eq!(
            entry["parameter_target"],
            json!({
                "kind": "selected",
                "parameter": {"kind": "rpn", "msb": 0, "lsb": parameter}
            }),
            "{entry}"
        );
    }
}

#[test]
fn welcome_native_range_data_can_reach_the_earlier_coarse_selection() {
    let dir = tempfile::tempdir().unwrap();
    let moved = dir.path().join("early-range.mid");
    let range = TrackEventKind::Midi {
        channel: u4::new(5),
        message: MidiMessage::Controller {
            controller: u7::new(6),
            value: u7::new(12),
        },
    };
    fixture_track(&moved, WELCOME, 1, |events| {
        let event = events
            .iter_mut()
            .find(|event| **event == (128, range))
            .unwrap();
        event.0 = 125;
    });
    let report = diff(Path::new(WELCOME), &moved);
    assert_eq!(
        report["parameters"],
        json!([
            {
                "channel": 5, "parameter": {"kind": "rpn", "msb": 0, "lsb": 0},
                "from": 128, "until": 129,
                "before": {"msb": 12, "lsb": null}, "after": null
            },
            {
                "channel": 5, "parameter": {"kind": "rpn", "msb": 0, "lsb": 0},
                "from": 129, "until": null,
                "before": {"msb": 12, "lsb": 0}, "after": {"msb": null, "lsb": 0}
            },
            {
                "channel": 5, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2},
                "from": 125, "until": null,
                "before": {"msb": 64, "lsb": null}, "after": {"msb": 12, "lsb": null}
            }
        ])
    );
    assert_eq!(report["controllers"], json!([]));
    assert_eq!(report["not_compared"], json!([]));
}

#[test]
fn beethoven_restatement_compares_the_parameter_that_receives_it() {
    let dir = tempfile::tempdir().unwrap();
    let take = |name: &str, restatement| {
        let path = dir.path().join(name);
        fixture_track(&path, BEETHOVEN, 1, |events| {
            events.extend(
                [
                    (41088, 101, 0),
                    (41112, 100, 2),
                    (41136, 6, 64),
                    (41160, 100, 1),
                    (41184, 6, 76),
                    (41196, 38, 0),
                    (41232, 100, 2),
                ]
                .into_iter()
                .chain(restatement)
                .map(|(tick, controller, value)| {
                    (
                        tick,
                        TrackEventKind::Midi {
                            channel: u4::new(1),
                            message: MidiMessage::Controller {
                                controller: u7::new(controller),
                                value: u7::new(value),
                            },
                        },
                    )
                }),
            );
        });
        path
    };
    let before = take("original.mid", None);
    let coarse = take("coarse.mid", Some((41256, 6, 76)));
    let fine = take("fine.mid", Some((41208, 6, 76)));
    let change = diff(&before, &coarse);
    assert_eq!(
        change["parameters"],
        json!([{
            "channel": 1, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2},
            "from": 41256, "until": null,
            "before": {"msb": 64, "lsb": null}, "after": {"msb": 76, "lsb": null}
        }])
    );
    assert_eq!(change["not_compared"], json!([]));
    let same = diff(&before, &fine);
    assert_eq!(same["parameters"], json!([]));
    assert_eq!(same["controllers"], json!([]));
    assert_eq!(same["not_compared"], json!([]));
    let human = common::human_output(&["diff", before.to_str().unwrap(), coarse.to_str().unwrap()]);
    assert!(human.contains("0 semitones -> +12 semitones"), "{human}");
}

#[test]
fn a_same_tick_selector_can_swap_with_data_that_writes_to_the_same_parameter() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, order| {
        let mut events = vec![
            control_change(0, 101, 0),
            control_change(0, 100, 2),
            control_change(0, 6, 64),
        ];
        events.extend(order);
        events.extend([strike(20, 60), release(500, 60)]);
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let select = control_change(10, 100, 2);
    for (controller, value) in [(6, 64), (6, 76), (96, 0)] {
        let data = control_change(10, controller, value);
        let before = take("before.mid", [select, data]);
        let after = take("after.mid", [data, select]);
        for (a, b) in [(&before, &after), (&after, &before)] {
            let comparison = diff(a, b);
            assert_eq!(comparison["parameters"], json!([]));
            assert_eq!(comparison["rank_disagreements"], json!([]));
            assert_eq!(
                common::human_output(&["diff", a.to_str().unwrap(), b.to_str().unwrap()]).trim(),
                "no differences"
            );
        }
    }
}

#[test]
fn a_reset_can_swap_with_data_that_has_no_selected_parameter_on_either_side() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, pair: [_; 2]| {
        let events = [control_change(0, 101, 127), control_change(0, 100, 127)]
            .into_iter()
            .chain(pair)
            .collect();
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let reset = control_change(40, 121, 0);
    let data = control_change(40, 6, 76);
    let before = take("reset-first.mid", [reset, data]);
    let after = take("data-first.mid", [data, reset]);
    for (a, b) in [(&before, &after), (&after, &before)] {
        assert_eq!(diff(a, b)["rank_disagreements"], json!([]));
        assert_eq!(
            common::human_output(&["diff", a.to_str().unwrap(), b.to_str().unwrap()]),
            "no differences\n"
        );
    }
}

#[test]
fn same_tick_reselection_to_a_different_recipient_keeps_the_order_comparison() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, order| {
        let mut events = vec![
            control_change(0, 101, 0),
            control_change(0, 100, 2),
            control_change(0, 6, 64),
            control_change(5, 100, 1),
            control_change(5, 6, 64),
        ];
        events.extend(order);
        events.extend([strike(20, 60), release(500, 60)]);
        build_state_tracks(&dir.path().join(name), &[events])
    };
    for value in [64, 65] {
        let select = control_change(10, 100, 2);
        let data = control_change(10, 6, value);
        let before = take("before.mid", [select, data]);
        let after = take("after.mid", [data, select]);
        let comparison = diff(&before, &after);
        let ranks = comparison["rank_disagreements"].as_array().unwrap();
        assert_eq!(ranks.len(), 1);
        assert_eq!(ranks[0]["pair"], "parameter_select_before_data");
        assert_eq!(ranks[0]["tick"], 10);
        let parameters = comparison["parameters"].as_array().unwrap();
        if value == 64 {
            assert!(parameters.is_empty(), "both recipients held MSB 64");
        } else {
            assert_eq!(parameters.len(), 2);
            assert_eq!(parameters[0]["parameter"]["lsb"], 1);
            assert_eq!(parameters[0]["after"], json!({"msb": 65, "lsb": null}));
            assert_eq!(parameters[1]["parameter"]["lsb"], 2);
            assert_eq!(parameters[1]["before"], json!({"msb": 65, "lsb": null}));
        }
    }
}

#[test]
fn repeat_increment_and_decrement_each_change_the_coarse_value() {
    use common::{build_state_tracks, control_change, release, strike};
    let dir = tempfile::tempdir().unwrap();
    for (controller, once, twice) in [(96, 65, 66), (97, 63, 62)] {
        let take = |name, repeated| {
            let mut events = vec![
                control_change(0, 101, 0),
                control_change(0, 100, 2),
                control_change(0, 6, 64),
                control_change(3, controller, 127),
            ];
            if repeated {
                events.push(control_change(5, controller, 127));
            }
            events.extend([strike(10, 60), release(20, 60)]);
            build_state_tracks(&dir.path().join(name), &[events])
        };
        let before = take("once.mid", false);
        let after = take("twice.mid", true);
        let comparison = diff(&before, &after);
        assert_eq!(
            comparison["parameters"],
            json!([{
                "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2},
                "from": 5, "until": null,
                "before": {"msb": once, "lsb": null}, "after": {"msb": twice, "lsb": null}
            }])
        );
        assert_eq!(comparison["not_compared"], json!([]));
    }
}

#[test]
fn registered_relative_steps_follow_the_parameters_own_units() {
    use common::{build_state_tracks, control_change};
    let dir = tempfile::tempdir().unwrap();
    for (parameter, controller, msb, lsb, next_msb, next_lsb) in [
        (0, 96, 2, 99, 3, 0),
        (0, 97, 2, 0, 1, 99),
        (1, 96, 64, 127, 65, 0),
        (1, 97, 64, 0, 63, 127),
    ] {
        let mut events = vec![
            control_change(0, 101, 0),
            control_change(0, 100, parameter),
            control_change(0, 6, msb),
            control_change(0, 38, lsb),
        ];
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            std::slice::from_ref(&events),
        );
        events.push(control_change(10, controller, 42));
        let after = build_state_tracks(&dir.path().join("after.mid"), &[events]);
        let comparison = diff(&before, &after);
        assert_eq!(
            comparison["parameters"],
            json!([{
                "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": parameter},
                "from": 10, "until": null,
                "before": {"msb": msb, "lsb": lsb}, "after": {"msb": next_msb, "lsb": next_lsb}
            }])
        );
    }
}

#[test]
fn passage_opens_with_repeated_steps_and_keeps_values_after_reset() {
    use common::{build_take_setting, control_change};
    let dir = tempfile::tempdir().unwrap();
    let path = build_take_setting(
        &dir.path().join("opening.mid"),
        480,
        &[(0, 4, 4)],
        &[
            control_change(0, 101, 0),
            control_change(0, 100, 2),
            control_change(0, 6, 64),
            control_change(1920, 96, 0),
            control_change(1920, 96, 0),
            control_change(1920, 121, 0),
            control_change(1920, 6, 76),
            control_change(1930, 101, 0),
            control_change(1930, 100, 2),
            control_change(1930, 97, 0),
        ],
        &[(2040, 840, 60)],
    );
    let args = ["inspect", path.to_str().unwrap(), "--bars", "2:2"];
    let report: Value =
        serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat())).unwrap();
    let rpn = json!({"kind": "selected", "parameter": {"kind": "rpn", "msb": 0, "lsb": 2}});
    assert_eq!(
        report["parameters"],
        json!([{
            "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2}, "tick": 1920,
            "kind": "determinate", "value": {"msb": 66, "lsb": null},
        }])
    );
    let first = report["first_tick_events"][0]["events"].as_array().unwrap();
    assert_eq!(first[0]["parameter_target"], rpn);
    assert_eq!(first[1]["parameter_target"], rpn);
    assert_eq!(first[3]["parameter_target"], json!({"kind": "disabled"}));
    let human = common::human_output(&args);
    assert_eq!(human.matches("CC96=0 to RPN (0,2)").count(), 2, "{human}");
    assert!(
        human.contains("CC6=76, parameter selection disabled"),
        "{human}"
    );
}

#[test]
fn parallel_data_keeps_a_shared_selection_and_compares_independent_value_bytes() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, value| {
        build_state_tracks(
            &dir.path().join(name),
            &[
                vec![
                    control_change(0, 101, 0),
                    control_change(0, 100, 1),
                    control_change(1, 6, 64),
                    control_change(1, 38, 0),
                    control_change(10, 6, 65),
                ],
                vec![control_change(10, 38, value)],
            ],
        )
    };
    let before = take("before.mid", 8);
    let after = take("after.mid", 9);
    let comparison = diff(&before, &after);
    assert_eq!(
        comparison["parameters"],
        json!([{
            "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 1},
            "from": 10, "until": null,
            "before": {"msb": 65, "lsb": 8}, "after": {"msb": 65, "lsb": 9}
        }])
    );
    assert_eq!(comparison["not_compared"], json!([]));
}

#[test]
fn many_tracks_can_write_the_same_data_byte_alongside_its_other_byte() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, semitones| {
        let mut tracks = vec![vec![
            control_change(0, 101, 0),
            control_change(0, 100, 0),
            control_change(0, 6, 1),
            control_change(0, 38, 0),
        ]];
        tracks.extend(vec![vec![control_change(10, 6, semitones)]; 6]);
        tracks.push(vec![control_change(10, 38, 30)]);
        build_state_tracks(&dir.path().join(name), &tracks)
    };
    let before = take("two-semitones.mid", 2);
    let after = take("twelve-semitones.mid", 12);

    let comparison = diff(&before, &after);
    assert_eq!(
        comparison["parameters"],
        json!([{
            "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 0},
            "from": 10, "until": null,
            "before": {"msb": 2, "lsb": 30}, "after": {"msb": 12, "lsb": 30},
        }])
    );
    assert_eq!(comparison["not_compared"], json!([]));
}

#[test]
fn parallel_conflicting_writes_keep_the_target_and_disclose_the_unranked_value() {
    use common::{build_state_tracks, control_change};
    let dir = tempfile::tempdir().unwrap();
    let path = build_state_tracks(
        &dir.path().join("unranked.mid"),
        &[
            vec![
                control_change(0, 101, 0),
                control_change(0, 100, 2),
                control_change(10, 6, 65),
            ],
            vec![control_change(10, 6, 66)],
        ],
    );
    let report: Value = serde_json::from_str(&common::json_output(&[
        "inspect",
        path.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    let targets: Vec<_> = report["stated_controllers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|statement| statement["controller"] == 6)
        .map(|statement| &statement["parameter_target"])
        .collect();
    let coarse = json!({"kind": "selected", "parameter": {"kind": "rpn", "msb": 0, "lsb": 2}});
    assert_eq!(targets, vec![&coarse; 2]);

    let comparison = diff(&path, &path);
    assert_eq!(comparison["parameters"], json!([]));
    assert_eq!(
        comparison["not_compared"],
        json!([{
            "kind": "message_context", "before": 2, "after": 2, "locations": [
                {"track": 0, "tick": 10, "before_track_names": [], "after_track_names": [], "unranked_parameter_data": true},
                {"track": 1, "tick": 10, "before_track_names": [], "after_track_names": [], "unranked_parameter_data": true}
            ]
        }])
    );
}

#[test]
fn a_known_parameter_byte_can_differ_while_the_other_is_unranked() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, semitones| {
        build_state_tracks(
            &dir.path().join(name),
            &[
                vec![
                    control_change(0, 101, 0),
                    control_change(0, 100, 0),
                    control_change(10, 6, semitones),
                ],
                vec![control_change(10, 38, 20)],
                vec![control_change(10, 38, 30)],
            ],
        )
    };
    let before = take("two-semitones.mid", 2);
    let after = take("twelve-semitones.mid", 12);
    let report = diff(&before, &after);
    assert_eq!(
        report["parameters"],
        json!([{
            "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 0},
            "from": 10, "until": null,
            "before": {"kind": "undeterminable", "known": {"msb": 2, "lsb": null}},
            "after": {"kind": "undeterminable", "known": {"msb": 12, "lsb": null}},
        }])
    );
    assert_eq!(
        report["not_compared"][0]["locations"][0]["unranked_parameter_data"],
        true
    );
    assert_eq!(diff(&after, &after)["parameters"], json!([]));

    let human = common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]);
    assert!(
        human.contains("undeterminable (known MSB 2) -> undeterminable (known MSB 12)"),
        "{human}"
    );
    assert!(!human.contains("cents unstated"), "{human}");
}

#[test]
fn data_after_conflicting_selectors_is_unranked_until_the_selection_recovers() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = build_state_tracks(
        &dir.path().join("selection-conflict.mid"),
        &[
            vec![
                control_change(1, 6, 64),
                control_change(3, 101, 0),
                control_change(3, 100, 2),
                control_change(3, 6, 64),
                control_change(9, 100, 1),
                control_change(16, 6, 76),
                control_change(19, 100, 2),
                control_change(20, 6, 77),
            ],
            vec![control_change(9, 100, 2)],
        ],
    );

    let comparison = diff(&take, &take);
    assert_eq!(comparison["not_compared"][0]["kind"], "message_context");
    assert_eq!(
        comparison["not_compared"][0]["locations"],
        json!([{
            "track": 0, "tick": 16, "before_track_names": [], "after_track_names": [],
            "unranked_parameter_data": true,
        }])
    );
}

#[test]
fn an_unresolved_entry_can_reach_an_address_first_observed_in_a_comparison() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let reset = (80, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x01, 0xf7]));
    let before = build_state_tracks(
        &dir.path().join("ambiguous.mid"),
        &[
            vec![
                control_change(0, 101, 0),
                control_change(0, 100, 1),
                control_change(30, 6, 76),
                control_change(50, 121, 0),
                control_change(60, 101, 0),
                control_change(60, 100, 1),
                control_change(60, 6, 64),
                reset,
            ],
            vec![control_change(0, 100, 2)],
        ],
    );
    let after = build_state_tracks(
        &dir.path().join("determinate.mid"),
        &[vec![
            control_change(0, 101, 0),
            control_change(0, 100, 1),
            control_change(30, 6, 76),
            control_change(35, 101, 1),
            control_change(35, 6, 80),
            control_change(50, 121, 0),
            reset,
            control_change(100, 101, 0),
            control_change(100, 100, 2),
            control_change(100, 6, 77),
        ]],
    );

    let report = diff(&before, &after);
    assert_eq!(
        report["parameters"],
        json!([
            {
                "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 1},
                "from": 60, "until": 80,
                "before": {"msb": 64, "lsb": null}, "after": {"msb": 76, "lsb": null},
            },
            {
                "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2},
                "from": 100, "until": null,
                "before": null, "after": {"msb": 77, "lsb": null},
            },
            {
                "channel": 0, "parameter": {"kind": "rpn", "msb": 1, "lsb": 1},
                "from": 35, "until": 80,
                "before": null, "after": {"msb": 80, "lsb": null},
            },
        ])
    );
    assert!(report["not_compared"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| {
            entry["locations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|site| site["tick"] == 30 && site["unranked_parameter_data"] == true)
        }));
}

#[test]
fn inspection_carries_earlier_ambiguity_into_an_address_observed_later() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = build_state_tracks(
        &dir.path().join("partial-selection.mid"),
        &[vec![
            control_change(0, 101, 0),
            control_change(0, 6, 76),
            control_change(10, 100, 2),
            control_change(10, 6, 64),
        ]],
    );
    let report: Value = serde_json::from_str(&common::json_output(&[
        "inspect",
        take.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    assert_eq!(
        report["parameters"],
        json!([{
            "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2},
            "tick": 0, "kind": "undeterminable", "known": {"msb": null, "lsb": null},
        }])
    );
}

#[test]
fn restated_parameter_data_does_not_move_other_context_messages() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for controller in [84, 88, 123] {
        let take = |name, restate, reverse| {
            let mut events = vec![
                control_change(0, 101, 0),
                control_change(0, 100, 2),
                control_change(0, 6, 64),
            ];
            if restate {
                events.push(control_change(10, 6, 64));
            }
            let mut at_tick = [control_change(10, controller, 0), strike(10, 60)];
            if reverse {
                at_tick.reverse();
            }
            events.extend(at_tick);
            events.push(release(20, 60));
            build_state_tracks(&dir.path().join(name), &[events])
        };
        let before = take("before.mid", false, false);
        let restated = take("restated.mid", true, false);
        let reversed = take("reversed.mid", true, true);

        assert_eq!(diff(&before, &restated)["not_compared"], json!([]));
        assert_eq!(
            diff(&before, &reversed)["not_compared"],
            json!([{
                "kind": "message_context", "before": 1, "after": 1, "locations": [{
                    "track": 0, "tick": 10, "before_track_names": [], "after_track_names": [],
                }]
            }])
        );
    }
}

#[test]
fn nrpn_relative_messages_keep_the_target_when_the_amount_is_undeterminable() {
    use common::{build_take_setting, control_change};
    let dir = tempfile::tempdir().unwrap();
    let take = |name, increment| {
        let mut events = vec![
            control_change(0, 6, 76),
            control_change(10, 99, 1),
            control_change(10, 98, 2),
            control_change(10, 6, 16),
            control_change(10, 38, 27),
        ];
        if increment {
            events.push(control_change(15, 96, 17));
        }
        build_take_setting(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &events,
            &[(1940, 500, 60)],
        )
    };
    let before = take("absolute.mid", false);
    let after = take("relative.mid", true);
    let report: Value = serde_json::from_str(&common::json_output(&[
        "inspect",
        after.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    let events = report["stated_controllers"].as_array().unwrap();
    assert_eq!(
        events[0]["parameter_target"],
        json!({"kind": "undeterminable"})
    );
    let nrpn = json!({"kind": "nrpn", "msb": 1, "lsb": 2});
    let step = events.last().unwrap();
    assert_eq!(step["controller"], 96);
    assert_eq!(
        step["parameter_target"],
        json!({"kind": "selected", "parameter": nrpn})
    );

    let report: Value = serde_json::from_str(&common::json_output(&[
        "inspect",
        after.to_str().unwrap(),
        "--bars",
        "2:2",
        "--json",
    ]))
    .unwrap();
    assert_eq!(
        report["parameters"],
        json!([{
            "channel": 0, "parameter": nrpn, "tick": 1920, "kind": "undeterminable",
            "known": {"msb": null, "lsb": null}
        }])
    );
    let comparison = diff(&before, &after);
    assert_eq!(comparison["parameters"], json!([]));
    assert_eq!(comparison["not_compared"][0]["kind"], "message_context");
    assert_eq!(comparison["not_compared"][0]["locations"][0]["tick"], 15);
}

#[test]
fn an_opaque_relative_step_that_changes_recipient_still_discloses_that_context() {
    use common::{build_state_tracks, control_change};
    let dir = tempfile::tempdir().unwrap();
    let take = |name, number| {
        build_state_tracks(
            &dir.path().join(name),
            &[vec![
                control_change(0, 99, 1),
                control_change(0, 98, number),
                control_change(10, 96, 0),
            ]],
        )
    };
    let before = take("before.mid", 2);
    let after = take("after.mid", 3);
    let comparison = diff(&before, &after);
    assert_eq!(comparison["parameters"], json!([]));
    assert_eq!(
        comparison["not_compared"],
        json!([{
            "kind": "message_context", "before": 1, "after": 1, "locations": [{
                "track": 0, "tick": 10, "before_track_names": [], "after_track_names": [],
                "unranked_parameter_data": false,
            }]
        }])
    );
}

#[test]
fn reversing_an_opaque_relative_step_against_an_absolute_entry_is_disclosed() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let take = |name, at_tick: [_; 2]| {
        let mut events = vec![control_change(0, 99, 1), control_change(0, 98, 2)];
        events.extend(at_tick);
        build_state_tracks(&dir.path().join(name), &[events])
    };
    let entry = control_change(10, 6, 16);
    let step = control_change(10, 96, 0);
    let before = take("entry-first.mid", [entry, step]);
    let after = take("step-first.mid", [step, entry]);

    assert_eq!(
        diff(&before, &after)["not_compared"],
        json!([{
            "kind": "message_context", "before": 1, "after": 1, "locations": [{
                "track": 0, "tick": 10, "before_track_names": [], "after_track_names": [],
            }]
        }])
    );
}

#[test]
fn format_two_uses_no_shared_selection() {
    use common::{build_state_tracks, control_change};
    let dir = tempfile::tempdir().unwrap();
    let shared = build_state_tracks(
        &dir.path().join("shared.mid"),
        &[
            vec![control_change(0, 101, 0), control_change(0, 100, 2)],
            vec![control_change(10, 6, 65)],
        ],
    );
    let bytes = std::fs::read(shared).unwrap();
    let mut smf = Smf::parse(&bytes).unwrap();
    smf.header.format = midly::Format::Sequential;
    let sequential = dir.path().join("sequential.mid");
    smf.save(&sequential).unwrap();
    let report: Value = serde_json::from_str(&common::json_output(&[
        "inspect",
        sequential.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    assert_eq!(report["state_readings_omitted"], true);
    assert_eq!(report["parameters"], json!([]));
    assert_eq!(
        report["stated_controllers"][2]["parameter_target"],
        json!({"kind": "undeterminable"})
    );
    let comparison = diff(&sequential, &sequential);
    assert_eq!(comparison["parameters"], json!([]));
    assert_eq!(
        comparison["not_compared"][0]["kind"],
        "independent_sequences"
    );
}

#[test]
fn broadcast_system_on_ends_the_previous_selection_and_parameter_value() {
    use common::{build_state_tracks, control_change, release, strike};
    let dir = tempfile::tempdir().unwrap();
    let complete = [(240, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x01, 0xf7]))];
    let split = [
        (120, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09])),
        (240, TrackEventKind::Escape(&[0x01, 0xf7])),
    ];
    for packets in [&complete[..], &split] {
        let take = |name, reselect| {
            let mut events = vec![
                control_change(0, 101, 0),
                control_change(0, 100, 2),
                control_change(0, 6, 64),
            ];
            events.extend_from_slice(packets);
            if reselect {
                events.extend([control_change(480, 101, 0), control_change(480, 100, 2)]);
            }
            events.extend([
                control_change(480, 6, 76),
                strike(600, 60),
                release(1080, 60),
            ]);
            build_state_tracks(&dir.path().join(name), &[events])
        };
        let before = take("without-selection.mid", false);
        let after = take("with-selection.mid", true);
        let comparison = diff(&before, &after);
        assert_eq!(
            comparison["parameters"],
            json!([{
                "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 2},
                "from": 480, "until": null,
                "before": null, "after": {"msb": 76, "lsb": null}
            }])
        );
        assert_eq!(comparison["not_compared"], json!([]));

        let report: Value = serde_json::from_str(&common::json_output(&[
            "inspect",
            before.to_str().unwrap(),
            "--json",
        ]))
        .unwrap();
        let write = report["stated_controllers"]
            .as_array()
            .unwrap()
            .last()
            .unwrap();
        assert_eq!(write["parameter_target"], json!({"kind": "disabled"}));
    }
}

#[test]
fn many_tracks_can_agree_on_one_selection_before_the_data_arrives() {
    use common::{build_state_tracks, control_change};
    let dir = tempfile::tempdir().unwrap();
    let mut tracks = vec![vec![control_change(0, 101, 0), control_change(0, 100, 2)]; 5];
    tracks[2].push(control_change(480, 6, 76));
    let path = build_state_tracks(&dir.path().join("agreed.mid"), &tracks);
    let report: Value = serde_json::from_str(&common::json_output(&[
        "inspect",
        path.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    let write = report["stated_controllers"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(
        write["parameter_target"],
        json!({
            "kind": "selected", "parameter": {"kind": "rpn", "msb": 0, "lsb": 2}
        })
    );
}

/// Pitch-bend range as 12 semitones and 99 cents, selected again at Tick 400,
/// with `after` written to the Take (#161).
fn reselected_range(
    dir: &Path,
    name: &str,
    before_reselect: &[(u8, u8)],
    after_reselect: &[(u8, u8)],
) -> std::path::PathBuf {
    use common::{build_state_tracks, control_change, release, strike};
    let mut events = vec![control_change(0, 101, 0), control_change(0, 100, 0)];
    events.extend([control_change(10, 6, 12), control_change(11, 38, 99)]);
    events.extend(
        before_reselect
            .iter()
            .map(|&(controller, value)| control_change(300, controller, value)),
    );
    events.extend([control_change(400, 101, 0), control_change(400, 100, 0)]);
    events.extend(
        after_reselect
            .iter()
            .map(|&(controller, value)| control_change(401, controller, value)),
    );
    events.extend([strike(600, 60), release(1080, 60)]);
    build_state_tracks(&dir.join(name), &[events])
}

#[test]
fn a_half_restated_after_reselection_leaves_the_other_half_not_determined() {
    let dir = tempfile::tempdir().unwrap();
    let common = reselected_range(dir.path(), "common.mid", &[], &[]);
    for (name, write, known) in [
        ("msb.mid", (6, 12), json!({"msb": 12, "lsb": null})),
        ("lsb.mid", (38, 99), json!({"msb": null, "lsb": 99})),
    ] {
        let take = reselected_range(dir.path(), name, &[], &[write]);
        let comparison = diff(&common, &take);
        assert_eq!(
            comparison["parameters"],
            json!([{
                "channel": 0, "parameter": {"kind": "rpn", "msb": 0, "lsb": 0},
                "from": 401, "until": null,
                "before": {"msb": 12, "lsb": 99},
                "after": {"kind": "undeterminable", "known": known}
            }]),
            "{name}"
        );
        assert_eq!(comparison["controllers"], json!([]));
        // The half the file wrote is not counted as covered.
        assert_eq!(
            comparison["not_compared"][0]["locations"][0]["tick"], 401,
            "{name}"
        );
    }
}

#[test]
fn a_parameter_stated_whole_keeps_its_result_after_reselection() {
    let dir = tempfile::tempdir().unwrap();
    let common = reselected_range(dir.path(), "common.mid", &[], &[]);
    for (name, before, after) in [
        // both halves after the reselection, restating the same values
        ("both.mid", &[][..], &[(6, 12), (38, 99)][..]),
        // the MSB written before the reselection, nothing after
        ("early.mid", &[(6, 12)][..], &[][..]),
    ] {
        let take = reselected_range(dir.path(), name, before, after);
        let comparison = diff(&common, &take);
        assert_eq!(comparison["parameters"], json!([]), "{name}");
        assert_eq!(comparison["not_compared"], json!([]), "{name}");
    }
}

/// Tuning Program 0 under tuning bank 0, then bank 1 selected at Tick 300 and
/// the program selector returned to at Tick 310, with `extra` written (#161).
fn tuning_banks(dir: &Path, name: &str, extra: Option<u32>) -> std::path::PathBuf {
    use common::{build_state_tracks, control_change, release, strike};
    let mut events = vec![
        control_change(100, 101, 0),
        control_change(100, 100, 4),
        control_change(101, 6, 0),
        control_change(110, 100, 3),
        control_change(111, 6, 0),
        control_change(300, 100, 4),
        control_change(301, 6, 1),
        control_change(310, 100, 3),
        strike(600, 60),
        release(1080, 60),
    ];
    if let Some(tick) = extra {
        events.push(control_change(tick, 6, 0));
    }
    events.sort_by_key(|(tick, _)| *tick);
    build_state_tracks(&dir.join(name), &[events])
}

#[test]
fn a_tuning_program_restated_after_a_bank_selection_is_disclosed_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let common = tuning_banks(dir.path(), "common.mid", None);

    let after_bank = tuning_banks(dir.path(), "after-bank.mid", Some(500));
    let comparison = diff(&common, &after_bank);
    assert_eq!(comparison["parameters"], json!([]));
    let not_compared = comparison["not_compared"].as_array().unwrap();
    assert_eq!(not_compared.len(), 1, "{comparison}");
    assert_eq!(not_compared[0]["kind"], "message_context");
    assert_eq!(not_compared[0]["locations"][0]["tick"], 500);

    let before_bank = tuning_banks(dir.path(), "before-bank.mid", Some(200));
    let comparison = diff(&common, &before_bank);
    assert_eq!(comparison["parameters"], json!([]));
    assert_eq!(comparison["not_compared"], json!([]));
}

/// The fixture's channel 2 range, then 99 cents at Tick 69 and the range
/// selected again at Tick 400, with `extra` (controller, Tick, value) added (#161).
fn welcome_range(path: &Path, extra: &[(u8, u32, u8)]) {
    fixture_track(path, WELCOME, 1, |events| {
        let write = |controller: u8, value: u8| TrackEventKind::Midi {
            channel: u4::new(2),
            message: MidiMessage::Controller {
                controller: u7::new(controller),
                value: u7::new(value),
            },
        };
        events.push((69, write(38, 99)));
        events.push((400, write(101, 0)));
        events.push((400, write(100, 0)));
        for &(controller, tick, value) in extra {
            events.push((tick, write(controller, value)));
        }
    });
}

#[test]
fn welcome_range_restated_by_one_half_after_reselection_is_not_determined() {
    let dir = tempfile::tempdir().unwrap();
    let common = dir.path().join("common.mid");
    welcome_range(&common, &[]);
    let range = json!({"kind": "rpn", "msb": 0, "lsb": 0});
    for (name, write, known) in [
        ("msb.mid", (6, 401, 12), json!({"msb": 12, "lsb": null})),
        ("lsb.mid", (38, 401, 99), json!({"msb": null, "lsb": 99})),
    ] {
        let take = dir.path().join(name);
        welcome_range(&take, &[write]);
        let comparison = diff(&common, &take);
        assert_eq!(
            comparison["parameters"],
            json!([{
                "channel": 2, "parameter": range,
                "from": 401, "until": null,
                "before": {"msb": 12, "lsb": 99},
                "after": {"kind": "undeterminable", "known": known}
            }]),
            "{name}"
        );
    }
}

#[test]
fn welcome_range_stated_whole_after_reselection_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let common = dir.path().join("common.mid");
    welcome_range(&common, &[]);
    for (name, extra) in [
        ("both.mid", vec![(6, 401, 12), (38, 401, 99)]),
        ("early.mid", vec![(6, 399, 12)]),
    ] {
        let take = dir.path().join(name);
        welcome_range(&take, &extra);
        let comparison = diff(&common, &take);
        assert_eq!(comparison["parameters"], json!([]), "{name}");
        assert_eq!(comparison["not_compared"], json!([]), "{name}");
    }
}

#[test]
fn welcome_range_halves_split_across_ticks_are_not_determined_until_both_are_stated() {
    let dir = tempfile::tempdir().unwrap();
    let common = dir.path().join("common.mid");
    welcome_range(&common, &[]);
    let split = dir.path().join("split.mid");
    welcome_range(&split, &[(6, 401, 12), (38, 402, 99)]);
    let comparison = diff(&common, &split);
    assert_eq!(
        comparison["parameters"],
        json!([{
            "channel": 2, "parameter": {"kind": "rpn", "msb": 0, "lsb": 0},
            "from": 401, "until": 402,
            "before": {"msb": 12, "lsb": 99},
            "after": {"kind": "undeterminable", "known": {"msb": 12, "lsb": null}}
        }])
    );
    assert_eq!(comparison["not_compared"], json!([]));
}
