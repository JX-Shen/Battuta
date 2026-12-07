//! A Reset All Controllers, and the Controller readings taken across one — #63.
//!
//! CC121 ends the values in force for Controllers reset by RP-015 (#108).
//! A reading across an applicable reset names where it is and asserts no value.
//!
//! Every expected result is a literal over a Take built here, or read out of
//! `fixtures/expressive.mid` with `midly`.

mod common;

use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const RESET_ALL_CONTROLLERS: u8 = 121;

fn control(channel: u8, controller: u8, value: u8) -> TrackEventKind<'static> {
    TrackEventKind::Midi {
        channel: channel.into(),
        message: MidiMessage::Controller {
            controller: controller.into(),
            value: value.into(),
        },
    }
}

fn reset(channel: u8) -> TrackEventKind<'static> {
    control(channel, RESET_ALL_CONTROLLERS, 0)
}

fn strike(pitch: u8) -> TrackEventKind<'static> {
    TrackEventKind::Midi {
        channel: 0.into(),
        message: MidiMessage::NoteOn {
            key: pitch.into(),
            vel: 64.into(),
        },
    }
}

fn release(pitch: u8) -> TrackEventKind<'static> {
    TrackEventKind::Midi {
        channel: 0.into(),
        message: MidiMessage::NoteOff {
            key: pitch.into(),
            vel: 0.into(),
        },
    }
}

/// A Take of 4/4 at 480 PPQ: a conductor track stating the time signature, then
/// each of `tracks` as (Tick, event) in the order it is written, every one
/// ending at Bar 5.
fn take(dir: &Path, name: &str, tracks: &[Vec<(u32, TrackEventKind<'static>)>]) -> PathBuf {
    let end = 4 * 1920;
    let mut smf = Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(480.into())),
        tracks: vec![vec![
            TrackEvent {
                delta: 0.into(),
                kind: TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
            },
            TrackEvent {
                delta: end.into(),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            },
        ]],
    };
    for events in tracks {
        let mut track = Vec::new();
        let mut previous = 0;
        for &(tick, kind) in events {
            track.push(TrackEvent {
                delta: (tick - previous).into(),
                kind,
            });
            previous = tick;
        }
        track.push(TrackEvent {
            delta: (end - previous).into(),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });
        smf.tracks.push(track);
    }
    let path = dir.join(name);
    smf.save(&path).expect("the Take is writable");
    path
}

/// `fixtures/expressive.mid` with one event added: CC121 on channel 0, on
/// track 1 at Tick 3000 (Bar 3 beat 1+120 in its 3/4 at 480 PPQ), after any
/// event already at that Tick. The reproduction in #63's body.
fn expressive_with_a_reset(dir: &Path) -> PathBuf {
    let bytes = std::fs::read(common::EXPRESSIVE).expect("the fixture is readable");
    let mut smf = Smf::parse(&bytes).expect("the fixture parses");
    let events = &mut smf.tracks[1];
    let mut tick = 0;
    let mut at = events.len();
    for (index, event) in events.iter().enumerate() {
        if tick + event.delta.as_int() > 3000 {
            at = index;
            break;
        }
        tick += event.delta.as_int();
    }
    // The event that follows keeps its own Tick: what it waited is now split
    // between the reset and itself.
    let rest = events[at].delta.as_int() - (3000 - tick);
    events[at].delta = rest.into();
    events.insert(
        at,
        TrackEvent {
            delta: (3000 - tick).into(),
            kind: reset(0),
        },
    );
    let path = dir.join("reset.mid");
    smf.save(&path).expect("the Take is writable");
    path
}

/// What channel 0 of `fixtures/expressive.mid` last states for CC11 before Tick
/// 3000, read with `midly`: the value a reader of the old output was told is in
/// force across the reset.
fn expressive_cc11_before_the_reset() -> u8 {
    let bytes = std::fs::read(common::EXPRESSIVE).expect("the fixture is readable");
    let smf = Smf::parse(&bytes).expect("the fixture parses");
    let mut last = None;
    for track in &smf.tracks {
        let mut tick = 0;
        for event in track {
            tick += event.delta.as_int();
            if let TrackEventKind::Midi {
                channel,
                message: MidiMessage::Controller { controller, value },
            } = event.kind
            {
                if channel.as_int() == 0 && controller.as_int() == 11 && tick <= 3000 {
                    last = Some(value.as_int());
                }
            }
        }
    }
    last.expect("the fixture states CC11 on channel 0")
}

fn json(args: &[&str]) -> Value {
    serde_json::from_str(&common::json_output(args)).expect("--json is JSON")
}

fn controller(listing: &Value, channel: u64, number: u64) -> &Value {
    listing["controllers"]
        .as_array()
        .expect("the payload has controllers")
        .iter()
        .find(|held| held["channel"] == channel && held["controller"] == number)
        .unwrap_or_else(|| panic!("no CC{number} on channel {channel}: {listing:#}"))
}

/// The reproduction in #63's body. Bar 4 begins after the reset and states
/// nothing for CC11, so what the channel holds there is the reset — and no
/// value, least of all the one stated before it.
#[test]
fn reads_a_controller_as_reset_after_a_reset_all_controllers() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = expressive_with_a_reset(dir.path());
    let path = take.to_str().expect("a path");
    assert_eq!(expressive_cc11_before_the_reset(), 100);

    assert_eq!(
        common::human_output(&["inspect", path, "--bars", "4:4"]),
        "\
tempo at tick 4320: 120 bpm (500000 us per quarter), stated at tick 0

no programs stated

channel 0  CC11 (expression controller)          reset at bar 3 beat 1+120 (Reset All Controllers)
channel 1  CC64 (damper pedal on/off (sustain))  0

channel 0  bend  0

channel 0  pressure 0, stated at tick 3000

bar 4 beat 1  track 1  channel 0  C5 release velocity 0
bar 4 beat 1  track 3  channel 2  G2 release velocity 0

bar 4 beat 1  track 1  D5  velocity 70  duration 1440  t1:c0:p74:s4320:n0
bar 4 beat 1  track 2  F4  velocity 60  duration 480   t2:c1:p65:s4320:n0
bar 4 beat 1  track 3  G2  velocity 55  duration 1440  t3:c2:p43:s4320:n0
"
    );

    let listing = json(&["inspect", path, "--bars", "4:4", "--json"]);
    assert_eq!(
        controller(&listing, 0, 11)["value"],
        json!({"kind": "reset", "at": 3000}),
        "the reading carries its kind and the reset's Tick, and no value"
    );
    for extreme in ["peak", "lowest"] {
        assert_eq!(
            controller(&listing, 0, 11)[extreme],
            json!({"kind": "no_value"}),
            "a passage that holds no value for CC11 has no {extreme}"
        );
    }
}

#[test]
fn inspect_resets_expression_and_keeps_volume_in_force() {
    let dir = tempfile::tempdir().unwrap();
    let source = take(
        dir.path(),
        "reset.mid",
        &[vec![
            (0, control(0, 7, 90)),
            (0, control(0, 11, 60)),
            (1920, reset(0)),
        ]],
    );
    let path = source.to_str().unwrap();
    let listing = json(&["inspect", path, "--bars", "2:2", "--json"]);
    assert_eq!(
        controller(&listing, 0, 7)["value"],
        json!({"kind": "determinate", "value": 90})
    );
    assert_eq!(
        controller(&listing, 0, 11)["value"],
        json!({"kind": "reset", "at": 1920})
    );
    let human = common::human_output(&["inspect", path, "--bars", "2:2"]);
    assert!(
        human
            .lines()
            .any(|line| line.starts_with("channel 0  CC7 ") && line.ends_with("90")),
        "{human}"
    );
    assert!(
        human
            .lines()
            .any(|line| line.starts_with("channel 0  CC11 ")
                && line.ends_with("reset at bar 2 beat 1 (Reset All Controllers)")),
        "{human}"
    );
}

#[test]
fn diff_reports_a_reset_for_expression_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut events = vec![(0, control(0, 7, 90)), (0, control(0, 11, 60))];
    let before = take(dir.path(), "before.mid", &[events.clone()]);
    events.push((1920, reset(0)));
    let after = take(dir.path(), "after.mid", &[events]);
    let result = json(&[
        "diff",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
        "--json",
    ]);
    let changes = result["controllers"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{result}");
    assert_eq!(changes[0]["controller"], 11);
    assert_eq!(changes[0]["before"]["at_start"], 60);
    assert_eq!(changes[0]["after"]["at_start"], Value::Null);
    assert_eq!(changes[0]["after"]["reset_at_start"], 1920);
}

#[test]
fn passage_inherits_unlisted_controllers_across_a_reset_on_another_track() {
    let dir = tempfile::tempdir().unwrap();
    let source = take(
        dir.path(),
        "before.mid",
        &[
            vec![
                (0, control(0, 7, 90)),
                (0, control(0, 10, 33)),
                (0, control(0, 0, 8)),
            ],
            vec![(480, reset(0))],
        ],
    );
    let passage = battuta::Take::read(&source)
        .unwrap()
        .passage("2:2".parse().unwrap())
        .unwrap();
    let path = dir.path().join("passage.mid");
    passage.write(&path).unwrap();
    assert_eq!(
        raw_controls(&path),
        vec![
            (1, 0, 0, 7, 90),
            (1, 0, 0, 10, 33),
            (1, 0, 0, 0, 8),
            (2, 0, 0, 121, 0)
        ]
    );
}

/// The line `inspect` prints for channel 0's CC11, out of the whole output.
fn controller_line(take: &Path, bars: &str) -> String {
    let said = common::human_output(&["inspect", take.to_str().expect("a path"), "--bars", bars]);
    said.lines()
        .find(|line| line.starts_with("channel 0  CC11"))
        .unwrap_or_else(|| panic!("no CC11 row in:\n{said}"))
        .to_string()
}

/// CC11 at 100 from Bar 1, a reset at Bar 2 and CC11 at `restated` from Bar 3,
/// all on one track: what is in force where each Bar begins is a literal.
fn reset_then_restated_to(dir: &Path, restated: u8) -> PathBuf {
    take(
        dir,
        &format!("restated-{restated}.mid"),
        &[vec![
            (0, control(0, 11, 100)),
            (0, strike(60)),
            (480, release(60)),
            (1920, reset(0)),
            (3840, control(0, 11, restated)),
        ]],
    )
}

/// A later statement of the Controller reads as that value again: the reset
/// holds until the Take says something else, and no longer.
#[test]
fn a_later_statement_reads_as_its_value_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = reset_then_restated_to(dir.path(), 70);

    assert_eq!(
        controller_line(&take, "2:2"),
        "channel 0  CC11 (expression controller)  reset at bar 2 beat 1 (Reset All Controllers)"
    );
    assert_eq!(
        controller_line(&take, "3:3"),
        "channel 0  CC11 (expression controller)  70"
    );
    assert_eq!(
        controller_line(&take, "4:4"),
        "channel 0  CC11 (expression controller)  70"
    );
}

/// A passage the reset falls inside says so on the Controller's row. Its
/// extremes are values and cannot: the row would otherwise read as 100 held
/// across the whole passage — the second half of #63's reproduction.
#[test]
fn a_reset_inside_the_passage_is_said_on_the_row() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = reset_then_restated_to(dir.path(), 70);
    let path = take.to_str().expect("a path");

    assert_eq!(
        controller_line(&take, "1:2"),
        "channel 0  CC11 (expression controller)  100  \
         reset at bar 2 beat 1 (Reset All Controllers)"
    );
    assert_eq!(
        controller_line(&take, "2:3"),
        "channel 0  CC11 (expression controller)  \
         reset at bar 2 beat 1 (Reset All Controllers)  \
         peak 70 at bar 3 beat 1, lowest 70 at bar 3 beat 1"
    );

    let listing = json(&["inspect", path, "--bars", "1:2", "--json"]);
    let held = controller(&listing, 0, 11);
    assert_eq!(held["value"], json!({"kind": "determinate", "value": 100}));
    assert_eq!(held["resets"], json!([1920]));
}

/// Two Takes differing only by a CC121 differ in a Controller: from the reset
/// on, one holds 100 and the other holds whatever the reset leaves, which is no
/// value this file states. #63's reproduction against the fixture it was made
/// from.
///
/// The reset event itself is still disclosed as a channel mode message not
/// compared (#62): what it does beyond the Controllers the Take had set is not
/// compared. The fixture holds one, its CC123, and the reproduction adds one.
#[test]
fn diff_reports_a_reset_as_a_controller_difference() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = expressive_with_a_reset(dir.path());
    let path = take.to_str().expect("a path");

    assert_eq!(
        common::human_output(&["diff", common::EXPRESSIVE, path]),
        "controller  bar 3 beat 1+120 onwards  channel 0  CC11 (expression controller)  \
         100 -> reset at bar 3 beat 1+120 (Reset All Controllers)\n\
         bend        bar 3 beat 1+120 onwards  channel 0  unstated -> 0\n\
         not compared: channel mode message (before 1, after 2), MIDI messages in context (before 1, after 2)\n  \
         message placement differs on track 1 at Tick 3000\n"
    );

    let payload = json(&["diff", common::EXPRESSIVE, path, "--json"]);
    assert_eq!(
        payload["controllers"],
        json!([{
            "channel": 0,
            "controller": 11,
            "from": 3000,
            "until": null,
            "before": {
                "at_start": 100, "at_end": 100, "peak": 100, "peak_at": 3000,
                "lowest": 100, "lowest_at": 3000,
                "reset_at_start": null, "resets": [],
            },
            "after": {
                "at_start": null, "at_end": null, "peak": null, "peak_at": null,
                "lowest": null, "lowest_at": null,
                "reset_at_start": 3000, "resets": [],
                "reset_sources": [{"at": 3000, "sources": ["reset_all_controllers"]}],
            },
        }]),
        "a reset side carries where the reset is, and no value"
    );
}

/// A side that is reset inside a span and stated again says so. Without it
/// the after side below would read as 100 held throughout, every number on it
/// true — ADR-0009's founding case, arriving by a reset.
#[test]
fn a_reset_inside_a_span_is_said_on_its_side() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = take(
        dir.path(),
        "before.mid",
        &[vec![
            (0, control(0, 11, 90)),
            (0, strike(60)),
            (480, release(60)),
        ]],
    );
    let after = reset_then_restated_to(dir.path(), 100);

    assert_eq!(
        common::human_output(&[
            "diff",
            before.to_str().expect("a path"),
            after.to_str().expect("a path"),
        ]),
        "\
controller  bar 1 beat 1 onwards  channel 0  CC11 (expression controller)
  before    90
  after     100, reset at bar 2 beat 1 (Reset All Controllers), ends at 100
bend        bar 2 beat 1 onwards  channel 0  unstated -> 0
not compared: channel mode message (before 0, after 1), MIDI messages in context (before 0, after 1)
  message placement differs on track 1 at Tick 1920
"
    );
}

/// CC11 at 10 from Tick 300, a reset at Tick 600 and CC11 at 5 from Tick 900,
/// on one track: Bar 1 beat 1+300, beat 2+120 and beat 2+420 in 4/4 at 480 PPQ.
fn ten_reset_five(dir: &Path) -> PathBuf {
    take(
        dir,
        "ten-reset-five.mid",
        &[vec![
            (0, strike(60)),
            (300, control(0, 11, 10)),
            (480, release(60)),
            (600, reset(0)),
            (900, control(0, 11, 5)),
        ]],
    )
}

/// A side's clauses are stated in the order they happen, resets among the
/// extremes. And an extreme reached after a reset is not a fall or a rise from
/// the value the side began on, which the reset ended: it is named as the
/// lowest, with no direction — #69's review of #63 and #68.
#[test]
fn a_span_side_states_its_reset_in_time_order_and_no_fall_across_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = take(
        dir.path(),
        "twenty.mid",
        &[vec![
            (0, strike(60)),
            (300, control(0, 11, 20)),
            (480, release(60)),
        ]],
    );
    let after = ten_reset_five(dir.path());

    assert_eq!(
        common::human_output(&[
            "diff",
            before.to_str().expect("a path"),
            after.to_str().expect("a path"),
        ]),
        "\
controller  bar 1 beat 1+300 onwards  channel 0  CC11 (expression controller)
  before    20
  after     10, reset at bar 1 beat 2+120 (Reset All Controllers), lowest 5 at bar 1 beat 2+420, ends at 5
bend        bar 1 beat 2+120 onwards  channel 0  unstated -> 0
not compared: channel mode message (before 0, after 1), MIDI messages in context (before 0, after 1)
  message placement differs on track 1 at Tick 600
"
    );

    // An extreme before the reset keeps its direction: the value it moved from
    // is still in force there.
    let dips_then_resets = take(
        dir.path(),
        "dips-then-resets.mid",
        &[vec![
            (0, strike(60)),
            (300, control(0, 11, 10)),
            (450, control(0, 11, 5)),
            (480, release(60)),
            (600, reset(0)),
            (900, control(0, 11, 50)),
        ]],
    );
    assert_eq!(
        common::human_output(&[
            "diff",
            before.to_str().expect("a path"),
            dips_then_resets.to_str().expect("a path"),
        ]),
        "\
controller  bar 1 beat 1+300 onwards  channel 0  CC11 (expression controller)
  before    20
  after     10, down to 5 at bar 1 beat 1+450, reset at bar 1 beat 2+120 (Reset All Controllers), peak 50 at bar 1 beat 2+420, ends at 50
bend        bar 1 beat 2+120 onwards  channel 0  unstated -> 0
not compared: channel mode message (before 0, after 1), MIDI messages in context (before 0, after 1)
  message placement differs on track 1 at Tick 600
"
    );
}

/// `inspect`'s Controller row states its extremes and its resets in the order
/// they happen, through the same ordering as `diff`'s sides.
#[test]
fn an_inspect_row_states_its_reset_in_time_order() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = ten_reset_five(dir.path());

    assert_eq!(
        controller_line(&take, "1:1"),
        "channel 0  CC11 (expression controller)  unstated  \
         peak 10 at bar 1 beat 1+300, reset at bar 1 beat 2+120 (Reset All Controllers), \
         lowest 5 at bar 1 beat 2+420"
    );
}

/// Two resets are one state wherever each was sent, as two equal values are
/// wherever each was stated: a second reset over one already in force is no
/// Controller difference.
#[test]
fn a_reset_over_a_reset_is_no_controller_difference() {
    let dir = tempfile::tempdir().expect("temp dir");
    let once = take(
        dir.path(),
        "once.mid",
        &[vec![(0, control(0, 11, 100)), (1920, reset(0))]],
    );
    let twice = take(
        dir.path(),
        "twice.mid",
        &[vec![
            (0, control(0, 11, 100)),
            (1920, reset(0)),
            (3840, reset(0)),
        ]],
    );

    let payload = json(&[
        "diff",
        once.to_str().expect("a path"),
        twice.to_str().expect("a path"),
        "--json",
    ]);
    assert_eq!(payload["controllers"], json!([]));
}

/// A reset ends only what is in force. A Controller nothing had set before it
/// is still unstated after it, and one stated after a reset at the same Tick —
/// how an export commonly opens a channel — holds the value stated.
#[test]
fn a_reset_ends_only_what_is_in_force() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = take(
        dir.path(),
        "opening.mid",
        &[vec![
            (0, reset(0)),
            (0, control(0, 1, 100)),
            (0, strike(60)),
            (480, release(60)),
            (1920, reset(0)),
            (3840, control(0, 11, 80)),
        ]],
    );
    let path = take.to_str().expect("a path");

    assert_eq!(
        common::human_output(&["inspect", path, "--bars", "1:1"])
            .lines()
            .find(|line| line.starts_with("channel 0  CC1 ")),
        Some("channel 0  CC1 (modulation wheel or lever)  100"),
        "the reset written before the statement at one Tick ends nothing"
    );

    let listing = json(&["inspect", path, "--bars", "2:3", "--json"]);
    assert_eq!(
        controller(&listing, 0, 1)["value"],
        json!({"kind": "reset", "at": 1920})
    );
    assert_eq!(
        controller(&listing, 0, 11)["value"],
        json!({"kind": "unstated"}),
        "a reset before a Controller is first stated leaves it unstated"
    );
    assert_eq!(controller(&listing, 0, 11)["resets"], json!([]));
}

/// A reset on one track and a statement on another, at one Tick, have no order
/// between them the file states (ADR-0008): one order leaves the value, the
/// other the reset. So the reading is indeterminate, and the reset is one of its
/// candidates, with no value.
#[test]
fn a_reset_unranked_against_a_statement_is_indeterminate() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = take(
        dir.path(),
        "unranked.mid",
        &[
            vec![
                (0, control(0, 11, 100)),
                (0, strike(60)),
                (480, release(60)),
                (1920, reset(0)),
            ],
            vec![(1920, control(0, 11, 60))],
        ],
    );
    let path = take.to_str().expect("a path");

    let listing = json(&["inspect", path, "--bars", "2:2", "--json"]);
    assert_eq!(
        controller(&listing, 0, 11)["value"],
        json!({"kind": "indeterminate", "candidates": [
            {"track": 1, "track_names": [], "tick": 1920, "value": null},
            {"track": 2, "track_names": [], "tick": 1920, "value": 60},
        ]})
    );
    let said = common::human_output(&["inspect", path, "--bars", "2:2"]);
    assert!(
        said.contains(
            "indeterminate (reset from track 1 at tick 1920; 60 from track 2 at tick 1920)"
        ),
        "{said}"
    );
}

// #79: process checks use literal MIDI, including the reset that is not an Edit target.
fn raw_controls(path: &Path) -> Vec<(usize, u32, u8, u8, u8)> {
    let bytes = std::fs::read(path).unwrap();
    let smf = Smf::parse(&bytes).unwrap();
    let mut found = Vec::new();
    for (track, events) in smf.tracks.iter().enumerate() {
        let mut tick = 0;
        for event in events {
            tick += event.delta.as_int();
            if let TrackEventKind::Midi {
                channel,
                message: MidiMessage::Controller { controller, value },
            } = event.kind
            {
                found.push((
                    track,
                    tick,
                    channel.as_int(),
                    controller.as_int(),
                    value.as_int(),
                ));
            }
        }
    }
    found
}

#[test]
fn a_volume_edit_opposite_a_reset_needs_no_order_allowance() {
    let dir = tempfile::tempdir().unwrap();
    let source = common::build_state_tracks(
        &dir.path().join("source.mid"),
        &[vec![(0, control(0, 7, 90))], vec![(480, reset(0))]],
    );
    let edit =
        r#"{"kind":"set_controller","track":0,"channel":0,"controller":7,"tick":480,"value":70}"#;
    let output = common::apply_state_case(&source, edit, &[], true);
    assert_eq!(
        raw_controls(&output),
        vec![(0, 0, 0, 7, 90), (0, 480, 0, 7, 70), (1, 480, 0, 121, 0)]
    );
}

#[test]
fn edited_controller_opposite_a_reset_requires_its_exact_site() {
    let dir = tempfile::tempdir().unwrap();
    let source = common::build_state_tracks(
        &dir.path().join("source.mid"),
        &[vec![(0, control(0, 11, 80))], vec![(480, reset(0))]],
    );
    let edit =
        r#"{"kind":"set_controller","track":0,"channel":0,"controller":11,"tick":480,"value":100}"#;
    for allowed in [
        &[][..],
        &["t1:c0:s480"][..],
        &["t0:c1:s480"][..],
        &["t0:c0:s0"][..],
    ] {
        common::apply_state_case(&source, edit, allowed, false);
    }
    let out = common::apply_state_case(&source, edit, &["t0:c0:s480"], true);
    assert_eq!(
        raw_controls(&out),
        vec![(0, 0, 0, 11, 80), (0, 480, 0, 11, 100), (1, 480, 0, 121, 0)]
    );
}

#[test]
fn removing_or_moving_a_controller_exposes_a_source_reset_conflict() {
    for action in [
        r#""kind":"delete_controller""#,
        r#""kind":"move_controller","delta_ticks":480"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = common::build_state_tracks(
            &dir.path().join("source.mid"),
            &[
                vec![
                    (480, control(0, 11, 70)),
                    (480, reset(0)),
                    (480, control(0, 11, 70)),
                ],
                vec![(480, control(0, 11, 70))],
            ],
        );
        let edit = format!(r#"{{{action},"track":0,"channel":0,"controller":11,"tick":480}}"#);
        for allowed in [&[][..], &["t1:c0:s480"][..], &["t0:c0:s960"][..]] {
            common::apply_state_case(&source, &edit, allowed, false);
        }
        let out = common::apply_state_case(&source, &edit, &["t0:c0:s480"], true);
        let mut expected = vec![(0, 480, 0, 11, 70), (0, 480, 0, 121, 0)];
        if action.contains("move") {
            expected.push((0, 960, 0, 11, 70));
        }
        expected.push((1, 480, 0, 11, 70));
        assert_eq!(raw_controls(&out), expected);
    }
}

#[test]
fn reset_checks_read_the_final_batch_and_preserve_safe_orders() {
    let cases = [
        (
            vec![vec![(480, reset(0))], vec![]],
            r#"{"kind":"set_controller","track":0,"channel":0,"controller":11,"tick":480,"value":70}"#,
            vec![(0, 480, 0, 121, 0), (0, 480, 0, 11, 70)],
        ),
        (
            vec![vec![], vec![(480, reset(1))]],
            r#"{"kind":"set_controller","track":0,"channel":0,"controller":11,"tick":480,"value":70}"#,
            vec![(0, 480, 0, 11, 70), (1, 480, 1, 121, 0)],
        ),
        (
            vec![vec![], vec![(0, reset(0))]],
            r#"{"kind":"set_controller","track":0,"channel":0,"controller":11,"tick":480,"value":70}"#,
            vec![(0, 480, 0, 11, 70), (1, 0, 0, 121, 0)],
        ),
        (
            vec![vec![], vec![(480, reset(0))]],
            r#"{"kind":"set_controller","track":0,"channel":0,"controller":11,"tick":480,"value":70},{"kind":"set_controller","track":1,"channel":0,"controller":11,"tick":480,"value":70}"#,
            vec![
                (0, 480, 0, 11, 70),
                (1, 480, 0, 121, 0),
                (1, 480, 0, 11, 70),
            ],
        ),
    ];
    for (tracks, edits, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let source = common::build_state_tracks(&dir.path().join("safe.mid"), &tracks);
        let out = common::apply_state_case(&source, edits, &[], true);
        assert_eq!(raw_controls(&out), expected);
    }
}

#[test]
fn unrelated_edits_preserve_carried_reset_ambiguity() {
    for edits in [
        "",
        r#"{"kind":"set_controller","track":0,"channel":1,"controller":11,"tick":960,"value":50}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = common::build_state_tracks(
            &dir.path().join("carried.mid"),
            &[vec![(480, control(0, 11, 70))], vec![(480, reset(0))]],
        );
        let out = common::apply_state_case(&source, edits, &[], true);
        let mut expected = vec![(0, 480, 0, 11, 70)];
        if !edits.is_empty() {
            expected.push((0, 960, 1, 11, 50));
        }
        expected.push((1, 480, 0, 121, 0));
        assert_eq!(raw_controls(&out), expected);
    }
}

#[test]
fn passage_reset_order_loss_is_refused_before_play_or_render_starts() {
    for command in ["play", "render"] {
        let dir = tempfile::tempdir().unwrap();
        let source = take(
            dir.path(),
            "source.mid",
            &[
                vec![
                    (0, control(0, 11, 80)),
                    (2000, strike(60)),
                    (2400, release(60)),
                ],
                vec![(480, reset(0))],
            ],
        );
        let before = std::fs::read(&source).unwrap();
        let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
        let fake = common::fake_fluidsynth(dir.path());
        // The ordinary fake omits version calls from its log. This one records every invocation.
        let invoked = dir.path().join("invoked");
        let script = format!("#!/bin/sh\n: > '{}'\nexit 0\n", invoked.display());
        std::fs::write(fake.dir.join("fluidsynth"), script).unwrap();
        let temp = dir.path().join("temporary");
        std::fs::create_dir(&temp).unwrap();
        let out = dir.path().join("out.wav");
        for existing in [false, true] {
            if existing {
                std::fs::write(&out, b"existing output").unwrap();
            }
            let mut process = common::mid();
            process
                .arg(command)
                .arg(&source)
                .args(["--bars", "2:2", "--rig"])
                .arg(&rig)
                .env("PATH", &fake.dir)
                .env("TMPDIR", &temp);
            if command == "render" {
                process.arg("-o").arg(&out);
            }
            let result = process.output().unwrap();
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert_eq!(result.status.code(), Some(1), "{command}: {stderr}");
            for text in [
                "CC11",
                "Reset All Controllers",
                "track 1",
                "track 2",
                "would state no order",
                "Nothing has been written",
            ] {
                assert!(stderr.contains(text), "{command} missing {text}: {stderr}");
            }
            assert!(
                !invoked.exists(),
                "even the synthesiser version must not be invoked"
            );
            assert!(!fake.handed.exists());
            assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
            assert_eq!(std::fs::read(&source).unwrap(), before);
            if existing {
                assert_eq!(std::fs::read(&out).unwrap(), b"existing output");
            } else {
                assert!(!out.exists());
            }
        }
    }
}

#[test]
fn safe_reset_passages_keep_literal_events_and_carried_ambiguity() {
    let cases = [
        (
            vec![vec![(0, control(0, 11, 80)), (480, reset(0))]],
            vec![(0, 0, 0, 11, 80), (0, 0, 0, 121, 0)],
        ),
        (
            vec![vec![(0, reset(0)), (480, control(0, 11, 80))]],
            vec![(0, 0, 0, 121, 0), (0, 0, 0, 11, 80)],
        ),
        (
            vec![vec![
                (0, control(0, 11, 80)),
                (480, reset(0)),
                (600, control(0, 11, 70)),
            ]],
            vec![(0, 0, 0, 11, 80), (0, 0, 0, 121, 0), (0, 0, 0, 11, 70)],
        ),
        (
            vec![vec![(0, control(0, 11, 80))], vec![(480, reset(1))]],
            vec![(0, 0, 0, 11, 80), (0, 0, 1, 121, 0)],
        ),
        (
            vec![vec![(480, control(0, 11, 80))], vec![(480, reset(0))]],
            vec![(0, 0, 0, 11, 80), (0, 0, 0, 121, 0)],
        ),
    ];
    for (mut tracks, expected) in cases {
        tracks[0].extend([(2000, strike(60)), (2400, release(60))]);
        for command in ["play", "render"] {
            let dir = tempfile::tempdir().unwrap();
            let source = take(dir.path(), "safe.mid", &tracks);
            let before = std::fs::read(&source).unwrap();
            let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
            let fake = common::fake_fluidsynth(dir.path());
            std::fs::write(&fake.renders, common::wave(&[1, 2, 3, 4])).unwrap();
            let mut process = common::mid();
            process
                .arg(command)
                .arg(&source)
                .args(["--bars", "2:2", "--rig"])
                .arg(&rig)
                .env("PATH", &fake.dir);
            let out = dir.path().join("out.wav");
            if command == "render" {
                process.arg("-o").arg(&out);
            }
            let result = process.output().unwrap();
            assert!(
                result.status.success(),
                "{command}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(raw_controls(&fake.handed), expected);
            let bytes = std::fs::read(&fake.handed).unwrap();
            let smf = Smf::parse(&bytes).unwrap();
            let mut tick = 0;
            let notes: Vec<_> = smf.tracks[0]
                .iter()
                .filter_map(|event| {
                    tick += event.delta.as_int();
                    match event.kind {
                        TrackEventKind::Midi {
                            channel,
                            message: MidiMessage::NoteOn { key, vel },
                        } => Some((tick, channel.as_int(), key.as_int(), vel.as_int(), true)),
                        TrackEventKind::Midi {
                            channel,
                            message: MidiMessage::NoteOff { key, vel },
                        } => Some((tick, channel.as_int(), key.as_int(), vel.as_int(), false)),
                        _ => None,
                    }
                })
                .collect();
            assert_eq!(notes, vec![(80, 0, 60, 64, true), (480, 0, 60, 0, false)]);
            assert_eq!(std::fs::read(&source).unwrap(), before);
        }
    }
}

#[test]
fn passage_reset_order_loss_has_a_typed_library_error_in_either_direction() {
    for (statement, reset_tick) in [(0, 480), (480, 0)] {
        let dir = tempfile::tempdir().unwrap();
        let source = take(
            dir.path(),
            "source.mid",
            &[
                vec![(statement, control(0, 11, 80))],
                vec![(reset_tick, reset(0))],
            ],
        );
        assert!(matches!(
            battuta::Take::read(&source).unwrap().passage("2:2".parse().unwrap()).unwrap_err(),
            battuta::Error::PassageWouldLoseControllerResetOrder {
                controller:11, channel:0, stated_track:1, stated_tick,
                reset_track:2, reset_tick:at,
            } if stated_tick == statement && at == reset_tick
        ));
    }
}

#[test]
fn setting_expression_leaves_it_in_force_after_a_same_tick_reset() {
    let dir = tempfile::tempdir().unwrap();
    for (number, original, value, expected) in [
        (11, None, 0, vec![(121, 0), (11, 0)]),
        (11, Some(0), 0, vec![(121, 0), (11, 0)]),
        (11, Some(0), 40, vec![(121, 0), (11, 40)]),
        (7, None, 40, vec![(7, 40), (121, 0)]),
    ] {
        let mut events = vec![(480, strike(60)), (480, reset(0))];
        if let Some(original) = original {
            events.push((480, control(0, number, original)));
        }
        events.push((960, release(60)));
        let source = take(dir.path(), "expression.mid", &[events]);
        let edit = format!(
            r#"{{"kind":"set_controller","track":1,"channel":0,"controller":{number},"tick":480,"value":{value}}}"#
        );
        let output = common::apply_state_case(&source, &edit, &[], true);
        let controls: Vec<_> = raw_controls(&output)
            .into_iter()
            .map(|(_, _, _, number, value)| (number, value))
            .collect();
        assert_eq!(controls, expected);
    }
}

#[test]
fn reset_centres_the_effective_bend_in_written_order() {
    let dir = tempfile::tempdir().unwrap();
    let bend = |value| common::pitch_bend(0, value).1;
    let before = (480, bend(-171));
    let reset_at = (960, reset(0));
    let source = take(dir.path(), "reset.mid", &[vec![before, reset_at]]);
    let centre = take(
        dir.path(),
        "centre.mid",
        &[vec![before, reset_at, (961, bend(0))]],
    );
    let down = take(
        dir.path(),
        "down.mid",
        &[vec![before, reset_at, (961, bend(-171))]],
    );
    let comparison = |other: &Path| {
        json(&[
            "diff",
            source.to_str().unwrap(),
            other.to_str().unwrap(),
            "--tolerance",
            "0",
            "--json",
        ])
    };
    assert_eq!(comparison(&centre)["bends"], json!([]));
    let difference = comparison(&down);
    assert_eq!(difference["bends"][0]["from"], 961);
    assert_eq!(difference["bends"][0]["before"]["at_start"], 0);
    assert_eq!(difference["bends"][0]["after"]["at_start"], -171);

    for (name, tracks, value) in [
        (
            "reset-last.mid",
            vec![vec![(1920, bend(-171)), (1920, reset(0))]],
            json!({"kind":"determinate","value":0}),
        ),
        (
            "bend-last.mid",
            vec![vec![(1920, reset(0)), (1920, bend(-171))]],
            json!({"kind":"determinate","value":-171}),
        ),
        (
            "split.mid",
            vec![vec![(1920, reset(0))], vec![(1920, bend(-171))]],
            json!({"kind":"indeterminate","candidates":[{"track":1,"track_names":[],"tick":1920,"value":0},{"track":2,"track_names":[],"tick":1920,"value":-171}]}),
        ),
    ] {
        let input = take(dir.path(), name, &tracks);
        let listing = json(&[
            "inspect",
            input.to_str().unwrap(),
            "--bars",
            "2:2",
            "--json",
        ]);
        assert_eq!(listing["bends"][0]["value"], value, "{name}");
    }
    let listing = json(&["inspect", source.to_str().unwrap(), "--json"]);
    assert_eq!(
        listing["bends"][0]["extremes"],
        json!({
            "kind":"complete","furthest_down":-171,"furthest_down_at":480,
            "furthest_up":0,"furthest_up_at":960
        })
    );
    assert_eq!(listing["stated_bends"].as_array().unwrap().len(), 1);
}

#[test]
fn broadcast_gm_reset_centres_bend_at_completion() {
    use TrackEventKind::{Escape, SysEx};

    let dir = tempfile::tempdir().unwrap();
    for (packets, centred) in [
        (vec![(1920, SysEx(&[0x7e, 0x7f, 9, 1, 0xf7]))], true),
        (
            vec![(1920, SysEx(&[0x7e, 0x7f, 9])), (1920, Escape(&[1, 0xf7]))],
            true,
        ),
        (
            vec![(1919, SysEx(&[0x7e, 0x7f, 9])), (1920, Escape(&[1, 0xf7]))],
            true,
        ),
        (vec![(1919, SysEx(&[0x7e, 0x7f, 9, 1]))], false),
    ] {
        let example = |name, restatement| {
            let mut events = vec![(480, common::pitch_bend(0, -4096).1)];
            events.extend(packets.iter().copied());
            if let Some(value) = restatement {
                events.push((1921, common::pitch_bend(0, value).1));
            }
            events.push((2400, common::pitch_bend(0, 2000).1));
            take(dir.path(), name, &[events])
        };
        let base = example("base.mid", None);
        let current = if centred { 0 } else { -4096 };
        let other = if centred { -4096 } else { 0 };
        let listing = json(&["inspect", base.to_str().unwrap(), "--bars", "2:2", "--json"]);
        assert_eq!(
            listing["bends"][0]["value"],
            json!({"kind":"determinate","value":current}),
            "{packets:?}"
        );
        let diff = |before: &Path, after: &Path| {
            json(&[
                "diff",
                before.to_str().unwrap(),
                after.to_str().unwrap(),
                "--tolerance",
                "0",
                "--json",
            ])
        };
        let same = example("same.mid", Some(current));
        assert_eq!(diff(&base, &same)["bends"], json!([]));
        let changed = example("changed.mid", Some(other));
        for (before, after, start, end) in [
            (&base, &changed, current, other),
            (&changed, &base, other, current),
        ] {
            let result = diff(before, after);
            let bend = &result["bends"][0];
            assert_eq!(bend["from"], 1921);
            assert_eq!(bend["until"], 2400);
            assert_eq!(bend["before"]["at_start"], start);
            assert_eq!(bend["after"]["at_start"], end);
        }
    }
}

#[test]
fn broadcast_gm_reset_ends_volume_when_the_message_completes() {
    use TrackEventKind::{Escape, SysEx};

    let dir = tempfile::tempdir().unwrap();
    for (packets, until) in [
        (vec![(1920, SysEx(&[0x7e, 0x7f, 9, 1, 0xf7]))], Some(1920)),
        (
            vec![(1920, SysEx(&[0x7e, 0x7f, 9])), (1920, Escape(&[1, 0xf7]))],
            Some(1920),
        ),
        (
            vec![(1919, SysEx(&[0x7e, 0x7f, 9])), (1920, Escape(&[1, 0xf7]))],
            Some(1920),
        ),
        (vec![(1919, SysEx(&[0x7e, 0x7f, 9, 1]))], None),
        (vec![(1920, reset(0))], None),
    ] {
        let example = |name, volume| {
            let mut events = vec![(480, control(0, 7, volume))];
            events.extend(packets.iter().copied());
            take(dir.path(), name, &[events])
        };
        let original = example("original.mid", 125);
        let softer = example("softer.mid", 24);
        let listing = json(&[
            "inspect",
            original.to_str().unwrap(),
            "--bars",
            "2:2",
            "--json",
        ]);
        let expected = if let Some(at) = until {
            json!({"kind":"reset","at":at})
        } else {
            json!({"kind":"determinate","value":125})
        };
        assert_eq!(controller(&listing, 0, 7)["value"], expected, "{packets:?}");
        let diff = json(&[
            "diff",
            original.to_str().unwrap(),
            softer.to_str().unwrap(),
            "--json",
        ]);
        assert_eq!(diff["controllers"][0]["from"], 480);
        assert_eq!(diff["controllers"][0]["until"], json!(until));
    }
}

#[test]
fn a_broadcast_on_an_explicitly_different_output_leaves_bend_and_volume_in_force() {
    let dir = tempfile::tempdir().unwrap();
    let port = |number: u8| {
        (
            0,
            TrackEventKind::Meta(MetaMessage::MidiPort(number.into())),
        )
    };
    let make = |name, volume, bend| {
        take(
            dir.path(),
            name,
            &[
                vec![
                    port(0),
                    (480, control(0, 7, volume)),
                    (480, common::pitch_bend(0, bend).1),
                ],
                vec![
                    port(1),
                    (1919, TrackEventKind::SysEx(&[0x7e, 0x7f, 9])),
                    (1920, TrackEventKind::Escape(&[1, 0xf7])),
                ],
            ],
        )
    };
    let before = make("before.mid", 125, -4096);
    let after = make("after.mid", 24, -2048);
    let listing = json(&[
        "inspect",
        before.to_str().unwrap(),
        "--bars",
        "2:2",
        "--json",
    ]);
    assert_eq!(
        controller(&listing, 0, 7)["value"],
        json!({"kind":"determinate","value":125})
    );
    assert_eq!(
        listing["bends"][0]["value"],
        json!({"kind":"determinate","value":-4096})
    );
    let diff = json(&[
        "diff",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(diff["controllers"][0]["until"], Value::Null);
    assert_eq!(diff["bends"][0]["until"], Value::Null);
}

#[test]
fn a_controller_edit_is_placed_after_a_broadcast_completed_from_an_earlier_tick() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = TrackEventKind::SysEx(&[0x7e, 0x7f, 9]);
    let completion = TrackEventKind::Escape(&[1, 0xf7]);
    for (start, tail) in [
        (vec![], vec![]),
        (
            vec![(0, TrackEventKind::Meta(MetaMessage::MidiPort(0.into())))],
            vec![
                (480, TrackEventKind::Meta(MetaMessage::MidiPort(1.into()))),
                (480, strike(60)),
                (720, release(60)),
            ],
        ),
    ] {
        let make = |name, pair| {
            let events = start
                .iter()
                .copied()
                .chain([(479, prefix)])
                .chain(pair)
                .chain(tail.iter().copied())
                .collect();
            take(dir.path(), name, &[events])
        };
        let input = make("input.mid", [(480, control(0, 7, 125)), (480, completion)]);
        let expected = make(
            "expected.mid",
            [(480, completion), (480, control(0, 7, 24))],
        );
        let result = common::apply_state_case(
            &input,
            r#"{"kind":"set_controller","track":1,"channel":0,"controller":7,"tick":480,"value":24}"#,
            &[],
            true,
        );
        assert_eq!(
            common::event_stream(&result),
            common::event_stream(&expected)
        );
        std::fs::remove_file(result).unwrap();
    }
}

/// What sent a reset is a fact the Take states, and the wording names it: a
/// CC121 reads as before #158, a completed broadcast GM System On as itself,
/// and a reset that both sent is said to be both (#63, #158).
const GM_SYSTEM_ON: &[u8] = &[0x7e, 0x7f, 9, 1, 0xf7];

fn gm(tick: u32) -> (u32, TrackEventKind<'static>) {
    (tick, TrackEventKind::SysEx(GM_SYSTEM_ON))
}

/// The line `inspect` prints for channel 0's `CC<number>`.
fn row(take: &Path, bars: &str, number: u8) -> String {
    let said = common::human_output(&["inspect", take.to_str().unwrap(), "--bars", bars]);
    let prefix = format!("channel 0  CC{number} ");
    said.lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no CC{number} row in:\n{said}"))
        .to_string()
}

#[test]
fn inspect_names_a_gm_system_on_as_what_reset_the_controller() {
    let dir = tempfile::tempdir().unwrap();
    let take = take(
        dir.path(),
        "gm.mid",
        &[vec![
            (0, control(0, 11, 100)),
            (0, control(0, 7, 90)),
            gm(1920),
        ]],
    );
    assert_eq!(
        row(&take, "2:2", 11),
        "channel 0  CC11 (expression controller)  reset at bar 2 beat 1 (General MIDI System On)"
    );
    assert_eq!(
        row(&take, "2:2", 7),
        "channel 0  CC7 (channel volume)          reset at bar 2 beat 1 (General MIDI System On)"
    );
    let listing = json(&["inspect", take.to_str().unwrap(), "--bars", "2:2", "--json"]);
    for number in [7, 11] {
        let held = controller(&listing, 0, number);
        assert_eq!(held["value"], json!({"kind":"reset","at":1920}));
        assert_eq!(
            held["reset_sources"],
            json!([{"at":1920,"sources":["gm_system_on"]}])
        );
    }
}

#[test]
fn a_cc121_keeps_its_name_and_leaves_volume_in_force_where_a_gm_system_on_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let take = take(
        dir.path(),
        "cc121.mid",
        &[vec![
            (0, control(0, 11, 100)),
            (0, control(0, 7, 90)),
            (1920, reset(0)),
        ]],
    );
    assert_eq!(
        row(&take, "2:2", 11),
        "channel 0  CC11 (expression controller)  reset at bar 2 beat 1 (Reset All Controllers)"
    );
    assert!(row(&take, "2:2", 7).ends_with("  90"));
    let listing = json(&["inspect", take.to_str().unwrap(), "--bars", "2:2", "--json"]);
    assert_eq!(
        controller(&listing, 0, 11)["reset_sources"],
        json!([{"at":1920,"sources":["reset_all_controllers"]}])
    );
    assert!(controller(&listing, 0, 7)
        .as_object()
        .unwrap()
        .get("reset_sources")
        .is_none());
}

#[test]
fn each_reset_in_a_passage_is_named_by_what_sent_it() {
    let dir = tempfile::tempdir().unwrap();
    let take = take(
        dir.path(),
        "both.mid",
        &[vec![
            (0, control(0, 11, 100)),
            (1920, reset(0)),
            (2400, control(0, 11, 80)),
            gm(3840),
        ]],
    );
    assert_eq!(
        row(&take, "1:3", 11),
        "channel 0  CC11 (expression controller)  100  \
         peak 100 at bar 1 beat 1, reset at bar 2 beat 1 (Reset All Controllers), \
         lowest 80 at bar 2 beat 2, reset at bar 3 beat 1 (General MIDI System On)"
    );
}

#[test]
fn a_reset_sent_by_both_at_one_place_is_named_for_both() {
    let dir = tempfile::tempdir().unwrap();
    let both = "channel 0  CC11 (expression controller)  \
                reset at bar 2 beat 1 (Reset All Controllers and General MIDI System On)";
    let across_tracks = take(
        dir.path(),
        "across.mid",
        &[
            vec![(0, control(0, 11, 100)), (1920, reset(0))],
            vec![gm(1920)],
        ],
    );
    assert_eq!(row(&across_tracks, "2:2", 11), both);
    let one_track = take(
        dir.path(),
        "one.mid",
        &[vec![(0, control(0, 11, 100)), (1920, reset(0)), gm(1920)]],
    );
    assert_eq!(row(&one_track, "2:2", 11), both);
    let listing = json(&[
        "inspect",
        across_tracks.to_str().unwrap(),
        "--bars",
        "2:2",
        "--json",
    ]);
    assert_eq!(
        controller(&listing, 0, 11)["reset_sources"],
        json!([{"at":1920,"sources":["reset_all_controllers","gm_system_on"]}])
    );
}

#[test]
fn a_statement_after_the_reset_at_its_own_place_leaves_no_reset_to_name() {
    let dir = tempfile::tempdir().unwrap();
    let take = take(
        dir.path(),
        "restated.mid",
        &[vec![
            (0, control(0, 11, 100)),
            gm(1920),
            (1920, control(0, 11, 70)),
        ]],
    );
    assert_eq!(
        row(&take, "2:2", 11),
        "channel 0  CC11 (expression controller)  70"
    );
}

/// Two Takes that differ by one reset, said on a span: the side that has the
/// reset names what sent it, and a comparison does not tell a GM System On from
/// a CC121 (#63: two resets agree wherever each was sent).
#[test]
fn diff_names_the_source_of_a_reset_on_its_side_and_never_compares_it() {
    let dir = tempfile::tempdir().unwrap();
    let plain = take(dir.path(), "plain.mid", &[vec![(0, control(0, 11, 100))]]);
    let by_gm = take(
        dir.path(),
        "by-gm.mid",
        &[vec![(0, control(0, 11, 100)), gm(1920)]],
    );
    let by_cc121 = take(
        dir.path(),
        "by-cc121.mid",
        &[vec![(0, control(0, 11, 100)), (1920, reset(0))]],
    );
    let said = |after: &Path| {
        common::human_output(&["diff", plain.to_str().unwrap(), after.to_str().unwrap()])
    };
    let by_gm_said = said(&by_gm);
    assert!(
        by_gm_said.contains("100 -> reset at bar 2 beat 1 (General MIDI System On)"),
        "{by_gm_said}"
    );
    let by_cc121_said = said(&by_cc121);
    assert!(
        by_cc121_said.contains("100 -> reset at bar 2 beat 1 (Reset All Controllers)"),
        "{by_cc121_said}"
    );
    let json = json(&[
        "diff",
        plain.to_str().unwrap(),
        by_gm.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        json["controllers"][0]["after"]["reset_sources"],
        json!([{"at":1920,"sources":["gm_system_on"]}])
    );
    assert!(json["controllers"][0]["before"]
        .as_object()
        .unwrap()
        .get("reset_sources")
        .is_none());
    let same = common::human_output(&["diff", by_gm.to_str().unwrap(), by_cc121.to_str().unwrap()]);
    assert!(!same.contains("controller "), "{same}");
}

/// Where one side is unranked, both readings are said, and a side that reads as
/// a reset still names what sent it.
#[test]
fn a_candidate_difference_names_the_source_of_the_reset_a_side_reads_as() {
    let dir = tempfile::tempdir().unwrap();
    let said =
        |name, tracks: &[Vec<(u32, TrackEventKind<'static>)>]| take(dir.path(), name, tracks);
    let unranked = said(
        "unranked.mid",
        &[
            vec![(0, control(0, 11, 100)), (1920, control(0, 11, 50))],
            vec![(1920, reset(0))],
        ],
    );
    for (name, events, source, named) in [
        (
            "by-gm.mid",
            vec![(0, control(0, 11, 100)), gm(1920)],
            "gm_system_on",
            "General MIDI System On",
        ),
        (
            "by-cc121.mid",
            vec![(0, control(0, 11, 100)), (1920, reset(0))],
            "reset_all_controllers",
            "Reset All Controllers",
        ),
    ] {
        let reset_side = said(name, &[events]);
        let payload = json(&[
            "diff",
            reset_side.to_str().unwrap(),
            unranked.to_str().unwrap(),
            "--json",
        ]);
        let item = &payload["controller_candidate_differences"][0];
        assert_eq!(item["before"], json!({"kind":"reset","at":1920}));
        assert_eq!(item["before_reset_sources"], json!([source]));
        assert!(item
            .as_object()
            .unwrap()
            .get("after_reset_sources")
            .is_none());
        let human = common::human_output(&[
            "diff",
            reset_side.to_str().unwrap(),
            unranked.to_str().unwrap(),
        ]);
        assert!(
            human.contains(&format!(
                "before reset at bar 2 beat 1 ({named}) -> after indeterminate"
            )),
            "{human}"
        );
    }
}
