use std::collections::HashMap;
use std::path::PathBuf;

/// Say what differs between two Takes.
///
/// Only the Piece is compared. Two Takes heard through different Rigs are not
/// different Takes, and no Rig difference is ever reported here.
///
/// Not all of the Piece is compared: some of what a Take holds is not looked at
/// yet. Where the two Takes differ in a kind of content that is not compared,
/// the diff says so after everything else, naming each such kind and how much
/// of it each Take holds, and does not say `no differences`:
///
///     no determinate differences; not compared: key signature (before 0, after 1)
///
/// That line names the kinds and counts. The counts are of events, except for a release velocity, which is read through
/// the notes `diff` matched: `release velocity (2 matched notes differ)`. In
/// `--json` the same is `not_compared`, one entry per kind with its `kind` and
/// the `before` and `after` counts of events, or for `release_velocity`
/// `notes_differing`. Releases with no paired strike on their own track
/// are counted separately as `unpaired_release`, with track, Tick, channel
/// and message for each differing release in `locations`.
/// `held_key_order` counts sites where a release and strike of an already
/// held key reverse their written order, with the track, Tick, channel and
/// pitch in `locations`.
/// `damper_lift` counts sites where a same-Tick lift and re-press of the
/// damper pedal ends a released note's sustain; `sostenuto_lift` counts the
/// same for the sostenuto pedal and a latched note. Its locations list the notes ended on each Take.
///
/// A comparison involving MIDI format 2 uses track numbers and local Ticks
/// for notes. The `independent_sequences` entry in `not_compared` gives the
/// formats, track counts, known sequence ends and track numbers where written
/// Time Signature, Tempo or channel-state statements differ. Shared state,
/// Rank, Bars and Elapsed time readings are omitted.
///
/// Notes on the same track and channel can match when their start Ticks are
/// within the tolerance. The assignment makes as many pairs as possible, then
/// minimises total Tick distance, total pitch distance, differing release
/// messages and differences in duration or strike velocity, in that order.
/// Note order breaks remaining ties.
/// Unmatched notes are Added or Removed.
///
/// With `--tolerance 0`, a pair must also share its start Tick and pitch.
/// Stacks at one address keep their occurrence order. If their counts differ,
/// the same attribute priorities choose the survivors, then earliest
/// occurrences. The tolerance is stated on stderr and in `--json`.
///
/// The diff discloses stacked correspondences and simultaneous strikes that
/// admit another pairing at the same total pitch distance. JSON carries these
/// under `stacked_note_matches` and `ambiguous_note_matches`.
///
/// Which Program each channel is on is compared too, and reported as a state
/// rather than as an event: `program bar 3 beat 1 channel 1 unstated -> 60 (GM
/// french horn)` says this part is on a horn from Bar 3 where it was on nothing
/// the file named. A Take that states no Program and one that states program 0
/// are different Pieces here, although they sound identical on a General MIDI
/// bank. Which Program is selected is in the file and so is the Piece; what it
/// sounds like is the Rig, and is not compared.
/// The Program comparison includes the Bank it read. Bank Select affects the
/// comparison once a Program reads it, and a restatement of the same selection
/// reports no change. `programs` carries `before_bank` and `after_bank` where
/// the Take states those values. `program_strikes` reports a difference at a
/// matched strike that the continuing selections at its Tick leave out.
/// `unranked_program_banks` and `unranked_program_strikes` disclose selections
/// whose written order the Takes did not settle.
///
/// Controllers are compared per channel and Controller number, as what is in
/// force over a span rather than event by event, so a crescendo written as forty
/// control changes is one difference and not forty. A row names the stretch the
/// two Takes disagree over, then says for each Take what it holds where the
/// stretch begins, or `unstated` where it holds nothing, never 0; `up to` and
/// `down to` the highest and the lowest value it reaches inside the stretch,
/// each where it is first reached, unless that is the value it began on; and
/// `ends at` the value it holds at the end, whenever it has moved at all, even
/// where it ends on the value it began on. A side that never moves is just its
/// one value. A side that began `unstated` and holds one value inside says
/// `reaching` it. For example:
///
///     controller  bar 2 beat 2+240 until bar 3 beat 2  channel 2  CC11 (expression controller)
///       before    80
///       after     70, down to 50 at bar 2 beat 3+240, ends at 70
///
/// Where neither Take moves off the value it begins the stretch on, the
/// difference is one line ending in the two values, before `->` after. In
/// `--json` each side carries `at_start`, `at_end`, `peak`, `peak_at`, `lowest`
/// and `lowest_at`.
///
/// Reset All Controllers (CC121) resets the Controllers listed by RP-015 and
/// leaves other Controller values in force. A completed broadcast General MIDI System On
/// resets all Controllers. An affected Controller reads as
/// reset until restated. A reset differs from every value and from `unstated`,
/// while two resets agree wherever each was sent, so what sent one never
/// makes a difference. A side says a reset where it happens and what sent it —
/// `100 -> reset at bar 3 beat 1+120 (Reset All Controllers)`, or `(General MIDI
/// System On)`, or both where both sent it. This continuing-state
/// reading gives the reset's location without substituting a Controller value. A
/// side's extremes and resets are said in the order they happen, and an extreme
/// reached after a reset is named `peak` or `lowest` rather than `up to` or
/// `down to`: the value the side began on is no longer in force there. In
/// `--json` each side also carries `reset_at_start`, the Tick of the reset in
/// force where the span begins (`at_start` is then null), and `resets`, the
/// Ticks of those inside the span; a side with either and a null `at_end` ends
/// the span reset; `reset_sources` lists, for each of those Ticks, the senders
/// as `reset_all_controllers` or `gm_system_on`, and is left out where a side
/// has no reset. `controller_candidate_differences` say the same of a reading
/// that is a reset in `before_reset_sources` and `after_reset_sources`. Added or removed reset messages are disclosed under
/// `not_compared`. The Rank comparison below can report a change in order
/// between a reset and another event at the same Tick.
///
/// What a row does not state is the shape: how many times a Take rose or fell
/// between those values. For that, run `mid inspect --bars` over the span on
/// both Takes, which lists every statement. `inspect` places a Take in its own
/// Bar lines, so where this diff says the time signatures differ, the span's
/// Bars are the before Take's and name other Ticks in the after Take: find the
/// span there by its Ticks, `from` and `until` in `--json`, which `mid inspect
/// --json` on the after Take carries as `tick` on every statement.
///
/// Tempo and pitch bend are compared the same way, as what is in force rather
/// than as the events that set it. A tempo row covers the stretch the two Takes
/// are at different tempos and says the extreme each reaches inside it, so an
/// accelerando written as forty tempo events is one row and not forty. A bend
/// row is the same for one channel, in the raw signed units the file carries:
/// the bend event carries no semitone range. A range stated through RPN 0
/// remains part of the Piece and is compared with the other channel
/// parameters. An unstated range depends on the Rig. A Take that
/// states no tempo and one that states 120 are different Pieces here, as are a
/// channel bent back to the centre and a channel never bent.
///
/// Parameter rows name the RPN or NRPN whose value in force differs.
/// Repeating a Data Entry for the same parameter and value adds no difference.
/// `parameters` in JSON gives the channel, selector numbers, the span's Ticks
/// and the written value bytes on each side. A value reads
/// `undeterminable (known MSB 12)` where the parameter was selected again and
/// only one of its two bytes has been stated since: whether the receiver keeps
/// or clears the other byte is the Rig's, so `mid` names only the byte the file
/// stated. In JSON that side is `{"kind": "undeterminable", "known": {"msb":
/// 12, "lsb": null}}`. Context the file leaves undeterminable is disclosed in
/// `not_compared`.
///
/// `MIDI messages in context` (`message_context` in JSON) covers the Controller
/// messages whose meaning depends on what is stated around them: Bank Select,
/// Data Entry, Data Increment and Decrement, RPN and NRPN selection, Channel
/// Mode messages, and controllers 84 and 88. Where one Take places such a
/// message on another track, at another Tick, or in another written order among
/// the messages at its Tick, the diff does not judge which later message or
/// note it governs, and says only that the placement was not compared in
/// context. Its detail line is `message placement differs on track N at Tick
/// T`; the same kind also reports `parameter data is unranked` or `is
/// undeterminable` at a Tick.
///
/// Same-Tick ordering is compared too, and it is a layer under both of those.
/// A file is a sequence, so *the same Tick* means *no time between* rather than
/// *at once*, and two Takes holding the same events at the same Ticks can still
/// be two Pieces: `rank bar 3 beat 1 channel 1 program before its notes  after
/// follows the rule, before does not` says that one of them meets a Program
/// after the chord it governs, so that chord sounds on the instrument the Take
/// had before.
///
/// Rank comparison reports where swapping events changes the state or sound
/// left when the Tick is done. Two strikes of a chord do not affect what either
/// reads. A Program reads the Bank Select, a strike reads the Program, and a
/// cut acts on the notes it finds.
///
/// Each Rank disagreement identifies the corresponding events whose relative
/// direction changed. Different mixed orders may both depart from a placement
/// convention. For a pair with no convention, both correctness flags are false.
/// In JSON, the pair determines the shape of `rank_disagreements[].relations`:
/// each entry has a statement and a matched note, or two statements. A
/// statement corresponds by track, address, value and same-value occurrence
/// at the site. Notes use the matching described above. Unmatched relations
/// are not ordering changes.
///
/// Where a stack changes count, the report names the address, the count in
/// each Take and the note identities the matching paired, removed or added.
///
/// Where a Take writes such a pair across two tracks, the file states no order
/// at all and the comparison cannot be made. Those sites are reported as
/// `unranked` and are not themselves differences. Written same-track pairs
/// are still compared at such sites. With unranked content, an
/// otherwise empty comparison reports no determinate differences and states
/// that some content was not compared.
///
/// Conflicting cross-track values persist until a determinate overwrite.
/// Their intervals and candidate sources appear
/// under `unranked_programs`, `unranked_controllers`, `unranked_tempos` and
/// `unranked_bends` in JSON. `tempo_candidate_differences` and
/// `controller_candidate_differences` carry both readings when candidates
/// participate in the comparison. They mark a definite difference where
/// the possibilities on the two sides have no value in common.
/// Channel-state/strike sites appear separately under
/// `unranked_state_sites`. Determinate differences elsewhere remain reported.
/// A Controller candidate whose `value` is null is an applicable reset:
/// that track's last word at that Tick is a reset, printed `reset from track N`.
///
/// A matched note reports everything about it that differs, in the fixed order
/// pitch, start, duration, velocity — a note that was both moved and softened
/// reports both. `--json` gives both of its identities, because a note that
/// moved is called one thing in the before Take and another in the after; the
/// human reading is a description of what happened to the music, and says where
/// the note is rather than what it is named.
///
/// A change in total length, including trailing silence, is reported in Ticks.
/// In JSON, `length_ticks` holds the before and after lengths, or null when equal.
///
/// Every position printed, on both sides, is read against the before Take's Bar
/// lines, so that one position is one Tick throughout; where the before Take
/// has no Bar lines, every position is a Tick, with the Elapsed time the before
/// Take's tempos give it beside it where they give one. Where the two Takes' time
/// signatures differ, so that the after Take's own Bar lines would place its
/// Ticks elsewhere, the diff says so before its rows:
///
///     time signatures differ; every position is in the before Take's Bar lines
///
/// Where the before Take has no Bar lines, the Elapsed times beside its Ticks
/// are the before Take's in the same way, and where the two Takes' tempos would
/// put some Tick at a different Elapsed time and a row carries one, the diff
/// says that once too, before its rows:
///
///     tempos differ; every elapsed time is the before Take's
///
/// It does not say how they differ. In `--json`, whose Ticks are never read as
/// positions, the same is `bar_lines_differ`, true where the two Takes' Bar
/// lines differ; a position read from those Ticks is read, as here, against the
/// before Take's. `elapsed_times_differ` is true where the two Takes' tempos
/// read some Tick at a different Elapsed time.
///
/// Note rows quote the track's names beside its number in written order, from
/// the after Take for an added note and the before Take otherwise. Match
/// disclosures give the track number. A ranked statement or an uncompared
/// location shows both names where the Takes name its track
/// differently: `track 1 "piano" -> "keys"`, with `unnamed` for a Take that
/// states no name. Otherwise a track with no name prints only its number. A
/// row about a channel carries none.
///
/// In JSON, note objects carry `track_names`. Match disclosures carry the
/// numeric `track`. A ranked statement, an
/// unranked state site and an uncompared location each describe both Takes,
/// so they carry `before_track_names` and `after_track_names` instead (and the
/// site `before_against_track_names` and `after_against_track_names`). Each is
/// a list in written order, empty where the track states none.
/// Invalid UTF-8 names appear as byte escapes in text. JSON includes the
/// original bytes of those names beside their lossy strings.
///
/// The two Takes must count the same number of Ticks to the quarter note. Ticks
/// are the truth here and are never converted, so Takes at two denominations
/// are refused rather than compared as if a Tick meant the same thing in each.
#[derive(clap::Args)]
#[command(verbatim_doc_comment)]
pub struct Args {
    /// The Take to compare from.
    before: PathBuf,

    /// The Take to compare to.
    after: PathBuf,

    /// How far apart in Ticks two notes may start and still be the same note,
    /// moved. Defaults to a sixteenth note — the Take's ticks per quarter note
    /// divided by four, so 120 at the usual 480. Below 4 PPQ, the default
    /// pairs only at the same Tick and JSON sets `same_tick_only`. An explicit
    /// 0 pairs only at the same Tick and pitch, including within a stack.
    #[arg(long, value_name = "TICKS")]
    tolerance: Option<u32>,

    /// Emit structured output for an agent to consume.
    #[arg(long)]
    json: bool,
}

pub fn run(args: Args) -> battuta::Result<()> {
    let before = battuta::Take::read(&args.before)?;
    let after = battuta::Take::read(&args.after)?;
    let diff = &battuta::diff::diff(&before, &after, args.tolerance)?;
    let track_names = crate::wording::TrackNames {
        before: &before.track_name_bytes()?,
        after: &after.track_name_bytes()?,
    };

    // The library decides *that* the tolerance is part of the answer — it is a
    // field of the `Diff` — and this decides what it says and where it goes.
    // Stderr, so that `--json` on stdout stays one JSON document and a pipeline
    // redirecting the payload cannot drop the disclosure with it. The same
    // reasoning as the Rig disclosure; see ADR-0005.
    eprintln!("{}", crate::wording::diff_tolerance(diff));

    if args.json {
        println!("{}", track_names.json(diff));
        return Ok(());
    }

    // Every position on both sides is read against the before Take's Bar
    // lines, and where the after Take's differ that is said once, before any
    // row it frames: #64.
    let independent = diff
        .not_compared
        .iter()
        .any(|entry| entry.kind == battuta::Uncompared::IndependentSequences);
    let readings = if independent {
        crate::wording::Readings::none(track_names)
    } else {
        crate::wording::Readings::of(&before).with_track_names(track_names)
    };
    let readings = &readings;
    // Asked once the rows are worded, because the Elapsed time line is said
    // only where some row carries one — #73.
    let frame = || {
        let bars = diff
            .bar_lines_differ
            .then(|| crate::wording::frame(readings.bars));
        let elapsed = (diff.elapsed_times_differ && readings.gave_elapsed())
            .then(crate::wording::elapsed_frame);
        bars.into_iter().chain(elapsed)
    };

    // The kinds this diff did not compare and the two Takes differ in, which
    // follow whatever else is printed: #62.
    let not_compared = (!diff.not_compared.is_empty())
        .then(|| crate::wording::not_compared(track_names, &diff.not_compared));

    if diff.is_empty() {
        let sites = unranked_rows(readings, &diff.unranked_sites);
        let states = unranked_state_rows(readings, diff);
        if !sites.is_empty() || !states.is_empty() {
            for line in frame() {
                println!("{line}");
            }
        }
        if diff.has_unranked() {
            println!("no determinate differences; some content was not compared");
        } else if let Some(not_compared) = &not_compared {
            println!("no determinate differences; {not_compared}");
        } else {
            println!("no differences");
        }
        // And then, if there are any, the sites where the ordering question
        // could not be put. They are not differences — `is_empty` does not
        // consult them — but a reader who has just been told the two Takes
        // agree is owed the places the comparison stopped short of. Suppressing
        // them here would make "no differences" the strongest sentence `mid`
        // prints and the least examined.
        crate::wording::table(&sites);
        crate::wording::table(&states);
        if diff.has_unranked() {
            if let Some(not_compared) = &not_compared {
                println!("{not_compared}");
            }
        }
        show_note_matches(diff);
        return Ok(());
    }

    let mut rows = Vec::new();
    // Tempo above everything, because it is the only row that is about the whole
    // Take rather than a channel or a note. A Take that got faster reframes every
    // row beneath it, orchestration included.
    for difference in &diff.tempos {
        rows.extend(crate::wording::tempo_rows(readings, difference));
    }
    // Orchestration first. A channel that changed instrument reframes every note
    // row under it — the same notes on a horn are a different passage — so it is
    // read before them rather than after.
    for difference in &diff.programs {
        rows.push(vec![
            "program".to_string(),
            match difference.until {
                Some(_) => crate::wording::span(readings, difference.at, difference.until),
                None => crate::wording::at(readings, difference.at),
            },
            crate::wording::channel(difference.channel),
            crate::wording::program_difference(difference),
        ]);
    }
    for difference in &diff.program_strikes {
        let has_rank_row = diff.rank_disagreements.iter().any(|rank| {
            rank.pair == battuta::RankedPairKind::ProgramBeforeStrike
                && rank.relations.iter().any(|relation| matches!(
                    relation,
                    battuta::rank::RankRelationChange::StatementNote { before_note, after_note, .. }
                        if before_note == &difference.before_note && after_note == &difference.after_note
                ))
        });
        let names_a_bank = [difference.before, difference.after]
            .into_iter()
            .flatten()
            .any(|side| side.bank.is_some());
        if !has_rank_row || names_a_bank {
            rows.push(vec![
                "program".to_string(),
                crate::wording::at(readings, difference.at),
                crate::wording::channel(difference.channel),
                crate::wording::program_strike_difference(difference),
            ]);
        }
    }
    // Controller data next, and above the notes for the reason the orchestration
    // is: what the expression is doing reframes every note row under it. One row
    // per stretch the two Takes disagree over, never one per event — the whole
    // of #13's difficulty, settled by comparing what is in force (ADR-0007).
    for difference in &diff.controllers {
        rows.extend(crate::wording::controller_rows(readings, difference));
    }
    for difference in &diff.parameters {
        rows.push(crate::wording::parameter_difference(readings, difference));
    }
    // Bends beside the Controller rows, because they are the same kind of fact
    // about the same channel — what the expression is doing — and a reader
    // looking for it should not have to find it in two places.
    for difference in &diff.bends {
        rows.extend(crate::wording::bend_rows(readings, difference));
    }
    // Then the ordering, which is the layer under both of those: the same
    // Program at the same Tick, met on the other side of the notes it governs.
    // Above the notes for their reason — a chord that sounds on the instrument
    // the Take names and a chord that does not are the same rows underneath.
    for difference in &diff.rank_disagreements {
        rows.push(vec![
            "rank".to_string(),
            crate::wording::at(readings, difference.tick),
            crate::wording::channel(difference.channel),
            difference.pair.named().to_string(),
            crate::wording::rank_difference(track_names, difference),
        ]);
    }
    for note in &diff.added {
        rows.push(described("added", readings, track_names.after, note));
    }
    for note in &diff.removed {
        rows.push(described("removed", readings, track_names.before, note));
    }
    // How many notes share each address, so that a row describing one of a
    // collision can say which. Read from the before Take, because that is the
    // one the row names a note in.
    let crowding = crowding(&before)?;
    for change in &diff.changed {
        let mut row = vec!["changed".to_string()];
        // The note as it was, not as it became: the reader knows the before
        // Take, and each clause says where its field went.
        row.extend(crate::wording::names(
            readings,
            track_names.before,
            &change.before,
            crowding_at(&crowding, &change.before),
        ));
        row.push(stated(change, readings));
        rows.push(row);
    }
    // Last, and after the differences rather than among them, because they are
    // not differences.
    rows.extend(unranked_rows(readings, &diff.unranked_sites));
    rows.extend(unranked_state_rows(readings, diff));
    for line in frame() {
        println!("{line}");
    }
    crate::wording::table(&rows);
    if let Some(length) = diff.length_ticks {
        println!("{}", crate::wording::length_difference(length));
    }
    if let Some(not_compared) = &not_compared {
        println!("{not_compared}");
    }
    show_note_matches(diff);
    Ok(())
}

fn show_note_matches(diff: &battuta::Diff) {
    for stack in &diff.stacked_note_matches {
        println!("{}", crate::wording::stacked_note_match(stack));
    }
    for site in &diff.ambiguous_note_matches {
        println!("{}", crate::wording::ambiguous_note_match(site));
    }
}

fn unranked_state_rows(
    readings: &crate::wording::Readings,
    diff: &battuta::Diff,
) -> Vec<Vec<String>> {
    let track_names = readings.track_names;
    let mut rows = Vec::new();
    for interval in &diff.unranked_tempos {
        let mut uncovered = interval.clone();
        if let Some(first_compared) = diff.tempo_candidate_differences.iter().find(|item| {
            item.from >= interval.from && interval.until.is_none_or(|until| item.from < until)
        }) {
            uncovered.until = Some(first_compared.from);
        }
        if uncovered.until != Some(uncovered.from) {
            rows.extend(crate::wording::unranked_comparison(
                readings,
                "tempo".to_string(),
                &uncovered,
                crate::wording::tempo_value,
            ));
        }
    }
    for difference in &diff.tempo_candidate_differences {
        rows.push(crate::wording::tempo_candidate_difference(
            readings, difference,
        ));
    }
    for item in &diff.unranked_programs {
        rows.extend(crate::wording::unranked_comparison(
            readings,
            format!("program channel {}", item.channel),
            &item.interval,
            |value| value.to_string(),
        ));
    }
    for interval in &diff.unranked_program_banks {
        let side = |bank: Option<&battuta::Bank>, names| {
            bank.map_or_else(
                || "Bank unstated".to_string(),
                |bank| crate::wording::bank_reading(readings, names, bank),
            )
        };
        rows.push(vec![
            if interval.definite {
                "program bank differs (partly unranked)"
            } else {
                "program bank unranked"
            }
            .to_string(),
            crate::wording::span(readings, interval.from, interval.until),
            crate::wording::channel(interval.channel),
            format!(
                "before {}, after {}",
                side(interval.before.as_ref(), track_names.before),
                side(interval.after.as_ref(), track_names.after)
            ),
        ]);
    }
    for strike in &diff.unranked_program_strikes {
        // The Rank row already names an unranked Program/strike relation here.
        if strike.before.is_none()
            && strike.after.is_none()
            && diff.unranked_sites.iter().any(|site| {
                site.tick == strike.at
                    && site.channel == strike.channel
                    && site.pair == battuta::RankedPairKind::ProgramBeforeStrike
                    && site.in_before == strike.in_before
                    && site.in_after == strike.in_after
            })
        {
            continue;
        }
        let notes = match (strike.in_before, strike.in_after) {
            (true, true) if strike.before_note == strike.after_note => {
                format!("strike {} in both Takes", strike.before_note)
            }
            (true, true) => format!(
                "before strike {}, after strike {}",
                strike.before_note, strike.after_note
            ),
            (true, false) => format!("before strike {}", strike.before_note),
            (false, true) => format!("after strike {}", strike.after_note),
            (false, false) => unreachable!("an unranked strike has at least one open reading"),
        };
        let mut row = vec![
            if strike.definite {
                "program strike differs (partly unranked)"
            } else {
                "program unranked"
            }
            .to_string(),
            crate::wording::at(readings, strike.at),
            crate::wording::channel(strike.channel),
            notes,
        ];
        if strike.before.is_some() || strike.after.is_some() {
            let side =
                |reading: Option<&battuta::ProgramStrikeReading>, unranked, names| match reading {
                    Some(reading) => {
                        let program =
                            crate::wording::program(strike.channel, Some(reading.program));
                        match &reading.bank {
                            Some(bank) => format!(
                                "{program}, {}",
                                crate::wording::bank_reading(readings, names, bank)
                            ),
                            None => program,
                        }
                    }
                    None if unranked => "program unranked".to_string(),
                    None => "program unstated".to_string(),
                };
            row.push(format!(
                "before {}, after {}",
                side(strike.before.as_ref(), strike.in_before, track_names.before),
                side(strike.after.as_ref(), strike.in_after, track_names.after)
            ));
        }
        rows.push(row);
    }
    for item in &diff.controller_candidate_differences {
        rows.push(crate::wording::controller_candidate_difference(
            readings, item,
        ));
    }
    for interval in &diff.unranked_bends {
        for (name, names, candidates) in [
            ("before", track_names.before, &interval.before),
            ("after", track_names.after, &interval.after),
        ] {
            if candidates.is_empty() {
                continue;
            }
            let mut row = crate::wording::unranked_bend(
                readings,
                names,
                interval.channel,
                interval.from,
                interval.until,
                candidates,
            );
            row.insert(1, name.to_string());
            rows.push(row);
        }
    }
    for site in &diff.unranked_state_sites {
        // Each side's row names the tracks as that Take names them (#61).
        for (name, names, present, read) in [
            (
                "before",
                track_names.before,
                site.in_before,
                site.site.as_before(),
            ),
            (
                "after",
                track_names.after,
                site.in_after,
                site.site.as_after(),
            ),
        ] {
            if present {
                rows.push(vec![
                    name.to_string(),
                    crate::wording::unranked(readings, names, &read),
                ]);
            }
        }
    }
    rows
}

/// The sites where the ordering question could not be put, as rows.
///
/// Built in one place because they are printed in two — beneath "no
/// differences", and at the foot of a table that has some. The reader meets the
/// same row either way.
fn unranked_rows(
    readings: &crate::wording::Readings,
    sites: &[battuta::UnrankedSite],
) -> Vec<Vec<String>> {
    sites
        .iter()
        .map(|site| {
            vec![
                "unranked".to_string(),
                crate::wording::at(readings, site.tick),
                crate::wording::channel(site.channel),
                site.pair.named().to_string(),
                crate::wording::unranked_site(site),
            ]
        })
        .collect()
}

/// How many notes share each address — track, channel, pitch and start Tick —
/// in a Take.
///
/// One is the ordinary answer and means the address names a note. More than one
/// is a collision, and is what `wording::names` needs to know before it can
/// claim to have pointed at a note rather than at a place several notes are.
fn crowding(take: &battuta::Take) -> battuta::Result<HashMap<(usize, u8, u8, u32), usize>> {
    let mut counted = HashMap::new();
    for note in take.notes()? {
        *counted
            .entry((note.track, note.channel, note.pitch, note.start))
            .or_insert(0) += 1;
    }
    Ok(counted)
}

fn crowding_at(counted: &HashMap<(usize, u8, u8, u32), usize>, note: &battuta::Note) -> usize {
    counted
        .get(&(note.track, note.channel, note.pitch, note.start))
        .copied()
        .unwrap_or(1)
}

/// A note that arrived or left, described the way `inspect` lists one — the
/// same cells in the same order, behind what became of it.
fn described(
    verb: &str,
    readings: &crate::wording::Readings,
    track_names: &crate::wording::TrackNameBytes,
    note: &battuta::Note,
) -> Vec<String> {
    let mut row = vec![verb.to_string()];
    row.extend(crate::wording::note(readings, track_names, note));
    row
}

/// Each change as the two things it went between. Formatting only: which
/// changes there are, and the order they come in, are the library's.
///
/// A `start` change reads as *moved to*, not as one position arrow to another:
/// the row already opens with where the note was, and repeating it would spend
/// the widest clause on the line saying the same thing twice. It is also the one
/// classification the V0.1 spec names in the human's own words — "a moved note
/// reported as moved" — so it is the one that must not come out as `changed`
/// alone.
fn stated(change: &battuta::diff::NoteChange, readings: &crate::wording::Readings) -> String {
    use battuta::diff::Change;
    change
        .changes
        .iter()
        .map(|&kind| match kind {
            // `transposed to`, not one pitch arrow to another, for the reason
            // `moved to` reads that way: the row already opens with the note as
            // it was, so naming the pitch it came from would say it twice.
            Change::Pitch => format!(
                "transposed to {}",
                crate::wording::pitch(change.after.pitch)
            ),
            Change::Start => format!(
                "moved to {}",
                crate::wording::at(readings, change.after.start)
            ),
            Change::Duration => format!(
                "duration {} -> {}",
                change.before.duration, change.after.duration
            ),
            Change::Velocity => format!(
                "velocity {} -> {}",
                change.before.velocity, change.after.velocity
            ),
            _ => "unrecognised note change".to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}
