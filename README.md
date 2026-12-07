# Battuta

Battuta reads, changes, compares and plays MIDI files, and is built to be driven
by an AI agent. It is a Rust library, `battuta`, and a command-line tool, `mid`,
built on it.

```sh
cargo install battuta    # installs `mid`
```

## Architecture

```
  agent ──runs──▶ mid       arguments, wording, streams, --json, exit codes
                   │
                   ▼
                battuta   read · change · compare · hear
                   │
        ┌──────────┴──────────┐
      Piece                  Rig
   the .mid file        soundfont + FluidSynth
   (via midly)          (a subprocess)
```

What is inside the MIDI file is the **Piece**; what turns it into sound is the
**Rig**. Every command works on one side: `diff` reports only the Piece, and
`play` always names the Rig. The library decides the facts and the CLI decides
how to say them. Why each boundary sits where it does is in
[`docs/adr/`](./docs/adr/README.md).

Key modules of the library — the full map is its rustdoc
(`cargo doc --open`):

- `take` — one `.mid` file, held as its events.
- `note` — a note's identity, derived from its track, channel, pitch and start Tick.
- `bars`, `elapsed` — where a Tick falls in Bars and in seconds.
- `program`, `controller`, `parameter`, `bend` — what a channel has in force, and where the file says so.
- `edit` — Edit Sets, and applying one to produce a new Take.
- `combine` — one Take from two versions and their common original.
- `derive` — the Edit Set that turns one Take into another.
- `diff`, `rank` — what differs between two Takes, including order within one Tick.
- `rig`, `render` — hearing a Take, or writing it to a WAV.

## Tools

- `mid info` — what a Take is: format, tracks, PPQ, tempo, time signature, length.
- `mid inspect` — every note, with the identity that names it.
- `mid apply` — apply an Edit Set, writing a new Take.
- `mid combine` — one Take from two versions and their common original.
- `mid derive` — the Edit Set that turns one Take into another.
- `mid diff` — what differs between two Takes.
- `mid play`, `mid render` — hear a Take, or render it to WAV, through a Rig you chose.

`mid help` and `mid <command> --help` are the reference; `mid apply --help` is
the complete Edit Set format. `play` and `render` need FluidSynth on `PATH` and
a soundfont, given by `--rig` or `BATTUTA_SOUNDFONT`.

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

## Documentation

- [`CHARTER.md`](./CHARTER.md) — scope, postures and non-goals.
- [`docs/adr/`](./docs/adr/README.md) — the principles the code is built on.
- [`decision` issues](https://github.com/JX-Shen/Battuta/issues?q=label%3Adecision) — each judgement about one behaviour, with the options rejected.
- [`GLOSSARY.md`](./GLOSSARY.md) — every term, with its Chinese equivalent.
- [`docs/fixtures.md`](./docs/fixtures.md) — where each sourced test input came from.
- [Releases](https://github.com/JX-Shen/Battuta/releases) — what each version changed.
- [Essays](https://jxshen.me/essays/making-midi-diffs-readable) — worked sessions with MIDI and audio.

## Building

```sh
cargo build --release   # target/release/mid
cargo test
```

The release gate is [`.github/workflows/ci.yml`](./.github/workflows/ci.yml).

## Contributing

Issues and discussion are on [GitHub](https://github.com/JX-Shen/Battuta/issues);
if you tried `mid` and got stuck, [say where](https://github.com/JX-Shen/Battuta/issues/new?template=trial.md).
[`AGENTS.md`](https://github.com/JX-Shen/Battuta/blob/main/AGENTS.md) is how
work is done in this repository, by people and agents alike, and
[`docs/agents/testing.md`](./docs/agents/testing.md) is what makes a test
evidence here.

## License

MIT. If Battuta has been useful to you, you can
[leave a one-time tip](https://jxshen.me/tip/?project=battuta).
