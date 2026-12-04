//! Rank as the oracle a comparison asks — ADR-0008's amendment, #33.
//!
//! Every Take here holds the *same events at the same Ticks* as the one it is
//! compared with. That is the whole point: the layers `mid diff` already had —
//! notes, Programs, Controllers — all answer "no differences" to every pair
//! below, because the difference is not in what the file says but in the order
//! it says it. A synthesiser hears two different things.
//!
//! What is deliberately not here is a comparison of two event streams, which
//! ADR-0007 refuses by name. Nothing below reads an event's position for its own
//! sake; each reads the order of a pair one event of which governs the other,
//! which is the only order the rule makes a claim about.

mod common;

/// The tolerance disclosure, which every `mid diff` writes to stderr. Not part
/// of any assertion here, and named so that a reader of the output below is not
/// left wondering where it went.
fn diff(before: &std::path::Path, after: &std::path::Path) -> String {
    common::human_output(&[
        "diff",
        before.to_str().expect("a path"),
        after.to_str().expect("a path"),
    ])
}

fn diff_json(before: &std::path::Path, after: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&common::json_output(&[
        "diff",
        before.to_str().expect("a path"),
        after.to_str().expect("a path"),
        "--json",
    ]))
    .expect("the payload is JSON")
}

/// A Program met after the notes it governs is a different Piece from the same
/// Program met before them.
///
/// The counterexample #29 asks for by name. Both Takes state program 40 on
/// channel 0 at Tick 0 and strike A4 there; `programs` agrees, the note lists
/// agree, and the after Take's chord sounds on whatever the channel was on
/// before — which, here, is nothing the file names.
#[test]
fn a_program_met_after_the_notes_it_governs_is_a_difference() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::program_change(0, 40),
            common::strike(0, 69),
            common::release(480, 69),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::program_change(0, 40),
            common::release(480, 69),
        ],
        &[],
    );

    assert_eq!(
        diff(&before, &after),
        "rank  bar 1 beat 1  channel 0  program before its notes  before follows the rule, \
         after does not; track 1 program 40 occurrence 0 vs strike t1:c0:p69:s0:n0: \
         state before note -> state after note\n"
    );
}

/// The same disagreement, the other way round, and everything the payload says
/// about it.
#[test]
fn the_payload_names_the_pair_and_says_which_take_follows_the_rule() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::program_change(0, 40),
            common::release(480, 69),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::program_change(0, 40),
            common::strike(0, 69),
            common::release(480, 69),
        ],
        &[],
    );

    let payload = diff_json(&before, &after);
    assert_eq!(
        payload["rank_disagreements"],
        serde_json::json!([{
            "tick": 0,
            "channel": 0,
            "pair": "program_before_strike",
            "before_is_correct": false,
            "after_is_correct": true,
            "relations": [{
                "statement": { "track": 1, "before_track_names": [], "after_track_names": [], "value": 40, "occurrence": 0 },
                "before_note": "t1:c0:p69:s0:n0",
                "after_note": "t1:c0:p69:s0:n0",
                "before_state_first": false,
                "after_state_first": true,
            }],
        }])
    );
    assert_eq!(payload["unranked_sites"], serde_json::json!([]));
    assert_eq!(
        diff(&before, &after),
        "rank  bar 1 beat 1  channel 0  program before its notes  after follows the rule, \
         before does not; track 1 program 40 occurrence 0 vs strike t1:c0:p69:s0:n0: \
         state after note -> state before note\n"
    );
}

/// A damper met before the notes it should not catch is a difference.
///
/// ADR-0008's second pair, and the one notation had already settled: a
/// pianist's `Ped.` under a beat means the foot comes down as the hand lifts.
/// The after Take's pedal arrives first and holds a note the Take ends there.
#[test]
fn a_damper_met_before_the_releases_at_its_tick_is_a_difference() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::release(480, 69),
            common::control_change(480, 64, 127),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::control_change(480, 64, 127),
            common::release(480, 69),
        ],
        &[],
    );

    assert_eq!(
        diff(&before, &after),
        "rank  bar 1 beat 2  channel 0  damper after its releases  before follows the rule, \
         after does not; track 1 CC64 127 occurrence 0 vs release t1:c0:p69:s0:n0: \
         state after note -> state before note\n"
    );
}

/// Two note-ons of a chord written the other way round are not a difference.
///
/// Neither note governs the other, so the rule ranks the pair not at all and
/// their written order carries no claim about the music. Reporting it would be
/// reporting the byte order of a chord, which is the event-stream comparison
/// ADR-0007 refuses.
#[test]
fn two_strikes_of_one_tick_carry_no_order_to_disagree_about() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::strike(0, 72),
            common::release(480, 69),
            common::release(480, 72),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 72),
            common::strike(0, 69),
            common::release(480, 72),
            common::release(480, 69),
        ],
        &[],
    );

    assert_eq!(diff(&before, &after), "no differences\n");
    assert_eq!(
        diff_json(&before, &after)["rank_disagreements"],
        serde_json::json!([])
    );
}

/// A Controller that is not the damper carries no ordering claim either.
///
/// The rule ADR-0008 states for a damper is notation's, and it is about a
/// damper. An expression curve met on the other side of a note at one Tick is
/// left alone rather than ranked by analogy — the pairs are the two the record
/// names, and a third would be this project inventing one.
#[test]
fn an_expression_value_and_a_release_carry_no_order_to_disagree_about() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::release(480, 69),
            common::control_change(480, 11, 100),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::control_change(480, 11, 100),
            common::release(480, 69),
        ],
        &[],
    );

    assert_eq!(diff(&before, &after), "no differences\n");
}

/// A Take compared with itself has no ordering disagreement with itself.
#[test]
fn a_take_does_not_disagree_with_itself_about_rank() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take_setting(
        &dir.path().join("take.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::program_change(0, 40),
            common::release(480, 69),
        ],
        &[],
    );

    assert_eq!(diff(&take, &take), "no differences\n");
}

/// A pair split across two tracks is reported as unranked and is not a
/// difference.
///
/// `build_take_stating_apart` writes the notes on one track and the Program on
/// another, which is exactly the place ADR-0008 says the file states no order
/// and none the rule can give. Both Takes leave it open, so neither can be
/// compared with the other — and `no differences` is still the answer, because
/// a site the question could not be put at is not an answer of "different".
#[test]
fn a_pair_split_across_two_tracks_is_reported_and_is_not_a_difference() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_stating_apart(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[common::program_change(0, 40)],
        &[(0, 480, 69)],
    );
    let after = common::build_take_stating_apart(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[common::program_change(0, 40)],
        &[(0, 480, 69)],
    );

    assert_eq!(
        diff(&before, &after),
        "no determinate differences; some content was not compared\n\
         unranked  bar 1 beat 1  channel 0  program before its notes  neither states an order \
         between the tracks\n\
         before  bar 1 beat 1  the program change for channel 0 on track 2 has no order the file states against notes of that channel on track 1  (t2:c0:s0)\n\
         after   bar 1 beat 1  the program change for channel 0 on track 2 has no order the file states against notes of that channel on track 1  (t2:c0:s0)\n"
    );

    let payload = diff_json(&before, &after);
    assert_eq!(payload["rank_disagreements"], serde_json::json!([]));
    assert_eq!(
        payload["unranked_sites"],
        serde_json::json!([{
            "tick": 0,
            "channel": 0,
            "pair": "program_before_strike",
            "in_before": true,
            "in_after": true,
        }])
    );
}

/// A note difference and an ordering difference are two layers of one answer,
/// and a reader can tell which is which.
///
/// #29's mixed counterexample. The velocity change and the reordering are
/// independent, and neither hides the other.
#[test]
fn a_note_change_and_an_ordering_change_are_both_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::program_change(0, 40),
            common::strike(0, 69),
            common::release(480, 69),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::program_change(0, 40),
            common::release(960, 69),
        ],
        &[],
    );

    let output = diff(&before, &after);
    assert!(
        output.starts_with(
            "rank     bar 1 beat 1  channel 0  program before its notes  before follows the rule, \
         after does not; track 1 program 40 occurrence 0 vs strike t1:c0:p69:s0:n0: \
         state before note -> state after note\n\
         changed  bar 1 beat 1  track 1    channel 0                 A4  duration 480 -> 960\n"
        ),
        "{output}"
    );
}

/// Every field the payload had before this is still there, under its own name
/// and its own type. #29's compatibility constraint, as an assertion.
#[test]
fn rank_fields_preserve_the_existing_diff_payload() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_take_setting(
        &dir.path().join("take.mid"),
        480,
        &[(0, 4, 4)],
        &[common::strike(0, 69), common::release(480, 69)],
        &[],
    );

    let payload = diff_json(&take, &take);
    for list in [
        "added",
        "bends",
        "changed",
        "controllers",
        "not_compared",
        "programs",
        "rank_disagreements",
        "removed",
        "tempos",
        "unranked_bends",
        "unranked_controllers",
        "unranked_programs",
        "unranked_sites",
        "unranked_state_sites",
        "unranked_tempos",
    ] {
        assert!(payload[list].is_array(), "{list} must remain a list");
    }
    for flag in ["bar_lines_differ", "elapsed_times_differ"] {
        assert!(payload[flag].is_boolean(), "{flag} must remain a boolean");
    }
    assert!(payload["tolerance_ticks"].is_u64());
    assert_eq!(
        payload.as_object().unwrap().get("length_ticks"),
        Some(&serde_json::Value::Null)
    );
}

/// A strike sharing a Tick with a damper is not what the damper is ranked
/// against.
///
/// ADR-0008 ranks a damper against the notes *released* at its Tick, and
/// against nothing else. A Tick that ends one note and begins another is the
/// limit `mid apply --help` states rather than a rule: one point cannot be both
/// after the releases and before the strikes, and this reports the half the
/// record decides rather than inventing the other.
#[test]
fn a_strike_at_the_dampers_tick_is_not_what_it_is_ranked_against() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::release(480, 69),
            common::strike(480, 71),
            common::control_change(480, 64, 127),
            common::release(960, 71),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::release(480, 69),
            common::control_change(480, 64, 127),
            common::strike(480, 71),
            common::release(960, 71),
        ],
        &[],
    );

    assert_eq!(diff(&before, &after), "no differences\n");
}

/// A note-on at velocity zero is a release here too.
///
/// The format spells a release two ways and `fixtures/stacked.mid` uses both.
/// Counting the second spelling as a strike would leave a damper ranked against
/// nothing at a Tick where it is ranked against something — the same mistake the
/// placement rule avoids one layer down, made by the reading instead of by the
/// write.
#[test]
fn a_note_on_at_velocity_zero_is_a_release_for_the_damper_too() {
    fn released(tick: u32, key: u8) -> (u32, midly::TrackEventKind<'static>) {
        (
            tick,
            midly::TrackEventKind::Midi {
                channel: midly::num::u4::new(0),
                message: midly::MidiMessage::NoteOn {
                    key: midly::num::u7::new(key),
                    vel: midly::num::u7::new(0),
                },
            },
        )
    }

    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            released(480, 69),
            common::control_change(480, 64, 127),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 69),
            common::control_change(480, 64, 127),
            released(480, 69),
        ],
        &[],
    );

    assert_eq!(
        diff(&before, &after),
        "rank  bar 1 beat 2  channel 0  damper after its releases  before follows the rule, \
         after does not; track 1 CC64 127 occurrence 0 vs release t1:c0:p69:s0:n0: \
         state after note -> state before note\n"
    );
}

/// A pair only one of the two Takes carries is not an ordering difference.
///
/// The after Take states no Program at all, so there is nothing at that Tick
/// whose order could disagree with anything. What changed is the content, and
/// `programs` already says so; reporting it here as well would be one change
/// counted twice under two names, and would tell a reader that an ordering they
/// never wrote is wrong.
#[test]
fn a_pair_the_other_take_does_not_carry_is_not_an_ordering_difference() {
    let dir = tempfile::tempdir().expect("temp dir");
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::program_change(0, 40),
            common::strike(0, 69),
            common::release(480, 69),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[common::strike(0, 69), common::release(480, 69)],
        &[],
    );

    assert_eq!(
        diff(&before, &after),
        "program  bar 1 beat 1  channel 0  40 (GM violin) -> unstated\n"
    );
    assert_eq!(
        diff_json(&before, &after)["rank_disagreements"],
        serde_json::json!([])
    );
}

/// A mixed site can change its Program/strike relations while both Takes
/// depart from the placement rule. See #33.
#[test]
fn two_mixed_program_sites_can_disagree_about_which_strike_precedes_the_program() {
    let dir = tempfile::tempdir().expect("temp dir");
    let build = |name: &str, first, second| {
        common::build_take_setting(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &[
                common::program_change(0, 0),
                common::strike(480, first),
                common::program_change(480, 40),
                common::strike(480, second),
                common::release(960, 60),
                common::release(960, 64),
            ],
            &[],
        )
    };
    let before = build("before.mid", 60, 64);
    let after = build("after.mid", 64, 60);
    for take in [&before, &after] {
        assert_eq!(diff(take, take), "no differences\n");
    }
    for (left, right) in [(&before, &after), (&after, &before)] {
        let payload = diff_json(left, right);
        assert_eq!(payload["changed"], serde_json::json!([]));
        assert_eq!(payload["programs"], serde_json::json!([]));
        assert_eq!(payload["rank_disagreements"].as_array().unwrap().len(), 1);
        let rank = &payload["rank_disagreements"][0];
        assert_eq!(rank["before_is_correct"], false);
        assert_eq!(rank["after_is_correct"], false);
        let first_pitch = if left == &before { 60 } else { 64 };
        let second_pitch = if left == &before { 64 } else { 60 };
        assert_eq!(
            rank["relations"],
            serde_json::json!([
                {
                    "statement": {"track": 1, "before_track_names": [], "after_track_names": [], "value": 40, "occurrence": 0},
                    "before_note": format!("t1:c0:p{first_pitch}:s480:n0"),
                    "after_note": format!("t1:c0:p{first_pitch}:s480:n0"),
                    "before_state_first": false, "after_state_first": true,
                },
                {
                    "statement": {"track": 1, "before_track_names": [], "after_track_names": [], "value": 40, "occurrence": 0},
                    "before_note": format!("t1:c0:p{second_pitch}:s480:n0"),
                    "after_note": format!("t1:c0:p{second_pitch}:s480:n0"),
                    "before_state_first": true, "after_state_first": false,
                }
            ])
        );
        let human = diff(left, right);
        assert!(human.contains("neither follows the rule"));
        assert!(human.contains(&format!(
            "strike t1:c0:p{first_pitch}:s480:n0: state after note -> state before note"
        )));
        assert!(human.contains(&format!(
            "strike t1:c0:p{second_pitch}:s480:n0: state before note -> state after note"
        )));
    }
}

/// A one-sided cross-track pair is still disclosed in either comparison
/// direction, even when the other Take carries no pair. See #33.
#[test]
fn a_one_sided_unranked_site_is_disclosed_in_both_comparison_directions() {
    let dir = tempfile::tempdir().expect("temp dir");
    let unranked = common::build_take_stating_apart(
        &dir.path().join("unranked.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::program_change(0, 40),
            common::program_change(480, 40),
        ],
        &[(480, 480, 69)],
    );
    let absent = common::build_take_stating_apart(
        &dir.path().join("absent.mid"),
        480,
        &[(0, 4, 4)],
        &[common::program_change(0, 40)],
        &[(480, 480, 69)],
    );
    for (left, right, in_before, in_after) in [
        (&unranked, &absent, true, false),
        (&absent, &unranked, false, true),
    ] {
        let payload = diff_json(left, right);
        assert_eq!(payload["rank_disagreements"], serde_json::json!([]));
        assert!(battuta::diff::diff(
            &battuta::Take::read(left).expect("before Take"),
            &battuta::Take::read(right).expect("after Take"),
            Some(0),
        )
        .expect("comparable Takes")
        .is_empty());
        assert_eq!(
            payload["unranked_sites"],
            serde_json::json!([{
                "tick": 480,
                "channel": 0,
                "pair": "program_before_strike",
                "in_before": in_before,
                "in_after": in_after,
            }])
        );
    }
}

/// Permuting strikes on one side of a Program changes no causal relation. #33.
#[test]
fn a_mixed_site_ignores_strike_permutations_that_do_not_cross_the_state() {
    let dir = tempfile::tempdir().unwrap();
    let build = |name: &str, first, second| {
        common::build_take_setting(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &[
                common::strike(0, first),
                common::strike(0, second),
                common::program_change(0, 40),
                common::strike(0, 67),
                common::release(480, 60),
                common::release(480, 64),
                common::release(480, 67),
            ],
            &[],
        )
    };
    let before = build("before.mid", 60, 64);
    let after = build("after.mid", 64, 60);
    assert_eq!(diff(&before, &after), "no differences\n");
    assert_eq!(diff(&after, &before), "no differences\n");
}

/// Repeated statements and colliding notes retain their own occurrences. The
/// second Program 40 selects a new Bank, so crossing it changes the strike
/// even though the Program number repeats (#33, #147).
#[test]
fn duplicate_notes_and_statements_keep_their_corresponding_relations() {
    let dir = tempfile::tempdir().unwrap();
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::control_change(0, 0, 0),
            common::strike(0, 60),
            common::program_change(0, 40),
            common::control_change(0, 0, 8),
            common::strike(0, 60),
            common::program_change(0, 40),
            common::release(480, 60),
            common::release(480, 60),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::control_change(0, 0, 0),
            common::strike(0, 60),
            common::program_change(0, 40),
            common::control_change(0, 0, 8),
            common::program_change(0, 40),
            common::strike(0, 60),
            common::release(480, 60),
            common::release(480, 60),
        ],
        &[],
    );
    let payload = diff_json(&before, &after);
    assert_eq!(payload["changed"], serde_json::json!([]));
    assert_eq!(
        payload["rank_disagreements"][0]["relations"],
        serde_json::json!([{
            "statement": {"track": 1, "before_track_names": [], "after_track_names": [], "value": 40, "occurrence": 1},
            "before_note": "t1:c0:p60:s0:n1", "after_note": "t1:c0:p60:s0:n1",
            "before_state_first": false, "after_state_first": true,
        }])
    );
    assert_eq!(diff(&before, &before), "no differences\n");
    assert_eq!(diff(&after, &after), "no differences\n");
}

/// Damper relations name the released note and its original start, rather
/// than the release's position in a list. #33.
#[test]
fn mixed_damper_sites_report_which_note_release_crossed_the_state() {
    let dir = tempfile::tempdir().unwrap();
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 60),
            common::strike(240, 64),
            common::release(480, 60),
            common::control_change(480, 64, 127),
            common::release(480, 64),
        ],
        &[],
    );
    let after = common::build_take_setting(
        &dir.path().join("after.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::strike(0, 60),
            common::strike(240, 64),
            common::release(480, 64),
            common::control_change(480, 64, 127),
            common::release(480, 60),
        ],
        &[],
    );
    let payload = diff_json(&before, &after);
    assert_eq!(payload["changed"], serde_json::json!([]));
    let rank = &payload["rank_disagreements"][0];
    assert_eq!(rank["pair"], "damper_after_release");
    assert_eq!(rank["before_is_correct"], false);
    assert_eq!(rank["after_is_correct"], false);
    assert_eq!(
        rank["relations"],
        serde_json::json!([
            { "statement": {"track": 1, "before_track_names": [], "after_track_names": [], "value": 127, "occurrence": 0},
              "before_note": "t1:c0:p60:s0:n0", "after_note": "t1:c0:p60:s0:n0",
              "before_state_first": false, "after_state_first": true },
            { "statement": {"track": 1, "before_track_names": [], "after_track_names": [], "value": 127, "occurrence": 0},
              "before_note": "t1:c0:p64:s240:n0", "after_note": "t1:c0:p64:s240:n0",
              "before_state_first": true, "after_state_first": false }
        ])
    );
    let human = diff(&before, &after);
    assert!(human.contains("release t1:c0:p60:s0:n0: state after note -> state before note"));
    assert!(human.contains("release t1:c0:p64:s240:n0: state before note -> state after note"));
    assert_eq!(diff(&before, &before), "no differences\n");
}

/// Rank uses the correspondence selected by diff's existing tolerance. #33.
#[test]
fn rank_reuses_note_matching_and_does_not_match_unrelated_statements() {
    let dir = tempfile::tempdir().unwrap();
    let before = common::build_take_setting(
        &dir.path().join("before.mid"),
        480,
        &[(0, 4, 4)],
        &[
            common::program_change(0, 40),
            common::strike(0, 60),
            common::release(480, 60),
        ],
        &[],
    );
    let build = |name: &str, value| {
        common::build_take_setting(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &[
                common::strike(0, 64),
                common::program_change(0, value),
                common::release(480, 64),
            ],
            &[],
        )
    };
    let after = build("after.mid", 40);
    let changed_state = build("changed-state.mid", 41);
    let read = |path: &std::path::Path| battuta::Take::read(path).unwrap();
    let exact = battuta::diff::diff(&read(&before), &read(&after), Some(0)).unwrap();
    assert!(exact.rank_disagreements.is_empty());
    assert_eq!(exact.added.len(), 1);
    assert_eq!(exact.removed.len(), 1);
    let inferred = battuta::diff::diff(&read(&before), &read(&after), None).unwrap();
    assert_eq!(inferred.rank_disagreements.len(), 1);
    let relation = &inferred.rank_disagreements[0].relations[0];
    let battuta::rank::RankRelationChange::StatementNote {
        before_note,
        after_note,
        ..
    } = relation
    else {
        panic!("the program is ranked against a strike");
    };
    assert_eq!(before_note.to_string(), "t1:c0:p60:s0:n0");
    assert_eq!(after_note.to_string(), "t1:c0:p64:s0:n0");
    let human = diff(&before, &after);
    assert!(human.contains("t1:c0:p60:s0:n0 -> t1:c0:p64:s0:n0"));
    let unmatched = battuta::diff::diff(&read(&before), &read(&changed_state), None).unwrap();
    assert!(unmatched.rank_disagreements.is_empty());
    assert!(!unmatched.programs.is_empty());
}

#[test]
fn same_tick_cuts_disagree_with_a_strike_only_on_its_channel() {
    use common::{build_state_tracks, control_change, release_on, strike_on};

    let dir = tempfile::tempdir().unwrap();
    for controller in [120, 123, 7] {
        for strike_channel in [0, 1] {
            let cut = control_change(0, controller, if controller == 7 { 40 } else { 0 });
            let strike = strike_on(strike_channel, 0, 60);
            let release = release_on(strike_channel, 480, 60);
            let before = build_state_tracks(
                &dir.path().join("before.mid"),
                &[vec![cut, strike, release]],
            );
            let after =
                build_state_tracks(&dir.path().join("after.mid"), &[vec![strike, cut, release]]);
            let causal = controller != 7 && strike_channel == 0;
            for (source, target) in [(&before, &after), (&after, &before)] {
                let diff = diff_json(source, target);
                let sites = diff["rank_disagreements"].as_array().unwrap();
                assert_eq!(
                    sites.len(),
                    usize::from(causal),
                    "CC{controller} and strike on channel {strike_channel}: {diff}"
                );
                if causal {
                    assert_eq!(sites[0]["tick"], 0);
                    assert_eq!(sites[0]["channel"], 0);
                }
            }
        }
    }
}

#[test]
fn derive_does_not_return_an_empty_edit_set_for_a_cut_order_swap() {
    use common::{build_state_tracks, control_change, release, strike};
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    for number in [120, 123] {
        let cut = control_change(0, number, 0);
        let strike = strike(0, 60);
        let release = release(480, 60);
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[vec![cut, strike, release]],
        );
        let after =
            build_state_tracks(&dir.path().join("after.mid"), &[vec![strike, cut, release]]);
        let edits = dir.path().join("edits.json");
        for (source, target) in [(&before, &after), (&after, &before)] {
            let assertion = common::mid()
                .arg("derive")
                .args([source, target])
                .arg("-o")
                .arg(&edits)
                .arg("--json")
                .assert()
                .failure();
            let report: Value = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
            assert_eq!(
                report["refusal"],
                json!([{"kind": "event_order", "track": 0, "tick": 0}])
            );
            assert!(!edits.exists());
        }
    }
}

#[test]
fn a_sostenuto_pedal_captures_the_strike_only_if_the_strike_came_first() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let pedal = control_change(0, 66, 127);
    let onset = strike(0, 60);
    let tail = [release(480, 60), control_change(1440, 66, 0)];
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[[&[pedal, onset], &tail[..]].concat()],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[[&[onset, pedal], &tail[..]].concat()],
    );
    assert_rank_swap(&before, &after, 0);
}

fn assert_rank_swap(before: &std::path::Path, after: &std::path::Path, tick: u32) {
    use serde_json::{json, Value};

    let edits = before.with_file_name("edits.json");
    for (source, target) in [(before, after), (after, before)] {
        assert_rank_site(source, target, tick);

        let outcome = common::mid()
            .arg("derive")
            .args([source, target])
            .arg("-o")
            .arg(&edits)
            .arg("--json")
            .assert()
            .failure();
        let report: Value = serde_json::from_slice(&outcome.get_output().stdout).unwrap();
        assert_eq!(
            report["refusal"],
            json!([{"kind": "event_order", "track": 0, "tick": tick}])
        );
        assert!(!edits.exists());
    }
}

fn assert_rank_site(before: &std::path::Path, after: &std::path::Path, tick: u32) {
    let diff = diff_json(before, after);
    let sites = diff["rank_disagreements"].as_array().unwrap();
    assert_eq!(sites.len(), 1, "{diff}");
    assert_eq!(sites[0]["tick"], tick);
    assert_eq!(sites[0]["channel"], 0);
}

#[test]
fn the_bank_selected_when_the_program_changes_is_a_rank_relation() {
    use common::{build_state_tracks, control_change, program_change};

    let dir = tempfile::tempdir().unwrap();
    for number in [0, 32] {
        let bank = control_change(0, number, 8);
        let program = program_change(0, 4);
        let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![bank, program]]);
        let after = build_state_tracks(&dir.path().join("after.mid"), &[vec![program, bank]]);
        assert_rank_swap(&before, &after, 0);
        let report = diff_json(&before, &after);
        let site = &report["rank_disagreements"][0];
        assert_eq!(site["pair"], "bank_select_before_program");
        assert_eq!(site["before_is_correct"], true);
        assert_eq!(site["after_is_correct"], false);
        let relation = &site["relations"][0];
        assert_eq!(relation["statement"]["controller"], number);
        assert_eq!(relation["statement"]["value"], 8);
        assert!(relation["other_statement"].get("controller").is_none());
        assert_eq!(relation["other_statement"]["value"], 4);
        assert_eq!(relation["before_statement_first"], true);
        assert_eq!(relation["after_statement_first"], false);
    }
}

#[test]
fn parameter_selection_orders_with_every_data_entry_spelling() {
    use common::{build_state_tracks, control_change, event_stream, mid};
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    for selection in [98, 99, 100, 101] {
        for data in [6, 38, 96, 97] {
            let address = control_change(0, selection, 0);
            let value = control_change(0, data, 0);
            let before =
                build_state_tracks(&dir.path().join("before.mid"), &[vec![address, value]]);
            let after = build_state_tracks(&dir.path().join("after.mid"), &[vec![value, address]]);
            if selection < 100 {
                assert_rank_swap(&before, &after, 0);
                continue;
            }

            assert_rank_site(&before, &after, 0);
            assert_rank_site(&after, &before, 0);
            let refusal = mid()
                .args(["derive", "--json"])
                .args([&before, &after])
                .arg("-o")
                .arg(&edits)
                .assert()
                .failure();
            let report: Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
            assert_eq!(
                report["refusal"],
                json!([{"kind":"event_order","track":0,"tick":0}])
            );
            assert!(!edits.exists());

            let derived = mid()
                .args(["derive", "--json"])
                .args([&after, &before])
                .arg("-o")
                .arg(&edits)
                .assert()
                .success();
            let report: Value = serde_json::from_slice(&derived.get_output().stdout).unwrap();
            assert_eq!(report["replay"]["kind"], "event_for_event");
            mid()
                .arg("apply")
                .args([&after, &edits])
                .arg("-o")
                .arg(&replay)
                .assert()
                .success();
            assert_eq!(event_stream(&replay), event_stream(&before));
            std::fs::remove_file(&edits).unwrap();
        }
    }
}

#[test]
fn all_notes_off_reads_the_damper_and_changes_which_notes_sostenuto_can_capture() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for pedal in [64, 66] {
        let cut = control_change(480, 123, 0);
        let down = control_change(480, pedal, 127);
        let onset = strike(0, 60);
        let tail = [release(1200, 60), control_change(1440, pedal, 0)];
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[[&[onset, cut, down], &tail[..]].concat()],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[[&[onset, down, cut], &tail[..]].concat()],
        );
        assert_rank_swap(&before, &after, 480);
    }
}

#[test]
fn a_release_reads_whether_the_sostenuto_pedal_captured_the_note() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let onset = strike(0, 60);
    let lift = release(480, 60);
    let down = control_change(480, 66, 127);
    let up = control_change(1440, 66, 0);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![onset, lift, down, up]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![onset, down, lift, up]],
    );
    assert_rank_swap(&before, &after, 480);
}

#[test]
fn combine_refuses_an_opposite_bank_order_that_the_source_edit_set_did_not_write() {
    use common::{build_state_tracks, control_change, event_stream, program_change};

    let dir = tempfile::tempdir().unwrap();
    let bank = control_change(0, 0, 8);
    let program = program_change(0, 4);
    let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![bank, program]]);
    let opposite = build_state_tracks(&dir.path().join("opposite.mid"), &[vec![program, bank]]);
    let edits = common::empty_edit_set(dir.path());
    let combined = dir.path().join("combined.mid");
    let combine = |other: &std::path::Path| {
        common::mid()
            .arg("combine")
            .arg(&before)
            .arg("--side")
            .args([&before, &edits])
            .arg("--side")
            .args([other, &edits])
            .arg("-o")
            .arg(&combined)
            .arg("--json")
            .assert()
    };
    combine(&before).success();
    assert_eq!(event_stream(&combined), event_stream(&before));

    let refusal = combine(&opposite).failure();
    let report: serde_json::Value = serde_json::from_slice(&refusal.get_output().stdout).unwrap();
    assert_eq!(report["refusal"]["kind"], "source_evidence_mismatch");
    assert_eq!(event_stream(&combined), event_stream(&before));
}

#[test]
fn a_controller_reset_orders_only_with_values_it_changes_under_rp015() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    for (controller, value, differs) in [
        (1, 127, true),
        (11, 0, true),
        (64, 127, true),
        (65, 127, true),
        (66, 127, true),
        (67, 127, true),
        (98, 0, true),
        (99, 0, true),
        (100, 0, true),
        (101, 0, true),
        (1, 0, false),
        (11, 127, false),
        (64, 0, false),
        (66, 0, false),
        (0, 8, false),
        (32, 8, false),
        (7, 45, false),
        (10, 45, false),
        (70, 45, false),
        (91, 45, false),
        (21, 45, false),
    ] {
        let reset = control_change(480, 121, 0);
        let statement = control_change(480, controller, value);
        let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![reset, statement]]);
        let after = build_state_tracks(&dir.path().join("after.mid"), &[vec![statement, reset]]);
        for (source, target) in [(&before, &after), (&after, &before)] {
            let report = diff_json(source, target);
            let sites = report["rank_disagreements"].as_array().unwrap();
            assert_eq!(
                sites.len(),
                usize::from(differs),
                "CC{controller}={value}: {report}"
            );
            if differs {
                assert_eq!(sites[0]["tick"], 480);
                assert_derive_replays_or_locates_order(source, target, 480);
            }
        }
    }
}

#[test]
fn controller_reset_and_each_release_order_converge_before_the_tick_ends() {
    use common::{build_state_tracks, control_change, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let before_tick = [control_change(0, 64, 127), strike(0, 60)];
    let reset = control_change(480, 121, 0);
    for (release, tail) in [
        (release(480, 60), vec![]),
        (control_change(480, 123, 0), vec![release(1440, 60)]),
    ] {
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[[&before_tick[..], &[release, reset], &tail[..]].concat()],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[[&before_tick[..], &[reset, release], &tail[..]].concat()],
        );
        assert_eq!(diff_json(&before, &after)["rank_disagreements"], json!([]));
        assert_eq!(diff_json(&after, &before)["rank_disagreements"], json!([]));
    }
}

#[test]
fn controller_reset_orders_with_data_that_reads_the_parameter_selection() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let rpn_msb = control_change(0, 101, 0);
    let rpn_lsb = control_change(0, 100, 0);
    for controller in [6, 38, 96, 97] {
        let reset = control_change(480, 121, 0);
        let data = control_change(480, controller, 12);
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[vec![rpn_msb, rpn_lsb, reset, data]],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[vec![rpn_msb, rpn_lsb, data, reset]],
        );
        for (source, target) in [(&before, &after), (&after, &before)] {
            let report = diff_json(source, target);
            let sites = report["rank_disagreements"].as_array().unwrap();
            assert_eq!(sites.len(), 1, "CC{controller}: {report}");
            assert_eq!(sites[0]["tick"], 480);
            assert_derive_replays_or_locates_order(source, target, 480);
        }
    }
}

#[test]
fn program_zero_can_change_the_preset_of_a_same_tick_strike() {
    use common::{build_state_tracks, program_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let current = program_change(0, 8);
    let next = program_change(480, 0);
    let onset = strike(480, 60);
    let lift = release(960, 60);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![current, next, onset, lift]],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![current, onset, next, lift]],
    );
    let report = diff_json(&before, &after);
    assert_eq!(report["rank_disagreements"][0]["tick"], 480);
    assert_eq!(
        report["rank_disagreements"][0]["pair"],
        "program_before_strike"
    );
}

#[test]
fn a_controller_reset_centres_bend_and_clears_both_pressure_messages() {
    use common::{build_state_tracks, control_change, pitch_bend, release, strike};
    use midly::{
        num::{u4, u7},
        MidiMessage, TrackEventKind,
    };

    let dir = tempfile::tempdir().unwrap();
    let reset = control_change(480, 121, 0);
    let pressure = |message| {
        (
            480,
            TrackEventKind::Midi {
                channel: u4::new(0),
                message,
            },
        )
    };
    for (message, kind, expected_value) in [
        (pitch_bend(480, 8191), "bend", 8191),
        (
            pressure(MidiMessage::ChannelAftertouch { vel: u7::new(127) }),
            "channel_pressure",
            127,
        ),
        (
            pressure(MidiMessage::Aftertouch {
                key: u7::new(60),
                vel: u7::new(127),
            }),
            "polyphonic_pressure",
            127,
        ),
        (pitch_bend(480, 0), "bend", 0),
        (
            pressure(MidiMessage::ChannelAftertouch { vel: u7::new(0) }),
            "channel_pressure",
            0,
        ),
    ] {
        let prefix = strike(0, 60);
        let suffix = release(1440, 60);
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[vec![prefix, reset, message, suffix]],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[vec![prefix, message, reset, suffix]],
        );
        let report = diff_json(&before, &after);
        let sites = report["rank_disagreements"].as_array().unwrap();
        assert_eq!(
            sites.len(),
            usize::from(expected_value != 0),
            "{kind}: {report}"
        );
        if expected_value != 0 {
            let second = &sites[0]["relations"][0]["other_statement"];
            assert_eq!(second["kind"], kind);
            assert_eq!(second["value"], expected_value);
            assert_derive_replays_or_locates_order(&before, &after, 480);
            assert_derive_replays_or_locates_order(&after, &before, 480);
        }
    }
}

#[test]
fn entry_and_increment_address_the_same_parameter_component_under_rp018() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    for (parameter, data, value) in [(0, 38, 20), (2, 6, 66), (2, 6, 126)] {
        let msb = control_change(0, 101, 0);
        let lsb = control_change(0, 100, parameter);
        let entry = control_change(480, data, value);
        let increment = control_change(480, 96, 0);
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[vec![msb, lsb, entry, increment]],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[vec![msb, lsb, increment, entry]],
        );
        assert_rank_swap(&before, &after, 480);
    }
}

#[test]
fn the_last_of_two_parameter_families_selected_at_a_tick_changes_what_data_targets() {
    use common::{build_state_tracks, control_change};

    let dir = tempfile::tempdir().unwrap();
    let prefix = [
        control_change(0, 101, 0),
        control_change(0, 100, 0),
        control_change(120, 99, 0),
        control_change(120, 98, 0),
    ];
    let registered = control_change(480, 100, 0);
    let assignable = control_change(480, 98, 0);
    let data = control_change(960, 6, 12);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[[&prefix[..], &[registered, assignable, data]].concat()],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[[&prefix[..], &[assignable, registered, data]].concat()],
    );
    assert_rank_swap(&before, &after, 480);
}

fn assert_derive_replays_or_locates_order(
    before: &std::path::Path,
    after: &std::path::Path,
    tick: u32,
) {
    use common::{event_stream, mid};
    use serde_json::Value;

    let temp = tempfile::tempdir().unwrap();
    let edits = temp.path().join("edits.json");
    let output = mid()
        .arg("derive")
        .args([before, after])
        .arg("-o")
        .arg(&edits)
        .arg("--json")
        .output()
        .unwrap();
    if output.status.success() {
        let replay = temp.path().join("replay.mid");
        mid()
            .arg("apply")
            .arg(before)
            .arg(&edits)
            .arg("-o")
            .arg(&replay)
            .assert()
            .success();
        assert_eq!(event_stream(&replay), event_stream(after));
    } else {
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            report["refusal"].as_array().unwrap().iter().any(|site| {
                site["track"] == 0
                    && site["tick"] == tick
                    && matches!(site["kind"].as_str(), Some("event_order" | "controller"))
            }),
            "{report}"
        );
        assert!(!edits.exists());
    }
}

#[test]
fn same_address_reordering_is_reported_as_the_value_left_in_force() {
    use common::{build_state_tracks, control_change};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let a = control_change(0, 11, 20);
    let b = control_change(0, 11, 40);
    let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![a, b]]);
    let after = build_state_tracks(&dir.path().join("after.mid"), &[vec![b, a]]);
    let report = diff_json(&before, &after);
    assert_eq!(report["rank_disagreements"], json!([]));
    assert_eq!(report["controllers"][0]["before"]["at_start"], 40);
    assert_eq!(report["controllers"][0]["after"]["at_start"], 20);
}

#[test]
fn releasing_sostenuto_does_not_state_a_transfer_to_the_damper() {
    use common::{build_state_tracks, control_change, program_change, release, strike};
    use midly::{Format, Smf};
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let damper = control_change(480, 64, 127);
    let sostenuto = control_change(480, 66, 0);
    let format_zero = |name, pair: &[(u32, midly::TrackEventKind<'static>)]| {
        let path = build_state_tracks(
            &dir.path().join(name),
            &[[
                &[
                    program_change(0, 19),
                    strike(0, 60),
                    control_change(120, 66, 127),
                    release(240, 60),
                ],
                pair,
                &[control_change(1440, 64, 0)],
            ]
            .concat()],
        );
        let bytes = std::fs::read(&path).unwrap();
        let mut smf = Smf::parse(&bytes).unwrap();
        smf.header.format = Format::SingleTrack;
        smf.save(&path).unwrap();
        path
    };

    let before = format_zero("before.mid", &[damper, sostenuto][..]);
    let after = format_zero("after.mid", &[sostenuto, damper][..]);
    for (source, target) in [(&before, &after), (&after, &before)] {
        assert_eq!(diff_json(source, target)["rank_disagreements"], json!([]));
        let edits = dir.path().join("edits.json");
        common::mid()
            .arg("derive")
            .args([source, target])
            .arg("-o")
            .arg(&edits)
            .assert()
            .success();
        let result: Value = serde_json::from_slice(&std::fs::read(edits).unwrap()).unwrap();
        assert_eq!(result, json!({"edits": []}));
    }
}

fn bank_edit() -> serde_json::Value {
    serde_json::json!({"kind": "set_controller", "track": 0, "channel": 0,
                       "tick": 0, "controller": 0, "value": 8})
}

fn bank_rank_cases(
    dir: &std::path::Path,
) -> [(&'static str, std::path::PathBuf, std::path::PathBuf); 3] {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let program = program_change(0, 4);
    let tail = [strike(0, 60), release(480, 60)];
    let previous = control_change(0, 0, 0);
    let chosen = control_change(0, 0, 8);
    [
        ("insert", vec![program], vec![chosen, program]),
        (
            "replace-before",
            vec![previous, program],
            vec![chosen, program],
        ),
        (
            "replace-after",
            vec![program, previous],
            vec![program, chosen],
        ),
    ]
    .map(|(case, source, expected)| {
        let before = build_state_tracks(
            &dir.join(format!("{case}-before.mid")),
            &[[source.as_slice(), &tail].concat()],
        );
        let target = build_state_tracks(
            &dir.join(format!("{case}-target.mid")),
            &[[expected.as_slice(), &tail].concat()],
        );
        (case, before, target)
    })
}

#[test]
fn apply_inserts_bank_selection_before_program_and_replaces_it_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let edit = common::edit_set(dir.path(), "set-bank", &bank_edit().to_string());
    for (case, before, target) in bank_rank_cases(dir.path()) {
        let after = dir.path().join(format!("{case}-after.mid"));
        common::mid()
            .arg("apply")
            .args([&before, &edit])
            .arg("-o")
            .arg(&after)
            .assert()
            .success();
        assert_eq!(
            common::event_stream(&after),
            common::event_stream(&target),
            "{case}"
        );
    }
}

#[test]
fn diff_reports_bank_value_changes_that_the_program_reads_when_rank_is_kept() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    for (case, before, target) in bank_rank_cases(dir.path()) {
        let report = diff_json(&before, &target);
        assert_eq!(report["rank_disagreements"], json!([]), "{case}");
        assert_eq!(report["controllers"], json!([]), "{case}");
        if case == "replace-after" {
            assert_eq!(diff(&before, &target), "no differences\n", "{case}");
            continue;
        }
        let programs = report["programs"].as_array().unwrap();
        assert_eq!(programs.len(), 1, "{case}");
        assert_eq!(programs[0]["before"], 4);
        assert_eq!(programs[0]["after"], 4);
        assert_eq!(programs[0]["after_bank"], json!({"msb": 8, "lsb": null}));
        let before_bank = if case == "insert" {
            json!(null)
        } else {
            json!({"msb": 0, "lsb": null})
        };
        assert_eq!(programs[0]["before_bank"], before_bank);
    }
    let (correct, reversed) = opposed_bank_orders(dir.path());
    for (source, target) in [(&correct, &reversed), (&reversed, &correct)] {
        let diff = diff_json(source, target);
        let sites = diff["rank_disagreements"].as_array().unwrap();
        assert_eq!(sites.len(), 1, "{diff}");
        assert_eq!(sites[0]["tick"], 0);
        assert_eq!(sites[0]["channel"], 0);
    }
}

fn opposed_bank_orders(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    use common::{build_state_tracks, control_change, program_change, release, strike};

    let bank = control_change(0, 0, 8);
    let program = program_change(0, 4);
    let tail = [strike(0, 60), release(480, 60)];
    let build = |name, pair: [_; 2]| {
        build_state_tracks(&dir.join(name), &[[pair.as_slice(), &tail].concat()])
    };
    (
        build("bank-first.mid", [bank, program]),
        build("program-first.mid", [program, bank]),
    )
}

#[test]
fn derive_finds_the_bank_edit_and_refuses_to_reorder_bank_and_program() {
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let expected = json!({"edits": [bank_edit()]});
    for (case, before, target) in bank_rank_cases(dir.path()) {
        let derived = dir.path().join(format!("{case}-derived.json"));
        common::mid()
            .arg("derive")
            .args([&before, &target])
            .arg("-o")
            .arg(&derived)
            .assert()
            .success();
        let result: Value = serde_json::from_slice(&std::fs::read(derived).unwrap()).unwrap();
        assert_eq!(result, expected, "{case}");
    }
    let (correct, reversed) = opposed_bank_orders(dir.path());
    let edits = dir.path().join("no-edits.json");
    for (source, target) in [(&correct, &reversed), (&reversed, &correct)] {
        let outcome = common::mid()
            .arg("derive")
            .args([source, target])
            .arg("-o")
            .arg(&edits)
            .arg("--json")
            .assert()
            .failure();
        let report: Value = serde_json::from_slice(&outcome.get_output().stdout).unwrap();
        assert_eq!(
            report["refusal"],
            json!([{"kind": "event_order", "track": 0, "tick": 0}])
        );
        assert!(!edits.exists());
    }
}

#[test]
fn a_new_parameter_selection_is_placed_before_data_entry_on_its_channel() {
    use common::{build_state_tracks, control_change, event_stream, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let data = control_change(0, 6, 12);
    let select = control_change(0, 101, 0);
    let onset = strike(0, 60);
    let lift = release(480, 60);
    let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![data, onset, lift]]);
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[vec![select, data, onset, lift]],
    );
    let edit = json!({"kind": "set_controller", "track": 0, "channel": 0,
                      "tick": 0, "controller": 101, "value": 0});
    let after = common::apply_state_case(&before, &edit.to_string(), &[], true);
    assert_eq!(event_stream(&after), event_stream(&target));
}

#[test]
fn a_preparation_still_goes_before_its_reader_when_it_was_written_later_in_the_edit_set() {
    use common::{
        build_state_tracks, control_change, event_stream, program_change, release, strike,
    };
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let onset = strike(0, 60);
    let lift = release(480, 60);
    let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![onset, lift]]);
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[vec![
            control_change(0, 32, 8),
            program_change(0, 4),
            control_change(0, 11, 50),
            onset,
            lift,
        ]],
    );
    let program = json!({"kind": "set_program", "track": 0, "channel": 0, "tick": 0, "program": 4});
    let bank = json!({"kind": "set_controller", "track": 0, "channel": 0,
                     "tick": 0, "controller": 32, "value": 8});
    let expression = json!({"kind": "set_controller", "track": 0, "channel": 0,
                           "tick": 0, "controller": 11, "value": 50});
    let after = common::apply_state_case(
        &before,
        &format!("{program}, {expression}, {bank}"),
        &[],
        true,
    );
    assert_eq!(event_stream(&after), event_stream(&target));
}

#[test]
fn adding_or_moving_a_strike_onto_a_cut_refuses_and_names_the_pair() {
    use common::{build_state_tracks, control_change, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    for (number, name) in [(120, "all sound off"), (123, "all notes off")] {
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[vec![
                control_change(120, number, 0),
                strike(240, 60),
                release(480, 60),
            ]],
        );
        for edit in [
            json!({"kind": "add_note", "track": 0, "channel": 0, "pitch": 64,
                   "start": 120, "duration": 240, "velocity": 64}),
            json!({"kind": "move_note", "id": "t0:c0:p60:s240:n0", "delta_ticks": -120}),
        ] {
            let edits = common::edit_set(dir.path(), "cut-edit", &edit.to_string());
            let output = dir.path().join("never.mid");
            common::mid()
                .arg("apply")
                .args([&before, &edits])
                .arg("-o")
                .arg(&output)
                .assert()
                .failure()
                .stderr(predicates::str::contains(format!("CC{number}")))
                .stderr(predicates::str::contains(name))
                .stderr(predicates::str::contains("strike"))
                .stderr(predicates::str::contains("tick 120"))
                .stderr(predicates::str::contains("channel 0"));
            assert!(!output.exists());
        }
        let different_channel = json!({"kind": "add_note", "track": 0, "channel": 1,
                                       "pitch": 64, "start": 120, "duration": 240, "velocity": 64});
        common::apply_state_case(&before, &different_channel.to_string(), &[], true);
    }
}

#[test]
fn apply_requires_the_addressed_opt_in_to_write_bank_across_tracks_from_program() {
    use common::{build_state_tracks, control_change, event_stream, program_change};

    let dir = tempfile::tempdir().unwrap();
    let program = program_change(0, 4);
    let bank = control_change(0, 0, 8);
    let source = build_state_tracks(&dir.path().join("before.mid"), &[vec![], vec![program]]);
    let expected = build_state_tracks(
        &dir.path().join("expected.mid"),
        &[vec![bank], vec![program]],
    );
    let edits = common::edit_set(dir.path(), "cross-track-bank", &bank_edit().to_string());
    let after = dir.path().join("after.mid");
    let apply = || {
        let mut command = common::mid();
        command
            .arg("apply")
            .args([&source, &edits])
            .arg("-o")
            .arg(&after);
        command
    };
    apply()
        .assert()
        .failure()
        .stderr(predicates::str::contains("--allow-unranked t0:c0:s0"));
    assert!(!after.exists());
    apply()
        .args(["--allow-unranked", "t0:c0:s0"])
        .assert()
        .success();
    assert_eq!(event_stream(&after), event_stream(&expected));

    let empty = common::edit_set(dir.path(), "empty", "");
    let carried = dir.path().join("carried.mid");
    common::mid()
        .arg("apply")
        .args([&expected, &empty])
        .arg("-o")
        .arg(&carried)
        .assert()
        .success();
    assert_eq!(event_stream(&carried), event_stream(&expected));
}

#[test]
fn inspect_reports_bank_and_program_across_tracks() {
    use common::{build_state_tracks, control_change, program_change};
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    let take = build_state_tracks(
        &dir.path().join("unranked-bank.mid"),
        &[vec![control_change(0, 0, 8)], vec![program_change(0, 4)]],
    );
    let listing: Value = serde_json::from_str(&common::inspect_json(&take)).unwrap();
    assert_eq!(
        listing["unranked"],
        json!([{
            "tick": 0, "channel": 0, "controller": 0, "track": 0, "track_names": [],
            "against_track": 1, "against_track_names": [], "against": {"ranked_pair": "bank_select_before_program"}, "state": "controller"
        }])
    );
}

#[test]
fn a_strike_that_finishes_at_its_source_tick_keeps_carried_rank() {
    use common::{
        build_state_tracks, control_change, event_stream, program_change, release, strike,
    };
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let id = "t0:c0:p60:s120:n0";
    let move_by = |delta_ticks| json!({"kind": "move_note", "id": id, "delta_ticks": delta_ticks});
    let transpose = json!({"kind": "transpose_note", "id": id, "semitones": 1});
    for (name, event) in [
        ("cut", control_change(120, 120, 0)),
        ("program", program_change(120, 4)),
    ] {
        let before = build_state_tracks(
            &dir.path().join(format!("{name}-before.mid")),
            &[vec![strike(120, 60), event, release(480, 60)]],
        );
        let transposed = build_state_tracks(
            &dir.path().join(format!("{name}-transposed.mid")),
            &[vec![strike(120, 61), event, release(480, 61)]],
        );
        for (edit, expected) in [
            (move_by(0).to_string(), &before),
            (format!("{}, {}", move_by(10), move_by(-10)), &before),
            (transpose.to_string(), &transposed),
        ] {
            let actual = common::apply_state_case(&before, &edit, &[], true);
            assert_eq!(
                event_stream(&actual),
                event_stream(expected),
                "{name} {edit}"
            );
        }
    }
}

#[test]
fn apply_refuses_when_a_transposed_strike_cannot_keep_carried_rank_and_occurrence_order() {
    use common::{build_state_tracks, program_change, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let before = build_state_tracks(
        &dir.path().join("conflict.mid"),
        &[vec![
            strike(120, 60),
            program_change(120, 4),
            strike(120, 61),
            release(240, 60),
            release(360, 61),
        ]],
    );
    let edit = json!({"kind": "transpose_note", "id": "t0:c0:p60:s120:n0", "semitones": 1});
    let edits = common::edit_set(dir.path(), "transpose", &edit.to_string());
    let after = dir.path().join("never.mid");
    common::mid()
        .arg("apply")
        .args([&before, &edits])
        .arg("-o")
        .arg(&after)
        .assert()
        .failure()
        .stderr(predicates::str::contains("strike of pitch 61"))
        .stderr(predicates::str::contains("program change to 4"))
        .stderr(predicates::str::contains("carried Rank"));
    assert!(!after.exists());
}

#[test]
fn apply_changes_bank_value_in_an_inherited_cross_track_relation() {
    use common::{build_state_tracks, control_change, event_stream, program_change};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let program = program_change(0, 4);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[vec![program], vec![control_change(0, 0, 8)]],
    );
    let target = build_state_tracks(
        &dir.path().join("target.mid"),
        &[vec![program], vec![control_change(0, 0, 9)]],
    );
    let edit = json!({"kind": "set_controller", "track": 1, "channel": 0, "tick": 0, "controller": 0, "value": 9});
    let after = common::apply_state_case(&before, &edit.to_string(), &[], true);
    assert_eq!(event_stream(&after), event_stream(&target));
}

fn single_track_rank_take(
    path: &std::path::Path,
    events: Vec<(u32, midly::TrackEventKind<'static>)>,
) -> std::path::PathBuf {
    let path = common::build_state_tracks(path, &[events]);
    let bytes = std::fs::read(&path).unwrap();
    let mut smf = midly::Smf::parse(&bytes).unwrap();
    smf.header.format = midly::Format::SingleTrack;
    smf.save(&path).unwrap();
    path
}

fn portamento_take(
    path: &std::path::Path,
    earlier_release: u32,
    initial_switch: u8,
    (switch_first, value): (bool, u8),
) -> std::path::PathBuf {
    use common::{control_change, release, strike};

    let mut events = vec![
        control_change(0, 5, 32),
        control_change(0, 37, 0),
        control_change(0, 65, initial_switch),
        strike(240, 60),
    ];
    let mut same_tick = [control_change(480, 65, value), strike(480, 67)];
    if !switch_first {
        same_tick.swap(0, 1);
    }
    events.extend(same_tick);
    events.extend([release(earlier_release, 60), release(960, 67)]);
    events.sort_by_key(|event| event.0);
    single_track_rank_take(path, events)
}

#[test]
fn the_portamento_switch_ranks_against_a_strike_when_another_key_is_held() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let take = |name, release, initial, switch_first, value| {
        portamento_take(
            &dir.path().join(name),
            release,
            initial,
            (switch_first, value),
        )
    };
    let switch = take("switch-first.mid", 720, 0, true, 127);
    let strike = take("strike-first.mid", 720, 0, false, 127);
    for (before, after, before_state_first) in [(&switch, &strike, true), (&strike, &switch, false)]
    {
        let result = diff_json(before, after);
        assert_eq!(result["controllers"], json!([]));
        let sites = result["rank_disagreements"].as_array().unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0]["pair"], "portamento_and_strike");
        assert_eq!(sites[0]["tick"], 480);
        assert_eq!(sites[0]["channel"], 0);
        assert_eq!(sites[0]["relations"][0]["statement"]["track"], 0);
        assert_eq!(sites[0]["relations"][0]["statement"]["controller"], 65);
        assert_eq!(sites[0]["relations"][0]["before_note"], "t0:c0:p67:s480:n0");
        assert_eq!(
            sites[0]["relations"][0]["before_state_first"],
            before_state_first
        );
        assert!(diff(before, after).contains("portamento and strike"));
    }
    assert_eq!(diff(&switch, &switch).trim(), "no differences");
    for (release, initial) in [(360, 0), (720, 127)] {
        let a = take("control-switch-first.mid", release, initial, true, 127);
        let b = take("control-strike-first.mid", release, initial, false, 127);
        assert_eq!(diff(&a, &b).trim(), "no differences");
    }
    let changed = take("changed-value.mid", 720, 0, true, 64);
    let result = diff_json(&switch, &changed);
    assert_eq!(result["rank_disagreements"], json!([]));
    assert_eq!(result["controllers"][0]["controller"], 65);
}

#[test]
fn derive_verifies_the_portamento_switch_order_only_where_a_key_overlaps() {
    use serde_json::{json, Value};

    let dir = tempfile::tempdir().unwrap();
    for earlier_release in [720, 360] {
        let a = portamento_take(&dir.path().join("a.mid"), earlier_release, 0, (true, 127));
        let b = portamento_take(&dir.path().join("b.mid"), earlier_release, 0, (false, 127));
        for (before, after, switch_first) in [(&a, &b, false), (&b, &a, true)] {
            let edits = dir.path().join("edits.json");
            let result = common::mid()
                .args(["derive", "--json"])
                .args([before, after])
                .arg("-o")
                .arg(&edits)
                .output()
                .unwrap();
            let report: Value = serde_json::from_slice(&result.stdout).unwrap();
            if earlier_release == 720 && !switch_first {
                assert_eq!(result.status.code(), Some(1), "{report}");
                assert_eq!(
                    report["refusal"],
                    json!([{"kind":"event_order","track":0,"tick":480}])
                );
                assert!(!edits.exists());
            } else {
                assert!(result.status.success(), "{report}");
                if earlier_release == 720 {
                    let replay = dir.path().join("replay.mid");
                    common::mid()
                        .arg("apply")
                        .args([before, &edits])
                        .arg("-o")
                        .arg(&replay)
                        .assert()
                        .success();
                    assert_eq!(report["replay"]["kind"], "event_for_event");
                    assert_eq!(common::event_stream(&replay), common::event_stream(after));
                } else {
                    assert_eq!(report["replay"]["kind"], "rank_equivalent");
                }
                std::fs::remove_file(edits).unwrap();
            }
        }
    }
}

#[test]
fn apply_resolves_carried_strikes_after_a_later_edit_vacates_the_pitch() {
    use common::{control_change, event_stream, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let cut = control_change(0, 120, 0);
    let before = single_track_rank_take(
        &dir.path().join("before.mid"),
        vec![
            strike(0, 60),
            cut,
            strike(0, 61),
            release(60, 60),
            release(60, 61),
        ],
    );
    let target = single_track_rank_take(
        &dir.path().join("target.mid"),
        vec![
            strike(0, 61),
            cut,
            strike(0, 62),
            release(60, 61),
            release(60, 62),
        ],
    );
    let transpose = |id| json!({"kind": "transpose_note", "id": id, "semitones": 1});
    let edits = format!(
        "{}, {}",
        transpose("t0:c0:p60:s0:n0"),
        transpose("t0:c0:p61:s0:n0")
    );
    let after = common::apply_state_case(&before, &edits, &[], true);
    assert_eq!(event_stream(&after), event_stream(&target));
}

#[test]
fn placing_a_program_between_strike_edits_can_require_two_edit_sets() {
    use common::{control_change, event_stream, program_change, release, strike};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let cut = control_change(0, 120, 0);
    let before = single_track_rank_take(
        &dir.path().join("before.mid"),
        vec![
            strike(0, 60),
            cut,
            strike(0, 61),
            release(60, 60),
            release(60, 61),
        ],
    );
    let target = single_track_rank_take(
        &dir.path().join("target.mid"),
        vec![
            program_change(0, 4),
            strike(0, 61),
            cut,
            strike(0, 62),
            release(60, 61),
            release(60, 62),
        ],
    );
    let transpose = |id| json!({"kind": "transpose_note", "id": id, "semitones": 1});
    let first = transpose("t0:c0:p60:s0:n0");
    let last = transpose("t0:c0:p61:s0:n0");
    let program = json!({"kind": "set_program", "track": 0, "channel": 0, "tick": 0, "program": 4});
    let mixed = common::edit_set(dir.path(), "mixed", &format!("{first}, {program}, {last}"));
    let never = dir.path().join("never.mid");
    common::mid()
        .arg("apply")
        .args([&before, &mixed])
        .arg("-o")
        .arg(&never)
        .assert()
        .failure()
        .stderr(predicates::str::contains("on track 0, at tick 0"))
        .stderr(predicates::str::contains(
            "program change on channel 0 behind a note it governs",
        ));
    assert!(!never.exists());

    let transposed = common::apply_state_case(&before, &format!("{first}, {last}"), &[], true);
    let program = common::edit_set(dir.path(), "program", &program.to_string());
    let after = dir.path().join("after.mid");
    common::mid()
        .arg("apply")
        .args([&transposed, &program])
        .arg("-o")
        .arg(&after)
        .assert()
        .success();
    assert_eq!(event_stream(&after), event_stream(&target));
}

#[test]
fn channel_mode_cuts_keep_their_message_identity() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for number in 124..=127 {
        let note = strike(120, 60);
        let off = release(480, 60);
        let mode = control_change(120, number, u8::from(number == 126));
        let before = build_state_tracks(&dir.path().join("before.mid"), &[vec![note, mode, off]]);
        let after = build_state_tracks(&dir.path().join("after.mid"), &[vec![mode, note, off]]);
        let difference = diff_json(&before, &after);
        let rank = &difference["rank_disagreements"][0];
        assert_eq!(rank["tick"], 120);
        assert_eq!(rank["channel"], 0);
        assert_eq!(rank["pair"], "all_notes_off_and_strike");
        assert_eq!(rank["relations"][0]["statement"]["controller"], number);
        assert!(diff(&before, &after).contains(&format!("CC{number}")));
    }
}

#[test]
fn an_unheld_keys_release_and_strike_are_ranked_in_both_written_orders() {
    use common::{build_state_tracks, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for (held, pitch) in [(false, 60), (false, 61), (true, 60)] {
        let mut prefix = Vec::new();
        if held {
            prefix.push(strike(0, 60));
        }
        let lift = release(480, pitch);
        let onset = strike(480, 60);
        let tail = release(960, 60);
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[prefix.iter().copied().chain([lift, onset, tail]).collect()],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[prefix.iter().copied().chain([onset, lift, tail]).collect()],
        );
        let difference = diff_json(&before, &after);
        let ranks = difference["rank_disagreements"].as_array().unwrap();
        if !held && pitch == 60 {
            assert_eq!(ranks[0]["pair"], "release_and_strike");
            assert_eq!(ranks[0]["relations"][0]["statement"]["key"], 60);
            assert!(diff(&before, &after).contains("release of pitch 60"));
            let edits = dir.path().join("derived.json");
            let derived = common::mid()
                .arg("derive")
                .args([&before, &after])
                .arg("-o")
                .arg(&edits)
                .arg("--json")
                .output()
                .unwrap();
            if derived.status.success() {
                let out = dir.path().join("derived.mid");
                common::mid()
                    .arg("apply")
                    .args([&before, &edits])
                    .arg("-o")
                    .arg(&out)
                    .assert()
                    .success();
                assert_eq!(common::event_stream(&out), common::event_stream(&after));
            } else {
                let refusal: serde_json::Value = serde_json::from_slice(&derived.stdout).unwrap();
                assert!(
                    refusal["refusal"].as_array().unwrap().iter().any(|item| {
                        item["kind"] == "event_order" && item["track"] == 0 && item["tick"] == 480
                    }),
                    "{refusal}"
                );
            }
        } else {
            assert!(ranks.is_empty(), "{ranks:?}");
        }
    }
}

#[test]
fn a_new_cross_track_release_and_strike_meeting_is_refused() {
    use common::{build_state_tracks, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let off = vec![release(480, 60)];
    let onset = vec![strike(720, 60), release(960, 60)];
    for (tracks, moved_track) in [([off.clone(), onset.clone()], 1), ([onset, off], 0)] {
        let before = build_state_tracks(&dir.path().join("before.mid"), &tracks);
        let edit = format!(
            r#"{{"kind":"move_note","id":"t{moved_track}:c0:p60:s720:n0","delta_ticks":-240}}"#
        );
        let edits = common::edit_set(dir.path(), "cross-track-release-edit", &edit);
        let output = dir.path().join("never.mid");
        common::mid()
            .arg("apply")
            .args([&before, &edits])
            .arg("-o")
            .arg(&output)
            .assert()
            .failure()
            .stderr(predicates::str::contains(
                "release and strike of the same key",
            ))
            .stderr(predicates::str::contains("tick 480"));
        assert!(!output.exists());
    }
    let carried = build_state_tracks(
        &dir.path().join("carried.mid"),
        &[
            vec![release(480, 60)],
            vec![strike(480, 60), release(960, 60)],
        ],
    );
    let copied = common::apply_state_case(&carried, "", &[], true);
    assert_eq!(
        common::event_stream(&carried),
        common::event_stream(&copied)
    );
    let listing: serde_json::Value = serde_json::from_str(&common::inspect_json(&carried)).unwrap();
    assert_eq!(listing["unranked"][0]["state"], "release");
    assert_eq!(listing["unranked"][0]["tick"], 480);
}

#[test]
fn reports_a_written_damper_order_change_alongside_an_unranked_release() {
    let dir = tempfile::tempdir().expect("temp dir");
    let damper = common::control_change(480, 64, 118);
    let treble_release = common::release(480, 90);
    let bass = vec![common::strike(0, 47), common::release(480, 47)];
    let before = common::build_state_tracks(
        &dir.path().join("before.mid"),
        &[
            vec![common::strike(0, 90), treble_release, damper],
            bass.clone(),
        ],
    );
    let after = common::build_state_tracks(
        &dir.path().join("after.mid"),
        &[vec![common::strike(0, 90), damper, treble_release], bass],
    );
    let changes = diff_json(&before, &after);
    let unranked = serde_json::json!([{
        "tick": 480,
        "channel": 0,
        "pair": "damper_after_release",
        "in_before": true,
        "in_after": true,
    }]);
    assert_eq!(changes["unranked_sites"], unranked);
    assert_eq!(
        changes["rank_disagreements"],
        serde_json::json!([{
            "tick": 480,
            "channel": 0,
            "pair": "damper_after_release",
            "before_is_correct": true,
            "after_is_correct": false,
            "relations": [{
                "statement": {
                    "track": 0, "before_track_names": [], "after_track_names": [],
                    "value": 118, "occurrence": 0,
                },
                "before_note": "t0:c0:p90:s0:n0",
                "after_note": "t0:c0:p90:s0:n0",
                "before_state_first": false,
                "after_state_first": true,
            }],
        }])
    );
    let self_comparison = diff_json(&before, &before);
    assert_eq!(self_comparison["unranked_sites"], unranked);
    assert_eq!(self_comparison["rank_disagreements"], serde_json::json!([]));
}

#[test]
fn a_release_and_strike_are_compared_when_only_one_history_leaves_the_key_up() {
    use common::{build_state_tracks, control_change, release, strike};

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

    for (first, second, release_first) in [(&before, &after, false), (&after, &before, true)] {
        let difference = diff_json(first, second);
        let ranks = difference["rank_disagreements"].as_array().unwrap();
        assert_eq!(ranks.len(), 1, "{difference}");
        assert_eq!(ranks[0]["tick"], 480);
        assert_eq!(ranks[0]["pair"], "release_and_strike");
        assert_eq!(
            ranks[0]["relations"][0]["before_statement_first"],
            release_first
        );
        assert_eq!(
            ranks[0]["relations"][0]["after_statement_first"],
            !release_first
        );
    }
}

#[test]
fn all_sound_off_leaves_the_key_up_for_a_later_release_and_strike() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    for (cut, pitch, ranked) in [(120, 60, true), (123, 60, true), (120, 61, false)] {
        let prefix = [strike(0, 60), control_change(240, cut, 0)];
        let lift = release(480, pitch);
        let on = strike(480, 60);
        let tail = [release(960, 60), release(1440, 60)];
        let before = build_state_tracks(
            &dir.path().join("before.mid"),
            &[prefix.into_iter().chain([lift, on]).chain(tail).collect()],
        );
        let after = build_state_tracks(
            &dir.path().join("after.mid"),
            &[prefix.into_iter().chain([on, lift]).chain(tail).collect()],
        );
        let difference = diff_json(&before, &after);
        let ranks = difference["rank_disagreements"].as_array().unwrap();
        assert_eq!(
            ranks.len(),
            usize::from(ranked),
            "CC{cut}, {pitch}: {difference}"
        );
        if ranked {
            assert_eq!(ranks[0]["tick"], 480);
            assert_eq!(ranks[0]["pair"], "release_and_strike");
        }
    }
}

#[test]
fn a_third_tracks_release_can_lift_a_key_at_the_same_tick() {
    use common::{build_note_event_take, inspect_json};

    let dir = tempfile::tempdir().unwrap();
    for (lift_tick, pitch, ranked) in [(480, 60, true), (479, 60, true), (480, 61, false)] {
        let tracks = |strike_tick| {
            [
                vec![(0, 0x90, 60, 80), (lift_tick, 0x80, 60, 17)],
                vec![(480, 0x80, pitch, 35)],
                vec![(strike_tick, 0x90, 60, 90), (960, 0x80, 60, 99)],
            ]
        };
        let together = build_note_event_take(&dir.path().join("together.mid"), &tracks(480));
        let listing: serde_json::Value = serde_json::from_str(&inspect_json(&together)).unwrap();
        let sites = listing["unranked"].as_array().unwrap();
        assert_eq!(
            sites.iter().any(|site| {
                site["tick"] == 480
                    && site["track"] == 1
                    && site["against_track"] == 2
                    && site["state"] == "release"
            }),
            ranked,
            "lift at {lift_tick}, pitch {pitch}: {sites:?}"
        );

        let separate = build_note_event_take(&dir.path().join("separate.mid"), &tracks(720));
        let edits = common::edit_set(
            dir.path(),
            "move",
            r#"{"kind":"move_note","id":"t2:c0:p60:s720:n0","delta_ticks":-240}"#,
        );
        let output = dir.path().join("output.mid");
        let mut command = common::mid();
        command
            .arg("apply")
            .args([&separate, &edits])
            .arg("-o")
            .arg(&output);
        if ranked {
            command
                .assert()
                .failure()
                .stderr(predicates::str::contains("tick 480"))
                .stderr(predicates::str::contains(
                    "release and strike of the same key",
                ))
                .stderr(predicates::str::contains("and 2"));
            assert!(!output.exists());
        } else {
            command.assert().success();
        }
    }
}

#[test]
fn a_release_without_a_local_strike_has_rank_against_the_damper() {
    use common::{build_state_tracks, control_change, release, strike};

    let dir = tempfile::tempdir().unwrap();
    let first_track = vec![strike(0, 60), release(1440, 60)];
    let damper_up = control_change(1, 64, 0);
    let damper_down = control_change(480, 64, 127);
    let lift = release(480, 60);
    let finish = control_change(960, 64, 0);
    let before = build_state_tracks(
        &dir.path().join("before.mid"),
        &[
            first_track.clone(),
            vec![damper_up, lift, damper_down, finish],
        ],
    );
    let after = build_state_tracks(
        &dir.path().join("after.mid"),
        &[first_track, vec![damper_up, damper_down, lift, finish]],
    );
    let difference = diff_json(&before, &after);
    let ranks = difference["rank_disagreements"].as_array().unwrap();
    assert_eq!(ranks.len(), 1, "{difference}");
    assert_eq!(ranks[0]["tick"], 480);
    assert_eq!(ranks[0]["pair"], "damper_after_release");
    assert_eq!(
        ranks[0]["relations"][0]["other_statement"]["kind"],
        "release"
    );
    assert_eq!(ranks[0]["relations"][0]["other_statement"]["key"], 60);
    assert_eq!(ranks[0]["relations"][0]["before_statement_first"], false);
    assert_eq!(ranks[0]["relations"][0]["after_statement_first"], true);
}

#[test]
fn diff_discloses_a_causal_portamento_switch_and_strike_on_different_tracks() {
    use common::{build_take_stating_apart, control_change};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let take = |name, earlier_duration, initial_switch| {
        build_take_stating_apart(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &[
                control_change(0, 5, 32),
                control_change(0, 65, initial_switch),
                control_change(1920, 65, 127),
            ],
            &[(1600, earlier_duration, 60), (1920, 180, 67)],
        )
    };
    let overlapping = take("overlap.mid", 400, 0);
    let no_overlap = take("no-overlap.mid", 300, 0);
    let restatement = take("restatement.mid", 400, 127);
    for (before, after, in_before, in_after) in [
        (&overlapping, &no_overlap, true, false),
        (&no_overlap, &overlapping, false, true),
        (&overlapping, &overlapping, true, true),
    ] {
        let changes = diff_json(before, after);
        assert_eq!(changes["rank_disagreements"], json!([]));
        assert_eq!(
            changes["unranked_sites"],
            json!([{
                "tick":1920,"channel":0,"pair":"portamento_and_strike",
                "in_before":in_before,"in_after":in_after
            }])
        );
        assert!(diff(before, after).contains("portamento and strike"));
    }
    for control in [no_overlap, restatement] {
        assert_eq!(diff_json(&control, &control)["unranked_sites"], json!([]));
    }
}
