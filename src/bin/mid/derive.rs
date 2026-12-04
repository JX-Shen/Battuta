use battuta::Error;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Derive an Edit Set that turns one Take into another.
///
/// Takes must have the same format and track structure. Each track must have
/// exactly one End-of-Track event, as its last event. When the PPQs differ by
/// an integer factor, the target is read at the source PPQ if every event can
/// be placed there exactly. Notes at the same Tick and pitch can pair by
/// default. A positive tolerance admits moves and transpositions, bounded
/// by the difference in start Ticks in the source PPQ.
/// Controller, Program and Tempo statements are reached at their own addresses.
/// Event order within a Tick follows the same Rank rules as diff. Unreachable
/// differences are listed by kind, track and Tick.
///
/// Before writing, the Edit Set is applied and the resulting Take is
/// re-read to verify the events against the target. The receipt says whether
/// they match event for event at the source PPQ, gives the first track and Tick
/// where written order differs, and records the correspondence where a stack
/// changes count. On refusal or failed verification the output is left untouched.
/// With --json, the refusal is a list of objects with kind, track and tick,
/// with null for an unavailable location. A write failure gives `failure` with
/// kind `output_write_failed`, the path and the reason.
#[derive(clap::Args)]
#[command(verbatim_doc_comment)]
pub struct Args {
    /// The Take the Edit Set applies to. Opened read-only.
    before: PathBuf,

    /// The Take the Edit Set must reproduce. Opened read-only.
    after: PathBuf,

    /// Where to write the verified Edit Set. Required, and never an input.
    #[arg(short = 'o', long = "output")]
    output: PathBuf,

    /// Maximum distance between start Ticks. 0 pairs only at the same Tick and pitch.
    #[arg(long = "tolerance", value_name = "TICKS", default_value_t = 0)]
    tolerance_ticks: u32,

    /// State the result and any refusal as JSON on stdout.
    #[arg(long)]
    json: bool,
}

pub fn run(args: Args) -> battuta::Result<()> {
    let (report, receipt) = battuta::derive::derive_to_edit_set_with_receipt(
        &args.before,
        &args.after,
        &args.output,
        args.tolerance_ticks,
    );
    let battuta::derive::DerivationReport {
        tolerance_ticks,
        rescaling,
        result,
    } = report;
    eprintln!("{}", crate::wording::tolerance(tolerance_ticks));
    if let Some(scaling) = rescaling {
        eprintln!("{}", crate::wording::rescaling(scaling));
    }

    let report = match &result {
        Ok(()) => Some(json!({ "output": args.output })),
        Err(error @ Error::Write { path, .. }) => Some(json!({
            "output": null,
            "failure": {
                "kind": "output_write_failed",
                "path": path.display().to_string(),
                "detail": error.to_string(),
            },
        })),
        Err(error) => {
            refusal(error, &args).or_else(|| rescaling.map(|_| json!({ "output": null })))
        }
    };
    if args.json {
        if let Some(mut report) = report {
            report["tolerance_ticks"] = json!(tolerance_ticks);
            if let Some(scaling) = rescaling {
                report["rescaling"] = json!(scaling);
            }
            if let Some(receipt) = receipt {
                report["replay"] = json!(receipt.replay);
                report["stacked_note_matches"] = json!(receipt.stacked_note_matches);
            }
            println!("{}", crate::json(&report));
        }
    } else if let Some(receipt) = receipt {
        eprintln!(
            "{}",
            crate::wording::replay_precision(receipt.replay, rescaling)
        );
        for stack in &receipt.stacked_note_matches {
            eprintln!("{}", crate::wording::stacked_note_match(stack));
        }
        println!("{}", args.output.display());
    }
    result
}

fn refusal(error: &Error, args: &Args) -> Option<Value> {
    match error {
        Error::DeriveInexactPpq {
            before_ppq,
            after_ppq,
            difference,
        } => Some(json!({
            "output": null,
            "refusal": [difference],
            "before_ppq": before_ppq,
            "after_ppq": after_ppq
        })),
        Error::DerivePpqTick {
            rescaling,
            difference,
            reason,
        } => {
            eprintln!("{}", crate::wording::unreachable_difference(difference));
            Some(json!({
                "output": null,
                "refusal": [difference],
                "before_ppq": rescaling.before_ppq,
                "after_ppq": rescaling.after_ppq,
                "reason": reason
            }))
        }
        Error::DeriveInvalidInputTrackEnds {
            differences,
            before,
            after,
        } => {
            let mut problems = Vec::new();
            for (side, path, issues) in [
                ("source", &args.before, before),
                ("target", &args.after, after),
            ] {
                for issue in issues {
                    eprintln!("{}", crate::wording::input_track_end(side, path, issue));
                    problems.push(json!({
                        "side": side, "path": path, "track": issue.track, "tick": issue.tick
                    }));
                }
            }
            Some(json!({
                "output": null,
                "refusal": differences,
                "track_end_problems": problems,
            }))
        }
        Error::DeriveInvalidTrackEnds { differences }
        | Error::DeriveMatchedStrikeOrder { differences }
        | Error::DeriveUnreachable { differences }
        | Error::DeriveVerificationFailed { differences }
        | Error::DeriveReplayFailed { differences, .. } => {
            for difference in differences {
                eprintln!("{}", crate::wording::unreachable_difference(difference));
            }
            Some(json!({ "output": null, "refusal": differences }))
        }
        _ => None,
    }
}
