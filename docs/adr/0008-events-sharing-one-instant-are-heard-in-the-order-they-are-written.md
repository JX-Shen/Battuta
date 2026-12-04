# Events sharing one instant are heard in the order they are written

Where several events share one instant, the order they are written in is the
order they are heard. One rule decides that order; nothing states it.

MIDI has no simultaneity. A file is a sequence, and *the same Tick* means *no
time between*, not *at once* — a synthesiser meets those events one after
another and acts on each as it arrives. So a Tick is not an instant but a
sequence carrying one timestamp, and every event in it has a **Rank**.

A score does not have to answer this. Notation has two dimensions: a state lives
above, below or to the left of the staff — a key signature, a tempo marking, a
`Ped.` — and the notes live on it. A state written at a moment governs that
moment, and *which is read first* never arises, because the state is not in the
queue at all. MIDI has one dimension and everything is in one queue. Flattening
two dimensions into one is lossy, and the loss is exactly this: a question
notation never had to answer, which a file must answer anyway, every time.

So the answer is not a matter of taste to be settled per event kind. It is one
rule, and where notation has already settled the case, the rule translates it
rather than inventing: a Program is met before the notes struck at its Tick,
because a note has to sound on the instrument the Take now names; a damper is
met after the notes released at its Tick, because that is what a pianist's
`Ped.` under a beat means — the foot comes down as the hand lifts, and does not
catch what has just ended.

## Considered Options

**Leaving it to each Edit**, which is what the code did until this was written.
The order was decided in five separate places — by event kind, by Edit arm, by
which end of a list a lookup started from, by when a target was resolved, and by
which track an event sat on — each by whoever wrote that branch, none against a
rule, because there was no rule and the concept had no name. It produced five
defects of one shape: a command that succeeded, a file that was valid, a reading
that reported one thing and a synthesiser that produced another. Not one was
caught by a test. Every one was found by rendering audio and comparing it.

**Letting an Edit state a Rank.** It would answer every case exactly and it is
refused. An Edit Set that addresses below the Tick is addressing the encoding
rather than the music, and it is one step from the selector `CHARTER.md` forbids
by name. A Rank is derived from this rule; it is never an input.

**Normalising a Take's event order on read**, so that every Tick arrives in a
shape the rule handles cleanly. Refused twice over. It contradicts ADR-0003 in
that ADR's own words — the same events *in the same order* — so an empty Edit
Set would stop being empty, and `mid diff`, which compares state, would report
no difference between two files that differ. And it is not the harmless
tidying it appears to be: the same reordering is bit-identical on one Take and
32 dB apart on another, because whether it is audible depends on what else
shares the Tick. Taken seriously, the criterion that licenses it also licenses
deleting an overridden duplicate statement, which ADR-0003 forbids.

**A table of event kinds**, each with its own placement. It is where the code
already was, and it makes *from this Tick* mean different things depending on
which controller number an Edit names. One rule that a reader can apply is worth
more than a table that is right more often.

## Consequences

**One rule, applied in one place.** A branch that adds an event says what kind
of thing it is placing; it does not choose a number. The placement is decided
where the Edit runs, against the Tick as it stands then — and that is enough,
which is not obvious. An Edit running later can still carry a note onto the same
Tick, but a strike is placed behind everything already there, so it arrives
behind anything an earlier Edit put in front of the strikes. The one case that
could have forced the decision to be deferred to re-encoding is closed by the
rule for strikes, not by timing.

**Every lookup asks the same question the rule answers.** Where a Take states
one thing twice at an address, *the one in force* means the last by Rank. A
lookup that finds it by position in an array is asking a different question, and
will answer differently as soon as anything is re-ranked.

**A Rank is checkable without a Rig.** The rule is a property of the written
track: state before the strikes it governs, a release before a strike of its own
pitch, and each of one Edit Set's insertions in the order it asked for. That is
an assertion over the finished track, not a listening test — and it would have
caught all five defects that produced this record.

**Where the file cannot express the answer, `mid` refuses.** A Rank orders
events within one track. A channel's state written on one track and its notes on
another have no order the file states, and none this rule can give them, so an
Edit that would depend on one is refused rather than answered plausibly
(`CHARTER.md`). Everything a Tick *does* determine is documented instead, in
`mid apply --help`, so that an agent can predict the placement rather than
discover it.

**Carried-in order is the author's.** Where a Take was written with a release
behind a strike at one Tick, that is a fact about the file and ADR-0003 keeps it.
The rule places what an Edit puts there; it does not rearrange what arrived.

## Amended: Rank is also the oracle for comparison and combination

The rule that decides which order is correct for writing also decides which
order is correct for comparing. `mid diff` uses Rank to detect ordering
differences between two Takes: where the two Takes place causally-dependent
events in different orders at one Tick, that is a difference the diff reports
and that `is_empty()` answers for.

The same list decides what a combination may refuse. Where two Alternatives
made from one Take are combined, each carries an order it established at the
Ticks it changed, and the result inherits it; where the two established
opposite orders for one pair, the combination refuses **only if the rule ranks
that pair** — that is, only where `diff` between the two Alternatives would
report the site. A pair the rule does not rank — two releases meeting at one
Tick — is ordered by a stated convention and the site is disclosed, because
neither order is a claim the file makes and a refusal there would hand the
human a choice no surface of theirs can inform (`CHARTER.md`, *Refuse rather
than answer plausibly*, and its limit). Comparison and combination read one
list of ranked pairs; neither keeps its own. Extended under #51, 2026-09-30,
where this was the second judgement found arguing from the first; the
combination itself, its inputs and its diagnostics are that issue's.

Only event pairs the rule assigns a determinate Rank to are compared for
ordering. Two events the rule does not rank — two NoteOns on the same Tick,
none governing the other — have no causal dependency, so their written order is
not a claim about the music, and diff compares them by content alone. A `Diff`
carries both the ranked-pair disagreements and, separately, any Unranked sites
where cross-track events prevented a comparison the rule could not give; Unranked
sites are reported for transparency but are not differences, and do not affect
`is_empty()`.

The option already considered and refused — normalising a Take's event order on
read — remains refused. That changes the events; this reads their order. Reading
an order the file states is not the same as rewriting it, and ADR-0003's
guarantee ("same events in the same order") is intact: a round-trip through
`apply` produces the same events in the same order, whether or not `diff` has
compared those events' Ranks against another Take's.

## Amended: what makes a pair causal, and where a new event goes

Until this amendment the list of ranked pairs was written down pair by pair:
a Program and the strikes at its Tick, a damper and the releases at its Tick.
Three more were then found by rendering — an All Sound Off and a strike, a
Bank Select and a Program, a parameter selection and the Data Entry it
directs — each heard differently in its two written orders while `diff`
reported nothing and `derive` returned an empty Edit Set. A list extended by
counter-example is the table this record already refused, arriving one row
at a time. So the list is replaced by the criterion it was an instance of.

**Two events at one Tick, on one track and one channel, are a causal pair
when swapping them changes what the Tick leaves behind: the channel's state,
or what is sounding, once the Tick is done.** The pair does not commute. A
Program and a strike do not: swapped, the note sounds on another instrument.
A damper and a release do not: swapped, the note is held or it is not. What
each message does to a channel is a fact MIDI states, not a judgement this
project makes; it is recorded once per message, cited to the specification,
and whether two messages commute is computed from those facts. Every reader
of Rank — comparison, derivation, combination, placement — takes its pairs
from that computation, and none keeps a list. Where the specification leaves
the outcome to the receiver, the file states no dependency and there is no
pair. A message whose effect is continuous rather than taken at an instant
does not form a pair with one that only meets it there: a strike and a
volume change swapped at one Tick leave the same note at the same volume.
What a Rig makes audible is evidence that a pair is causal, never the test,
because the Rig is not the Piece.

The first wording of this amendment, written the same day, said a pair was
causal when one event changes something the other reads at its own instant.
Before release it was found both too wide and too narrow. Reset All
Controllers against All Notes Off, or against a release, fits that wording,
yet both orders converge by the end of the Tick. Reset All Controllers
against a damper statement fits nothing in it, since both write and neither
reads, yet the damper is left in different states. Reading and writing was
the common case of commutation, not its definition.

This is not the refused table of event kinds. That table gave each kind its
own placement; this one records what each kind does, and placement is still
decided by one rule. The criterion says *whether* order matters. It does not
say *which* order, and the rule does, in three clauses that translate what
musicians already do:

- **The instrument is made ready before it sounds.** What a strike reads is
  placed before the strikes at its Tick, as a Program always was; and where
  one preparation reads another, the one read comes first: the bank before
  the Program chosen from it, the parameter before the value written to it.
- **The hand lifts before the foot comes down.** A damper is placed after the
  releases at its Tick, unchanged.
- **A cut has no convention.** An event that ends what is sounding, met at one
  Tick with a strike, has two orders that are both intentional: the note
  re-enters after the cut, or the cut takes it with it. Notation does not
  choose, and neither does the tool. An Edit that newly makes such a meeting
  refuses there and identifies the events; the consumer can put the two
  outcomes to the author in musical terms (ADR-0005, and *Human owns the
  taste* in `CHARTER.md`).

Carried-in order is still the author's: reading, comparing and combining use
the order a Take writes wherever it writes one, and an Edit preserves what it
did not name. The clauses place only what an Edit puts there. Normalising a
Take's order on read, or rewriting it by these clauses on request, remains
refused for the reasons above. Amended 2026-12-02 under #98; the facts per
message and their evidence are that issue's.

## Amended: placement follows the Edit's request

**An Edit keeps every event it does not move where it was written. An event it
moves or writes is placed where it does what the Edit asked.** It goes after a
same-Tick reset that would undo it, and behind a resident strike of the same
key, so that the resident keeps its identity (ADR-0002).

This extends the carried-order rule to Edits that can take effect at an event's
original Tick. Amended 2026-12-04 under #143.
