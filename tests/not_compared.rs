//! `mid diff` names the content it did not compare — #62, under ADR-0009.
//!
//! `no differences` is the strongest sentence `mid` prints, and it was printed
//! about Takes that differ in content `diff` never looks at. What is tested here
//! is that it is now printed only where it is true, and that everywhere else the
//! kinds that differ are named instead.
//!
//! The kinds are not written down in this file. They are read out of
//! `battuta::Uncompared`, the type that decides them, through `serde` naming
//! every variant it would have accepted — the way `tests/contract.rs` reads the
//! Edit kinds. What is written here is one example Take per kind, and a kind
//! without one fails `every_kind_not_compared_is_named_rather_than_no_differences`,
//! so a kind added to the type cannot go untested, and a kind `diff` starts
//! comparing fails the same test until it leaves the type.
//!
//! Each event-kind example is `fixtures/expressive.mid` with one event added or changed,
//! as the reproductions in #62 build them. The expected counts are literals over
//! that fixture, which `tests/common/mod.rs` describes: one time signature on
//! track 0, one channel mode message (CC123 on track 2), twelve notes each
//! released by a note-off, four tracks each ending at its last event, and none
//! of the rest. The independent sequence example uses an unchanged Format 2 Take.

mod common;

use common::mid;

use midly::num::{u4, u7};
use midly::{MetaMessage, MidiMessage, TrackEventKind};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The kinds `diff` does not compare, from the type that decides them.
fn kinds() -> Vec<String> {
    let refusal = serde_json::from_str::<battuta::Uncompared>(r#""""#)
        .expect_err("an empty name is not a kind")
        .to_string();
    let (_, listed) = refusal
        .split_once("expected one of ")
        .expect("serde names the variants it would have taken");
    listed
        .split(&[',', ' '][..])
        .filter_map(|word| word.trim().strip_prefix('`'))
        .filter_map(|word| word.split('`').next())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// A Take's events with absolute Ticks, one list per track.
type Tracks<'a> = Vec<Vec<(u32, TrackEventKind<'a>)>>;

/// Put an event on a track at a Tick: after anything already there, before the
/// end of track. A SysEx goes before them instead, as a setup message would. An
/// event past the end of track moves the end to it, so that the end stays last.
fn add<'a>(tracks: &mut Tracks<'a>, track: usize, tick: u32, kind: TrackEventKind<'a>) {
    let events = &mut tracks[track];
    let (end, _) = events.pop().expect("a track has an end");
    let at = if matches!(kind, TrackEventKind::SysEx(_)) {
        events.iter().position(|&(t, _)| t >= tick)
    } else {
        events.iter().position(|&(t, _)| t > tick)
    }
    .unwrap_or(events.len());
    events.insert(at, (tick, kind));
    events.push((end.max(tick), TrackEventKind::Meta(MetaMessage::EndOfTrack)));
}

fn on_channel_0(message: MidiMessage) -> TrackEventKind<'static> {
    TrackEventKind::Midi {
        channel: u4::new(0),
        message,
    }
}

/// A fixture changed by `change`, written to `dir/name.mid`.
fn fixture_with(input: &str, dir: &Path, name: &str, change: impl FnOnce(&mut Tracks)) -> PathBuf {
    let bytes = std::fs::read(input).expect("the fixture is readable");
    let smf = midly::Smf::parse(&bytes).expect("the fixture parses");
    let mut tracks: Tracks = smf
        .tracks
        .iter()
        .map(|track| {
            let mut tick = 0;
            track
                .iter()
                .map(|event| {
                    tick += event.delta.as_int();
                    (tick, event.kind)
                })
                .collect()
        })
        .collect();
    change(&mut tracks);
    save_take(dir.join(format!("{name}.mid")), smf.header, tracks)
}

fn save_take(path: PathBuf, header: midly::Header, tracks: Tracks<'_>) -> PathBuf {
    let tracks = tracks
        .into_iter()
        .map(|events| {
            let mut previous = 0;
            events
                .into_iter()
                .map(|(tick, kind)| {
                    let delta = midly::num::u28::new(tick - previous);
                    previous = tick;
                    midly::TrackEvent { delta, kind }
                })
                .collect()
        })
        .collect();
    midly::Smf { header, tracks }
        .save(&path)
        .expect("the Take is written");
    path
}

/// One kind's example: what the human output calls it, how much of it is
/// counted, and the change that makes the after Take.
struct Example {
    words: &'static str,
    count: Count,
    change: fn(&mut Tracks),
}

/// How much of a kind is counted, in the unit the kind is counted in.
enum Count {
    /// How many events of it each Take holds.
    Events(usize, usize),
    /// How many written state statements each Take holds on independent timelines.
    WrittenState(usize, usize),
    /// How many matched notes differ in it.
    NotesDiffering(usize),
}

impl Count {
    fn json(&self, kind: &str) -> Value {
        match *self {
            Count::Events(before, after) | Count::WrittenState(before, after) => {
                json!({ "kind": kind, "before": before, "after": after })
            }
            Count::NotesDiffering(notes) => json!({ "kind": kind, "notes_differing": notes }),
        }
    }

    fn said(&self) -> String {
        match *self {
            Count::Events(before, after) => format!("before {before}, after {after}"),
            Count::WrittenState(before, after) => {
                format!("before {before}, after {after} written Time Signature, Tempo and channel-state events")
            }
            Count::NotesDiffering(1) => "1 matched note differs".to_string(),
            Count::NotesDiffering(notes) => format!("{notes} matched notes differ"),
        }
    }
}

/// The example for a kind, by the name the type gives it. `None` is a kind this
/// file has no example for, which is a failure, not a skip.
fn example(kind: &str) -> Option<Example> {
    let example = |words, before, after, change| {
        Some(Example {
            words,
            count: Count::Events(before, after),
            change,
        })
    };
    match kind {
        // `FF 58 04 04 02 18 08` on track 0 at Tick 2880. Track 0's end moves
        // with it, to the new last event.
        "time_signature" => example("time signature", 1, 2, |tracks| {
            add(
                tracks,
                0,
                2880,
                TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
            )
        }),
        // `D0 40` on track 1 at Tick 1440.
        "channel_pressure" => example("channel pressure", 0, 1, |tracks| {
            add(
                tracks,
                1,
                1440,
                on_channel_0(MidiMessage::ChannelAftertouch { vel: u7::new(64) }),
            )
        }),
        // `A0 47 40` on track 1 at Tick 1440.
        "polyphonic_key_pressure" => example("polyphonic key pressure", 0, 1, |tracks| {
            add(
                tracks,
                1,
                1440,
                on_channel_0(MidiMessage::Aftertouch {
                    key: u7::new(71),
                    vel: u7::new(64),
                }),
            )
        }),
        // `B0 7B 00`, All Notes Off, on track 1 at Tick 3000. The fixture's
        // own CC123 is the one before. Not #62's own reproduction, a Reset All
        // Controllers at the same place: since #63 that reset is also read as
        // ending the CC11 channel 0 holds, which is a determinate Controller
        // difference, while the event itself stays disclosed here.
        "channel_mode" => example("channel mode message", 1, 2, |tracks| {
            add(
                tracks,
                1,
                3000,
                on_channel_0(MidiMessage::Controller {
                    controller: u7::new(123),
                    value: u7::new(0),
                }),
            )
        }),
        // Device-addressed GM System On on track 0 at Tick 0 (#158).
        "sysex" => example("SysEx", 0, 1, |tracks| {
            add(
                tracks,
                0,
                0,
                TrackEventKind::SysEx(&[0x7E, 0x10, 0x09, 0x01, 0xF7]),
            )
        }),
        // `FF 59 02 02 00`, two sharps, major, on track 0 at Tick 0.
        "key_signature" => example("key signature", 0, 1, |tracks| {
            add(
                tracks,
                0,
                0,
                TrackEventKind::Meta(MetaMessage::KeySignature(2, false)),
            )
        }),
        // `FF 05 02 6C 61`, the lyric `la`, on track 1 at Tick 0.
        "lyric" => example("lyric", 0, 1, |tracks| {
            add(
                tracks,
                1,
                0,
                TrackEventKind::Meta(MetaMessage::Lyric(b"la")),
            )
        }),
        // `FF 01 02 68 69`, the text `hi`, on track 1 at Tick 0.
        "text" => example("text", 0, 1, |tracks| {
            add(tracks, 1, 0, TrackEventKind::Meta(MetaMessage::Text(b"hi")))
        }),
        // `FF 03 06 56 69 6F 6C 69 6E`, the track name `Violin`, on track 1 at
        // Tick 0.
        "track_name" => example("track name", 0, 1, |tracks| {
            add(
                tracks,
                1,
                0,
                TrackEventKind::Meta(MetaMessage::TrackName(b"Violin")),
            )
        }),
        // Track 1's first note-off, `80 45 00` at Tick 1440, given a release
        // velocity: `80 45 40`. One matched note now differs in it.
        "release_velocity" => Some(Example {
            words: "release velocity",
            count: Count::NotesDiffering(1),
            change: |tracks| {
                let (_, kind) = tracks[1]
                    .iter_mut()
                    .find(|(tick, kind)| {
                        *tick == 1440
                            && matches!(
                                kind,
                                TrackEventKind::Midi {
                                    message: MidiMessage::NoteOff { .. },
                                    ..
                                }
                            )
                    })
                    .expect("track 1 releases a note at Tick 1440");
                *kind = on_channel_0(MidiMessage::NoteOff {
                    key: u7::new(69),
                    vel: u7::new(64),
                });
            },
        }),
        "unpaired_release" => example("unpaired release", 0, 1, |tracks| {
            add(tracks, 2, 240, common::release(240, 69).1);
        }),
        // The conductor track ends a beat after its last event, within the
        // Take's total length of 5760 Ticks.
        "end_of_track" => example("end of track", 0, 1, |tracks| {
            let (tick, _) = tracks[0].last_mut().expect("track 0 has an end");
            *tick += 480;
        }),
        "premature_end_of_track" => example("premature end of track", 0, 1, |tracks| {
            add(tracks, 0, 0, TrackEventKind::Meta(MetaMessage::EndOfTrack));
        }),
        // `FF 21 01 00`, a MIDI port, on track 1 at Tick 0.
        "other" => example("other event", 0, 1, |tracks| {
            add(
                tracks,
                1,
                0,
                TrackEventKind::Meta(MetaMessage::MidiPort(u7::new(0))),
            )
        }),
        _ => None,
    }
}

/// Every list in a diff's payload that holds a determinate difference.
const DETERMINATE: [&str; 8] = [
    "added",
    "removed",
    "changed",
    "programs",
    "controllers",
    "rank_disagreements",
    "tempos",
    "bends",
];

fn diff_json(before: &str, after: &Path) -> Value {
    serde_json::from_str(&common::json_output(&[
        "diff",
        before,
        after.to_str().expect("a path"),
        "--json",
    ]))
    .expect("diff --json is JSON")
}

fn track_end(tick: u32) -> (u32, TrackEventKind<'static>) {
    (tick, TrackEventKind::Meta(MetaMessage::EndOfTrack))
}

#[test]
fn a_valid_track_end_is_compared_at_its_absolute_tick() {
    let dir = tempfile::tempdir().unwrap();
    let take = |name, events| {
        save_take(
            dir.path().join(name),
            midly::Header::new(midly::Format::Parallel, midly::Timing::Metrical(480.into())),
            vec![events, vec![track_end(160)]],
        )
    };
    let quiet_tail = take("tail.mid", vec![common::tempo(0, 500_000), track_end(80)]);
    let restated = take(
        "restated.mid",
        vec![
            common::tempo(0, 500_000),
            common::tempo(80, 500_000),
            track_end(80),
        ],
    );
    let moved = take(
        "moved.mid",
        vec![
            common::tempo(0, 500_000),
            common::tempo(100, 500_000),
            track_end(100),
        ],
    );
    for (before, after) in [
        (&quiet_tail, &quiet_tail),
        (&quiet_tail, &restated),
        (&restated, &quiet_tail),
    ] {
        assert_eq!(
            diff_json(before.to_str().unwrap(), after)["not_compared"],
            json!([])
        );
        assert_eq!(
            common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()])
                .trim(),
            "no differences"
        );
    }
    for (before, after, old_tick, new_tick, old_count, new_count) in [
        (&quiet_tail, &moved, 80, 100, 2, 1),
        (&moved, &quiet_tail, 100, 80, 1, 2),
    ] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert!(diff["length_ticks"].is_null(), "{diff}");
        assert_eq!(
            diff["not_compared"],
            json!([{
                "kind": "end_of_track", "before": old_count, "after": new_count,
                "locations": [{"track": 0, "before_track_names": [], "after_track_names": [],
                    "before_tick": old_tick, "after_tick": new_tick}]
            }])
        );
        let human =
            common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]);
        assert!(
            human.contains(&format!(
                "end of track on track 0 (before Tick {old_tick}, after Tick {new_tick})"
            )),
            "{human}"
        );
    }

    let note_ends = |name, end| {
        take(
            name,
            vec![
                common::strike(10, 60),
                common::release(end, 60),
                track_end(end),
            ],
        )
    };
    let shorter = note_ends("shorter.mid", 20);
    let longer = note_ends("longer.mid", 30);
    for (before, after) in [(&shorter, &longer), (&longer, &shorter)] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert_eq!(diff["changed"][0]["changes"], json!(["duration"]));
        assert_eq!(diff["not_compared"], json!([]));
    }
}

#[test]
fn a_trailing_end_differs_from_a_missing_end_on_the_same_track() {
    let dir = tempfile::tempdir().unwrap();
    let mut notes = vec![common::strike(10, 60), common::release(20, 60)];
    let take = |name, events| {
        save_take(
            dir.path().join(name),
            midly::Header::new(midly::Format::Parallel, midly::Timing::Metrical(480.into())),
            vec![events, vec![track_end(160)]],
        )
    };
    let missing = take("missing.mid", notes.clone());
    notes.push(track_end(80));
    let trailing = take("trailing.mid", notes);

    for (before, after, before_tick, after_tick) in [
        (&trailing, &missing, Some(80), None),
        (&missing, &trailing, None, Some(80)),
    ] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert!(diff["length_ticks"].is_null(), "{diff}");
        assert_eq!(
            diff["not_compared"],
            json!([{
                "kind": "end_of_track", "before": 1 + usize::from(before_tick.is_some()),
                "after": 1 + usize::from(after_tick.is_some()),
                "locations": [{"track": 0, "before_track_names": [], "after_track_names": [],
                    "before_tick": before_tick, "after_tick": after_tick}]
            }])
        );
    }
}

#[test]
fn a_premature_track_end_is_reported_on_each_side_that_writes_it() {
    let dir = tempfile::tempdir().unwrap();
    let original = Path::new(common::FIXTURE);
    let early_end = |name, tick| {
        fixture_with(common::FIXTURE, dir.path(), name, |tracks| {
            add(
                tracks,
                2,
                tick,
                TrackEventKind::Meta(MetaMessage::EndOfTrack),
            );
        })
    };
    let at_release = early_end("at-release", 475);
    let after_release = early_end("after-release", 476);
    for (before, after, before_tick, after_tick) in [
        (original, at_release.as_path(), None, Some(475)),
        (at_release.as_path(), original, Some(475), None),
        (original, after_release.as_path(), None, Some(476)),
        (after_release.as_path(), original, Some(476), None),
        (
            at_release.as_path(),
            at_release.as_path(),
            Some(475),
            Some(475),
        ),
    ] {
        let diff = diff_json(before.to_str().unwrap(), after);
        let premature =
            |tick: Option<u32>| tick.map(|tick| json!({"tick": tick, "events_after": 47}));
        assert_eq!(
            diff["not_compared"],
            json!([{
                "kind": "premature_end_of_track", "before": usize::from(before_tick.is_some()),
                "after": usize::from(after_tick.is_some()),
                "locations": [{"track": 2, "before_track_names": [], "after_track_names": [],
                    "before": premature(before_tick), "after": premature(after_tick)}]
            }])
        );
        for field in ["added", "removed", "changed"] {
            assert_eq!(diff[field], json!([]), "{field}");
        }
        let human =
            common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]);
        for (side, tick) in [("before", before_tick), ("after", after_tick)] {
            if let Some(tick) = tick {
                assert!(human.contains(&format!("premature end of track on {side} track 2 at Tick {tick} (47 events follow)")), "{human}");
            }
        }
    }

    let cropped = fixture_with(common::FIXTURE, dir.path(), "cropped", |tracks| {
        tracks[2].retain(|&(tick, _)| tick <= 475);
        tracks[2].push(track_end(475));
    });
    let diff = diff_json(common::FIXTURE, &cropped);
    assert_eq!(diff["removed"].as_array().unwrap().len(), 23);
    assert_eq!(
        diff["not_compared"],
        json!([{
            "kind": "end_of_track", "before": 3, "after": 2,
            "locations": [{"track": 2, "before_track_names": [], "after_track_names": [],
                "before_tick": 11516, "after_tick": 475}]
        }])
    );
}

fn portamento_control_takes(dir: &Path) -> [PathBuf; 3] {
    let c = common::strike(10, 60);
    let e = common::strike(10, 64);
    let portamento = common::control_change(10, 84, 48);
    [
        ("between.mid", [c, portamento, e]),
        ("first.mid", [portamento, c, e]),
        ("reversed.mid", [e, portamento, c]),
    ]
    .map(|(name, order)| portamento_control_take(dir, name, order.into()))
}

fn portamento_control_take(
    dir: &Path,
    name: &str,
    mut events: Vec<(u32, TrackEventKind<'static>)>,
) -> PathBuf {
    events.extend([
        common::release(20, 60),
        common::release(20, 64),
        track_end(20),
    ]);
    save_take(
        dir.join(name),
        midly::Header::new(
            midly::Format::SingleTrack,
            midly::Timing::Metrical(480.into()),
        ),
        vec![events],
    )
}

#[test]
fn cc84_written_in_a_different_order_is_disclosed_without_reading_its_effect() {
    let dir = tempfile::tempdir().unwrap();
    let [between, first, reversed] = portamento_control_takes(dir.path());
    for (before, after) in [
        (&between, &first),
        (&first, &between),
        (&between, &reversed),
        (&reversed, &between),
    ] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert_eq!(
            diff["not_compared"],
            json!([{
                "kind": "message_context", "before": 1, "after": 1,
                "locations": [{"track": 0, "before_track_names": [], "after_track_names": [], "tick": 10}]
            }])
        );
        for field in DETERMINATE {
            assert_eq!(diff[field], json!([]), "{field}");
        }
        let human =
            common::human_output(&["diff", before.to_str().unwrap(), after.to_str().unwrap()]);
        assert!(
            human.contains("not compared: MIDI messages in context (before 1, after 1)"),
            "{human}"
        );
        assert!(
            human.contains("message placement differs on track 0 at Tick 10"),
            "{human}"
        );
    }
    assert_eq!(
        diff_json(between.to_str().unwrap(), &between)["not_compared"],
        json!([])
    );
}

fn message_context(report: &Value) -> Option<&Value> {
    report["not_compared"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["kind"] == "message_context")
}

#[test]
fn a_cc84_value_change_can_keep_or_reverse_its_written_order() {
    let dir = tempfile::tempdir().unwrap();
    let strike = |key: u8, velocity: u8| {
        (
            10,
            on_channel_0(MidiMessage::NoteOn {
                key: key.into(),
                vel: velocity.into(),
            }),
        )
    };
    let c = strike(60, 80);
    let e = strike(64, 80);
    let original = common::control_change(10, 84, 48);
    let changed = common::control_change(10, 84, 50);
    let take = |name, events| portamento_control_take(dir.path(), name, events);
    let before = take("before.mid", vec![c, original, e]);
    let value_only = take("value-only.mid", vec![c, changed, e]);
    let reversed = take("reversed.mid", vec![e, changed, c]);
    let louder_c = strike(60, 81);
    let louder_e = strike(64, 81);
    let louder = take("louder.mid", vec![louder_c, changed, louder_e]);
    let louder_reversed = take("louder-reversed.mid", vec![louder_e, changed, louder_c]);
    let adjacent = take("adjacent.mid", vec![c, original, changed, e]);
    let adjacent_reversed = take("adjacent-reversed.mid", vec![c, changed, original, e]);

    for (before, after, count) in [
        (&before, &reversed, 1),
        (&before, &louder_reversed, 1),
        (&adjacent, &adjacent_reversed, 2),
    ] {
        for (before, after) in [(before, after), (after, before)] {
            let diff = diff_json(before.to_str().unwrap(), after);
            assert_eq!(
                message_context(&diff),
                Some(&json!({
                    "kind": "message_context", "before": count, "after": count,
                    "locations": [{"track": 0, "before_track_names": [],
                        "after_track_names": [], "tick": 10}]
                })),
                "{diff}"
            );
        }
    }
    for after in [&value_only, &louder] {
        for (before, after) in [(&before, after), (after, &before)] {
            let diff = diff_json(before.to_str().unwrap(), after);
            assert!(message_context(&diff).is_none(), "{diff}");
        }
    }
}

#[test]
fn the_listed_messages_are_disclosed_when_their_track_or_tick_changes() {
    let dir = tempfile::tempdir().unwrap();
    let take = |name, track: usize, tick, number| {
        let mut tracks = vec![vec![track_end(40)]; 2];
        tracks[track].insert(0, common::control_change(tick, number, 0));
        save_take(
            dir.path().join(name),
            midly::Header::new(midly::Format::Parallel, midly::Timing::Metrical(480.into())),
            tracks,
        )
    };
    for number in [
        6, 38, 96, 97, 98, 99, 100, 101, 84, 88, 120, 121, 122, 123, 124, 125, 126, 127,
    ] {
        let original = take("original.mid", 0, 10, number);
        let moved = take("moved.mid", 0, 12, number);
        let moved_track = take("moved-track.mid", 1, 10, number);
        for (before, after, track, tick) in [
            (&original, &moved, 0, 12),
            (&moved, &original, 0, 12),
            (&original, &moved_track, 1, 10),
            (&moved_track, &original, 1, 10),
        ] {
            let diff = diff_json(before.to_str().unwrap(), after);
            assert_eq!(
                message_context(&diff),
                Some(&json!({
                    "kind": "message_context", "before": 1, "after": 1,
                    "locations": [
                        {"track": 0, "before_track_names": [], "after_track_names": [], "tick": 10},
                        {"track": track, "before_track_names": [], "after_track_names": [], "tick": tick}
                    ]
                })),
                "CC{number}: {diff}"
            );
        }
    }
}

#[test]
fn other_written_changes_leave_message_placement_undisclosed() {
    let dir = tempfile::tempdir().unwrap();
    let take = |name, mut channel_events: Vec<_>| {
        channel_events.extend([
            common::strike(10, 60),
            common::release(20, 60),
            track_end(20),
        ]);
        save_take(
            dir.path().join(name),
            midly::Header::new(
                midly::Format::SingleTrack,
                midly::Timing::Metrical(480.into()),
            ),
            vec![channel_events],
        )
    };
    let left = take(
        "left.mid",
        vec![
            common::control_change(3, 11, 40),
            common::control_change(5, 84, 48),
        ],
    );
    let right = take(
        "right.mid",
        vec![
            common::control_change(4, 11, 40),
            common::control_change(5, 84, 50),
        ],
    );
    let left_bank = vec![
        common::control_change(0, 0, 0),
        common::control_change(0, 32, 0),
        common::program_change(0, 0),
        common::control_change(5, 0, 1),
    ];
    let mut right_bank = left_bank.clone();
    right_bank.push(common::program_change(6, 0));
    let left_bank = take("left-bank.mid", left_bank);
    let right_bank = take("right-bank.mid", right_bank);
    for (before, after) in [
        (&left, &right),
        (&right, &left),
        (&left_bank, &right_bank),
        (&right_bank, &left_bank),
    ] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert!(message_context(&diff).is_none(), "{diff}");
    }
}

fn two_independent_sequences(dir: &Path) -> PathBuf {
    use midly::{Format, Header, Smf, Timing, TrackEvent};

    let path = dir.join("independent.mid");
    let end = TrackEvent {
        delta: 120.into(),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    };
    Smf {
        header: Header::new(Format::Sequential, Timing::Metrical(480.into())),
        tracks: vec![
            vec![
                TrackEvent {
                    delta: 0.into(),
                    kind: TrackEventKind::Meta(MetaMessage::Tempo(500_000.into())),
                },
                end,
            ],
            vec![end],
        ],
    }
    .save(&path)
    .unwrap();
    path
}

#[test]
fn serde_gives_up_every_kind_not_compared() {
    let kinds = kinds();
    // Not a count and not a list, for `tests/contract.rs`'s reason: only that
    // the reading worked, so a `serde` whose wording changed fails here rather
    // than leaving the test below checking nothing.
    assert!(kinds.len() > 1, "read no kinds out of serde: {kinds:?}");
    assert!(
        kinds
            .iter()
            .all(|kind| kind.chars().all(|c| c.is_ascii_lowercase() || c == '_')),
        "read something that is not a kind: {kinds:?}"
    );
}

/// Each of #62's reproductions, and one for every other kind the type names:
/// the after Take differs from the fixture in that kind alone, and the diff
/// says so by name instead of saying `no differences`.
///
/// Both directions of the list's drift fail here. A kind with no example fails
/// on the `expect`. A kind `diff` has started comparing fails on the empty
/// determinate lists, because its example now produces a difference.
#[test]
fn every_kind_not_compared_is_named_rather_than_no_differences() {
    let dir = tempfile::tempdir().expect("temp dir");
    for kind in kinds() {
        let (before, take, words, count) = if kind == "held_key_order" {
            let (before, take) = held_key_order_takes(dir.path());
            (
                before,
                take,
                "held-key release and strike order",
                Count::Events(1, 1),
            )
        } else if kind == "damper_lift" {
            let before = damper_lift_take(&dir.path().join("damper-before.mid"), 360, None, 960);
            let take = damper_lift_take(&dir.path().join("damper-after.mid"), 360, Some(960), 960);
            (before, take, "damper lift", Count::Events(0, 1))
        } else if kind == "sostenuto_lift" {
            let before =
                pedal_lift_take(&dir.path().join("sostenuto-before.mid"), 66, 360, None, 960);
            let take = pedal_lift_take(
                &dir.path().join("sostenuto-after.mid"),
                66,
                360,
                Some(960),
                960,
            );
            (before, take, "sostenuto lift", Count::Events(0, 1))
        } else if kind == "message_context" {
            let [before, take, _] = portamento_control_takes(dir.path());
            (
                before,
                take,
                "MIDI messages in context",
                Count::Events(1, 1),
            )
        } else if kind == "independent_sequences" {
            let same = two_independent_sequences(dir.path());
            (
                same.clone(),
                same,
                "shared state, Rank, Bars and Elapsed time for independent sequences",
                Count::WrittenState(1, 1),
            )
        } else {
            let Example {
                words,
                count,
                change,
            } = example(&kind)
                .unwrap_or_else(|| panic!("`{kind}` is not compared and has no example here"));
            let take = fixture_with(common::EXPRESSIVE, dir.path(), &kind, change);
            (PathBuf::from(common::EXPRESSIVE), take, words, count)
        };
        let before = before.to_str().expect("a path");

        let mut diff = diff_json(before, &take);
        for field in DETERMINATE {
            assert_eq!(
                diff[field],
                json!([]),
                "`{kind}` alone made a determinate difference in `{field}`, so it is compared"
            );
        }
        for summary in diff["not_compared"].as_array_mut().unwrap() {
            summary.as_object_mut().unwrap().remove("locations");
        }
        let mut expected = vec![count.json(&kind)];
        let mut summary = format!("{words} ({})", count.said());
        if kind == "channel_mode" {
            expected.push(Count::Events(1, 2).json("message_context"));
            summary.push_str(", MIDI messages in context (before 1, after 2)");
        }
        assert_eq!(
            diff["not_compared"],
            json!(expected),
            "`{kind}` is not disclosed as it should be"
        );

        let prefix = if kind == "damper_lift" || kind == "sostenuto_lift" {
            ""
        } else {
            "no determinate differences; "
        };
        assert_eq!(
            common::human_output(&["diff", before, take.to_str().expect("a path")])
                .lines()
                .next()
                .expect("a summary"),
            format!("{prefix}not compared: {summary}"),
            "`{kind}`"
        );
    }
}

#[test]
fn cross_track_release_is_disclosed_separately_from_a_note_duration_change() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = fixture_with(common::ORCHESTRATED, dir.path(), "named", |tracks| {
        add(
            tracks,
            2,
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(b"Viola")),
        );
        add(
            tracks,
            2,
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(b"Vla")),
        );
    });
    let before = before.to_str().expect("a path");
    let added = fixture_with(before, dir.path(), "added", |tracks| {
        let (tick, release) = common::release(240, 69);
        add(tracks, 2, tick, release);
    });
    let resized = fixture_with(before, dir.path(), "resized", |tracks| {
        let event = tracks[1]
            .iter_mut()
            .find(|event| {
                event.0 == 480
                    && matches!(
                        event.1,
                        TrackEventKind::Midi {
                            message: MidiMessage::NoteOff { key, .. },
                            ..
                        } if key.as_int() == 69
                    )
            })
            .expect("the fixture releases A4 at Tick 480");
        event.0 = 240;
        tracks[1].sort_by_key(|event| event.0);
    });
    let added_diff = diff_json(before, &added);
    assert_eq!(
        added_diff["not_compared"],
        json!([{
            "kind": "unpaired_release", "before": 0, "after": 1,
            "locations": [{
                "track": 2, "tick": 240, "channel": 0, "before": 0, "after": 1,
                "before_track_names": ["Viola", "Vla"], "after_track_names": ["Viola", "Vla"],
                "message": { "kind": "note_off", "pitch": 69, "velocity": 0 },
            }],
        }])
    );
    let human = common::human_output(&["diff", before, added.to_str().expect("a path")]);
    assert!(
        human
            .contains(r#"track 2 "Viola" "Vla", Tick 240, channel 0, NoteOff pitch 69 velocity 0"#),
        "{human}"
    );
    assert_eq!(added_diff["changed"], json!([]));
    let resized_diff = diff_json(before, &resized);
    assert_eq!(resized_diff["changed"][0]["after"]["duration"], 240);
    assert_eq!(resized_diff["not_compared"], json!([]));
    assert_eq!(
        diff_json(before, Path::new(before))["not_compared"],
        json!([])
    );
}

#[test]
fn removing_only_the_schubert_unpaired_releases_is_disclosed_in_both_directions() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = "fixtures/external/vienna4x22-schubert-d783-15.mid";
    let unmatched = [
        (37440, 58),
        (65900, 65),
        (75110, 64),
        (85970, 63),
        (132370, 64),
        (142200, 65),
        (193510, 58),
        (200890, 56),
        (235070, 51),
        (265920, 58),
    ];
    let trimmed = fixture_with(before, dir.path(), "trimmed", |tracks| {
        tracks[0].retain(|&(tick, kind)| {
            !matches!(
                kind,
                TrackEventKind::Midi { channel, message: MidiMessage::NoteOff { key, vel } }
                    if channel.as_int() == 0 && vel.as_int() == 64
                        && unmatched.contains(&(tick, key.as_int()))
            )
        });
    });
    for (left, right, before, after) in [
        (before, trimmed.as_path(), 10, 0),
        (trimmed.to_str().expect("a path"), Path::new(before), 0, 10),
    ] {
        let diff = diff_json(left, right);
        let locations: Vec<_> = unmatched
            .iter()
            .map(|&(tick, pitch)| {
                json!({
                    "track": 0, "tick": tick, "channel": 0,
                    "before_track_names": [], "after_track_names": [],
                    "before": usize::from(before != 0), "after": usize::from(after != 0),
                    "message": { "kind": "note_off", "pitch": pitch, "velocity": 64 },
                })
            })
            .collect();
        assert_eq!(
            diff["not_compared"],
            json!([{
                "kind": "unpaired_release", "before": before, "after": after,
                "locations": locations,
            }])
        );
        for field in DETERMINATE {
            assert_eq!(diff[field], json!([]));
        }
    }
}

#[test]
fn a_restatement_or_trailing_silence_can_lengthen_a_take() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::RESTATED;
    let restatement = fixture_with(before, dir.path(), "restatement", |tracks| {
        let (tick, tempo) = common::tempo(6240, 500_000);
        add(tracks, 0, tick, tempo);
    });
    let silence = fixture_with(before, dir.path(), "silence", |tracks| {
        tracks[0].last_mut().expect("a track end").0 = 6240;
    });
    for after in [&restatement, &silence] {
        let diff = diff_json(before, after);
        assert_eq!(
            diff["length_ticks"],
            json!({ "before": 4800, "after": 6240 })
        );
        assert_eq!(diff["tempos"], json!([]));
        let human = common::human_output(&["diff", before, after.to_str().expect("a path")]);
        assert!(human.contains("4800 -> 6240 Ticks"), "{human}");
    }
    assert_eq!(
        diff_json(before, Path::new(before))["length_ticks"],
        Value::Null
    );
}

/// `no differences` survives where it is true. The fixture holds kinds `diff`
/// does not compare — a time signature, a channel mode message, release
/// velocities — and a Take does not differ from itself in any of them.
#[test]
fn a_take_compared_with_itself_still_has_no_differences() {
    assert_eq!(
        common::human_output(&["diff", common::EXPRESSIVE, common::EXPRESSIVE]),
        "no differences\n"
    );
    let diff = diff_json(common::EXPRESSIVE, Path::new(common::EXPRESSIVE));
    assert_eq!(diff["not_compared"], json!([]));
}

fn held_key_order_takes(dir: &Path) -> (PathBuf, PathBuf) {
    let write = |name: &str, meeting: [(u32, u8, u8, u8); 2]| {
        common::build_note_event_take(
            &dir.join(name),
            &[vec![
                (0, 0x90, 60, 75),
                meeting[0],
                meeting[1],
                (20, 0x80, 60, 99),
            ]],
        )
    };
    let release = (10, 0x80, 60, 17);
    let strike = (10, 0x90, 60, 90);
    (
        write("held-release-first.mid", [release, strike]),
        write("held-strike-first.mid", [strike, release]),
    )
}

#[test]
fn swapping_a_held_keys_release_and_strike_is_disclosed_outside_rank() {
    let dir = tempfile::tempdir().unwrap();
    let (release_first, strike_first) = held_key_order_takes(dir.path());
    for (before, after) in [
        (&release_first, &strike_first),
        (&strike_first, &release_first),
    ] {
        let result = diff_json(before.to_str().unwrap(), after);
        assert_eq!(result["rank_disagreements"], json!([]));
        assert_eq!(
            result["not_compared"],
            json!([{
                "kind": "held_key_order", "before": 1, "after": 1,
                "locations": [{
                    "kind": "held_key_order", "track": 0, "tick": 10, "channel": 0, "pitch": 60,
                    "before_track_names": [], "after_track_names": []
                }]
            }])
        );
        mid()
            .arg("diff")
            .args([before, after])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "held-key release and strike order on track 0 at Tick 10, channel 0, pitch 60",
            ));
    }
    assert_eq!(
        diff_json(strike_first.to_str().unwrap(), &strike_first)["not_compared"],
        json!([])
    );
    let changed = common::build_note_event_take(
        &dir.path().join("new-velocity.mid"),
        &[vec![
            (0, 0x90, 60, 75),
            (10, 0x90, 60, 91),
            (10, 0x80, 60, 17),
            (20, 0x80, 60, 99),
        ]],
    );
    let result = diff_json(strike_first.to_str().unwrap(), &changed);
    assert_eq!(result["not_compared"], json!([]));
    assert_eq!(result["changed"][0]["after"]["velocity"], 91);
}

fn pedal_lift_take(
    path: &Path,
    pedal: u8,
    release: u32,
    lift: Option<u32>,
    repress: u32,
) -> PathBuf {
    use common::{control_change, strike};

    let mut events = vec![
        strike(120, 60),
        control_change(180, pedal, 127),
        common::release(release, 60),
    ];
    if let Some(lift) = lift {
        events.push(control_change(lift, pedal, 0));
    }
    events.extend([
        control_change(repress, pedal, 127),
        control_change(1800, pedal, 0),
    ]);
    events.sort_by_key(|event| event.0);
    common::build_state_tracks(path, &[events])
}

fn damper_lift_take(path: &Path, release: u32, lift: Option<u32>, repress: u32) -> PathBuf {
    pedal_lift_take(path, 64, release, lift, repress)
}

#[test]
fn a_same_tick_damper_lift_names_the_note_whose_sustain_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let before = damper_lift_take(&dir.path().join("restated.mid"), 360, None, 960);
    let after = damper_lift_take(&dir.path().join("same-tick.mid"), 360, Some(960), 960);
    let note = json!(["t0:c0:p60:s120:n0"]);
    for (left, right, added) in [(&before, &after, true), (&after, &before, false)] {
        let reading = diff_json(left.to_str().unwrap(), right);
        assert_eq!(reading["controllers"], json!([]));
        assert_eq!(reading["rank_disagreements"], json!([]));
        let lift = &reading["not_compared"][0];
        assert_eq!(lift["kind"], "damper_lift");
        assert_eq!(lift["before"], usize::from(!added));
        assert_eq!(lift["after"], usize::from(added));
        let location = &lift["locations"][0];
        assert_eq!(location["track"], 0);
        assert_eq!(location["channel"], 0);
        assert_eq!(location["tick"], 960);
        assert_eq!(
            location["before_notes"],
            if added { json!([]) } else { note.clone() }
        );
        assert_eq!(
            location["after_notes"],
            if added { note.clone() } else { json!([]) }
        );
        mid()
            .arg("diff")
            .args([left, right])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "damper lift on track 0 at Tick 960, channel 0",
            ))
            .stdout(predicates::str::contains("t0:c0:p60:s120:n0"));
    }
    assert_eq!(
        diff_json(after.to_str().unwrap(), &after)["not_compared"],
        json!([])
    );

    let split = damper_lift_take(&dir.path().join("one-tick.mid"), 360, Some(960), 961);
    let reading = diff_json(before.to_str().unwrap(), &split);
    assert_eq!(reading["not_compared"], json!([]));
    let change = &reading["controllers"][0];
    assert_eq!(change["controller"], 64);
    assert_eq!(change["from"], 960);
    assert_eq!(change["until"], 961);

    let held_base = damper_lift_take(&dir.path().join("held-restated.mid"), 1440, None, 960);
    let held_pulse = damper_lift_take(&dir.path().join("held-pulse.mid"), 1440, Some(960), 960);
    for (left, right) in [(&held_base, &held_pulse), (&held_pulse, &held_base)] {
        assert_eq!(
            common::human_output(&["diff", left.to_str().unwrap(), right.to_str().unwrap()]).trim(),
            "no differences"
        );
    }

    let restated = fixture_with(
        before.to_str().unwrap(),
        dir.path(),
        "plain-restatement",
        |tracks| {
            add(tracks, 0, 960, common::control_change(960, 64, 127).1);
        },
    );
    assert_eq!(
        diff_json(before.to_str().unwrap(), &restated)["not_compared"],
        json!([])
    );
}

/// A constructed Take: C4 struck at 120 and latched by CC66 at 180, released at
/// 360. The lift at 960 lets the note go, and the press after it does not
/// bring it back (#163).
#[test]
fn a_same_tick_sostenuto_lift_names_the_note_it_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let take = |name: &str, release, lift, repress| {
        pedal_lift_take(&dir.path().join(name), 66, release, lift, repress)
    };
    let before = take("restated.mid", 360, None, 960);
    let after = take("same-tick.mid", 360, Some(960), 960);
    let note = json!(["t0:c0:p60:s120:n0"]);
    for (left, right, added) in [(&before, &after, true), (&after, &before, false)] {
        let reading = diff_json(left.to_str().unwrap(), right);
        assert_eq!(reading["controllers"], json!([]));
        let lift = &reading["not_compared"][0];
        assert_eq!(lift["kind"], "sostenuto_lift");
        assert_eq!(lift["before"], usize::from(!added));
        assert_eq!(lift["after"], usize::from(added));
        let location = &lift["locations"][0];
        assert_eq!(location["track"], 0);
        assert_eq!(location["channel"], 0);
        assert_eq!(location["tick"], 960);
        assert_eq!(
            location["before_notes"],
            if added { json!([]) } else { note.clone() }
        );
        assert_eq!(
            location["after_notes"],
            if added { note.clone() } else { json!([]) }
        );
        mid()
            .arg("diff")
            .args([left, right])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "sostenuto lift on track 0 at Tick 960, channel 0",
            ))
            .stdout(predicates::str::contains("t0:c0:p60:s120:n0"));
    }

    // The lift one Tick earlier is a Controller difference, not a disclosure.
    let split = take("one-tick.mid", 360, Some(960), 961);
    let reading = diff_json(before.to_str().unwrap(), &split);
    assert_eq!(reading["not_compared"], json!([]));
    assert_eq!(reading["controllers"][0]["controller"], 66);
    assert_eq!(reading["controllers"][0]["from"], 960);
    assert_eq!(reading["controllers"][0]["until"], 961);

    // The key still down: the lift changes nothing.
    let held_base = take("held-restated.mid", 1440, None, 960);
    let held_pulse = take("held-pulse.mid", 1440, Some(960), 960);
    for (left, right) in [(&held_base, &held_pulse), (&held_pulse, &held_base)] {
        assert_eq!(
            common::human_output(&["diff", left.to_str().unwrap(), right.to_str().unwrap()]).trim(),
            "no differences"
        );
    }

    // A restatement without a lift.
    let restated = fixture_with(
        before.to_str().unwrap(),
        dir.path(),
        "plain-restatement",
        |tracks| {
            add(tracks, 0, 960, common::control_change(960, 66, 127).1);
        },
    );
    assert_eq!(
        diff_json(before.to_str().unwrap(), &restated)["not_compared"],
        json!([])
    );
}

/// Both pedals latch and sustain C4, and both are lifted and pressed again at
/// one Tick: a constructed Take. Each lift is disclosed under its own pedal,
/// naming the note (#163).
#[test]
fn both_pedals_lifted_at_one_tick_are_each_disclosed() {
    use common::{control_change, release, strike};
    let dir = tempfile::tempdir().unwrap();
    let take = |name: &str, lifted: bool| {
        let mut events = vec![
            strike(120, 60),
            control_change(150, 64, 127),
            control_change(180, 66, 127),
            release(360, 60),
        ];
        if lifted {
            events.extend([control_change(960, 64, 0), control_change(960, 66, 0)]);
        }
        events.extend([
            control_change(960, 64, 127),
            control_change(960, 66, 127),
            control_change(1800, 64, 0),
            control_change(1800, 66, 0),
        ]);
        events.sort_by_key(|event| event.0);
        common::build_state_tracks(&dir.path().join(name), &[events])
    };
    let before = take("both-restated.mid", false);
    let after = take("both-lifted.mid", true);
    let reading = diff_json(before.to_str().unwrap(), &after);
    assert_eq!(reading["controllers"], json!([]));
    let kinds: Vec<_> = reading["not_compared"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let location = &entry["locations"][0];
            (
                entry["kind"].as_str().unwrap(),
                location["tick"].as_u64().unwrap(),
                location["after_notes"].clone(),
            )
        })
        .collect();
    let note = json!(["t0:c0:p60:s120:n0"]);
    assert_eq!(
        kinds,
        [
            ("damper_lift", 960, note.clone()),
            ("sostenuto_lift", 960, note)
        ]
    );
}

#[test]
fn overture_discloses_the_written_damper_lift_on_the_piano_track() {
    let dir = tempfile::tempdir().unwrap();
    let overture = "fixtures/external/cc0-midis-overture.mid";
    let variant = fixture_with(overture, dir.path(), "damper-lift", |tracks| {
        let state = |value: u8| TrackEventKind::Midi {
            channel: 7.into(),
            message: MidiMessage::Controller {
                controller: 64.into(),
                value: value.into(),
            },
        };
        let piano = &mut tracks[8];
        let before_restatement = piano
            .iter()
            .position(|event| *event == (77040, state(122)))
            .unwrap();
        piano.insert(before_restatement, (77040, state(0)));
    });
    let reading = diff_json(overture, &variant);
    assert_eq!(reading["controllers"], json!([]));
    let lift = &reading["not_compared"][0];
    assert_eq!(lift["kind"], "damper_lift");
    let location = &lift["locations"][0];
    assert_eq!(location["track"], 8);
    assert_eq!(location["channel"], 7);
    assert_eq!(location["tick"], 77040);
    assert!(location["after_notes"]
        .as_array()
        .unwrap()
        .contains(&json!("t8:c7:p86:s76320:n0")));
}

/// A determinate difference does not hide the disclosure: the row is printed,
/// and the kinds not compared follow it. Two kinds here, in the order the type
/// declares them, which is the order `mid` lists them in.
#[test]
fn a_difference_and_a_kind_not_compared_are_both_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = fixture_with(common::EXPRESSIVE, dir.path(), "both", |tracks| {
        // Track 3's first note, A2 on channel 2 at Tick 0, from velocity 55 to 70.
        let (_, kind) = tracks[3].first_mut().expect("track 3 strikes first");
        *kind = TrackEventKind::Midi {
            channel: u4::new(2),
            message: MidiMessage::NoteOn {
                key: u7::new(45),
                vel: u7::new(70),
            },
        };
        add(
            tracks,
            1,
            1440,
            on_channel_0(MidiMessage::ChannelAftertouch { vel: u7::new(64) }),
        );
        add(
            tracks,
            0,
            0,
            TrackEventKind::Meta(MetaMessage::KeySignature(2, false)),
        );
    });

    assert_eq!(
        common::human_output(&["diff", common::EXPRESSIVE, take.to_str().expect("a path")]),
        "\
changed  bar 1 beat 1  track 3  channel 2  A2  velocity 55 -> 70
not compared: key signature (before 0, after 1), channel pressure (before 0, after 1)
"
    );
    let diff = diff_json(common::EXPRESSIVE, &take);
    assert_eq!(diff["changed"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        diff["not_compared"],
        json!([
            { "kind": "key_signature", "before": 0, "after": 1 },
            { "kind": "channel_pressure", "before": 0, "after": 1 },
        ])
    );
}

/// The help no longer reads as if all of the Piece were compared.
#[test]
fn the_help_says_some_of_the_piece_is_not_compared() {
    let out = common::mid()
        .args(["diff", "--help"])
        .output()
        .expect("mid runs");
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(
        help.contains("not compared:"),
        "the help does not say how a kind not compared is reported:\n{help}"
    );
}

/// `mid diff --help` is the only place the kind "MIDI messages in context" is
/// defined (#164), so its definition is carried by the help.
#[test]
fn the_help_defines_midi_messages_in_context() {
    let out = common::mid()
        .args(["diff", "--help"])
        .output()
        .expect("mid runs");
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for sentence in [
        "`MIDI messages in context` (`message_context` in JSON) covers the Controller",
        "Mode messages, and controllers 84 and 88.",
        "`message placement differs on track N at Tick",
    ] {
        assert!(
            help.contains(sentence),
            "the help does not define MIDI messages in context ({sentence:?}):\n{help}"
        );
    }
}

#[test]
fn diff_compares_selectable_bar_grids_with_fractional_beats() {
    let dir = tempfile::tempdir().expect("temp dir");
    let build = |name, numerator, denominator| {
        common::build_take(
            &dir.path().join(name),
            15,
            &[(0, numerator, denominator)],
            &[(0, 60, 60)],
        )
    };
    let two_eighths = build("two_eighths.mid", 2, 8);
    let four_eighths = build("four_eighths.mid", 4, 8);
    let two_quarters = build("two_quarters.mid", 2, 4);
    let four_eighths_path = four_eighths.to_str().expect("a path");
    let different_metronome = fixture_with(four_eighths_path, dir.path(), "metronome", |tracks| {
        let (_, signature) = tracks[0]
            .iter_mut()
            .find(|(_, kind)| matches!(kind, TrackEventKind::Meta(MetaMessage::TimeSignature(..))))
            .expect("a conductor time signature");
        *signature = TrackEventKind::Meta(MetaMessage::TimeSignature(4, 3, 12, 8));
    });
    assert_eq!(
        diff_json(two_eighths.to_str().expect("a path"), &four_eighths)["bar_lines_differ"],
        true
    );
    assert_eq!(
        diff_json(four_eighths_path, &two_quarters)["bar_lines_differ"],
        true
    );
    assert_eq!(
        diff_json(four_eighths_path, &different_metronome)["bar_lines_differ"],
        false
    );
}

// #126: the CPJKU Schubert replay has no SysEx. Each complete tuning writes
// one octave of offsets to the selected channels, with C at -50 or +50 cents.
const SCHUBERT_TUNING: &str = "fixtures/external/cpjku-vienna4x22-schubert-d783-15.mid";
const LOWER_C: &[u8] = &[
    0x7f, 0x7f, 0x08, 0x08, 0, 0, 1, 14, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
];
const RAISE_C: &[u8] = &[
    0x7f, 0x7f, 0x08, 0x08, 0, 0, 1, 114, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
];
const OTHER_CHANNEL: &[u8] = &[
    0x7f, 0x7f, 0x08, 0x08, 0, 0, 2, 114, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7,
];

fn with_scale_tunings(dir: &Path, name: &str, in_order: [&'static [u8]; 2]) -> PathBuf {
    fixture_with(SCHUBERT_TUNING, dir, name, |tracks| {
        // add inserts each SysEx ahead of the other events at its Tick.
        for payload in in_order.into_iter().rev() {
            add(tracks, 0, 400, TrackEventKind::SysEx(payload));
        }
    })
}

#[test]
fn diff_discloses_a_same_tick_tuning_order_change_at_its_track_and_tick() {
    let dir = tempfile::tempdir().unwrap();
    let a = with_scale_tunings(dir.path(), "a", [LOWER_C, RAISE_C]);
    let b = with_scale_tunings(dir.path(), "b", [RAISE_C, LOWER_C]);
    let b = fixture_with(b.to_str().unwrap(), dir.path(), "named", |tracks| {
        add(
            tracks,
            0,
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(b"Piano")),
        );
    });
    let receipt = diff_json(a.to_str().unwrap(), &b);
    assert_eq!(
        receipt["not_compared"],
        json!([
            {"kind": "sysex", "before": 2, "after": 2, "locations": [{
                "track": 0, "tick": 400, "before_track_names": [], "after_track_names": ["Piano"],
            }]},
            {"kind": "track_name", "before": 0, "after": 1},
        ])
    );
    let comparison = battuta::diff::diff(
        &battuta::Take::read(&a).unwrap(),
        &battuta::Take::read(&b).unwrap(),
        Some(0),
    )
    .unwrap();
    assert!(
        !comparison.is_empty(),
        "the changed written order is determinate"
    );
    mid()
        .arg("diff")
        .arg(&a)
        .arg(&b)
        .assert()
        .success()
        .stdout(predicates::str::contains(
            r#"SysEx order on track 0 unnamed -> "Piano" at Tick 400"#,
        ));
}

#[test]
fn derive_refuses_the_same_tick_tuning_swap_in_either_direction() {
    let dir = tempfile::tempdir().unwrap();
    let a = with_scale_tunings(dir.path(), "a", [LOWER_C, RAISE_C]);
    let b = with_scale_tunings(dir.path(), "b", [RAISE_C, LOWER_C]);
    let output = dir.path().join("derived.json");
    std::fs::write(&output, "keep existing output").unwrap();
    for (before, after) in [(&a, &b), (&b, &a)] {
        let result = mid()
            .args(["derive", "--json"])
            .arg(before)
            .arg(after)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(!result.status.success());
        let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            receipt["refusal"],
            json!([{"kind":"sysex_order", "track":0, "tick":400}])
        );
        assert_eq!(
            std::fs::read_to_string(&output).unwrap(),
            "keep existing output"
        );
    }
}

#[test]
fn identical_or_disjoint_tunings_commute_in_diff() {
    let dir = tempfile::tempdir().unwrap();
    for opposite in [LOWER_C, OTHER_CHANNEL] {
        let a = with_scale_tunings(dir.path(), "a", [LOWER_C, opposite]);
        let b = with_scale_tunings(dir.path(), "b", [opposite, LOWER_C]);
        assert_eq!(
            diff_json(a.to_str().unwrap(), &b)["not_compared"],
            json!([])
        );
    }
    let a = with_scale_tunings(dir.path(), "a", [LOWER_C, RAISE_C]);
    assert_eq!(
        diff_json(a.to_str().unwrap(), &a)["not_compared"],
        json!([])
    );
}

#[test]
fn identical_or_disjoint_tunings_commute_in_derive() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("derived.json");
    for opposite in [LOWER_C, OTHER_CHANNEL, RAISE_C] {
        let a = with_scale_tunings(dir.path(), "a", [LOWER_C, opposite]);
        let b = if opposite == RAISE_C {
            a.clone()
        } else {
            with_scale_tunings(dir.path(), "b", [opposite, LOWER_C])
        };
        mid()
            .arg("derive")
            .arg(&a)
            .arg(&b)
            .arg("-o")
            .arg(&output)
            .assert()
            .success();
        let result: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        assert_eq!(result, json!({"edits":[]}));
    }
}

fn with_split_scale_tunings(dir: &Path, name: &str, in_order: [&'static [u8]; 2]) -> PathBuf {
    fixture_with(SCHUBERT_TUNING, dir, name, |tracks| {
        let events = &mut tracks[0];
        let at = events.iter().position(|(tick, _)| *tick >= 400).unwrap();
        events.splice(
            at..at,
            in_order.into_iter().flat_map(|payload| {
                let (header, continuation) = payload.split_at(7);
                [
                    (400, TrackEventKind::SysEx(header)),
                    (400, TrackEventKind::Escape(continuation)),
                ]
            }),
        );
    })
}

#[test]
fn diff_discloses_reversed_same_tick_tunings_carried_by_separate_packets() {
    let dir = tempfile::tempdir().unwrap();
    let a = with_split_scale_tunings(dir.path(), "a", [LOWER_C, RAISE_C]);
    let b = with_split_scale_tunings(dir.path(), "b", [RAISE_C, LOWER_C]);
    let receipt = diff_json(a.to_str().unwrap(), &b);
    assert_eq!(
        receipt["not_compared"],
        json!([{"kind":"sysex", "before":2, "after":2, "locations":[{"track":0, "tick":400, "before_track_names":[], "after_track_names":[]}]}])
    );

    let commuting = with_split_scale_tunings(dir.path(), "c", [LOWER_C, OTHER_CHANNEL]);
    let commuting_swap = with_split_scale_tunings(dir.path(), "d", [OTHER_CHANNEL, LOWER_C]);
    assert_eq!(
        diff_json(commuting.to_str().unwrap(), &commuting_swap)["not_compared"],
        json!([])
    );
}

#[test]
fn derive_refuses_a_reversed_same_tick_tuning_when_its_value_is_in_the_continuation() {
    let dir = tempfile::tempdir().unwrap();
    let a = with_split_scale_tunings(dir.path(), "a", [LOWER_C, RAISE_C]);
    let b = with_split_scale_tunings(dir.path(), "b", [RAISE_C, LOWER_C]);
    let output = dir.path().join("derived.json");
    std::fs::write(&output, "keep existing output").unwrap();
    for (before, after) in [(&a, &b), (&b, &a)] {
        let result = mid()
            .args(["derive", "--json"])
            .arg(before)
            .arg(after)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            receipt["refusal"],
            json!([{"kind":"sysex_order", "track":0, "tick":400}])
        );
        assert_eq!(
            std::fs::read_to_string(&output).unwrap(),
            "keep existing output"
        );
    }
}

#[test]
fn an_independent_tuning_does_not_hide_a_reversed_pair() {
    let dir = tempfile::tempdir().unwrap();
    let a = with_scale_tunings(dir.path(), "a", [LOWER_C, RAISE_C]);
    let b = with_scale_tunings(dir.path(), "b", [RAISE_C, LOWER_C]);
    let b = fixture_with(b.to_str().unwrap(), dir.path(), "extra", |tracks| {
        add(tracks, 0, 400, TrackEventKind::SysEx(OTHER_CHANNEL));
    });
    let edits = dir.path().join("edits.json");
    for (before, after, old_count, new_count) in [(&a, &b, 2, 3), (&b, &a, 3, 2)] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert_eq!(
            diff["not_compared"],
            json!([{"kind":"sysex", "before":old_count, "after":new_count, "locations":[
                {"track":0, "tick":400, "before_track_names":[], "after_track_names":[]}
            ]}])
        );
        mid()
            .arg("diff")
            .args([before, after])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "SysEx order on track 0 at Tick 400",
            ));
        let derive = mid()
            .args(["derive", "--json"])
            .args([before, after])
            .arg("-o")
            .arg(&edits)
            .output()
            .unwrap();
        assert_eq!(derive.status.code(), Some(1));
        let receipt: Value = serde_json::from_slice(&derive.stdout).unwrap();
        assert_eq!(
            receipt["refusal"],
            json!([{"kind":"sysex_order", "track":0, "tick":400},
                   {"kind":"sysex", "track":0, "tick":400}])
        );
        assert!(!edits.exists());
    }
    assert_eq!(
        diff_json(b.to_str().unwrap(), &b)["not_compared"],
        json!([])
    );
}

#[test]
fn written_pressure_name_and_instrument_scope_changes_are_disclosed() {
    let dir = tempfile::tempdir().unwrap();
    let channel_pressure =
        |value: u8| on_channel_0(MidiMessage::ChannelAftertouch { vel: value.into() });
    let key_pressure = |value: u8| {
        on_channel_0(MidiMessage::Aftertouch {
            key: 60.into(),
            vel: value.into(),
        })
    };
    let name = |value| TrackEventKind::Meta(MetaMessage::TrackName(value));
    let prefix = |channel: u8| TrackEventKind::Meta(MetaMessage::MidiChannel(channel.into()));
    let instrument = TrackEventKind::Meta(MetaMessage::InstrumentName(b"Viola"));
    let cases = [
        (
            "channel_pressure",
            "channel pressure",
            vec![channel_pressure(20), channel_pressure(100)],
            vec![channel_pressure(100), channel_pressure(20)],
        ),
        (
            "polyphonic_key_pressure",
            "polyphonic key pressure",
            vec![key_pressure(20), key_pressure(100)],
            vec![key_pressure(100), key_pressure(20)],
        ),
        (
            "track_name",
            "track name",
            vec![name(b"Violin"), name(b"Vln I")],
            vec![name(b"Vln I"), name(b"Violin")],
        ),
        (
            "text",
            "instrument name",
            vec![prefix(0), instrument, prefix(1)],
            vec![prefix(0), prefix(1), instrument],
        ),
    ];
    for (kind, text, before, after) in cases {
        let write = |label: &str, events: Vec<_>| {
            common::build_state_tracks(
                &dir.path().join(format!("{kind}-{label}.mid")),
                &[events.into_iter().map(|event| (50, event)).collect()],
            )
        };
        let a = write("a", before);
        let b = write("b", after);
        let edits = dir.path().join("edits.json");
        for (before, after) in [(&a, &b), (&b, &a)] {
            let result = diff_json(before.to_str().unwrap(), after);
            let order = &result["not_compared"][0];
            assert_eq!(order["kind"], kind);
            assert_eq!(order["locations"][0]["tick"], 50);
            mid()
                .arg("diff")
                .args([before, after])
                .assert()
                .success()
                .stdout(predicates::str::contains(format!("{text} order")));
            let derive = mid()
                .args(["derive", "--json"])
                .args([before, after])
                .arg("-o")
                .arg(&edits)
                .output()
                .unwrap();
            assert_eq!(derive.status.code(), Some(1));
            let receipt: Value = serde_json::from_slice(&derive.stdout).unwrap();
            assert_eq!(
                receipt["refusal"],
                json!([{"kind":kind, "track":0, "tick":50}])
            );
            assert!(!edits.exists());
        }
        assert_eq!(
            diff_json(a.to_str().unwrap(), &a)["not_compared"],
            json!([])
        );
    }
}

#[test]
fn reordering_continuation_bytes_changes_the_assembled_tuning() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, first, second| {
        common::build_state_tracks(
            &dir.path().join(format!("{name}.mid")),
            &[vec![
                (100, TrackEventKind::SysEx(&LOWER_C[..7])),
                (110, TrackEventKind::Escape(first)),
                (110, TrackEventKind::Escape(second)),
                (110, TrackEventKind::Escape(&LOWER_C[9..])),
            ]],
        )
    };
    let a = write("a", &[14], &[64]);
    let b = write("b", &[64], &[14]);
    let edits = dir.path().join("edits.json");
    for (before, after) in [(&a, &b), (&b, &a)] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert_eq!(
            diff["not_compared"],
            json!([{"kind":"sysex", "before":1, "after":1, "locations":[
                {"track":0, "tick":110, "before_track_names":[], "after_track_names":[]}
            ]}])
        );
        let derive = mid()
            .args(["derive", "--json"])
            .args([before, after])
            .arg("-o")
            .arg(&edits)
            .output()
            .unwrap();
        assert_eq!(derive.status.code(), Some(1));
        let receipt: Value = serde_json::from_slice(&derive.stdout).unwrap();
        assert_eq!(
            receipt["refusal"],
            json!([{"kind":"sysex_order", "track":0, "tick":110}])
        );
        assert!(!edits.exists());
    }
    assert_eq!(
        diff_json(a.to_str().unwrap(), &a)["not_compared"],
        json!([])
    );
}

#[test]
fn a_standalone_f7_keeps_its_order_against_channel_messages() {
    use common::{build_state_tracks, release, strike};
    let dir = tempfile::tempdir().unwrap();
    let escape = (10, TrackEventKind::Escape(&[0xb0, 120, 0]));
    let on = strike(10, 60);
    let off = release(20, 60);
    let a = build_state_tracks(&dir.path().join("source.mid"), &[vec![on, escape, off]]);
    let b = build_state_tracks(&dir.path().join("target.mid"), &[vec![escape, on, off]]);
    let edits = dir.path().join("edits.json");
    for (before, after) in [(&a, &b), (&b, &a)] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert_eq!(diff["not_compared"][0]["kind"], "other");
        assert_eq!(diff["not_compared"][0]["locations"][0]["tick"], 10);
        mid()
            .arg("diff")
            .args([before, after])
            .assert()
            .success()
            .stdout(predicates::str::contains("standalone F7 order"));
        mid()
            .args(["derive", "--json"])
            .args([before, after])
            .arg("-o")
            .arg(&edits)
            .assert()
            .failure()
            .stdout(predicates::str::contains("event_order"));
        assert!(!edits.exists());
    }
    assert_eq!(
        diff_json(a.to_str().unwrap(), &a)["not_compared"],
        json!([])
    );
}

#[test]
fn gm_system_on_and_program_are_compared_in_written_order() {
    use common::{build_state_tracks, event_stream, program_change, release, strike};
    let dir = tempfile::tempdir().unwrap();
    let gm = (100, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x01, 0xf7]));
    let program = program_change(100, 40);
    let on = strike(160, 60);
    let off = release(300, 60);
    let a = build_state_tracks(
        &dir.path().join("program-first.mid"),
        &[vec![program, gm, on, off]],
    );
    let b = build_state_tracks(
        &dir.path().join("reset-first.mid"),
        &[vec![gm, program, on, off]],
    );
    for (before, after) in [(&a, &b), (&b, &a)] {
        let diff = diff_json(before.to_str().unwrap(), after);
        assert_eq!(diff["not_compared"][0]["kind"], "sysex");
        assert_eq!(diff["not_compared"][0]["locations"][0]["tick"], 100);
        mid()
            .arg("diff")
            .args([before, after])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "SysEx order on track 0 at Tick 100",
            ));
    }
    assert_eq!(
        diff_json(b.to_str().unwrap(), &b)["not_compared"],
        json!([])
    );
    let edits = dir.path().join("edits.json");
    mid()
        .args(["derive", "--json"])
        .args([&b, &a])
        .arg("-o")
        .arg(&edits)
        .assert()
        .failure()
        .stdout(predicates::str::contains("sysex_order"));
    assert!(!edits.exists());
    mid()
        .args(["derive", "--json"])
        .args([&a, &b])
        .arg("-o")
        .arg(&edits)
        .assert()
        .success()
        .stdout(predicates::str::contains("event_for_event"));
    let values: Value = serde_json::from_slice(&std::fs::read(&edits).unwrap()).unwrap();
    assert_eq!(
        values["edits"],
        json!([{"kind":"set_program","track":0,"channel":0,"tick":100,"program":40}])
    );
    let replay = dir.path().join("replay.mid");
    mid()
        .arg("apply")
        .args([&a, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(event_stream(&replay), event_stream(&b));
}

const GM_SYSTEM_ON: &[u8] = &[0x7e, 0x7f, 0x09, 0x01, 0xf7];
const GM2_SYSTEM_ON: &[u8] = &[0x7e, 0x7f, 0x09, 0x03, 0xf7];

#[test]
fn diff_discloses_a_changed_program_crossing_the_reset_with_the_last_program_unchanged() {
    use common::{build_state_tracks, program_change, release, strike};
    let dir = tempfile::tempdir().unwrap();
    let reset = (480, TrackEventKind::SysEx(GM_SYSTEM_ON));
    let on = strike(480, 60);
    let off = release(960, 60);
    let last_program = program_change(480, 41);
    let a = build_state_tracks(
        &dir.path().join("a.mid"),
        &[vec![program_change(480, 40), reset, on, last_program, off]],
    );
    let b = build_state_tracks(
        &dir.path().join("b.mid"),
        &[vec![reset, program_change(480, 42), on, last_program, off]],
    );
    for (before, after) in [(&a, &b), (&b, &a)] {
        let diff = diff_json(before.to_str().unwrap(), after);
        for field in DETERMINATE {
            assert_eq!(diff[field], json!([]), "{field}");
        }
        assert_eq!(
            diff["not_compared"],
            json!([{"kind":"sysex", "before":1, "after":1, "locations":[{
                "track":0, "tick":480, "before_track_names":[], "after_track_names":[]
            }]}])
        );
        mid()
            .arg("diff")
            .args([before, after])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "SysEx order on track 0 at Tick 480",
            ));
    }
}

#[test]
fn diff_discloses_a_changed_controller_crossing_the_reset_alongside_its_reading() {
    use common::{build_state_tracks, control_change};
    let dir = tempfile::tempdir().unwrap();
    let reset = (480, TrackEventKind::SysEx(GM_SYSTEM_ON));
    let a = build_state_tracks(
        &dir.path().join("a.mid"),
        &[vec![control_change(480, 11, 80), reset]],
    );
    let b = build_state_tracks(
        &dir.path().join("b.mid"),
        &[vec![reset, control_change(480, 11, 90)]],
    );
    for (before, after, old_value, new_value, old_reset, new_reset) in [
        (&a, &b, None, Some(90), Some(480), None),
        (&b, &a, Some(90), None, None, Some(480)),
    ] {
        let diff = diff_json(before.to_str().unwrap(), after);
        let change = &diff["controllers"][0];
        assert_eq!(change["controller"], 11);
        assert_eq!(change["before"]["at_start"], json!(old_value));
        assert_eq!(change["after"]["at_start"], json!(new_value));
        assert_eq!(change["before"]["reset_at_start"], json!(old_reset));
        assert_eq!(change["after"]["reset_at_start"], json!(new_reset));
        assert_eq!(
            diff["not_compared"],
            json!([{"kind":"sysex", "before":1, "after":1, "locations":[{
                "track":0, "tick":480, "before_track_names":[], "after_track_names":[]
            }]}])
        );
    }
    assert_eq!(
        diff_json(a.to_str().unwrap(), &a)["not_compared"],
        json!([])
    );
}

fn gm_statement_takes(
    dir: &Path,
    reset: &[(u32, TrackEventKind<'static>)],
    statement: (u32, TrackEventKind<'static>),
) -> [PathBuf; 2] {
    use common::{build_state_tracks, release, strike};

    let take = |name, mut events: Vec<_>| {
        events.extend([strike(720, 60), release(960, 60)]);
        build_state_tracks(&dir.join(name), &[events])
    };
    [
        take(
            "statement-first.mid",
            [statement]
                .into_iter()
                .chain(reset.iter().copied())
                .collect(),
        ),
        take(
            "reset-first.mid",
            reset.iter().copied().chain([statement]).collect(),
        ),
    ]
}

#[test]
fn diff_discloses_a_channel_statement_swapped_with_broadcast_gm_system_on() {
    let dir = tempfile::tempdir().unwrap();
    let channel_pressure = (
        480,
        on_channel_0(MidiMessage::ChannelAftertouch { vel: u7::new(80) }),
    );
    let key_pressure = (
        480,
        on_channel_0(MidiMessage::Aftertouch {
            key: u7::new(60),
            vel: u7::new(80),
        }),
    );
    let gm1 = [(480, TrackEventKind::SysEx(GM_SYSTEM_ON))];
    let gm2 = [(480, TrackEventKind::SysEx(GM2_SYSTEM_ON))];
    let gm1_split = [
        (480, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09])),
        (480, TrackEventKind::Escape(&[0x01, 0xf7])),
    ];
    let gm2_split = [
        (480, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09, 0x03])),
        (480, TrackEventKind::Escape(&[0xf7])),
    ];
    for (reset, statement) in [
        (&gm1[..], common::control_change(480, 11, 80)),
        (&gm2, common::pitch_bend_on(15, 480, 4096)),
        (&gm1, channel_pressure),
        (&gm2, key_pressure),
        (&gm1_split, common::control_change(480, 11, 80)),
        (&gm2_split, common::program_change(480, 40)),
    ] {
        let [a, b] = gm_statement_takes(dir.path(), reset, statement);
        for (before, after) in [(&a, &b), (&b, &a)] {
            assert_eq!(
                diff_json(before.to_str().unwrap(), after)["not_compared"],
                json!([{"kind":"sysex", "before":1, "after":1, "locations":[{
                    "track":0, "tick":480, "before_track_names":[], "after_track_names":[]
                }]}]),
                "{statement:?}"
            );
            mid()
                .arg("diff")
                .args([before, after])
                .assert()
                .success()
                .stdout(predicates::str::contains(
                    "SysEx order on track 0 at Tick 480",
                ));
        }
        assert_eq!(
            diff_json(a.to_str().unwrap(), &a)["not_compared"],
            json!([])
        );
    }
}

#[test]
fn diff_leaves_addressed_and_unfinished_gm_messages_out_of_controller_order() {
    let dir = tempfile::tempdir().unwrap();
    let expression = common::control_change(480, 11, 80);
    for payload in [&[0x7e, 0x10, 0x09, 0x01, 0xf7][..], &GM_SYSTEM_ON[..4]] {
        let [a, b] = gm_statement_takes(
            dir.path(),
            &[(480, TrackEventKind::SysEx(payload))],
            expression,
        );
        for (before, after) in [(&a, &b), (&b, &a)] {
            assert_eq!(
                diff_json(before.to_str().unwrap(), after)["not_compared"],
                json!([]),
                "{payload:?}"
            );
        }
    }
}

#[test]
fn diff_has_no_reset_order_change_when_independent_controllers_swap_after_the_reset() {
    let dir = tempfile::tempdir().unwrap();
    let reset = (480, TrackEventKind::SysEx(GM_SYSTEM_ON));
    let expression = common::control_change(480, 11, 80);
    let volume_on_another_channel = (
        480,
        TrackEventKind::Midi {
            channel: u4::new(15),
            message: MidiMessage::Controller {
                controller: u7::new(7),
                value: u7::new(100),
            },
        },
    );
    let a = common::build_state_tracks(
        &dir.path().join("a.mid"),
        &[vec![reset, expression, volume_on_another_channel]],
    );
    let b = common::build_state_tracks(
        &dir.path().join("b.mid"),
        &[vec![reset, volume_on_another_channel, expression]],
    );
    assert_eq!(
        diff_json(a.to_str().unwrap(), &b)["not_compared"],
        json!([])
    );
}

#[test]
fn derive_replays_expression_after_broadcast_gm_system_on_and_refuses_the_reverse() {
    assert_expression_reset_replay(&[(480, TrackEventKind::SysEx(GM_SYSTEM_ON))]);
    assert_expression_reset_replay(&[
        (480, TrackEventKind::SysEx(&[0x7e, 0x7f, 0x09])),
        (480, TrackEventKind::Escape(&[0x01, 0xf7])),
    ]);
}

fn assert_expression_reset_replay(reset: &[(u32, TrackEventKind<'static>)]) {
    let dir = tempfile::tempdir().unwrap();
    let [expression_first, reset_first] =
        gm_statement_takes(dir.path(), reset, common::control_change(480, 11, 80));
    let edits = dir.path().join("edits.json");
    let derive = |before, after| {
        mid()
            .args(["derive", "--json"])
            .args([before, after])
            .arg("-o")
            .arg(&edits)
            .output()
            .unwrap()
    };
    let refusal = derive(&reset_first, &expression_first);
    assert_eq!(refusal.status.code(), Some(1));
    let refusal: Value = serde_json::from_slice(&refusal.stdout).unwrap();
    assert_eq!(
        refusal["refusal"],
        json!([{"kind":"sysex_order", "track":0, "tick":480}])
    );
    assert!(!edits.exists());

    let result = derive(&expression_first, &reset_first);
    assert!(result.status.success(), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["replay"]["kind"], "event_for_event");
    let result: Value = serde_json::from_slice(&std::fs::read(&edits).unwrap()).unwrap();
    assert_eq!(
        result["edits"],
        json!([{"kind":"set_controller", "track":0, "channel":0, "tick":480, "controller":11, "value":80}])
    );
    let replay = dir.path().join("replay.mid");
    mid()
        .arg("apply")
        .args([&expression_first, &edits])
        .arg("-o")
        .arg(&replay)
        .assert()
        .success();
    assert_eq!(
        common::event_stream(&replay),
        common::event_stream(&reset_first)
    );
}

#[test]
fn diff_locates_a_strike_swapped_with_a_broadcast_completion() {
    use common::{build_state_tracks, release, strike};
    use TrackEventKind::{Escape, SysEx};

    let dir = tempfile::tempdir().unwrap();
    for (prefix, completion, compared) in [
        (vec![], (480, SysEx(GM_SYSTEM_ON)), true),
        (
            vec![(480, SysEx(&[0x7e, 0x7f, 9]))],
            (480, Escape(&[1, 0xf7])),
            true,
        ),
        (
            vec![(479, SysEx(&[0x7e, 0x7f, 9]))],
            (480, Escape(&[1, 0xf7])),
            true,
        ),
        (vec![], (480, SysEx(&[0x7e, 0x7f, 9, 1])), false),
        (vec![], (481, SysEx(GM_SYSTEM_ON)), false),
    ] {
        let key = strike(480, 60);
        let make = |name, pair| {
            let mut events: Vec<_> = prefix.iter().copied().chain(pair).collect();
            events.sort_by_key(|(tick, _)| *tick);
            events.push(release(720, 60));
            build_state_tracks(&dir.path().join(name), &[events])
        };
        let left = make("left.mid", [completion, key]);
        let right = make("right.mid", [key, completion]);
        for (before, after) in [(&left, &right), (&right, &left)] {
            let diff = diff_json(before.to_str().unwrap(), after);
            if compared {
                assert_eq!(diff["not_compared"][0]["kind"], "sysex");
                assert_eq!(diff["not_compared"][0]["locations"][0]["track"], 0);
                assert_eq!(diff["not_compared"][0]["locations"][0]["tick"], 480);
            } else {
                assert_eq!(diff["not_compared"], json!([]));
            }
        }
    }
}
