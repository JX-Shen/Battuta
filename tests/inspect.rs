mod common;

use common::{mid, FIXTURE};
use std::collections::HashSet;

#[test]
fn the_first_tick_lists_a_program_in_written_order_with_the_chord() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let tick = 1920;
    let program = common::program_change(tick, 40);
    let c = common::strike(tick, 60);
    let e = common::strike(tick, 64);
    let program_json = json!({"kind":"program","channel":0,"program":40});
    let c_json = json!({"kind":"strike","channel":0,"pitch":60});
    let e_json = json!({"kind":"strike","channel":0,"pitch":64});
    for (events, expected, human_order) in [
        (
            [program, c, e],
            [&program_json, &c_json, &e_json],
            "program 40 (GM violin) → C4 strike → E4 strike",
        ),
        (
            [c, program, e],
            [&c_json, &program_json, &e_json],
            "C4 strike → program 40 (GM violin) → E4 strike",
        ),
        (
            [c, e, program],
            [&c_json, &e_json, &program_json],
            "C4 strike → E4 strike → program 40 (GM violin)",
        ),
    ] {
        let events: Vec<_> = [common::program_change(0, 0)]
            .into_iter()
            .chain(events)
            .chain([common::release(2160, 60), common::release(2160, 64)])
            .collect();
        let take = common::build_take_setting(
            &dir.path().join("program.mid"),
            480,
            &[(0, 4, 4)],
            &events,
            &[],
        );
        let path = take.to_str().unwrap();
        let listing: serde_json::Value = serde_json::from_str(&common::json_output(&[
            "inspect", path, "--bars", "2:2", "--json",
        ]))
        .unwrap();
        assert_eq!(
            listing["programs"][0]["program"],
            json!({"kind":"determinate","value":40})
        );
        assert_eq!(
            listing["first_tick_events"],
            json!([{"track":1,"track_names":[],"tick":1920,"events":expected,"orders_with_note":true}]),
        );
        assert_eq!(
            listing["stated_programs"],
            json!([{"track":1,"track_names":[],"channel":0,"tick":1920,"program":40}]),
        );
        let human = common::human_output(&["inspect", path, "--bars", "2:2"]);
        assert!(human.contains(human_order), "{human}");
    }
}

#[test]
fn the_first_tick_counts_a_damper_excursion_and_collapses_restated_values_for_readers() {
    use midly::{Smf, TrackEvent};
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let source = "fixtures/external/cc0-midis-overture.mid";
    let bytes = std::fs::read(source).unwrap();
    let mut sustained = None;
    for (name, opening_values) in [
        ("sustained", vec![]),
        ("restated", vec![119, 119]),
        ("dip", vec![0, 119]),
    ] {
        let mut take = Smf::parse(&bytes).unwrap();
        let track = &mut take.tracks[8];
        let index = track
            .iter()
            .scan(0, |tick, event| {
                *tick += event.delta.as_int();
                Some(*tick)
            })
            .position(|tick| tick == 99840)
            .unwrap();
        let mut delta = track[index].delta;
        for (offset, &value) in opening_values.iter().enumerate() {
            track.insert(
                index + offset,
                TrackEvent {
                    delta,
                    kind: midly::TrackEventKind::Midi {
                        channel: 7.into(),
                        message: midly::MidiMessage::Controller {
                            controller: 64.into(),
                            value: u8::try_from(value).unwrap().into(),
                        },
                    },
                },
            );
            delta = 0.into();
        }
        track[index + opening_values.len()].delta = delta;
        let path = dir.path().join(format!("{name}.mid"));
        take.save(&path).unwrap();
        let path = path.to_str().unwrap();

        let windows = if name == "dip" {
            &["26:27", "27:27"][..]
        } else {
            &["27:27"][..]
        };
        for &window in windows {
            let listing: Value = serde_json::from_str(&common::json_output(&[
                "inspect", path, "--bars", window, "--json",
            ]))
            .unwrap();
            let damper = listing["controllers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|state| state["channel"] == 7 && state["controller"] == 64)
                .unwrap();
            // The 0 is overwritten at its own Tick, so it holds for no time
            // and is no extreme (#166).
            let expected_at = if window == "26:27" { 96000 } else { 99840 };
            assert_eq!(
                damper["lowest"],
                json!({"kind":"complete","value":119,"at":expected_at}),
                "{name}, Bars {window}"
            );
            let human = common::human_output(&["inspect", path, "--bars", window]);
            assert!(!human.contains("lowest 0 at"), "{human}");
            if window == "27:27" {
                assert_eq!(damper["value"], json!({"kind":"determinate","value":119}));
                let opening: Vec<_> = listing["stated_controllers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|event| {
                        event["track"] == 8
                            && event["channel"] == 7
                            && event["controller"] == 64
                            && event["tick"] == 99840
                    })
                    .map(|event| event["value"].as_u64().unwrap())
                    .collect();
                assert_eq!(opening, opening_values, "{name}");
                match name {
                    "sustained" => sustained = Some(human),
                    "restated" => assert_eq!(Some(human), sustained),
                    _ => assert!(human.contains("CC64=0 → CC64=119 → C7 strike"), "{human}"),
                }
            }
        }
    }
}

#[test]
fn the_first_tick_counts_a_bend_before_the_continuing_reading() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let take = common::build_take_setting(
        &dir.path().join("bend.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::pitch_bend(1920, -4000),
            common::pitch_bend(1920, 1000),
        ],
        &[(1920, 240, 60)],
    );
    let path = take.to_str().unwrap();
    let listing: serde_json::Value = serde_json::from_str(&common::json_output(&[
        "inspect", path, "--bars", "2:2", "--json",
    ]))
    .unwrap();
    assert_eq!(
        listing["bends"][0]["value"],
        json!({"kind":"determinate","value":1000})
    );
    // The -4000 is overwritten at its own Tick and holds for no time (#166).
    assert_eq!(
        listing["bends"][0]["extremes"],
        json!({"kind":"complete","furthest_down":1000,"furthest_down_at":1920,"furthest_up":1000,"furthest_up_at":1920}),
    );
    assert_eq!(listing["stated_bends"].as_array().unwrap().len(), 2);
    assert!(common::human_output(&["inspect", path, "--bars", "2:2"])
        .contains("bend -4000 → bend 1000 → C4 strike"));
}

#[test]
fn a_reset_inside_the_passage_counts_as_a_bend_extreme() {
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    for reset in [false, true] {
        let mut events = vec![common::pitch_bend(480, -4096)];
        if reset {
            events.push(common::control_change(2400, 121, 0));
        }
        let path = common::build_take_setting(
            &dir.path().join("recentre.mid"),
            480,
            &[(0, 4, 4)],
            &events,
            &[(2016, 1104, 60)],
        );
        let args = ["inspect", path.to_str().unwrap(), "--bars", "2:2"];
        let report: Value =
            serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat())).unwrap();
        assert_eq!(report["stated_bends"], json!([]));
        assert_eq!(
            report["bends"][0]["extremes"]["furthest_up"],
            if reset { 0 } else { -4096 }
        );
        let text = common::human_output(&args);
        assert_eq!(text.contains("0 at bar 2 beat 2"), reset, "{text}");
        assert!(!text.contains("-4096 at bar"), "{text}");
    }
}

#[test]
fn the_first_tick_distinguishes_a_lone_reset_from_a_bend() {
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    for (opening, kind, is_reset) in [
        (
            common::control_change(1920, 121, 0),
            "reset_all_controllers",
            true,
        ),
        (common::pitch_bend(1920, 0), "bend", false),
    ] {
        let pressure = (
            480,
            midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::ChannelAftertouch { vel: 100.into() },
            },
        );
        let path = common::build_take_setting(
            &dir.path().join("opening.mid"),
            480,
            &[(0, 4, 4)],
            &[pressure, opening],
            &[(2040, 840, 60)],
        );
        let args = ["inspect", path.to_str().unwrap(), "--bars", "2:2"];
        let report: Value =
            serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat())).unwrap();
        assert_eq!(
            report["bends"][0]["value"],
            json!({"kind": "determinate", "value": 0})
        );
        assert_eq!(report["first_tick_events"][0]["events"][0]["kind"], kind);
        let text = common::human_output(&args);
        assert_eq!(text.contains("Reset All Controllers"), is_reset, "{text}");
    }
}

#[test]
fn the_first_tick_keeps_relative_steps_and_collapses_controller_restatements() {
    use common::control_change;
    use serde_json::Value;

    let dir = tempfile::tempdir().unwrap();
    for number in [96, 97] {
        for count in [1, 2] {
            let mut events = vec![
                control_change(0, 101, 0),
                control_change(0, 100, 2),
                control_change(0, 6, 64),
            ];
            events.extend(std::iter::repeat_n(control_change(1920, number, 0), count));
            events.extend([control_change(1920, 11, 80), control_change(1920, 11, 80)]);
            let path = common::build_take_setting(
                &dir.path().join("steps.mid"),
                480,
                &[(0, 4, 4)],
                &events,
                &[(2040, 840, 60)],
            );
            let args = ["inspect", path.to_str().unwrap(), "--bars", "2:2"];
            let report: Value =
                serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat()))
                    .unwrap();
            assert_eq!(
                report["first_tick_events"][0]["events"]
                    .as_array()
                    .unwrap()
                    .len(),
                count + 2
            );
            let text = common::human_output(&args);
            assert_eq!(
                text.matches(&format!("CC{number}=0")).count(),
                count,
                "{text}"
            );
            assert_eq!(text.matches("CC11=80").count(), 1, "{text}");
        }
    }
}

#[test]
fn the_first_tick_preserves_written_release_for_paired_and_unpaired_notes() {
    use midly::{MidiMessage, TrackEventKind};
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    for (release, expected, wording) in [
        (
            MidiMessage::NoteOff {
                key: 60.into(),
                vel: 0.into(),
            },
            json!({"kind": "note_off", "velocity": 0}),
            "C4 release velocity 0",
        ),
        (
            MidiMessage::NoteOff {
                key: 60.into(),
                vel: 73.into(),
            },
            json!({"kind": "note_off", "velocity": 73}),
            "C4 release velocity 73",
        ),
        (
            MidiMessage::NoteOn {
                key: 60.into(),
                vel: 0.into(),
            },
            json!({"kind": "velocity_zero_note_on"}),
            "C4 release velocity-0 NoteOn",
        ),
    ] {
        for paired in [false, true] {
            let mut events = Vec::new();
            if paired {
                events.push(common::strike(1440, 60));
            }
            events.push((
                1920,
                TrackEventKind::Midi {
                    channel: 0.into(),
                    message: release,
                },
            ));
            let path = common::build_take_setting(
                &dir.path().join("release.mid"),
                480,
                &[(0, 4, 4)],
                &events,
                &[(2040, 840, 62)],
            );
            let args = ["inspect", path.to_str().unwrap(), "--bars", "2:2"];
            let report: Value =
                serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat()))
                    .unwrap();
            assert_eq!(
                report["first_tick_events"][0]["events"][0],
                json!({
                    "channel": 0, "kind": "release", "pitch": 60, "release": expected,
                })
            );
            let text = common::human_output(&args);
            assert!(text.contains(wording), "{text}");
        }
    }
}

#[test]
fn lists_every_note_with_an_identity() {
    let json = common::inspect_json(std::path::Path::new(FIXTURE));
    let notes = common::notes(&json);
    assert_eq!(notes.len(), 36);

    let ids: HashSet<String> = common::note_ids(&json).into_iter().collect();
    assert_eq!(ids.len(), 36, "every identity is distinct");

    for note in &notes {
        for field in [
            "id", "track", "channel", "pitch", "start", "duration", "velocity",
        ] {
            assert!(note.get(field).is_some(), "note is missing {field}: {note}");
        }
    }
}

/// The fixture's durations are one tick short of a beat, two beats and a bar.
/// A model that tidied them up to 480 / 960 / 1440 would still sound plausible,
/// which is why this is asserted rather than eyeballed.
#[test]
fn reports_durations_as_they_are_written() {
    let json = common::inspect_json(std::path::Path::new(FIXTURE));
    let durations: HashSet<u64> = common::notes(&json)
        .iter()
        .map(|note| note["duration"].as_u64().expect("duration is a number"))
        .collect();
    assert_eq!(durations, HashSet::from([475, 955, 1435]));
}

#[test]
fn identities_are_stable_across_repeated_reads() {
    let first = common::note_ids(&common::inspect_json(std::path::Path::new(FIXTURE)));
    let second = common::note_ids(&common::inspect_json(std::path::Path::new(FIXTURE)));
    assert_eq!(first, second);
}

#[test]
fn fails_on_a_take_that_is_not_there() {
    mid()
        .args(["inspect", "fixtures/no-such-take.mid", "--json"])
        .assert()
        .failure();
}

/// `mid inspect --bars <range> --json`, as an Output so a test can assert on
/// either the notes it lists or the refusal it prints.
fn inspect_bars(path: &std::path::Path, range: &str) -> std::process::Output {
    mid()
        .args(["inspect", "--bars", range, "--json"])
        .arg(path)
        .output()
        .expect("mid runs")
}

/// The Ticks the notes of a Bar range start on, which is the whole of what
/// `--bars` has to get right.
fn starts_in_bars(path: &std::path::Path, range: &str) -> Vec<u64> {
    let output = inspect_bars(path, range);
    assert!(
        output.status.success(),
        "inspect --bars {range} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    common::notes(&json)
        .iter()
        .map(|note| note["start"].as_u64().expect("start is a number"))
        .collect()
}

/// The passage a musician would point at. 18 of the fixture's 36 notes start in
/// Bars 5–8, which in 3/4 at 480 PPQ is Ticks 5760–11519. A 4/4 assumption
/// anywhere in the boundary arithmetic gives a different span and fails here.
#[test]
fn a_bar_range_returns_the_notes_starting_in_it() {
    let starts = starts_in_bars(std::path::Path::new(FIXTURE), "5:8");
    assert_eq!(starts.len(), 18);
    for start in starts {
        assert!(
            (5760..=11519).contains(&start),
            "note starting at {start} is not in Bars 5-8"
        );
    }
}

/// A single Bar is a range whose ends are equal, and Bar 1 begins at Tick 0 —
/// the two places an off-by-one hides.
#[test]
fn a_single_bar_range_returns_that_bar_alone() {
    let fixture = std::path::Path::new(FIXTURE);

    let fifth = starts_in_bars(fixture, "5:5");
    assert_eq!(fifth.len(), 5);
    assert!(fifth.iter().all(|start| (5760..=7199).contains(start)));

    let first = starts_in_bars(fixture, "1:1");
    assert_eq!(first.len(), 4);
    assert!(first.iter().all(|start| *start < 1440));
    assert!(first.contains(&0), "Bar 1 starts at Tick 0");
}

/// The fixture stops four Ticks inside Bar 8: `length_ticks` is 11516 where
/// eight Bars of 1440 would end at 11520. A partial final Bar is still a Bar, so
/// Bar 8 is selectable and Bar 9 does not exist.
#[test]
fn the_final_bar_counts_even_when_the_take_stops_inside_it() {
    let fixture = std::path::Path::new(FIXTURE);

    let eighth = starts_in_bars(fixture, "8:8");
    assert_eq!(eighth.len(), 4);
    assert!(eighth.iter().all(|start| (10080..=11519).contains(start)));

    let past_the_end = inspect_bars(fixture, "9:9");
    assert!(!past_the_end.status.success());
    let complaint = String::from_utf8_lossy(&past_the_end.stderr).to_string();
    assert!(
        complaint.contains("8 Bars") && complaint.contains("Bar 9"),
        "the refusal says neither how long the Take is nor which Bar was asked for: {complaint}"
    );
}

/// A Take whose last event lands exactly on a Bar line fills whole Bars and
/// gains no empty one after them. This is the ordinary case for a Take a DAW
/// wrote, and it is where counting "the Bar containing the last Tick" goes
/// wrong: it would report three Bars here and let `--bars 3:3` succeed.
#[test]
fn a_take_that_ends_on_a_bar_line_gains_no_empty_bar() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("two-whole-bars.mid"),
        480,
        &[(0, 3, 4)],
        // Two Bars of 3/4, the second note running right up to the Bar line.
        &[(0, 1440, 60), (1440, 1440, 62)],
    );

    assert_eq!(starts_in_bars(&take, "2:2"), vec![1440]);
    assert!(!inspect_bars(&take, "3:3").status.success());
}

/// Bar lines follow the time signature the Take states. 6/8 is what makes this
/// bite: a
/// Bar length computed as numerator × PPQ, ignoring the denominator, is right
/// for both 3/4 and 4/4 and wrong here.
#[test]
fn bar_lines_follow_the_stated_time_signature() {
    let dir = tempfile::tempdir().expect("temp dir");

    // 4/4 at 480 PPQ: a Bar is 1920 Ticks, so Bar 2 is 1920–3839.
    let four_four = common::build_take(
        &dir.path().join("four-four.mid"),
        480,
        &[(0, 4, 4)],
        &[
            (0, 240, 60),
            (1440, 240, 62),
            (1920, 240, 64),
            (3360, 240, 65),
        ],
    );
    assert_eq!(starts_in_bars(&four_four, "2:2"), vec![1920, 3360]);

    // 6/8 at 480 PPQ: six eighths is 1440 Ticks, the same Bar length as 3/4.
    let six_eight = common::build_take(
        &dir.path().join("six-eight.mid"),
        480,
        &[(0, 6, 8)],
        &[(0, 240, 60), (1440, 240, 62)],
    );
    assert_eq!(starts_in_bars(&six_eight, "2:2"), vec![1440]);
}

/// A note belongs to the Bar it *starts* in, even when it sustains past the Bar
/// line. Not one of the fixture's 36 notes crosses a Bar line, so this rule is
/// unexercised by it and needs a Take built to state it.
#[test]
fn a_note_belongs_to_the_bar_it_starts_in() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("across-the-bar-line.mid"),
        480,
        &[(0, 3, 4)],
        // The first note starts in Bar 1 and is still sounding in Bar 2.
        &[(1200, 600, 60), (1440, 240, 62)],
    );

    assert_eq!(starts_in_bars(&take, "1:1"), vec![1200]);
    assert_eq!(starts_in_bars(&take, "2:2"), vec![1440]);
}

/// Every way of asking for Bars that do not exist, each with its own remedy and
/// each a non-zero exit code.
#[test]
fn a_bar_range_that_cannot_be_honoured_is_refused() {
    let fixture = std::path::Path::new(FIXTURE);
    for (range, expected) in [
        ("9:9", "8 Bars long"),
        ("1:1000", "8 Bars long"),
        ("0:4", "1-indexed"),
        ("8:5", "runs backwards"),
        ("5", "FIRST:LAST"),
        ("nonsense", "FIRST:LAST"),
    ] {
        let output = inspect_bars(fixture, range);
        assert!(!output.status.success(), "--bars {range} was accepted");
        let complaint = String::from_utf8_lossy(&output.stderr).to_string();
        assert!(
            complaint.contains(expected),
            "--bars {range} was refused without saying {expected:?}: {complaint}"
        );
    }
}

/// A Take that states no time signature has no Bars. The MIDI spec says to
/// assume 4/4; battuta refuses instead, because a Bar number derived from a
/// time signature the Take never stated is a wrong answer with nothing to
/// reveal it.
/// See #3.
#[test]
fn a_take_that_states_no_time_signature_refuses_to_talk_about_bars() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("no-time-signature.mid"),
        480,
        &[],
        &[(0, 240, 60), (1440, 240, 62)],
    );

    // Everything that does not need Bar lines still works on it.
    assert_eq!(common::notes(&common::inspect_json(&take)).len(), 2);

    let output = inspect_bars(&take, "1:1");
    assert!(!output.status.success());
    let complaint = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        complaint.contains("no time signature") && complaint.contains("4/4"),
        "the refusal does not say what is missing or that 4/4 is not assumed: {complaint}"
    );
}

/// A Take that changes time signature part way through is refused too, and the
/// refusal names the Tick where it changes so the human can go and look at it.
#[test]
fn a_take_that_changes_time_signature_refuses_to_talk_about_bars() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("changes-time-signature.mid"),
        480,
        &[(0, 3, 4), (2880, 4, 4)],
        &[(0, 240, 60), (2880, 240, 62)],
    );

    let output = inspect_bars(&take, "1:1");
    assert!(!output.status.success());
    let complaint = String::from_utf8_lossy(&output.stderr).to_string();
    for expected in ["3/4", "4/4", "2880"] {
        assert!(
            complaint.contains(expected),
            "the refusal never mentions {expected}: {complaint}"
        );
    }
}

#[test]
fn bars_can_be_selected_before_a_terminal_unreadable_time_signature() {
    use midly::{MetaMessage, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let signature = |tick, power| (tick, Meta(MetaMessage::TimeSignature(4, power, 24, 8)));
    let take = |name, signatures| {
        common::build_state_tracks(
            &dir.path().join(name),
            &[
                signatures,
                vec![common::strike(120, 60), common::release(480, 60)],
            ],
        )
    };

    let terminal = take("terminal.mid", vec![signature(0, 2), signature(1920, 16)]);
    assert_eq!(starts_in_bars(&terminal, "1:1"), vec![120]);

    for at in [0, 1919] {
        let governing = take("governing.mid", vec![signature(0, 2), signature(at, 16)]);
        let output = inspect_bars(&governing, "1:1");
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("the file declares 65536"), "{stderr}");
    }

    let late = take("late.mid", vec![signature(1920, 2)]);
    let output = inspect_bars(&late, "1:1");
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("until tick 1920"), "{stderr}");
}

/// Some exports restate the same time signature at every Bar. The grid stays the same.
#[test]
fn a_restated_time_signature_is_not_a_change() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("restated-time-signature.mid"),
        480,
        &[(0, 3, 4), (1440, 3, 4), (2880, 3, 4)],
        &[(0, 240, 60), (1440, 240, 62), (2880, 240, 64)],
    );

    assert_eq!(starts_in_bars(&take, "2:2"), vec![1440]);
}

/// A time signature stated at Tick 5000 says nothing about Ticks 0–4999. Using
/// it for those Bars would apply a time signature backwards to before the Take
/// stated it
/// — the same wrong answer as assuming 4/4, one step over — so it is refused.
#[test]
fn a_time_signature_that_starts_late_governs_nothing_before_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("late-time-signature.mid"),
        480,
        &[(5000, 3, 4)],
        &[(0, 240, 60), (5000, 240, 62)],
    );

    let output = inspect_bars(&take, "1:1");
    assert!(!output.status.success(), "Bar 1 was gridded from nothing");
    let complaint = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        complaint.contains("5000"),
        "the refusal does not say where the time signature starts: {complaint}"
    );
}

/// Time signatures whose Bar length cannot be worked out at all. Neither is a
/// Bar this tool will round or guess at, and each says so in its own terms.
#[test]
fn a_time_signature_that_yields_no_bar_length_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");

    // 0/4 counts no beats, so it describes no Bar.
    let no_beats = common::build_take(
        &dir.path().join("no-beats.mid"),
        480,
        &[(0, 0, 4)],
        &[(0, 240, 60)],
    );
    let output = inspect_bars(&no_beats, "1:1");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("0/4"));

    // 1/32 at 1 Tick per quarter is an eighth of a Tick: not a Bar length.
    let fractional = common::build_take(
        &dir.path().join("fractional-bar.mid"),
        1,
        &[(0, 1, 32)],
        &[(0, 1, 60)],
    );
    let output = inspect_bars(&fractional, "1:1");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("whole number of ticks"),
        "a fractional Bar was not refused as one"
    );
}

/// The passage as a musician would point at it: Bar and Beat first, then the
/// note by name, and the identity last because that is what an Edit Set copies.
/// In the order the music happens rather than track by track, so the Bar numbers
/// only go forwards and the two notes of a chord sit next to each other.
///
/// Asserted whole. The columns and the order are the point — a `contains` on one
/// line could tell neither whether the lines line up nor which line came first.
#[test]
fn lists_a_passage_by_bar_beat_and_note_name() {
    assert_eq!(
        common::human_output(&["inspect", FIXTURE, "--bars", "5:6"]),
        "\
tempo at tick 5760: 60 bpm (1000000 us per quarter), stated at tick 0

no programs stated

no controllers stated

bar 5 beat 1  track 1  F#4  velocity 50  duration 955   t1:c0:p66:s5760:n0
bar 5 beat 1  track 2  A2   velocity 45  duration 475   t2:c1:p45:s5760:n0
bar 5 beat 2  track 2  A3   velocity 38  duration 955   t2:c1:p57:s6240:n0
bar 5 beat 2  track 2  C#4  velocity 38  duration 955   t2:c1:p61:s6240:n0
bar 5 beat 3  track 1  E4   velocity 50  duration 475   t1:c0:p64:s6720:n0
bar 6 beat 1  track 1  D4   velocity 50  duration 1435  t1:c0:p62:s7200:n0
bar 6 beat 1  track 2  A2   velocity 45  duration 475   t2:c1:p45:s7200:n0
bar 6 beat 2  track 2  A3   velocity 38  duration 955   t2:c1:p57:s7680:n0
bar 6 beat 2  track 2  C#4  velocity 38  duration 955   t2:c1:p61:s7680:n0
"
    );
}

/// A Take with no Bars to be positioned in is still listed, in the Ticks that
/// are the truth underneath them. `info` reports the missing Bar count and
/// `inspect --bars` refuses the range; listing every note refuses nothing,
/// because the Take is exactly the one you most need to look at. Each Tick
/// carries the Elapsed time the Take's 120 bpm gives it — #73.
#[test]
fn falls_back_to_ticks_when_the_bars_cannot_be_derived() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("no-time-signature.mid"),
        480,
        &[],
        &[(0, 240, 60), (960, 240, 62)],
    );
    let listing = common::human_output(&["inspect", take.to_str().expect("a path")]);
    assert!(
        listing.starts_with(
            "\
no programs stated

no controllers stated

tick 0 (0:00.00)    track 1  C4  velocity 64  duration 240  t1:c0:p60:s0:n0
tick 960 (0:01.00)  track 1  D4  velocity 64  duration 240  t1:c0:p62:s960:n0
"
        ),
        "{listing}"
    );
}

/// A note that does not land on a Beat is placed by the Beat it follows and the
/// Ticks it is past it — never rounded to the nearest one, which would put two
/// different notes in the same place and say the Take had said so.
#[test]
fn places_a_note_that_does_not_land_on_a_beat() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("upbeat.mid"),
        480,
        &[(0, 3, 4)],
        &[(240, 240, 66)],
    );
    let listing = common::human_output(&["inspect", take.to_str().expect("a path")]);
    assert!(listing.starts_with(
        "no programs stated\n\nno controllers stated\n\nbar 1 beat 1+240  track 1  F#4  velocity 64  duration 240  t1:c0:p66:s240:n0\n"
    ), "{listing}");
}

/// The two conventions a MIDI file does not state, at the ends where they show:
/// pitch 60 is middle C and middle C is called C4, so pitch 0 is C-1 and pitch
/// 127 is G9. See #7.
#[test]
fn names_middle_c_and_both_ends_of_the_pitch_range() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("range.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 240, 0), (480, 240, 60), (960, 240, 127)],
    );
    let listing = common::human_output(&["inspect", take.to_str().expect("a path")]);
    assert!(
        listing.starts_with(
            "\
no programs stated

no controllers stated

bar 1 beat 1  track 1  C-1  velocity 64  duration 240  t1:c0:p0:s0:n0
bar 1 beat 2  track 1  C4   velocity 64  duration 240  t1:c0:p60:s480:n0
bar 1 beat 3  track 1  G9   velocity 64  duration 240  t1:c0:p127:s960:n0
"
        ),
        "{listing}"
    );
}

/// A Take bigger than the fixture keeps its columns: every column is as wide as
/// its widest value, so a Bar in three figures or a duration in four does not
/// shunt the rest of its line out of line with the others.
#[test]
fn widens_a_column_to_its_widest_value() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("wide.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 240, 60), (1920, 1920, 61), (46080, 96, 127)],
    );
    let listing = common::human_output(&["inspect", take.to_str().expect("a path")]);
    assert!(
        listing.starts_with(
            "\
no programs stated

no controllers stated

bar 1 beat 1   track 1  C4   velocity 64  duration 240   t1:c0:p60:s0:n0
bar 2 beat 1   track 1  C#4  velocity 64  duration 1920  t1:c0:p61:s1920:n0
bar 25 beat 1  track 1  G9   velocity 64  duration 96    t1:c0:p127:s46080:n0
"
        ),
        "{listing}"
    );
}

/// A passage with nothing in it says so. Silence would read as a command that
/// had not run. What it says is that no note *starts* there, which is all #4's
/// membership rule establishes — #67.
#[test]
fn says_when_a_passage_holds_no_notes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("gap.mid"),
        480,
        &[(0, 4, 4)],
        &[(0, 240, 60), (3840, 240, 62)],
    );
    assert_eq!(
        common::human_output(&["inspect", take.to_str().expect("a path"), "--bars", "2:2"]),
        "tempo at tick 1920: 120 bpm (500000 us per quarter), stated at tick 0\n\nno notes start in this passage\n"
    );
}

/// #67's reproduction: an A4 struck on Bar 1 Beat 1 of a 3/4 Take lasts 2880
/// Ticks, through the whole of Bar 2, and nothing is struck in Bar 2. The
/// passage is not silent, so it does not read as silent: no note starts in it,
/// and one sounds into it.
#[test]
fn counts_a_note_sounding_through_a_passage_no_note_starts_in() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("held.mid"),
        480,
        &[(0, 3, 4)],
        &[(0, 2880, 69)],
    );
    assert_eq!(
        common::human_output(&["inspect", take.to_str().expect("a path"), "--bars", "2:2"]),
        "\
tempo at tick 1440: 120 bpm (500000 us per quarter), stated at tick 0

1 note started earlier sounds into this passage, not listed
no notes start in this passage
"
    );
}

/// A passage that does list notes is not thereby the whole of what sounds in
/// it. Bar 2 of this 4/4 Take starts at Tick 1920; the C4 and the G4 were
/// struck in Bar 1 and are still sounding there, and the E4 is released at
/// Tick 1920 exactly, so it is not.
#[test]
fn counts_the_notes_sounding_into_a_passage_beside_the_ones_listed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("held.mid"),
        480,
        &[(0, 4, 4)],
        &[
            (0, 2400, 60),
            (480, 1440, 64),
            (960, 1200, 67),
            (2400, 240, 62),
        ],
    );
    assert_eq!(
        common::human_output(&["inspect", take.to_str().expect("a path"), "--bars", "2:2"]),
        "\
tempo at tick 1920: 120 bpm (500000 us per quarter), stated at tick 0

no programs stated

no controllers stated

bar 2 beat 1  track 1  channel 0  E4 release velocity 0

2 notes started earlier sound into this passage, not listed
bar 2 beat 2  track 1  D4  velocity 64  duration 240  t1:c0:p62:s2400:n0
"
    );
}

/// Where nothing sounds into the passage, there is no held-in count. The E4 released at
/// Bar 2's first Tick is the edge: it has stopped sounding as the passage
/// begins.
#[test]
fn says_nothing_more_when_no_note_sounds_into_a_passage() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("released.mid"),
        480,
        &[(0, 4, 4)],
        &[(480, 1440, 64), (2400, 240, 62)],
    );
    assert_eq!(
        common::human_output(&["inspect", take.to_str().expect("a path"), "--bars", "2:2"]),
        "\
tempo at tick 1920: 120 bpm (500000 us per quarter), stated at tick 0

no programs stated

no controllers stated

bar 2 beat 1  track 1  channel 0  E4 release velocity 0

bar 2 beat 2  track 1  D4  velocity 64  duration 240  t1:c0:p62:s2400:n0
"
    );
}

/// The count is in the payload too, on every passage — nought where nothing
/// sounds in — and beside the keys that were already there.
#[test]
fn carries_the_count_of_notes_sounding_into_a_passage_in_json() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take(
        &dir.path().join("held.mid"),
        480,
        &[(0, 4, 4)],
        &[
            (0, 2400, 60),
            (480, 1440, 64),
            (960, 1200, 67),
            (2400, 240, 62),
        ],
    );
    let path = take.to_str().expect("a path");

    let passage: serde_json::Value = serde_json::from_str(&common::json_output(&[
        "inspect", path, "--bars", "2:2", "--json",
    ]))
    .expect("inspect --json is JSON");
    assert_eq!(passage["held_in"], 2);
    let ids: Vec<&str> = passage["notes"]
        .as_array()
        .expect("notes is an array")
        .iter()
        .map(|note| note["id"].as_str().expect("id is a string"))
        .collect();
    assert_eq!(ids, ["t1:c0:p62:s2400:n0"]);

    let opening: serde_json::Value = serde_json::from_str(&common::json_output(&[
        "inspect", path, "--bars", "1:1", "--json",
    ]))
    .expect("inspect --json is JSON");
    assert_eq!(opening["held_in"], 0);
}

#[test]
fn held_in_reads_the_voice_at_the_opening_instead_of_the_written_duration() {
    use common::control_change;
    use serde_json::Value;

    let dir = tempfile::tempdir().unwrap();
    for (settings, duration, held) in [
        (
            vec![control_change(1200, 64, 127), control_change(2200, 64, 0)],
            480,
            1,
        ),
        (vec![control_change(1200, 64, 0)], 480, 0),
        (vec![control_change(1680, 120, 0)], 1200, 0),
        (vec![], 1200, 1),
    ] {
        let take = common::build_take_setting(
            &dir.path().join("voice.mid"),
            480,
            &[(0, 4, 4)],
            &settings,
            &[(960, duration, 60), (2400, 240, 62)],
        );
        let args = ["inspect", take.to_str().unwrap(), "--bars", "2:2"];
        let json: Value =
            serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat())).unwrap();
        assert_eq!(json["held_in"], held);
        assert_eq!(json["notes"].as_array().unwrap().len(), 1);
        assert_eq!(json["notes"][0]["pitch"], 62);
        let text = common::human_output(&args);
        assert_eq!(
            text.contains("1 note started earlier sounds into this passage"),
            held == 1,
            "{text}"
        );
    }
}

#[test]
fn held_in_preserves_an_unordered_damper_and_release() {
    use common::control_change;
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let take = common::build_take_stating_apart(
        &dir.path().join("unranked.mid"),
        480,
        &[(0, 4, 4)],
        &[control_change(1440, 64, 127)],
        &[(960, 480, 60), (2400, 240, 62)],
    );
    let args = ["inspect", take.to_str().unwrap(), "--bars", "2:2"];
    let report: Value =
        serde_json::from_str(&common::json_output(&[&args[..], &["--json"]].concat())).unwrap();
    assert_eq!(report["held_in"], 0);
    assert_eq!(
        report["held_in_indeterminate"],
        json!(["t1:c0:p60:s960:n0"])
    );
    let text = common::human_output(&args);
    assert!(
        text.contains("may still be sounding: t1:c0:p60:s960:n0"),
        "{text}"
    );
}

/// A 4/4 Take at 480 PPQ, so that Bar 2 opens at Tick 1920: a conductor track,
/// then each given track as written.
fn held_take(path: &std::path::Path, tracks: &[Vec<(u32, midly::TrackEventKind<'static>)>]) {
    let end = 3840;
    let timed = |mut events: Vec<(u32, midly::TrackEventKind<'static>)>| {
        events.sort_by_key(|(tick, _)| *tick);
        events.push((
            end,
            midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
        ));
        let mut previous = 0;
        events
            .into_iter()
            .map(|(tick, kind)| {
                let delta = (tick - previous).into();
                previous = tick;
                midly::TrackEvent { delta, kind }
            })
            .collect::<Vec<_>>()
    };
    let conductor = vec![(
        0,
        midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(4, 2, 24, 8)),
    )];
    midly::Smf {
        header: midly::Header::new(midly::Format::Parallel, midly::Timing::Metrical(480.into())),
        tracks: std::iter::once(conductor)
            .chain(tracks.iter().cloned())
            .map(timed)
            .collect(),
    }
    .save(path)
    .unwrap();
}

/// #162: a receiver reads the channel's key, so a strike on a key another voice
/// holds leaves it to the receiver which voice goes on sounding.
#[test]
fn held_in_leaves_a_restruck_key_to_the_receiver() {
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("key.mid");
    let held = |tracks: &[Vec<_>]| -> Value {
        held_take(&path, tracks);
        serde_json::from_str(&common::json_output(&[
            "inspect",
            path.to_str().unwrap(),
            "--bars",
            "2:2",
            "--json",
        ]))
        .unwrap()
    };
    let note = |channel, start, end| {
        vec![
            common::strike_on(channel, start, 60),
            common::release_on(channel, end, 60),
        ]
    };

    // A release on another track can end the voice that was struck on a held key.
    let flute = held(&[note(0, 1000, 2800), note(0, 500, 1500)]);
    assert_eq!(flute["held_in"], 0);
    assert_eq!(
        flute["held_in_indeterminate"],
        json!(["t1:c0:p60:s1000:n0"])
    );
    let said = common::human_output(&["inspect", path.to_str().unwrap(), "--bars", "2:2"]);
    assert!(
        said.contains("may still be sounding: t1:c0:p60:s1000:n0"),
        "{said}"
    );

    // A restrike on a held key, on one track: both voices are the receiver's.
    let one_track = held(&[[note(0, 500, 2800), note(0, 1000, 3000)].concat()]);
    assert_eq!(one_track["held_in"], 0);
    assert_eq!(
        one_track["held_in_indeterminate"],
        json!(["t1:c0:p60:s500:n0", "t1:c0:p60:s1000:n0"])
    );

    // A release on another track at the Tick of the strike is unranked, so the
    // surviving voice is the receiver's, and so is a strike at the opening Tick.
    for (tracks, voice) in [
        (vec![note(0, 1000, 2800), note(0, 500, 1000)], "s1000"),
        (vec![note(0, 500, 2800), note(0, 1920, 2400)], "s500"),
    ] {
        let report = held(&tracks);
        assert_eq!(report["held_in"], 0, "{tracks:?}");
        assert_eq!(
            report["held_in_indeterminate"],
            json!([format!("t1:c0:p60:{voice}:n0")]),
            "{tracks:?}"
        );
    }

    // Controls: another channel, the earlier note deleted, a key that was up, a
    // strike one Tick after the other track's release or after the opening, and
    // a release at the Tick of the next strike on one track.
    for (tracks, count) in [
        (vec![note(0, 1000, 2800), note(1, 500, 1500)], 1),
        (vec![note(0, 1000, 2800)], 1),
        (vec![note(0, 1001, 2800), note(0, 500, 1000)], 1),
        (vec![note(0, 500, 2800), note(0, 1921, 2400)], 1),
        (vec![note(0, 1000, 2800), note(0, 100, 800)], 1),
        (vec![[note(0, 500, 1000), note(0, 1000, 2800)].concat()], 1),
        (vec![[note(0, 500, 2800), note(1, 1000, 3000)].concat()], 2),
    ] {
        let report = held(&tracks);
        assert_eq!(report["held_in"], count, "{tracks:?}");
        assert!(report["held_in_indeterminate"].is_null(), "{tracks:?}");
    }
}

// #80: the large absolute Tick is reached with legal 28-bit MIDI deltas.
fn state_at_tick(
    dir: &std::path::Path,
    tick: u32,
    event: midly::TrackEventKind<'static>,
) -> std::path::PathBuf {
    let mut events = Vec::new();
    for gap in 1..=16u32 {
        let at = gap * 0x0fff_ffff;
        if at < tick {
            events.push((
                at,
                midly::TrackEventKind::Meta(midly::MetaMessage::Text(b"")),
            ));
        }
    }
    events.push((tick, event));
    common::build_take_setting(&dir.join("state.mid"), 480, &[(0, 4, 4)], &events, &[])
}

#[test]
fn whole_take_includes_controller_at_maximum_tick() {
    let dir = tempfile::tempdir().unwrap();
    for tick in [u32::MAX - 1, u32::MAX] {
        let path = state_at_tick(dir.path(), tick, common::control_change(0, 11, 80).1);
        let before = std::fs::read(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
        assert_eq!(
            json["stated_controllers"],
            serde_json::json!([
                {"track":1,"track_names":[],"channel":0,"controller":11,"tick":tick,"value":80}
            ])
        );
        assert_eq!(
            json["controllers"][0]["peak"],
            serde_json::json!({"kind":"complete","value":80,"at":tick})
        );
        assert_eq!(
            json["controllers"][0]["lowest"],
            json["controllers"][0]["peak"]
        );
        let human = mid().arg("inspect").arg(&path).output().unwrap();
        assert!(human.status.success());
        let human = String::from_utf8(human.stdout).unwrap();
        assert!(
            human.contains("CC11") && human.contains("peak 80"),
            "{human}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn whole_take_includes_program_at_maximum_tick() {
    let dir = tempfile::tempdir().unwrap();
    for tick in [u32::MAX - 1, u32::MAX] {
        let path = state_at_tick(dir.path(), tick, common::program_change(0, 40).1);
        let json: serde_json::Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
        assert_eq!(
            json["stated_programs"],
            serde_json::json!([
                {"track":1,"track_names":[],"channel":0,"tick":tick,"program":40}
            ])
        );
        assert_eq!(json["programs"].as_array().unwrap().len(), 1);
        assert_eq!(json["programs"][0]["channel"], 0);
    }
}

#[test]
fn whole_take_includes_bend_at_maximum_tick() {
    let dir = tempfile::tempdir().unwrap();
    for tick in [u32::MAX - 1, u32::MAX] {
        let path = state_at_tick(dir.path(), tick, common::pitch_bend(0, -4000).1);
        let json: serde_json::Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
        assert_eq!(
            json["stated_bends"],
            serde_json::json!([
                {"track":1,"track_names":[],"channel":0,"tick":tick,"value":-4000}
            ])
        );
        assert_eq!(
            json["bends"][0]["extremes"],
            serde_json::json!({
                "kind":"complete","furthest_down":-4000,"furthest_down_at":tick,
                "furthest_up":-4000,"furthest_up_at":tick
            })
        );
    }
}

#[test]
fn bounded_inspection_keeps_its_exclusive_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    for tick in [1919, 1920] {
        for (kind, key, stated) in [
            (
                common::control_change(0, 11, 80).1,
                "controllers",
                "stated_controllers",
            ),
            (
                common::program_change(0, 40).1,
                "programs",
                "stated_programs",
            ),
            (common::pitch_bend(0, -4000).1, "bends", "stated_bends"),
        ] {
            let path = state_at_tick(dir.path(), tick, kind);
            let output = inspect_bars(&path, "1:1");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let count = usize::from(tick == 1919);
            assert_eq!(
                json[key].as_array().unwrap().len(),
                count,
                "{key} at {tick}"
            );
            assert_eq!(
                json[stated].as_array().unwrap().len(),
                count,
                "{stated} at {tick}"
            );
            if count == 1 {
                assert_eq!(json[stated][0]["tick"], 1919);
            }
        }
    }
}

#[test]
fn whole_take_discloses_a_reset_at_maximum_tick() {
    let dir = tempfile::tempdir().unwrap();
    let path = state_at_tick(dir.path(), u32::MAX, common::control_change(0, 121, 0).1);
    let bytes = std::fs::read(&path).unwrap();
    let mut smf = midly::Smf::parse(&bytes).unwrap();
    smf.tracks[1].insert(
        0,
        midly::TrackEvent {
            delta: 0.into(),
            kind: common::control_change(0, 11, 80).1,
        },
    );
    smf.save(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
    assert_eq!(
        json["controllers"][0]["resets"],
        serde_json::json!([4294967295u32])
    );
    assert_eq!(
        json["controllers"][0]["value"],
        serde_json::json!({"kind":"determinate","value":80})
    );
}

#[test]
fn the_last_tick_has_its_own_bar() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("last-bar.mid");
    let mut events = vec![midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(1, 2, 24, 8)),
    }];
    events.extend(last_tick_track(
        u32::MAX,
        &[
            midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOn {
                    key: 60.into(),
                    vel: 64.into(),
                },
            },
            midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOff {
                    key: 60.into(),
                    vel: 0.into(),
                },
            },
        ],
    ));
    midly::Smf {
        header: midly::Header::new(
            midly::Format::SingleTrack,
            midly::Timing::Metrical(1.into()),
        ),
        tracks: vec![events],
    }
    .save(&path)
    .unwrap();

    let json: serde_json::Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
    assert_eq!(json["notes"][0]["start"], 4294967295u32);
    let human = common::human_output(&["inspect", path.to_str().unwrap()]);
    assert!(human.contains("bar 4294967296 beat 1"), "{human}");
}

fn last_tick_track(
    tick: u32,
    kinds: &[midly::TrackEventKind<'static>],
) -> Vec<midly::TrackEvent<'static>> {
    // Absolute Ticks this large need several legal SMF deltas.
    let max_delta = 0x0fff_ffff;
    let mut events = vec![
        midly::TrackEvent {
            delta: max_delta.into(),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::Text(b"")),
        };
        (tick / max_delta) as usize
    ];
    let mut delta = tick % max_delta;
    for &kind in kinds
        .iter()
        .chain(&[midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack)])
    {
        events.push(midly::TrackEvent {
            delta: delta.into(),
            kind,
        });
        delta = 0;
    }
    events
}

#[test]
fn the_order_scan_reaches_the_last_tick() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("last-order.mid");
    for tick in [4294967294u32, 4294967295] {
        midly::Smf {
            header: midly::Header::new(
                midly::Format::Parallel,
                midly::Timing::Metrical(480.into()),
            ),
            tracks: [60, 80]
                .map(|value| last_tick_track(tick, &[common::control_change(0, 11, value).1]))
                .to_vec(),
        }
        .save(&path)
        .unwrap();

        let json: serde_json::Value = serde_json::from_str(&common::inspect_json(&path)).unwrap();
        let sites = json["unranked"].as_array().unwrap();
        assert_eq!(sites.len(), 2, "order sites at {tick}: {sites:?}");
        assert!(sites
            .iter()
            .all(|site| site["tick"] == tick && site["controller"] == 11));
        let human = common::human_output(&["inspect", path.to_str().unwrap()]);
        assert!(
            human.contains(&format!("tick {tick}")) && human.contains("CC11"),
            "{human}"
        );
    }
}

#[test]
fn fractional_beats_still_place_onsets_that_land_exactly_on_a_beat() {
    let dir = tempfile::tempdir().unwrap();
    let take = common::build_take(
        &dir.path().join("six-eight.mid"),
        95,
        &[(0, 6, 8)],
        &[(285, 10, 60), (333, 10, 61), (380, 10, 62), (475, 10, 64)],
    );
    let output = mid()
        .arg("inspect")
        .arg(&take)
        .args(["--bars", "2:2"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let human = String::from_utf8(output.stdout).unwrap();
    for (note, position) in [
        ("C4", "bar 2 beat 1"),
        ("C#4", "tick 333"),
        ("D4", "bar 2 beat 3"),
        ("E4", "bar 2 beat 5"),
    ] {
        assert!(
            human
                .lines()
                .any(|line| line.contains(note) && line.contains(position)),
            "{note} at {position}\n{human}"
        );
    }
}

#[test]
fn the_first_tick_lists_channel_mode_and_note_only_sequences() {
    let dir = tempfile::tempdir().unwrap();
    for (in_order, expected, human_order) in [
        (
            vec![
                common::control_change(1920, 120, 0),
                common::strike(1920, 60),
            ],
            vec!["channel_mode", "strike"],
            "CC120=0 → C4 strike",
        ),
        (
            vec![
                common::strike(1920, 60),
                common::control_change(1920, 120, 0),
            ],
            vec!["strike", "channel_mode"],
            "C4 strike → CC120=0",
        ),
        (vec![common::strike(1920, 60)], vec!["strike"], ""),
    ] {
        let mut events = in_order;
        events.push(common::release(2020, 60));
        let take = common::build_take_setting(
            &dir.path().join("opening.mid"),
            480,
            &[(0, 4, 4)],
            &events,
            &[],
        );
        let output = inspect_bars(&take, "2:2");
        assert!(output.status.success());
        let payload: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let observed: Vec<_> = payload["first_tick_events"][0]["events"]
            .as_array()
            .expect("first Tick has a written sequence")
            .iter()
            .map(|event| event["kind"].as_str().unwrap())
            .collect();
        assert_eq!(observed, expected);
        if !human_order.is_empty() {
            let human = common::human_output(&["inspect", take.to_str().unwrap(), "--bars", "2:2"]);
            assert!(human.contains(human_order), "{human}");
        }
    }
}

#[test]
fn the_opening_marks_the_rank_of_an_unheld_keys_release_and_strike() {
    let dir = tempfile::tempdir().unwrap();
    for (pitch, swapped) in [(60, false), (60, true), (61, false)] {
        let mut meeting = [common::release(1920, pitch), common::strike(1920, 60)];
        if swapped {
            meeting.reverse();
        }
        let events: Vec<_> = [
            common::strike(1800, 60),
            common::control_change(1860, 123, 0),
        ]
        .into_iter()
        .chain(meeting)
        .chain([common::release(2120, 60), common::release(2220, 60)])
        .collect();
        let take = common::build_take_setting(
            &dir.path().join("opening.mid"),
            480,
            &[(0, 4, 4)],
            &events,
            &[],
        );
        let output = inspect_bars(&take, "2:2");
        assert!(output.status.success(), "{:?}", output.stderr);
        let listing: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let first = &listing["first_tick_events"][0];
        assert_eq!(first["tick"], 1920);
        assert_eq!(first["orders_with_note"], pitch == 60, "{first}");
        let order = if swapped {
            ["strike", "release"]
        } else {
            ["release", "strike"]
        };
        assert_eq!(first["events"][0]["kind"], order[0]);
        assert_eq!(first["events"][1]["kind"], order[1]);

        let human = common::human_output(&["inspect", take.to_str().unwrap(), "--bars", "2:2"]);
        assert_eq!(
            human
                .lines()
                .any(|line| line.contains("release") && line.contains("C4 strike")),
            pitch == 60,
            "{human}"
        );
        if pitch == 61 {
            assert!(human.contains("C#4 release velocity 0"), "{human}");
        }
    }
}

#[test]
fn the_opening_marks_the_rank_of_a_portamento_switch_during_a_held_key() {
    use common::{control_change, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    for (release_tick, initial_switch, swapped, has_rank) in [
        (2000, 0, false, true),
        (2000, 0, true, true),
        (1900, 0, false, false),
        (2000, 127, false, false),
    ] {
        let mut opening = [control_change(1920, 65, 127), strike(1920, 67)];
        let mut written = [
            json!({"kind":"controller","channel":0,"controller":65,"value":127}),
            json!({"kind":"strike","channel":0,"pitch":67}),
        ];
        if swapped {
            opening.reverse();
            written.reverse();
        }
        let events: Vec<_> = [
            control_change(0, 5, 32),
            control_change(0, 65, initial_switch),
            strike(1600, 60),
        ]
        .into_iter()
        .chain(opening)
        .chain([release(release_tick, 60), release(2100, 67)])
        .collect();
        let take = common::build_take_setting(
            &dir.path().join("portamento.mid"),
            480,
            &[(0, 4, 4)],
            &events,
            &[],
        );
        let output = inspect_bars(&take, "2:2");
        assert!(output.status.success(), "{:?}", output.stderr);
        let listing: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            listing["first_tick_events"],
            json!([{
                "track":1,"track_names":[],"tick":1920,"events":written,"orders_with_note":has_rank
            }])
        );
        let human = common::human_output(&["inspect", take.to_str().unwrap(), "--bars", "2:2"]);
        let sequence = if swapped {
            "G4 strike → CC65=127"
        } else {
            "CC65=127 → G4 strike"
        };
        assert_eq!(human.contains(sequence), has_rank, "{human}");
    }
}
