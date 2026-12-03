use std::path::PathBuf;

/// Report what a Take is: format, tracks, PPQ, tempo, time signature and length.
///
/// Length is in Ticks, and so is everything else; the Bar count beside it is the
/// derived view. Bars need one time signature governing the whole Take, so a Take
/// that states none — or states one only part way in, or changes it — is reported
/// without a Bar count, and the length line says which. That line then gives the
/// length as an Elapsed time instead, read from the tempos the Take states, or
/// says why it cannot. An Elapsed time requires a usable opening tempo and
/// cannot count through a zero tempo or conflicting tempos. That reason is the
/// one for every row `inspect` and `diff` print without an Elapsed time.
///
/// Tempo and time signature are each read at their earliest stated Tick. Where
/// that is not Tick 0 the row says the Take states none until it, and where the
/// Take changes either later the row says how many times; it does not list the
/// changes. Restating what is already in force is not a change. Conflicting
/// cross-track final tempos are indeterminate and retain their candidates and
/// source locations.
///
/// In MIDI format 2 each track is an independent sequence. No shared timeline
/// is computed, so the length is the largest Tick reached by any track.
/// In JSON, `timeline` is `independent_sequences`, `tempo` is null and
/// `tempo_at` is omitted even if requested.
///
/// In JSON, `tempo.kind` distinguishes unstated, determinate and indeterminate;
/// `tempo.value` or `tempo.candidates` carries the corresponding reading.
/// `tempo_stated_from` and `time_signature_stated_from` are the Tick of the
/// earliest statement, null when there is none; `tempo_changes` and
/// `time_signature_changes` count the changes after it. The length's Elapsed
/// time is not in `--json`, which carries Ticks only.
///
/// `--at <TICK>` also reads the tempo in force at one Tick (0–4294967295).
/// The last statement at or before that Tick is in force, including a
/// statement exactly at it. Before the first statement the reading is
/// unstated. The last tempo remains in force after the Take ends.
/// An indeterminate reading lists the conflicting tracks and values.
///
/// In JSON, `tempo_at` has the same kind, value or candidates as `tempo`.
/// It also carries the requested `tick` and the source `stated_from` Tick.
/// `stated_from` is absent when the reading is unstated.
///
/// In JSON, `truncated` gives the missing tracks or cut track chunk and any
/// unreleased strikes if the file ends early, and is null otherwise.
#[derive(clap::Args)]
#[command(verbatim_doc_comment)]
pub struct Args {
    /// The Take to describe.
    take: PathBuf,

    /// Emit structured output for an agent to consume.
    #[arg(long)]
    json: bool,

    /// Read the tempo in force at this Tick.
    #[arg(long, value_name = "TICK")]
    at: Option<u32>,
}

#[derive(serde::Serialize)]
struct InfoJson<'a> {
    #[serde(flatten)]
    info: &'a battuta::Info,
    #[serde(skip_serializing_if = "Option::is_none")]
    tempo_at: Option<&'a battuta::take::TempoAt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline: Option<&'static str>,
}

pub fn run(args: Args) -> battuta::Result<()> {
    let take = battuta::Take::read(&args.take)?;
    let info = take.info()?;
    let tempo_at = match (info.independent_sequences, args.at) {
        (false, Some(tick)) => Some(take.tempo_at(tick)?),
        _ => None,
    };

    if args.json {
        println!(
            "{}",
            crate::json(&InfoJson {
                info: &info,
                tempo_at: tempo_at.as_ref(),
                timeline: info
                    .independent_sequences
                    .then_some("independent_sequences"),
            })
        );
        return Ok(());
    }

    if let Some(truncated) = &info.truncated {
        println!("{}", crate::wording::incomplete_take(truncated));
    }

    if info.independent_sequences {
        crate::wording::independent_sequences(&info);
        return Ok(());
    }

    let tempo = info
        .tempo
        .as_ref()
        .expect("shared timeline has a Tempo reading");

    // Through the same column mechanism `inspect` and `diff` use, rather than a
    // second one made of hand-typed spaces. The labels are the widest thing in
    // their column, so this lays out exactly as the spaces did.
    crate::wording::table(&[
        vec!["format".to_string(), info.format.to_string()],
        vec!["tracks".to_string(), info.tracks.to_string()],
        vec!["ppq".to_string(), info.ppq.to_string()],
        vec![
            "tempo".to_string(),
            stated_course(
                crate::wording::state_reading(
                    // The tempo's candidates are placed by Tick alone.
                    &crate::wording::Readings::none(),
                    tempo,
                    crate::wording::tempo_value,
                    crate::wording::tempo_value,
                ),
                info.tempo_stated_from,
                info.tempo_changes,
            ),
        ],
        vec![
            "time signature".to_string(),
            match info.time_signature {
                Some(ts) => stated_course(
                    format!("{}/{}", ts.numerator, ts.denominator),
                    info.time_signature_stated_from,
                    info.time_signature_changes,
                ),
                None => "unstated".to_string(),
            },
        ],
        vec![
            "length".to_string(),
            match info.length_bars {
                Some(bars) => format!("{} ticks ({bars} bars)", info.length_ticks),
                None => format!(
                    "{} ticks ({}; {})",
                    info.length_ticks,
                    elapsed(&take.elapsed_times()?, info.length_ticks),
                    no_bars(info.no_bars)
                ),
            },
        ],
    ]);
    if let Some(tempo_at) = tempo_at {
        println!("{}", crate::wording::tempo_at(&tempo_at));
    }
    Ok(())
}

/// How long a Take with no Bars lasts, or why that cannot be said, which is
/// the reason for every row of `inspect` and `diff` without one — #73.
fn elapsed(times: &battuta::ElapsedTimes, length_ticks: u32) -> String {
    use battuta::NoElapsedTime;
    match times.elapsed_at(length_ticks) {
        Ok(elapsed) => crate::wording::elapsed_time(elapsed),
        Err(NoElapsedTime::NoTempo) => "no elapsed time: no tempo stated".to_string(),
        Err(NoElapsedTime::TempoStartsLate { at }) => {
            format!("no elapsed time: no tempo stated until tick {at}")
        }
        Err(NoElapsedTime::TempoIndeterminate { from }) => {
            format!("elapsed time stops at tick {from}: the tempo there is indeterminate")
        }
        Err(NoElapsedTime::ZeroTempo { from: 0 }) => {
            "no elapsed time: the opening tempo is zero".to_string()
        }
        Err(NoElapsedTime::ZeroTempo { from }) => {
            format!("elapsed time stops at tick {from}: the tempo there is zero")
        }
        Err(_) => "no elapsed time".to_string(),
    }
}

/// Why a Take has no Bar count, in terms of the time signature row above it.
fn no_bars(reason: Option<battuta::NoBars>) -> &'static str {
    use battuta::NoBars;
    match reason {
        Some(NoBars::NoTimeSignature) => "bars need one stated time signature",
        Some(NoBars::TimeSignatureStartsLate) => "bars need a time signature stated at tick 0",
        Some(NoBars::TimeSignatureChanges) => "bars need one time signature throughout",
        _ => "bars cannot be derived; mid inspect --bars says why",
    }
}

/// The earliest stated reading, preceded by where it is stated when that is not
/// the opening, and followed by how many times it changes after — #65.
fn stated_course(first: String, stated_from: Option<u32>, changes: usize) -> String {
    let first = match stated_from {
        Some(tick) if tick > 0 => format!("unstated until tick {tick}, then {first}"),
        _ => first,
    };
    match changes {
        0 => first,
        1 => format!("{first}, then 1 change"),
        n => format!("{first}, then {n} changes"),
    }
}
