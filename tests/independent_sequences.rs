//! Format 2 has one local timeline per track (#138).

mod common;

use battuta::{Against, Error, Reading, State, Take};
use common::{control_change, event_stream, mid, pitch_bend, program_change, tempo};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use serde_json::{json, Value};
use std::fmt::Debug;
use std::path::{Path, PathBuf};

type Event = (u32, TrackEventKind<'static>);

fn write_take(path: PathBuf, format: Format, tracks: &[&[Event]]) -> PathBuf {
    Smf {
        header: Header::new(format, Timing::Metrical(480.into())),
        tracks: tracks
            .iter()
            .map(|events| {
                let mut previous = 0;
                events
                    .iter()
                    .map(|&(tick, kind)| {
                        let delta = (tick - previous).into();
                        previous = tick;
                        TrackEvent { delta, kind }
                    })
                    .collect()
            })
            .collect(),
    }
    .save(&path)
    .unwrap();
    path
}

#[track_caller]
fn assert_no_shared_timeline<T>(result: battuta::Result<T>, path: &Path) {
    let error = result.err();
    assert!(
        matches!(&error, Some(Error::NoSharedTimeline { path: actual }) if actual == path),
        "{error:?}"
    );
}

fn meta(tick: u32, message: MetaMessage<'static>) -> Event {
    (tick, TrackEventKind::Meta(message))
}

fn midi(tick: u32, message: MidiMessage) -> Event {
    (
        tick,
        TrackEventKind::Midi {
            channel: 0.into(),
            message,
        },
    )
}

fn strike(tick: u32, pitch: u8, velocity: u8) -> Event {
    midi(
        tick,
        MidiMessage::NoteOn {
            key: pitch.into(),
            vel: velocity.into(),
        },
    )
}

fn release(tick: u32, pitch: u8) -> Event {
    midi(
        tick,
        MidiMessage::NoteOff {
            key: pitch.into(),
            vel: 0.into(),
        },
    )
}

fn inspect_bars(path: &Path) -> std::process::Output {
    mid()
        .arg("inspect")
        .arg(path)
        .args(["--bars", "2:2", "--json"])
        .output()
        .unwrap()
}

#[test]
fn bars_require_a_shared_timeline_even_when_sequences_state_the_same_signature() {
    let dir = tempfile::tempdir().unwrap();
    let bar_two = |pitch| {
        [
            meta(0, MetaMessage::TimeSignature(4, 2, 24, 8)),
            strike(1920, pitch, 90),
            release(2040, pitch),
            meta(2050, MetaMessage::EndOfTrack),
        ]
    };
    let first = bar_two(60);
    let second = bar_two(64);
    let path = write_take(
        dir.path().join("independent.mid"),
        Format::Sequential,
        &[&first, &second],
    );
    let bars = "2:2".parse().unwrap();
    let take = Take::read(&path).unwrap();
    assert!(matches!(
        take.tick_span(bars),
        Err(Error::NoSharedTimeline { .. })
    ));
    assert!(matches!(
        take.passage(bars),
        Err(Error::NoSharedTimeline { .. })
    ));
    assert!(take.bar_lines().is_none());
    let output = inspect_bars(&path);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("without a shared timeline"));

    for (format, tracks) in [
        (Format::Parallel, vec![first.as_slice(), second.as_slice()]),
        (Format::SingleTrack, vec![first.as_slice()]),
    ] {
        let path = write_take(dir.path().join("shared.mid"), format, &tracks);
        let take = Take::read(&path).unwrap();
        let span = take.tick_span(bars).unwrap();
        assert_eq!((span.start, span.end), (1920, 3840), "{format:?}");
        assert!(take.passage(bars).is_ok(), "{format:?}");
        let output = inspect_bars(&path);
        assert!(output.status.success(), "{output:?}");
        let listing: Value = serde_json::from_slice(&output.stdout).unwrap();
        let ids: Vec<_> = listing["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| note["id"].clone())
            .collect();
        let expected = if format == Format::Parallel {
            vec![json!("t0:c0:p60:s1920:n0"), json!("t1:c0:p64:s1920:n0")]
        } else {
            vec![json!("t0:c0:p60:s1920:n0")]
        };
        assert_eq!(ids, expected, "{format:?}");
    }
}

fn apply_edit(before: &Path, edits: &Path, output: &Path) -> std::process::Output {
    mid()
        .arg("apply")
        .args([before, edits])
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

fn derive_edit(before: &Path, after: &Path, output: &Path) -> std::process::Output {
    mid()
        .arg("derive")
        .args([before, after])
        .arg("-o")
        .arg(output)
        .arg("--json")
        .output()
        .unwrap()
}

fn assert_replays(before: &Path, after: &Path, edits: &Path, scratch: &Path) {
    let applied = scratch.join("applied.mid");
    let output = apply_edit(before, edits, &applied);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(event_stream(&applied), event_stream(after));
    assert_derived_replays(before, after, scratch);
}

fn assert_derived_replays(before: &Path, after: &Path, scratch: &Path) {
    let derived = scratch.join("derived.json");
    let result = derive_edit(before, after, &derived);
    assert!(result.status.success(), "{result:?}");
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(receipt["replay"]["kind"], "event_for_event");
    let replayed = scratch.join("replayed.mid");
    let output = apply_edit(before, &derived, &replayed);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(event_stream(&replayed), event_stream(after));
}

#[test]
fn changing_one_sequences_tempo_does_not_conflict_with_another() {
    let dir = tempfile::tempdir().unwrap();
    let edits = common::edit_set(
        dir.path(),
        "tempo",
        r#"{"kind":"set_tempo","track":0,"tick":0,"micros_per_quarter":400000}"#,
    );
    let end = meta(120, MetaMessage::EndOfTrack);
    let original = [tempo(0, 500_000), end];
    let changed = [tempo(0, 400_000), end];
    for format in [Format::Sequential, Format::Parallel, Format::SingleTrack] {
        let folder = dir.path().join(format!("{format:?}"));
        std::fs::create_dir(&folder).unwrap();
        let tracks = |first| {
            let mut tracks: Vec<&[Event]> = vec![first];
            if format != Format::SingleTrack {
                tracks.push(&original);
            }
            tracks
        };
        let before = write_take(folder.join("before.mid"), format, &tracks(&original));
        let after = write_take(folder.join("after.mid"), format, &tracks(&changed));

        if format == Format::Parallel {
            let applied = folder.join("applied.mid");
            let result = apply_edit(&before, &edits, &applied);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            assert!(String::from_utf8_lossy(&result.stderr).contains("conflicting tempo"));
            assert!(!applied.exists());
            let derived = folder.join("derived.json");
            let result = derive_edit(&before, &after, &derived);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            let report: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(report["refusal"][0]["kind"], "unranked");
            assert!(!derived.exists());
        } else {
            assert_replays(&before, &after, &edits, &folder);
        }
    }
}

#[test]
fn a_program_in_another_sequence_cannot_block_an_edit_to_a_strike() {
    let dir = tempfile::tempdir().unwrap();
    let program = [program_change(10, 7), meta(120, MetaMessage::EndOfTrack)];
    let voice = |tick, velocity| {
        [
            strike(tick, 60, velocity),
            release(tick + 60, 60),
            meta(120, MetaMessage::EndOfTrack),
        ]
    };
    let original = voice(10, 90);
    let changed = voice(10, 72);
    let earlier = voice(9, 90);

    for format in [Format::Sequential, Format::Parallel, Format::SingleTrack] {
        let folder = dir.path().join(format!("{format:?}"));
        std::fs::create_dir(&folder).unwrap();
        let track = usize::from(format != Format::SingleTrack);
        let tracks = |voice| {
            if format == Format::SingleTrack {
                vec![voice]
            } else {
                vec![program.as_slice(), voice]
            }
        };
        let before = write_take(folder.join("before.mid"), format, &tracks(&original));
        let after = write_take(folder.join("after.mid"), format, &tracks(&changed));
        let set = folder.join("velocity.json");
        std::fs::write(
            &set,
            json!({"edits":[{
                "kind":"set_velocity", "id":format!("t{track}:c0:p60:s10:n0"), "velocity":72,
            }]})
            .to_string(),
        )
        .unwrap();
        assert_replays(&before, &after, &set, &folder);

        let before = write_take(folder.join("earlier.mid"), format, &tracks(&earlier));
        std::fs::write(
            &set,
            json!({"edits":[{
                "kind":"move_note", "id":format!("t{track}:c0:p60:s9:n0"), "delta_ticks":1,
            }]})
            .to_string(),
        )
        .unwrap();
        let out = folder.join("moved.mid");
        let result = apply_edit(&before, &set, &out);
        if format == Format::Parallel {
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            assert!(String::from_utf8_lossy(&result.stderr).contains("leaves a program"));
            assert!(!out.exists());
        } else {
            assert!(result.status.success(), "{result:?}");
            let expected = write_take(
                folder.join("moved-expected.mid"),
                format,
                &tracks(&original),
            );
            assert_eq!(event_stream(&out), event_stream(&expected));
        }
    }
}

#[test]
fn derive_refuses_to_exchange_independent_sequences_that_differ_only_in_tempo() {
    let dir = tempfile::tempdir().unwrap();
    let sequence = |tick| {
        [
            tempo(0, 500_000),
            tempo(tick, 400_000),
            strike(50, 60, 90),
            release(70, 60),
            meta(120, MetaMessage::EndOfTrack),
        ]
    };
    let first = sequence(10);
    let second = sequence(20);
    for format in [Format::Sequential, Format::Parallel, Format::SingleTrack] {
        let folder = dir.path().join(format!("{format:?}"));
        std::fs::create_dir(&folder).unwrap();
        let tracks = |first, second| {
            if format == Format::SingleTrack {
                vec![first]
            } else {
                vec![first, second]
            }
        };
        let before = write_take(
            folder.join("before.mid"),
            format,
            &tracks(first.as_slice(), second.as_slice()),
        );
        let after = write_take(
            folder.join("after.mid"),
            format,
            &tracks(second.as_slice(), first.as_slice()),
        );
        if format == Format::Sequential {
            let edits = folder.join("refused.json");
            let result = derive_edit(&before, &after, &edits);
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
        } else {
            assert_derived_replays(&before, &after, &folder);
        }
    }
}

fn success(command: &str, path: &Path, json: bool) -> String {
    let mut child = mid();
    child.arg(command).arg(path);
    if json {
        child.arg("--json");
    }
    let output = child.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn info_names_the_absolute_end_of_each_independent_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let first = [tempo(80, 500_000), meta(80, MetaMessage::EndOfTrack)];
    let second = [meta(120, MetaMessage::EndOfTrack)];
    let path = write_take(
        dir.path().join("independent.mid"),
        Format::Sequential,
        &[&first, &second],
    );
    let report: Value = serde_json::from_str(&success("info", &path, true)).unwrap();
    assert_eq!(report["format"], 2);
    assert_eq!(report["tracks"], 2);
    assert_eq!(report["length_ticks"], 120);
    assert_eq!(report["timeline"], "independent_sequences");
    assert_eq!(
        report["sequences"],
        json!([{"sequence":0, "end_tick":80}, {"sequence":1, "end_tick":120}])
    );
    let human = success("info", &path, false);
    assert!(
        human.contains("sequence 0") && human.contains("ends at tick 80"),
        "{human}"
    );
    assert!(
        human.contains("sequence 1") && human.contains("ends at tick 120"),
        "{human}"
    );

    for (format, tracks) in [
        (Format::Parallel, vec![first.as_slice(), second.as_slice()]),
        (Format::SingleTrack, vec![first.as_slice()]),
    ] {
        let path = write_take(dir.path().join("shared.mid"), format, &tracks);
        let report: Value = serde_json::from_str(&success("info", &path, true)).unwrap();
        let length = if format == Format::Parallel { 120 } else { 80 };
        assert_eq!(report["length_ticks"], length);
        assert!(report.get("sequences").is_none(), "{report}");
    }
}

fn different_clocks() -> ([Event; 9], [Event; 10]) {
    (
        [
            tempo(0, 500_000),
            program_change(0, 7),
            control_change(0, 11, 30),
            pitch_bend(0, -128),
            midi(0, MidiMessage::ChannelAftertouch { vel: 18.into() }),
            strike(960, 60, 90),
            tempo(1000, 400_000),
            release(1020, 60),
            meta(1020, MetaMessage::EndOfTrack),
        ],
        [
            tempo(0, 500_000),
            program_change(0, 2),
            control_change(0, 11, 90),
            pitch_bend(0, 256),
            midi(0, MidiMessage::ChannelAftertouch { vel: 84.into() }),
            tempo(480, 1_000_000),
            strike(960, 64, 90),
            tempo(1000, 750_000),
            release(1020, 64),
            meta(1080, MetaMessage::EndOfTrack),
        ],
    )
}

#[test]
fn inspect_lists_written_events_without_merging_independent_sequences() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = different_clocks();
    let path = write_take(
        dir.path().join("independent.mid"),
        Format::Sequential,
        &[&first, &second],
    );
    let human = success("inspect", &path, false);
    assert!(human.contains("independent sequences"), "{human}");
    assert!(human.contains("state readings are omitted"), "{human}");
    assert!(!human.contains("(0:01.50)"), "{human}");
    let output: Value = serde_json::from_str(&success("inspect", &path, true)).unwrap();
    assert_eq!(output["state_readings_omitted"], true);
    assert_eq!(
        output["sequences"],
        json!([{"sequence":0, "end_tick":1020}, {"sequence":1, "end_tick":1080}])
    );
    for field in [
        "programs",
        "controllers",
        "bends",
        "unranked",
        "unranked_tempos",
    ] {
        assert_eq!(output[field], json!([]), "{field}");
    }
    assert_eq!(output["stated_programs"][0]["track"], 0);
    assert_eq!(output["stated_programs"][0]["program"], 7);
    assert_eq!(output["stated_programs"][1]["track"], 1);
    assert_eq!(output["stated_programs"][1]["program"], 2);
    assert_eq!(output["stated_controllers"][0]["value"], 30);
    assert_eq!(output["stated_controllers"][1]["value"], 90);
    assert_eq!(output["stated_tempos"][2]["track"], 1);
    assert_eq!(output["stated_tempos"][2]["tick"], 480);
    assert_eq!(output["notes"][0]["id"], "t0:c0:p60:s960:n0");
    assert_eq!(output["notes"][1]["id"], "t1:c0:p64:s960:n0");

    let parallel = write_take(
        dir.path().join("parallel.mid"),
        Format::Parallel,
        &[&first, &second],
    );
    let human = success("inspect", &parallel, false);
    assert_eq!(human.matches("tick 960 (0:01.50)").count(), 2, "{human}");
    let whole: Value = serde_json::from_str(&success("inspect", &parallel, true)).unwrap();
    assert_eq!(whole["programs"][0]["program"]["kind"], "indeterminate");
    assert!(whole.get("state_readings_omitted").is_none(), "{whole}");

    for (index, (track, elapsed)) in [
        (first.as_slice(), "0:01.00"),
        (second.as_slice(), "0:01.50"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = write_take(
            dir.path().join(format!("single-{index}.mid")),
            Format::SingleTrack,
            &[track],
        );
        let human = success("inspect", &path, false);
        assert!(human.contains(&format!("tick 960 ({elapsed})")), "{human}");
    }
}

#[test]
fn the_library_state_report_keeps_independent_sequences_local() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = different_clocks();
    let state_of = |format| {
        let path = write_take(dir.path().join("state.mid"), format, &[&first, &second]);
        Take::read(&path).unwrap()
    };
    let independent = state_of(Format::Sequential);
    let report = independent.state_report(None).unwrap();
    let ends: Vec<_> = report
        .independent_sequences
        .unwrap()
        .iter()
        .map(|sequence| (sequence.sequence, sequence.end_tick))
        .collect();
    assert_eq!(ends, [(0, Some(1020)), (1, Some(1080))]);
    assert!(report.programs.programs.is_empty());
    assert!(report.controllers.controllers.is_empty());
    assert!(report.bends.bends.is_empty());
    assert!(report.unranked.is_empty());
    assert!(report.unranked_tempos.is_empty());
    let programs: Vec<_> = report
        .programs
        .stated
        .iter()
        .map(|event| (event.track, event.tick, event.program))
        .collect();
    assert_eq!(programs, [(0, 0, 7), (1, 0, 2)]);
    assert!(matches!(
        independent.state_report(Some("1:1".parse().unwrap())),
        Err(Error::NoSharedTimeline { .. })
    ));

    let parallel = state_of(Format::Parallel).state_report(None).unwrap();
    assert!(parallel.independent_sequences.is_none());
    assert!(matches!(
        &parallel.programs.programs[0].program,
        battuta::Reading::Indeterminate { candidates } if candidates.len() == 2
    ));
}

#[test]
fn tempo_and_elapsed_readings_need_one_shared_timeline() {
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let (first, second) = different_clocks();
    let tracks = [first.as_slice(), second.as_slice()];
    for sequences in [tracks.as_slice(), &tracks[..1]] {
        let path = write_take(
            dir.path().join("sequences.mid"),
            Format::Sequential,
            sequences,
        );
        let take = Take::read(&path).unwrap();
        assert_no_shared_timeline(take.tempo_at(960), &path);
        assert_no_shared_timeline(take.unranked_tempos(None), &path);
        assert_no_shared_timeline(take.elapsed_times(), &path);
    }
    for (format, tracks, (millis, source_tick, micros, bpm)) in [
        (
            Format::Parallel,
            tracks.as_slice(),
            (1500, 480, 1_000_000, 60.0),
        ),
        (Format::SingleTrack, &tracks[..1], (1000, 0, 500_000, 120.0)),
        (
            Format::SingleTrack,
            &tracks[1..],
            (1500, 480, 1_000_000, 60.0),
        ),
    ] {
        let path = write_take(dir.path().join("shared.mid"), format, tracks);
        let take = Take::read(&path).unwrap();
        let elapsed = take.elapsed_times().unwrap();
        assert_eq!(elapsed.elapsed_at(960), Ok(Duration::from_millis(millis)));

        let at = take.tempo_at(960).unwrap();
        assert_eq!((at.tick, at.stated_from), (960, Some(source_tick)));
        assert!(matches!(
            at.reading,
            Reading::Determinate { value }
                if value.micros_per_quarter == micros && value.beats_per_minute() == Some(bpm)
        ));

        let conflicts = take.unranked_tempos(None).unwrap();
        if format == Format::Parallel {
            let [conflict] = conflicts.as_slice() else {
                panic!("expected one conflict, got {conflicts:?}");
            };
            assert_eq!((conflict.from, conflict.until), (1000, None));
            let candidates: Vec<_> = conflict
                .candidates
                .iter()
                .map(|candidate| {
                    (
                        candidate.track,
                        candidate.tick,
                        candidate.value.micros_per_quarter,
                    )
                })
                .collect();
            assert_eq!(candidates, [(0, 1000, 400_000), (1, 1000, 750_000)]);
        } else {
            assert!(conflicts.is_empty(), "{conflicts:?}");
        }
    }
}

#[track_caller]
fn assert_opening_candidates<T: Debug + PartialEq, V>(reading: &Reading<V, T>, values: [T; 2]) {
    let Reading::Indeterminate { candidates } = reading else {
        panic!("expected an indeterminate opening reading");
    };
    let actual: Vec<_> = candidates
        .iter()
        .map(|candidate| {
            (
                candidate.track,
                candidate.track_names.as_ref(),
                candidate.tick,
                &candidate.value,
            )
        })
        .collect();
    let [first, second] = values.each_ref();
    assert_eq!(actual, [(0, &[][..], 0, first), (1, &[][..], 0, second)]);
}

#[test]
fn channel_state_and_rank_readings_need_one_shared_timeline() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = different_clocks();
    let tracks = [first.as_slice(), second.as_slice()];
    for sequences in [tracks.as_slice(), &tracks[..1]] {
        let path = write_take(
            dir.path().join("sequences.mid"),
            Format::Sequential,
            sequences,
        );
        let take = Take::read(&path).unwrap();
        assert_no_shared_timeline(take.programs_in(None), &path);
        assert_no_shared_timeline(take.controllers_in(None), &path);
        assert_no_shared_timeline(take.bends_in(None), &path);
        assert_no_shared_timeline(take.unranked(None), &path);
        assert_no_shared_timeline(take.channel_pressure_at(480), &path);
    }

    let path = write_take(dir.path().join("parallel.mid"), Format::Parallel, &tracks);
    let parallel = Take::read(&path).unwrap();
    assert_opening_candidates(
        &parallel.programs_in(None).unwrap().programs[0].program,
        [7, 2],
    );
    assert_opening_candidates(
        &parallel.controllers_in(None).unwrap().controllers[0].value,
        [Some(30), Some(90)],
    );
    assert_opening_candidates(
        &parallel.bends_in(None).unwrap().bends[0].value,
        [-128, 256],
    );
    let pressure = parallel.channel_pressure_at(480).unwrap();
    assert_eq!(
        (
            pressure[0].channel,
            pressure[0].tick,
            pressure[0].stated_from
        ),
        (0, 480, 0),
    );
    assert_opening_candidates(&pressure[0].reading, [18, 84]);
    let unranked_programs: Vec<_> = parallel
        .unranked(None)
        .unwrap()
        .into_iter()
        .filter(|site| site.state == State::Program && site.against == Against::Value)
        .map(|site| (site.track, site.against_track, site.tick, site.channel))
        .collect();
    assert_eq!(unranked_programs, [(0, 1, 0, Some(0)), (1, 0, 0, Some(0))]);

    for (events, program, controller, bend, pressure) in [
        (first.as_slice(), 7, 30, -128, 18),
        (second.as_slice(), 2, 90, 256, 84),
    ] {
        let path = write_take(
            dir.path().join("single.mid"),
            Format::SingleTrack,
            &[events],
        );
        let single = Take::read(&path).unwrap();
        assert_eq!(
            single.programs_in(None).unwrap().programs[0].program,
            Reading::Determinate { value: program }
        );
        assert_eq!(
            single.controllers_in(None).unwrap().controllers[0].value,
            Reading::Determinate { value: controller }
        );
        assert_eq!(
            single.bends_in(None).unwrap().bends[0].value,
            Reading::Determinate { value: bend }
        );
        assert_eq!(
            single.channel_pressure_at(480).unwrap()[0].reading,
            Reading::Determinate { value: pressure }
        );
        assert!(single.unranked(None).unwrap().is_empty());
    }
}

fn diff_output(before: &Path, after: &Path, json: bool) -> String {
    let mut child = mid();
    child.arg("diff").args([before, after]);
    if json {
        child.arg("--json");
    }
    let output = child.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn sequence_disclosure(report: &Value) -> &Value {
    &report["not_compared"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["kind"] == "independent_sequences")
        .unwrap_or_else(|| panic!("missing independent sequence disclosure: {report}"))["locations"]
        [0]
}

#[test]
fn diff_discloses_format_sequence_count_and_local_ends() {
    let dir = tempfile::tempdir().unwrap();
    let first = [tempo(80, 500_000), meta(80, MetaMessage::EndOfTrack)];
    let second = [meta(120, MetaMessage::EndOfTrack)];
    let later = [tempo(100, 500_000), meta(100, MetaMessage::EndOfTrack)];
    let same_end = [tempo(60, 500_000), meta(80, MetaMessage::EndOfTrack)];
    let added = [tempo(40, 500_000), meta(40, MetaMessage::EndOfTrack)];
    let original = write_take(
        dir.path().join("original.mid"),
        Format::Sequential,
        &[&first, &second],
    );
    let parallel = write_take(
        dir.path().join("parallel.mid"),
        Format::Parallel,
        &[&first, &second],
    );
    let structure_differs = |before: &Path, after: &Path| {
        let before = Take::read(before).unwrap();
        let after = Take::read(after).unwrap();
        !battuta::diff::diff(&before, &after, None)
            .unwrap()
            .is_empty()
    };

    for (before, after, formats) in [
        (&parallel, &original, (1, 2)),
        (&original, &parallel, (2, 1)),
    ] {
        let report: Value = serde_json::from_str(&diff_output(before, after, true)).unwrap();
        let disclosure = sequence_disclosure(&report);
        assert_eq!(
            (
                disclosure["before_format"].as_u64().unwrap(),
                disclosure["after_format"].as_u64().unwrap()
            ),
            formats
        );
        assert!(structure_differs(before, after));
        let human = diff_output(before, after, false);
        assert!(
            human.contains("MIDI format 1") && human.contains("MIDI format 2"),
            "{human}"
        );
        assert!(!human.contains("time signatures differ"), "{human}");
    }

    for (tracks, expected_ends, changed_structure) in [
        (
            vec![first.as_slice(), second.as_slice(), added.as_slice()],
            json!([80, 120, 40]),
            true,
        ),
        (
            vec![later.as_slice(), second.as_slice()],
            json!([100, 120]),
            true,
        ),
        (
            vec![same_end.as_slice(), second.as_slice()],
            json!([80, 120]),
            false,
        ),
    ] {
        let target = write_take(dir.path().join("target.mid"), Format::Sequential, &tracks);
        let report: Value = serde_json::from_str(&diff_output(&original, &target, true)).unwrap();
        let disclosure = sequence_disclosure(&report);
        assert_eq!(disclosure["before_tracks"], 2);
        assert_eq!(
            disclosure["after_tracks"],
            expected_ends.as_array().unwrap().len()
        );
        let ends: Vec<_> = disclosure["after_sequences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sequence| sequence["end_tick"].clone())
            .collect();
        assert_eq!(json!(ends), expected_ends);
        assert_eq!(disclosure["before_sequences"][0]["end_tick"], 80);
        assert!(report["length_ticks"].is_null(), "{report}");
        assert_eq!(structure_differs(&original, &target), changed_structure);
    }
}

#[test]
fn diff_distinguishes_premature_ends_from_valid_sequence_ends() {
    let dir = tempfile::tempdir().unwrap();
    let normal = [tempo(80, 500_000), meta(120, MetaMessage::EndOfTrack)];
    let premature = [
        meta(80, MetaMessage::EndOfTrack),
        tempo(80, 500_000),
        meta(120, MetaMessage::EndOfTrack),
    ];
    let second = [meta(160, MetaMessage::EndOfTrack)];
    let original = write_take(
        dir.path().join("original.mid"),
        Format::Sequential,
        &[&normal, &second],
    );
    let malformed = write_take(
        dir.path().join("malformed.mid"),
        Format::Sequential,
        &[&premature, &second],
    );
    let report: Value = serde_json::from_str(&diff_output(&original, &malformed, true)).unwrap();
    let sequence = sequence_disclosure(&report);
    assert_eq!(
        sequence["before_sequences"],
        json!([{"sequence": 0, "end_tick": 120}, {"sequence": 1, "end_tick": 160}])
    );
    assert_eq!(
        sequence["after_sequences"],
        json!([{"sequence": 0, "end_tick": null}, {"sequence": 1, "end_tick": 160}])
    );
    let disclosures = report["not_compared"].as_array().unwrap();
    assert_eq!(disclosures.len(), 2, "{report}");
    let fault = disclosures
        .iter()
        .find(|entry| entry["kind"] == "premature_end_of_track")
        .unwrap();
    assert_eq!(
        fault["locations"],
        json!([{"track": 0, "before_track_names": [], "after_track_names": [],
        "before": null, "after": {"tick": 80, "events_after": 2}}])
    );
}

#[test]
fn diff_names_where_written_state_changes_without_comparing_shared_readings() {
    let dir = tempfile::tempdir().unwrap();
    let sequence = |signature, program, changed_clock| {
        let mut events = vec![
            meta(0, MetaMessage::TimeSignature(signature, 2, 24, 8)),
            tempo(0, 500_000),
            program_change(0, program),
        ];
        if changed_clock {
            events.push(tempo(10, 400_000));
        }
        events.extend([
            strike(50, 60, 90),
            release(70, 60),
            meta(80, MetaMessage::EndOfTrack),
        ]);
        events
    };
    let first = sequence(4, 0, true);
    let second = sequence(4, 2, false);
    let moved_from = sequence(4, 0, false);
    let moved_to = sequence(4, 2, true);
    let changed_program = sequence(4, 1, true);
    let changed_signature = sequence(3, 2, false);

    for format in [Format::Sequential, Format::Parallel] {
        let before = write_take(dir.path().join("before.mid"), format, &[&first, &second]);
        let moved = write_take(
            dir.path().join("moved.mid"),
            format,
            &[&moved_from, &moved_to],
        );
        let program = write_take(
            dir.path().join("program.mid"),
            format,
            &[&changed_program, &second],
        );
        let metre = write_take(
            dir.path().join("metre.mid"),
            format,
            &[&first, &changed_signature],
        );
        for (after, written_changes) in [
            (&before, json!([])),
            (&moved, json!([0, 1])),
            (&program, json!([0])),
            (&metre, json!([1])),
        ] {
            let report: Value = serde_json::from_str(&diff_output(&before, after, true)).unwrap();
            if format == Format::Sequential {
                assert_eq!(
                    sequence_disclosure(&report)["state_statements_differ_on"],
                    written_changes
                );
                for field in [
                    "tempos",
                    "unranked_tempos",
                    "programs",
                    "unranked_programs",
                    "unranked_state_sites",
                    "unranked_sites",
                    "rank_disagreements",
                ] {
                    assert_eq!(report[field], json!([]), "{field}");
                }
                assert_eq!(report["bar_lines_differ"], false);
                assert_eq!(report["elapsed_times_differ"], false);
                let human = diff_output(&before, after, false);
                assert!(
                    human.contains("independent sequences") && human.contains("not compared"),
                    "{human}"
                );
                assert!(!human.contains("time signatures differ"), "{human}");
            } else {
                assert!(!report["not_compared"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["kind"] == "independent_sequences"));
                assert_eq!(report["tempos"], json!([]), "both tracks use one tempo map");
                assert_eq!(report["bar_lines_differ"], after == &metre);
                if after == &program {
                    assert_eq!(report["unranked_programs"].as_array().unwrap().len(), 1);
                }
            }
        }
    }
    let before = write_take(
        dir.path().join("single-before.mid"),
        Format::SingleTrack,
        &[&first],
    );
    let after = write_take(
        dir.path().join("single-after.mid"),
        Format::SingleTrack,
        &[&changed_program],
    );
    let single: Value = serde_json::from_str(&diff_output(&before, &after, true)).unwrap();
    assert_eq!(
        single["programs"],
        json!([{"at":0, "channel":0, "before":0, "after":1, "until":null}])
    );
}
