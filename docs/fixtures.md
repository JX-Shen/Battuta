# Sourced fixtures

Everything in `fixtures/external/` was produced by somebody else, on software
this project does not run. Every file there has an entry below, and the entry is
what makes the bytes checkable: a reader who wants to know that a fixture is
what this repository says it is fetches the source, takes its digest, and
compares. Nothing here is inferred from the bytes except where it says so.

A file in `fixtures/external/` with no entry below, or an entry naming no file,
is a fault, and `tests/fixtures.rs` is what says so. The digests are written
once, here, and that test reads them out of this file rather than out of a
second list beside it. The rest of `fixtures/` is this project's own work and is
not described here.

```
shasum -a 256 fixtures/external/groove-drummer8-funk.mid
```

Licences are recorded as the statement that was read and the date it was read,
not only as a name. A licence name is a copy of somebody else's page and can go
stale: of a corpus considered for this list and declined, the search result said
CC BY 4.0 on the day this file was written and the corpus's own `LICENSE.txt`
said CC BY-NC-SA 4.0. Reading the second is what kept it out.

`fixtures/external/` is not shipped in the crate. `CHARTER.md`'s *Distribution*
section says why.

---

## mutopia-beethoven-op61.mid

Beethoven, Concerto for Violin and Orchestra in D major, Op. 61, first
movement, typeset in LilyPond for the Mutopia Project from Breitkopf and
Härtel (1862–1865).

- Source: <https://www.mutopiaproject.org/ftp/BeethovenLv/O61/violin_concerto_1/violin_concerto_1.mid>
- SHA-256: `69fd077ebe5536528f1a6b92c51492b5b740f39bfbe77afe6389410bcb6401b1`
- Licence: Public Domain, stated per piece in the Mutopia catalogue entry for
  this movement. Read 2026-09-14 at
  <https://www.mutopiaproject.org/cgibin/make-table.cgi?searchingfor=Concerto&Composer=BeethovenLv>
- Production path: notation software. The file states its own producer in a
  text meta event on the control track: `GNU LilyPond 2.10.25`.

`mid info`: format 1, 14 tracks, ppq 384, 102.0000510000255 bpm, 4/4, 820608
ticks. `mid inspect`: thirteen channels, each on a Program the Take states at
Tick 0 and never restates; 3055 Controller events, all CC7; 17380 notes; no
bend, no SysEx.

This is the widest file here — fourteen tracks and a tempo the format cannot
spell exactly.

## mutopia-bach-bwv208.mid

J. S. Bach, *Schafe können sicher weiden*, from BWV 208, arranged for two
flutes, soprano and basso continuo, typeset in LilyPond for the Mutopia
Project.

- Source: <https://www.mutopiaproject.org/ftp/BachJS/BWV208/Sheep/Sheep.mid>
- SHA-256: `671d16499293e7911cbd717d68fbcc09f122d1195fb2349924c7b9409c4eec1f`
- Licence: Public Domain, stated per piece in the Mutopia catalogue entry for
  this piece. Read 2026-09-14 at
  <https://www.mutopiaproject.org/cgibin/make-table.cgi?searchingfor=Sheep>
- Production path: notation software, LilyPond, same corpus as the Beethoven.

`mid info`: format 1, 6 tracks, ppq 384, 60 bpm, 4/4, 61440 ticks.
`mid inspect`: four channels and **no Program stated on any of them**; 18
Controller events across two channels, all CC7; 1045 notes; no bend, no SysEx.
A channel the Take says nothing about is not a channel on program 0, and this
is the file that makes the difference visible.

The same production path as the Beethoven at a sixteenth of the size, for a
test that should not read seventeen thousand notes to prove its point.

## cc0-midis-overture.mid

`overture-2021.mid`, from a collection of MIDI files its author placed in the
public domain. Twelve named tracks — `trumpets`, `french horns`, `violin`,
`viola` and so on.

- Source: <https://raw.githubusercontent.com/m-malandro/CC0-midis/HEAD/midis/overture-2021.mid>
- Repository: <https://github.com/m-malandro/CC0-midis>
- SHA-256: `40859ffbb9103157aaccf3b9b9e493ffce91a74a67198491dc232861615d2eba`
- Licence: CC0 1.0 Universal, as `LICENSE` in the repository above.
  Read 2026-09-14 at
  <https://raw.githubusercontent.com/m-malandro/CC0-midis/HEAD/LICENSE>
- Production path: **not recorded.** The repository does not say what wrote
  these files, and the bytes carry no producer meta event — only track names.
  A sequenced multi-track arrangement is what the file looks like; which
  software made it is unknown and is left unknown.

`mid info`: format 1, 12 tracks, ppq 960, 160 bpm, 4/4, 464640 ticks.
`mid inspect`: eleven channels, one of them on a Program at Tick 0 and eight
further Programs stated later in the Take; 2201 Controller events across seven
channels (CC1, CC10, CC64); 3867 notes; 46 pitch-bend events on channel 5,
which dives to -8192 and returns to 0 around bar 36; no SysEx.

This file gives the Controller and bend readings a sequenced arrangement with
written pan, damper and a full downward bend.

## groove-drummer8-funk.mid

`drummer8/session2/2_funk_92_beat_4-4.mid` from the Groove MIDI Dataset: a
professional drummer playing funk at 92 bpm to a click on a Roland TD-11
electronic kit, captured live. 367.46 seconds; the dataset's `train` split.

- Source: <https://storage.googleapis.com/magentadata/datasets/groove/groove-v1.0.0-midionly.zip>,
  member `groove/drummer8/session2/2_funk_92_beat_4-4.mid`. The digest below is
  the member's, not the archive's: unzip first, then take it.
- SHA-256: `5e30e71033c9b0a8d907fc2615ea00755f5bc6f97c39d7dc893e3ff43b9c3ceb`
- Licence: CC BY 4.0, as `LICENSE` in the archive. Read 2026-09-14 at
  <https://magenta.withgoogle.com/datasets/groove>
- Attribution, as the licence requires: Groove MIDI Dataset, Jon Gillick,
  Adam Roberts, Jesse Engel, Douglas Eck and David Bamman, Google Magenta,
  2019, <https://magenta.withgoogle.com/datasets/groove>. The file is carried
  here unmodified.
- Production path: live performance capture. Per-file metadata — drummer,
  session, style, bpm, beat type, time signature, split — is in the archive's
  `info.csv`.

`mid info`: **format 0**, 1 track, ppq 480, 91.99998773333498 bpm, 4/4, 270450
ticks. `mid inspect`: one channel with no Program stated; 1964 Controller
events, all CC4, the hi-hat pedal; 3835 notes; no bend, no SysEx.

One of the two format 0 files this repository has; the other is
`vienna4x22-schubert-d783-15.mid`. Every other Take here, sourced or made, is
format 1.

---

## vienna4x22-schubert-d783-15.mid

`midi/Schubert_D783_no15_p01.mid` from the Vienna 4x22 Piano Corpus: Franz
Schubert, *Deutscher Tanz* in F minor, D. 783 No. 15, complete, played by the
corpus's pianist p01 on a Bösendorfer SE290, whose own sensors recorded the
performance, then converted to standard MIDI. The corpus has 22 Vienna
pianists, anonymised as p01–p22, each playing the same four excerpts.

- Source: <https://repo.mdw.ac.at/projects/IWK/the_vienna_4x22_piano_corpus/data/midi.zip>,
  member `midi/Schubert_D783_no15_p01.mid`. The digest below is the member's,
  not the archive's: unzip first, then take it. The archive read on 2026-10-23
  had SHA-256 `104adc24bc5bccc133fa174ff0055d88cd7a237005d233df52787bdc15d8e6af`.
- SHA-256: `b463212966e36734ad6be104efe97054ee9e09d688994e9954a9e1df1558d0c3`
- Licence: CC BY 4.0. Read 2026-10-23 in the DataCite record for DOI
  10.21939/4X22 (`rightsList`: "Creative Commons Attribution 4.0 International
  (CC BY 4.0)"), and stated the same way on the repository record and the
  project page, <https://repo.mdw.ac.at/projects/IWK/the_vienna_4x22_piano_corpus/index.html>.
  The archive itself holds no licence file. The repository's site-wide terms of
  use, linked from that page, returned 404 on the same day and were not read.
- Attribution, as the licence requires: The Vienna 4x22 Piano Corpus, Werner
  Goebl, University of Music and Performing Arts Vienna (mdw),
  <https://doi.org/10.21939/4X22>, CC BY 4.0. The file is carried here
  unmodified.
- Production path: live performance capture on a computer-monitored grand
  piano. The composition is in the public domain.

`mid info`: **format 0**, 1 track, ppq 4000, 120 bpm, no time signature,
350320 ticks, so no Bars. `mid inspect`: one channel with no Program stated;
1531 Controller events, 1514 of them CC64 (damper) and 17 CC67 (soft pedal);
316 notes; no bend.

A captured piano performance with no time signature, so it is where a Take
without Bars is met in the ordinary course.

## cpjku-vienna4x22-schubert-d783-15.mid

The same p01 performance as `vienna4x22-schubert-d783-15.mid`, in the
Institute of Computational Perception's edition of the Vienna 4x22 Piano
Corpus. The 2024 update shifted note and pedal times to align with the audio.
This edition uses 480 PPQ. #88 compares the two editions to exercise refusal
when neither PPQ is an integer multiple of the other.

- Source: [CPJKU edition, pinned MIDI](https://github.com/CPJKU/vienna4x22/blob/1033ade0899bfd03a89f370c9ad5d8443ddccd3e/midi/Schubert_D783_no15_p01.mid).
  [Change notes](https://github.com/CPJKU/vienna4x22/blob/1033ade0899bfd03a89f370c9ad5d8443ddccd3e/CHANGES.md).
- SHA-256: `9edbbcf32dc7d1bbd089b5af7fccdc16991baff69f4b616af7b70cc00331317f`
- Licence: CC BY 4.0 for the original and the Institute's updates. Read 2026-11-28.
  [CPJKU licence statement](https://github.com/CPJKU/vienna4x22/blob/1033ade0899bfd03a89f370c9ad5d8443ddccd3e/README.md#license).
- Attribution: The Vienna 4x22 Piano Corpus, Werner Goebl, University of Music
  and Performing Arts Vienna (mdw), <https://doi.org/10.21939/4X22>, with
  updates by the Institute of Computational Perception. This fixture is an
  unmodified copy of the CPJKU file.

## anomaria-welcome-to-natsu-island.mid

あのまりあ (Ano Maria), *Welcome To 夏 Island*, sequenced for the Roland SC-55.
The archived MIDI member is dated 1994-07-03.

- Source: [archived `welcome.lzh`](https://web.archive.org/web/20060207163602id_/http://www.page.sannet.ne.jp/m_okano/midi/midi/welcome.lzh),
  member `WELCOME.MID`. The digest below is of the member. The archive read on
  2026-12-05 has SHA-256 `5782aef0a0642a053cba5f145d2ac8d8fd170cbac875f52ad8fd79c209b7d09e`.
  The [archived catalogue](https://web.archive.org/web/20010822194302id_/http://www.page.sannet.ne.jp/m_okano/midi/midi.html)
  says the uploader obtained the author's permission
  (`一応、あのまりあさんの許可をいただいてUPしております`).
- SHA-256: `42a460f96b1f1d189a1fa2fb7f6d5c1dd18ae650f6cc06b3cdff5113ae3572dc`
- Licence: the author's notice in `WELCOME.DOC`. Read 2026-12-05 in CP932.
  The document SHA-256 is `9b75bf986fd00ce2a60248cd87c3d3279173c316bb8b79461c8e5e79e59f336c`.

  > 著作権は放棄しますので、ＵＰされたボードの規則・慣習などに反しない限り、無断転載・無断演奏・無断改変・無断使用・無断売買等を大歓迎します。

  “I relinquish copyright and welcome republication, performance, modification,
  use and sale without further permission, subject to the rules and customs of
  the board to which the work was uploaded.”
- Attribution: あのまりあ, credited in `WELCOME.DOC`. The fixture retains the
  author's credit and original MIDI bytes in recognition of the author's moral
  rights under [Article 59 of Japan's Copyright Act](https://www.japaneselawtranslation.go.jp/ja/laws/download/3379/14/s45Aa000480404je13.0_h30A30.pdf#page=78).
- Production path: `WELCOME.DOC` names Haji's CVR and K&R's RCC as production
  tools.

`mid info`: format 1, 10 tracks, 48 PPQ and 22,992 Ticks. The Take has Roland GS
messages, Bank Select and RPN coarse tuning, fine tuning and pitch-bend range.
#147 uses the Bank 8 electric-piano variation and a Program overwritten after
strikes at its Tick. #148 uses the authored fine-to-coarse tuning selection
and the saxophone's written bends.
