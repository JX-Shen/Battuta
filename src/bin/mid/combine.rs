use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Make one Take from two Alternatives and the common Take both were made from.
///
/// Each `--side` is an Alternative and the Edit Set that made it from the
/// common Take, exactly two of them. `-o` is required and is never one of the
/// inputs; on any refusal nothing is written.
///
/// Each side's Edit Set is first replayed on the common Take, and what it makes
/// has to be event-for-event the Take supplied beside it — the same tracks, the
/// same events in the same order, at the same Ticks. Bytes are not compared.
/// A side that does not replay, or replays to something else, is refused before
/// anything is read from either side. The sides are checked in the order given.
///
/// What each side actually changed then becomes a demand on a note of the
/// common Take. This release takes up three changes to an existing note: its
/// velocity (`set_velocity`), its duration (`resize_note`) and its presence
/// (`delete_note`). An Edit Set holding any other kind is refused. Only where a
/// note ends up counts, not the steps on the way, and a request for the value a
/// note already has asks for nothing: it is reported as having no effect and is
/// never a demand, nor a promise that the note stays as it is. Both sides asking
/// the same thing of a note is one demand.
///
/// Where the two sides demand different values of one field of one note, or one
/// deletes a note the other changes, that is a conflict. Every conflict found is
/// reported together, with the note and both demands, and the whole combination
/// is refused: nothing is settled by arithmetic or by choosing a side. Narrow an
/// Edit Set and combine again.
///
/// Otherwise every demand is applied to the common Take as one Edit Set, through
/// the same path `mid apply` takes and refused by the same checks. A problem
/// found only there — two changes each sound alone and impossible together — is
/// reported as found, not as the complete list of what stands in the way.
///
/// Then the events sharing each Tick are put in order. A side that moved an
/// event of a pair and holds both at a changed Tick establishes their order.
/// A replay that leaves that track and Tick unchanged establishes no order
/// there, even if a resize moved a release away and back. When neither side
/// moved either event at a changed Tick, the common Take's order stands.
/// A pair that first meets in the combined Take is ordered by where its notes
/// begin in the common Take. Where the sides establish opposite orders for
/// a ranked pair, the combination is refused (see `mid diff --help`). An
/// unranked disagreement uses the convention for first meetings and the site
/// is disclosed.
///
/// Every kept note must retain its complete release message. The combination
/// is refused when the established orders cannot preserve those messages,
/// or when an earlier strike would newly finish after a later strike of the
/// same channel and pitch on another track while their notes overlap.
///
/// A track's end moves only where a lengthened note now finishes past it, and
/// every end that moved is reported with where it was and where it is.
/// Deleting or shortening never moves one. A combination that changes nothing
/// at all is a success, and is reported as unchanged.
///
/// Without `--json`, what was verified and what the library states — requests
/// with no effect, disclosed sites, moved track ends, an unchanged result — are
/// lines on stderr, and the path written is the one line on stdout. A refusal
/// prints nothing on stdout.
///
/// With `--json`, every invocation that passes argument parsing writes one
/// document on stdout, whether it succeeds or fails.
/// It includes `common`, `sides` (each `take`, `edits` and `verified` — true
/// where it replayed and matched, false for a failed check, null for a check
/// that did not run) and `output`. On success it also includes `unchanged`,
/// `no_effect`, `disclosed_sites` and `track_ends`.
/// On failure `output` is null, the exit status is 1 and `refusal.kind` names
/// the failure. An unreadable input, including an incomplete Take, gives
/// `input_read_failed`, and an Edit Set that does not parse gives
/// `edit_set_parse_failed`. An output naming an input gives
/// `output_names_input`, and a write failure gives `output_write_failed`.
/// These refusals state a `path` and a `detail`. Refusals during combination
/// include `source_replay_failed`, `source_evidence_mismatch`,
/// `edit_outside_combination`, `conflict`, `order_contradiction` and
/// `core_invalid`. Other runtime errors give `combination_failed` with a
/// `detail`. The refusal is also stated on stderr.
#[derive(clap::Args)]
#[command(verbatim_doc_comment)]
pub struct Args {
    /// The common Take both Alternatives were made from. Opened read-only.
    common: PathBuf,

    /// An Alternative and the Edit Set that made it from the common Take.
    /// Given exactly twice.
    #[arg(
        long = "side",
        num_args = 2,
        value_names = ["TAKE", "EDITS"],
        action = clap::ArgAction::Append,
        required = true
    )]
    side: Vec<PathBuf>,

    /// Where to write the combined Take. Required, and never an input.
    #[arg(short = 'o', long = "output")]
    output: PathBuf,

    /// Emit structured output for an agent to consume.
    #[arg(long)]
    json: bool,
}

pub fn run(args: Args) -> battuta::Result<()> {
    let sides: Vec<(PathBuf, PathBuf)> = args
        .side
        .chunks(2)
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect();
    let mut verified = vec![None; sides.len()];
    let result = battuta::combine::combine_to_new_take_reporting(
        &args.common,
        &sides,
        &args.output,
        |side, matched| verified[side] = Some(matched),
    );

    let combined = match result {
        Ok(combined) => combined,
        Err(error) => {
            if args.json {
                let mut document = described(&args.common, &sides, &verified);
                document["output"] = Value::Null;
                document["refusal"] = refusal(&error);
                println!("{}", crate::json(&document));
            }
            for line in refused_lines(&error) {
                eprintln!("{line}");
            }
            return Err(error);
        }
    };

    if args.json {
        let mut document = described(&args.common, &sides, &verified);
        document["output"] = json!(args.output.display().to_string());
        document["unchanged"] = json!(combined.unchanged);
        document["no_effect"] = json!(combined.no_effect);
        document["disclosed_sites"] = json!(combined.disclosed_sites);
        document["track_ends"] = json!(combined.track_ends);
        println!("{}", crate::json(&document));
    }

    let readings = crate::wording::Readings::of(&combined.take);
    let readings = &readings;
    for (side, (take, edits)) in sides.iter().enumerate() {
        eprintln!("{}", crate::wording::verified_side(side, take, edits));
    }
    for entry in &combined.no_effect {
        eprintln!("{}", crate::wording::no_effect(entry));
    }
    for site in &combined.disclosed_sites {
        eprintln!("{}", crate::wording::disclosed_site(readings, site));
    }
    for end in &combined.track_ends {
        eprintln!("{}", crate::wording::track_end(readings, end));
    }
    if combined.unchanged {
        eprintln!("{}", crate::wording::unchanged());
    }
    if !args.json {
        println!("{}", args.output.display());
    }
    Ok(())
}

/// The part of the document that is the same whatever the outcome.
fn described(common: &Path, sides: &[(PathBuf, PathBuf)], verified: &[Option<bool>]) -> Value {
    json!({
        "common": common.display().to_string(),
        "sides": sides
            .iter()
            .enumerate()
            .map(|(side, (take, edits))| json!({
                "take": take.display().to_string(),
                "edits": edits.display().to_string(),
                "verified": verified[side],
            }))
            .collect::<Vec<_>>(),
    })
}

/// The refusal object states the library's error in the JSON document (#102).
fn refusal(error: &battuta::Error) -> Value {
    use battuta::Error;

    let at_path = |kind: &str, path: &Path, detail: String| json!({ "kind": kind, "path": path.display().to_string(), "detail": detail });
    match error {
        Error::Read { path, .. } | Error::Malformed { path, .. } | Error::TakeTooLong { path } => {
            at_path("input_read_failed", path, error.to_string())
        }
        Error::TruncatedTake { path, truncated } => at_path(
            "input_read_failed",
            path,
            crate::wording::incomplete_take(truncated),
        ),
        Error::EditSetUnreadable { path, .. } => {
            at_path("edit_set_parse_failed", path, error.to_string())
        }
        Error::CombineOverInput(path) => at_path("output_names_input", path, error.to_string()),
        Error::Write { path, .. } => at_path("output_write_failed", path, error.to_string()),
        Error::SourceReplayFailed { side, source, .. } => json!({
            "kind": "source_replay_failed",
            "side": side,
            "detail": crate::wording::error_detail(source),
        }),
        Error::SourceEvidenceMismatch { side, .. } => json!({
            "kind": "source_evidence_mismatch",
            "side": side,
        }),
        Error::EditOutsideCombination { side, take, edit }
        | Error::TempoEditOutsideCombination {
            side, take, edit, ..
        } => json!({
            "kind": "edit_outside_combination",
            "path": take.display().to_string(),
            "side": side,
            "edit": edit,
            "detail": error.to_string(),
        }),
        Error::Conflicts(conflicts) => json!({
            "kind": "conflict",
            "conflicts": conflicts,
        }),
        Error::OrderContradiction(contradictions) => json!({
            "kind": "order_contradiction",
            "contradictions": contradictions,
        }),
        Error::CoreInvalid(source) => json!({
            "kind": "core_invalid",
            "detail": crate::wording::error_detail(source),
        }),
        _ => json!({
            "kind": "combination_failed",
            "detail": error.to_string(),
        }),
    }
}

/// One line per thing a refusal lists, ahead of the refusal itself.
fn refused_lines(error: &battuta::Error) -> Vec<String> {
    match error {
        battuta::Error::Conflicts(conflicts) => {
            conflicts.iter().map(crate::wording::conflict).collect()
        }
        battuta::Error::OrderContradiction(contradictions) => contradictions
            .iter()
            .map(crate::wording::order_contradiction)
            .collect(),
        _ => Vec::new(),
    }
}
