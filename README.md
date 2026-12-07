# Battuta

Battuta reads, changes, compares and plays one MIDI file at a time, and is built
to be driven by an AI agent such as Claude Code or Codex. The agent holds the
musical intent; Battuta holds the facts. It says what is in the file, applies
mechanical changes to named events, reports exactly what differs between two
files, and plays a file through a soundfont you chose.

It is a Rust library, `battuta`, and a thin CLI, `mid`, on top of it.

```sh
cargo install battuta    # installs `mid`
mid help
```

## Architecture

```
            human ── listens, decides
              │
            agent ── holds the intent, writes Edit Sets
              │  runs
  ┌───────────▼──────────────────────────────────────────────────────┐
  │ mid  (src/bin/mid)                                               │
  │ arguments · wording · stdout/stderr · --json · exit codes        │
  └───────────┬──────────────────────────────────────────────────────┘
              │  calls
  ┌───────────▼──────────────────────────────────────────────────────┐
  │ battuta  (src/)                                                  │
  │                                                                  │
  │   Read          Take · Note ids · Bars · Elapsed time            │
  │                 what is in force: Program, Controller,           │
  │                 Parameter (RPN/NRPN), Bend                       │
  │   Change        Edit Set → apply → a new Take                    │
  │                 combine (two versions) · derive (Take → Edits)   │
  │   Compare       diff · Rank (order within one Tick)              │
  │   Hear          Rig · play · render                              │
  └───────┬──────────────────────────────────────────┬───────────────┘
          │                                          │
     Piece: the .mid file                    Rig: soundfont + FluidSynth
     parsed and written by midly             run as a subprocess
```

### The boundary everything else hangs on: Piece and Rig

What is inside the MIDI file belongs to the **Piece**. What is needed to turn it
into sound belongs to the **Rig**. The test is literal: *is it in the file?*
Notes, Program changes and Controller curves are; the soundfont and the
synthesiser are not.

Every command sits on one side. `inspect`, `apply`, `combine`, `derive` and
`diff` only ever see the Piece. `play` and `render` cross to the Rig, always
name the one they used, and fail rather than pick one. So "the brass sounds
wrong" can never be answered by rewriting a good part to compensate for a poor
sample.

### The two layers

**`battuta` decides the facts; `mid` decides the wording.** The library returns
typed facts — what a Take holds, what an Edit changed, what differs, which Rig
played — and never prints. The CLI turns them into English or JSON and owns the
streams and exit codes. The CLI is one consumer of the library, not the
program itself, and the library takes nothing process-global (signals,
environment, working directory) unless a caller asks for it by name.

### Inside the library

- **Read.** A *Take* is one `.mid` file, held as its events: an empty Edit Set
  writes back the same events. A note is named by its track, channel, pitch and
  start Tick (`t1:c0:p69:s0:n0`), so a name means the same thing in two files.
  Ticks are the only stored time; Bars, beats and seconds are derived from the
  file's own tempo and time signature. Programs, Controllers, RPN/NRPN
  parameters and pitch bend are read as *what is in force* at a point, with
  where the file said so, and with stated uncertainty where the file cannot
  decide.
- **Change.** There is one edit language, the *Edit Set*: a JSON list of typed,
  mechanical Edits, each naming something in the file. `apply` always writes a
  new Take, and an Edit Set that fails anywhere writes nothing. `combine` merges
  two versions after checking that each is exactly what its Edit Set makes of
  the common original, and refuses on any conflict. `derive` goes the other
  way, from two Takes to the Edit Set between them, and reports what it could
  not reach.
- **Compare.** `diff` reports Piece differences in musical terms. Events that
  share one Tick are heard in the order they are written, so *Rank* — that
  order — is part of what is compared, and what `diff` could not compare is
  stated rather than silently skipped.
- **Hear.** A *Rig* is resolved from `--rig`, then `BATTUTA_SOUNDFONT`, then
  failure. `play` streams through FluidSynth; `render` writes a WAV that records
  what made it.

What the core never holds is musical intent. There is no `make_sadder` Edit, and
there will not be.

## Where things are decided

| | |
| --- | --- |
| [`CHARTER.md`](./CHARTER.md) | scope, postures and non-goals |
| [`docs/adr/`](./docs/adr/README.md) | the principles the code is built on, one file each |
| [`decision` issues](https://github.com/JX-Shen/Battuta/issues?q=label%3Adecision) | each judgement about one behaviour, with the options it rejected; code cites them as `#N` |
| [`GLOSSARY.md`](./GLOSSARY.md) | every term, each with a pinned Chinese equivalent |
| [`AGENTS.md`](https://github.com/JX-Shen/Battuta/blob/main/AGENTS.md) | how agents work in this repository: naming, testing, releasing |
| [`docs/fixtures.md`](./docs/fixtures.md) | where each sourced test input came from, and its licence |
| [Releases](https://github.com/JX-Shen/Battuta/releases) | what each version changed |

The binary describes itself: `mid help` and `mid <command> --help` are the CLI
reference, and `mid apply --help` is the only complete list of Edit kinds. No
document repeats them, so none can disagree with the binary.

## Build and test

```sh
cargo build --release   # target/release/mid
cargo test
```

CI (`.github/workflows/ci.yml`) runs fmt, clippy, the tests and `cargo package`
on Linux; the tests on macOS; `check` and `test` at the manifest's
`rust-version`; and a fresh `cargo install` whose binary is checked against the
manifest and, on a tag, against the tag. What makes a test evidence here is
[`docs/agents/testing.md`](./docs/agents/testing.md).

`play` and `render` need FluidSynth on `PATH` and a soundfont;
[GeneralUser GS](https://github.com/mrbumpy409/GeneralUser-GS) is a good one.
Avoid the demo soundfont Homebrew ships with `fluid-synth`: it has no piano.

## Using it from your own project

<details>
<summary>A snippet for the <code>CLAUDE.md</code> or <code>AGENTS.md</code> of a project whose music is MIDI files</summary>

```markdown
## MIDI work

This project's music is MIDI files, worked on with `mid` (crate `battuta`).

- Run `mid help` first; `mid <command> --help` is the reference for each
  command. Run `mid apply --help` before writing any Edit Set — it is the
  complete format. Do not guess the schema from memory or from examples.
- Prefer `--json` on `info`, `inspect` and `diff` when reading results.
- `mid apply` always writes a new file; keep the original for comparison.
- When I like parts of two versions, use `mid combine` to keep both. Do not
  merge the Edit Sets by hand. If `mid` says a command does not exist, check
  `mid --version` before concluding the tool cannot do it.
- After a change, show me the `mid diff` and play the passage. If I listen
  somewhere other than `mid play`, still show me the diff; I will tell you
  what I heard. Either way, I decide whether it sounds better.
- If `mid play` fails because no soundfont is configured, tell me. Do not
  pick one yourself.
- Which Controller my instruments read for dynamics or expression depends on
  my sample library or soundfont. Ask me before writing Controller data; do
  not assume.
```

</details>

Worked sessions, with recorded output, MIDI and audio, are in the essays:
[Making a MIDI diff readable as music](https://jxshen.me/essays/making-midi-diffs-readable) ·
[Keeping changes from two musical experiments](https://jxshen.me/essays/keeping-changes-from-two-experiments) ·
[Why the instrument change didn't change the sound](https://jxshen.me/essays/accepting-ambiguity) ·
[The eight bars I built a MIDI tool around](https://jxshen.me/essays/the-eight-bars-behind-battuta).

Tried it? [Tell us where it got stuck](https://github.com/JX-Shen/Battuta/issues/new?template=trial.md).

Battuta is Italian for *bar*. It stands on [`midly`](https://github.com/negamartin/midly)
and [FluidSynth](https://www.fluidsynth.org/). If it has been useful to you, you
can [leave a one-time tip](https://jxshen.me/tip/?project=battuta).

## License

MIT
