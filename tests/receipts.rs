mod common;

use common::{event_stream, mid, write, FIXTURE};
use serde_json::{json, Value};
use std::path::Path;

fn apply(source: &Path, edits: &Path, output: &Path) {
    mid()
        .arg("apply")
        .args([source, edits])
        .arg("-o")
        .arg(output)
        .assert()
        .success();
}

fn derive(source: &Path, target: &Path, output: &Path) -> Value {
    let result = mid()
        .arg("derive")
        .args([source, target])
        .arg("-o")
        .arg(output)
        .arg("--json")
        .assert()
        .success();
    serde_json::from_slice(&result.get_output().stdout).unwrap()
}

#[test]
fn derive_discloses_the_first_event_difference_in_its_verified_replay() {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(FIXTURE);
    let recipe = dir.path().join("recipe.json");
    let target = dir.path().join("target.mid");
    let derived = dir.path().join("derived.json");
    let replay = dir.path().join("replay.mid");
    write(
        &recipe,
        r#"{"edits":[
            {"kind":"set_velocity","id":"t2:c1:p57:s480:n0","velocity":39},
            {"kind":"resize_note","id":"t2:c1:p57:s480:n0","delta_ticks":1},
            {"kind":"resize_note","id":"t2:c1:p57:s480:n0","delta_ticks":-1}
        ]}"#,
    );
    apply(source, &recipe, &target);
    assert_eq!(
        derive(source, &target, &derived)["replay"],
        json!({"kind":"rank_equivalent","first_difference":{"track":2,"tick":1435}})
    );
    apply(source, &derived, &replay);
    assert_ne!(event_stream(&replay), event_stream(&target));
    assert_eq!(
        derive(source, &replay, &derived)["replay"],
        json!({"kind":"event_for_event"})
    );

    mid()
        .arg("derive")
        .args([source, &target])
        .arg("-o")
        .arg(&derived)
        .assert()
        .success()
        .stderr(predicates::str::contains("track 2, tick 1435"));
}

#[test]
fn diff_and_derive_disclose_the_same_survivor_in_a_shrinking_stack() {
    let dir = tempfile::tempdir().unwrap();
    let strike = (0, 0x90, 60, 64);
    let source = common::build_note_event_take(
        &dir.path().join("source.mid"),
        &[vec![strike, strike, (10, 0x80, 60, 17), (20, 0x80, 60, 99)]],
    );
    let target = common::build_note_event_take(
        &dir.path().join("target.mid"),
        &[vec![strike, (20, 0x80, 60, 99)]],
    );
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    let removed = "t0:c0:p60:s0:n0";
    let survivor = "t0:c0:p60:s0:n1";
    let expected = json!([{
        "track":0,"channel":0,"pitch":60,"tick":0,"before_count":2,"after_count":1,
        "pairs":[{"before":survivor,"after":removed}],
        "removed":[removed],"added":[]
    }]);
    assert_eq!(diff(&source, &target)["stacked_note_matches"], expected);
    assert_eq!(
        derive(&source, &target, &edits)["stacked_note_matches"],
        expected
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&edits).unwrap()).unwrap(),
        json!({"edits":[{"kind":"delete_note","id":removed}]})
    );
    apply(&source, &edits, &replay);
    assert_eq!(event_stream(&replay), event_stream(&target));

    mid()
        .arg("diff")
        .args([&source, &target])
        .args(["--tolerance", "0"])
        .assert()
        .success()
        .stdout(predicates::str::contains("2 → 1"))
        .stdout(predicates::str::contains(format!("{survivor}→{removed}")));
    mid()
        .arg("derive")
        .args([&source, &target])
        .arg("-o")
        .arg(&edits)
        .assert()
        .success()
        .stderr(predicates::str::contains("2 → 1"))
        .stderr(predicates::str::contains(format!("{survivor}→{removed}")));
}

#[test]
fn a_shrinking_stack_keeps_the_release_even_when_two_edits_are_needed() {
    let dir = tempfile::tempdir().unwrap();
    let strike = (0, 0x90, 60, 64);
    let source = common::build_note_event_take(
        &dir.path().join("source.mid"),
        &[vec![
            strike,
            (0, 0x90, 60, 65),
            (20, 0x80, 60, 17),
            (30, 0x80, 60, 99),
        ]],
    );
    let target = common::build_note_event_take(
        &dir.path().join("target.mid"),
        &[vec![strike, (20, 0x80, 60, 99)]],
    );
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    let removed = "t0:c0:p60:s0:n0";
    let survivor = "t0:c0:p60:s0:n1";
    let expected = json!([{
        "track":0,"channel":0,"pitch":60,"tick":0,"before_count":2,"after_count":1,
        "pairs":[{"before":survivor,"after":removed}],
        "removed":[removed],"added":[]
    }]);
    let receipt = derive(&source, &target, &edits);
    assert_eq!(receipt["replay"], json!({"kind":"event_for_event"}));
    assert_eq!(receipt["stacked_note_matches"], expected);
    assert_eq!(diff(&source, &target)["stacked_note_matches"], expected);
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&edits).unwrap()).unwrap(),
        json!({"edits":[
            {"kind":"delete_note","id":removed},
            {"kind":"set_velocity","id":survivor,"velocity":64},
            {"kind":"resize_note","id":survivor,"delta_ticks":-10}
        ]})
    );
    apply(&source, &edits, &replay);
    assert_eq!(event_stream(&replay), event_stream(&target));
}

fn diff(source: &Path, target: &Path) -> Value {
    let result = mid()
        .arg("diff")
        .args([source, target])
        .args(["--tolerance", "0", "--json"])
        .assert()
        .success();
    serde_json::from_slice(&result.get_output().stdout).unwrap()
}

#[test]
fn inspect_distinguishes_a_zero_velocity_note_off_from_a_velocity_zero_note_on() {
    let dir = tempfile::tempdir().unwrap();
    let strike = (0, 0x90, 60, 64);
    let take = common::build_note_event_take(
        &dir.path().join("take.mid"),
        &[vec![
            strike,
            strike,
            (0, 0x90, 64, 64),
            (10, 0x80, 60, 0),
            (10, 0x90, 60, 0),
            (10, 0x80, 64, 99),
        ]],
    );
    let first = "t0:c0:p60:s0:n0";
    let second = "t0:c0:p60:s0:n1";
    let singleton = "t0:c0:p64:s0:n0";
    let observed = inspect_releases(&take);
    assert_eq!(observed[first], json!({"kind":"note_off","velocity":0}));
    assert_eq!(observed[second], json!({"kind":"velocity_zero_note_on"}));
    assert_eq!(
        observed[singleton],
        json!({"kind":"note_off","velocity":99})
    );

    let status = mid().arg("inspect").arg(&take).assert().success();
    let listing = std::str::from_utf8(&status.get_output().stdout).unwrap();
    let row = |id| listing.lines().find(|line| line.ends_with(id)).unwrap();
    assert!(row(first).contains("release velocity 0"));
    assert!(row(second).contains("release velocity-0 NoteOn"));
    assert!(!row(singleton).contains("release"));
}

fn inspect_releases(take: &Path) -> Value {
    let listing: Value = serde_json::from_str(&common::inspect_json(take)).unwrap();
    Value::Object(
        listing["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| {
                (
                    note["id"].as_str().unwrap().to_owned(),
                    note["release"].clone(),
                )
            })
            .collect(),
    )
}

#[test]
fn a_schubert_stack_uses_one_edit_and_reports_both_survivors() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new("fixtures/external/cpjku-vienna4x22-schubert-d783-15.mid");
    let recipe = dir.path().join("recipe.json");
    let stack = dir.path().join("stack.mid");
    let target = dir.path().join("target.mid");
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");

    write(
        &recipe,
        r#"{"edits":[
            {"kind":"move_note","id":"t0:c0:p73:s33355:n0","delta_ticks":-151},
            {"kind":"move_note","id":"t0:c0:p73:s33679:n0","delta_ticks":-475}
        ]}"#,
    );
    apply(fixture, &recipe, &stack);
    let first = "t0:c0:p73:s33204:n0";
    let second = "t0:c0:p73:s33204:n1";
    let third = "t0:c0:p73:s33204:n2";
    let one_edit = json!({"edits":[{"kind":"delete_note","id":first}]});
    write(&recipe, &one_edit.to_string());
    apply(&stack, &recipe, &target);

    let expected = json!([{
        "track":0,"channel":0,"pitch":73,"tick":33204,"before_count":3,"after_count":2,
        "pairs":[{"before":second,"after":first},{"before":third,"after":second}],
        "removed":[first],"added":[]
    }]);
    assert_eq!(diff(&stack, &target)["stacked_note_matches"], expected);
    assert_eq!(
        diff(&target, &stack)["stacked_note_matches"],
        json!([{
            "track":0,"channel":0,"pitch":73,"tick":33204,"before_count":2,"after_count":3,
            "pairs":[{"before":first,"after":second},{"before":second,"after":third}],
            "removed":[],"added":[first]
        }])
    );
    let receipt = derive(&stack, &target, &edits);
    assert_eq!(receipt["stacked_note_matches"], expected);
    assert_eq!(receipt["replay"], json!({"kind":"event_for_event"}));
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&edits).unwrap()).unwrap(),
        one_edit
    );
    apply(&stack, &edits, &replay);
    assert_eq!(event_stream(&replay), event_stream(&target));
}

#[test]
fn groove_inspection_identifies_which_stacked_snare_keeps_the_original_release() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new("fixtures/external/groove-drummer8-funk.mid");
    let recipe = dir.path().join("recipe.json");
    let stack = dir.path().join("stack.mid");
    let edits = dir.path().join("edits.json");
    let replay = dir.path().join("replay.mid");
    let ids = [
        "t0:c9:p38:s2392:n0",
        "t0:c9:p38:s2392:n1",
        "t0:c9:p38:s2392:n2",
    ];
    let add = json!({
        "kind":"add_note","track":0,"channel":9,"pitch":38,"start":2392,
        "duration":74,"velocity":127
    });
    for (recipe_edits, survivor) in [
        (json!([add, add]), 2),
        (
            json!([
                add,
                {"kind":"resize_note","id":ids[0],"delta_ticks":1},
                {"kind":"resize_note","id":ids[0],"delta_ticks":-1},
                add
            ]),
            1,
        ),
    ] {
        write(&recipe, &json!({"edits":recipe_edits}).to_string());
        apply(fixture, &recipe, &stack);
        let reading = inspect_releases(&stack);
        for (index, id) in ids.iter().enumerate() {
            let velocity = if index == survivor { 64 } else { 0 };
            assert_eq!(reading[*id], json!({"kind":"note_off","velocity":velocity}));
        }
        let receipt = derive(&stack, fixture, &edits);
        let removed: Vec<_> = ids
            .iter()
            .enumerate()
            .filter_map(|(index, &id)| (index != survivor).then_some(id))
            .collect();
        assert_eq!(
            receipt["stacked_note_matches"],
            json!([{
                "track":0,"channel":9,"pitch":38,"tick":2392,"before_count":3,"after_count":1,
                "pairs":[{"before":ids[survivor],"after":ids[0]}],"removed":removed,"added":[]
            }])
        );
        let produced = serde_json::from_slice::<Value>(&std::fs::read(&edits).unwrap()).unwrap();
        let expected: Vec<_> = removed
            .iter()
            .map(|id| json!({"kind":"delete_note","id":id}))
            .collect();
        assert_eq!(produced["edits"], json!(expected));
        apply(&stack, &edits, &replay);
        assert_eq!(event_stream(&replay), event_stream(fixture));
    }
}
