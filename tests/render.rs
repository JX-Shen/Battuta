//! `mid render`, watched through a fake FluidSynth (#70).
//!
//! The fake writes a WAV the test built, so every byte of the expected file is
//! known here: what FluidSynth wrote is the test's own literal, and what the
//! attribution must say is computed from the fixture and the soundfont with
//! `sha2`, never by asking `battuta`. That FluidSynth itself renders one Take
//! byte-identically twice is FluidSynth's, and is recorded by probe on #70.

mod common;

use common::{mid, wave, FAKE_FLUIDSYNTH_VERSION, FIXTURE};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The chunks of a RIFF file, in order, as (id, payload). Panics on a file
/// whose sizes do not add up, which is a failure of the file under test.
fn chunks(bytes: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let riff = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    assert_eq!(
        riff,
        bytes.len() - 8,
        "the RIFF size does not count the file"
    );
    let mut found = Vec::new();
    let mut at = 12;
    while at < bytes.len() {
        let id: [u8; 4] = bytes[at..at + 4].try_into().unwrap();
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        found.push((id, bytes[at + 8..at + 8 + size].to_vec()));
        at += 8 + size + size % 2;
    }
    assert_eq!(at, bytes.len(), "the chunks do not end where the file does");
    found
}

/// The text of one `INFO` field of a rendered file, without its terminator.
fn info(bytes: &[u8], field: &[u8; 4]) -> Option<String> {
    let (_, list) = chunks(bytes)
        .into_iter()
        .find(|(id, payload)| id == b"LIST" && payload.starts_with(b"INFO"))?;
    let mut at = 4;
    while at < list.len() {
        let id = &list[at..at + 4];
        let size = u32::from_le_bytes(list[at + 4..at + 8].try_into().unwrap()) as usize;
        let text = &list[at + 8..at + 8 + size];
        if id == field {
            let text = text
                .strip_suffix(b"\0")
                .expect("INFO text is NUL-terminated");
            return Some(String::from_utf8(text.to_vec()).expect("INFO text is UTF-8"));
        }
        at += 8 + size + size % 2;
    }
    None
}

fn sha256(path: &Path) -> String {
    format!(
        "{:x}",
        Sha256::digest(std::fs::read(path).expect("readable"))
    )
}

/// What the attribution of a render of `take` through `soundfont` must say.
fn expected_attribution(take: &Path, bars: &str, soundfont: &Path) -> String {
    format!(
        "rendered by battuta {}\n\
         take sha256:{}\n\
         bars {bars}\n\
         soundfont {} sha256:{}\n\
         fluidsynth {FAKE_FLUIDSYNTH_VERSION}",
        env!("CARGO_PKG_VERSION"),
        sha256(take),
        soundfont.file_name().unwrap().to_string_lossy(),
        sha256(soundfont),
    )
}

/// One render watched by a fake FluidSynth.
struct Render {
    output: std::process::Output,
    /// What the synthesiser received; empty when it was never reached.
    argv: Vec<String>,
    handed: PathBuf,
    handed_bank: PathBuf,
    /// The fake's own output, as it wrote it.
    written: Vec<u8>,
    soundfont: PathBuf,
    wav: PathBuf,
}

impl Render {
    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.output.stderr).into_owned()
    }

    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.output.stdout).into_owned()
    }

    fn rendered(&self) -> Vec<u8> {
        std::fs::read(&self.wav).expect("the rendered file exists")
    }
}

/// The fake's samples: odd in length, so the attribution has to start on a pad.
const SAMPLES: &[u8] = &[1, 2, 3, 4, 5, 6, 7];

fn render(dir: &Path, args: &[&str]) -> Render {
    let soundfont = common::fake_soundfont(&dir.join("chosen.sf2"));
    render_through(dir, args, Some(&soundfont), common::fake_fluidsynth(dir))
}

fn render_through(
    dir: &Path,
    args: &[&str],
    soundfont: Option<&Path>,
    fake: common::FakeFluidsynth,
) -> Render {
    render_writing(dir, args, soundfont, fake, wave(SAMPLES))
}

/// The same, with the fake writing `written` when asked to render.
fn render_writing(
    dir: &Path,
    args: &[&str],
    soundfont: Option<&Path>,
    fake: common::FakeFluidsynth,
    written: Vec<u8>,
) -> Render {
    std::fs::write(&fake.renders, &written).expect("scratch file is writable");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).expect("scratch dir is writable");
    let wav = out.join("take.wav");
    let mut command = mid();
    command.arg("render").args(args).arg("-o").arg(&wav);
    if let Some(soundfont) = soundfont {
        command.arg("--rig").arg(soundfont);
    }
    let output = command.env("PATH", &fake.dir).output().expect("mid runs");
    Render {
        argv: std::fs::read_to_string(&fake.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect(),
        handed: fake.handed,
        handed_bank: fake.bank,
        written,
        soundfont: soundfont.unwrap_or(Path::new("")).to_path_buf(),
        output,
        wav,
    }
}

/// The names of everything in a directory, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("the directory is readable")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Exactly what `play` hands FluidSynth, and the two things writing a file
/// needs: where, and as what. The file is a temporary one beside the output,
/// so that the output is renamed into place rather than written through.
#[test]
fn hands_fluidsynth_what_play_hands_it_and_the_file_to_write() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = common::build_note_event_take(
        &dir.path().join("one-track.mid"),
        &[vec![(0, 0x90, 60, 96), (480, 0x80, 60, 0)]],
    );
    let rendered = render(dir.path(), &[take.to_str().unwrap()]);
    assert!(rendered.output.status.success(), "{}", rendered.stderr());

    let soundfont = Path::new(&rendered.argv[7]);
    let wav = PathBuf::from(&rendered.argv[4]);
    assert_eq!(
        rendered.argv,
        vec![
            "-i",
            "-n",
            "-q",
            "-F",
            &rendered.argv[4],
            "-T",
            "wav",
            &rendered.argv[7],
            &rendered.argv[8]
        ]
    );
    assert_ne!(soundfont, rendered.soundfont);
    assert_eq!(sha256(&rendered.handed_bank), sha256(&rendered.soundfont));
    assert!(!soundfont.exists(), "temporary SoundFont survived render");
    assert_ne!(Path::new(&rendered.argv[8]), take);
    assert_eq!(
        common::event_stream(&rendered.handed),
        common::event_stream(&take)
    );
    assert!(
        !Path::new(&rendered.argv[8]).exists(),
        "temporary Take survived render"
    );
    assert_eq!(
        wav.parent(),
        rendered.wav.parent(),
        "not written beside its output"
    );
    assert_ne!(
        wav, rendered.wav,
        "FluidSynth wrote through the output itself"
    );
    assert!(!wav.exists(), "the temporary file outlived the command");
}

/// The file holds every byte FluidSynth wrote, where FluidSynth wrote it, and
/// after them the attribution: in `ICMT`, naming the Take and the soundfont by
/// digest, the passage, and the versions.
#[test]
fn the_file_is_what_fluidsynth_wrote_with_the_attribution_after_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rendered = render(dir.path(), &[FIXTURE]);
    assert!(rendered.output.status.success(), "{}", rendered.stderr());

    let file = rendered.rendered();
    assert_eq!(
        file[8..rendered.written.len()],
        rendered.written[8..],
        "what FluidSynth wrote was not kept as it wrote it"
    );
    let ids: Vec<[u8; 4]> = chunks(&file).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, vec![*b"fmt ", *b"data", *b"LIST"]);
    assert_eq!(
        info(&file, b"ICMT").expect("an ICMT field"),
        expected_attribution(Path::new(FIXTURE), "all", &rendered.soundfont)
    );
    assert_eq!(
        info(&file, b"ISFT").expect("an ISFT field"),
        format!("battuta {}", env!("CARGO_PKG_VERSION"))
    );
}

/// The fixture's Bars 5–8 are moved to the front, and the attribution names them.
#[test]
fn a_passage_is_handed_to_the_rig_and_named_in_the_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rendered = render(dir.path(), &[FIXTURE, "--bars", "5:8"]);
    assert!(rendered.output.status.success(), "{}", rendered.stderr());

    common::assert_fixture_bars_five_to_eight_strikes(&rendered.handed);
    assert!(
        !Path::new(rendered.argv.last().unwrap()).exists(),
        "the temporary passage outlived the command"
    );
    assert_eq!(
        info(&rendered.rendered(), b"ICMT").unwrap(),
        expected_attribution(Path::new(FIXTURE), "5:8", &rendered.soundfont)
    );
}

/// Compare the options, the handed input bytes and the attributed WAV across runs.
#[test]
fn rendering_one_take_twice_writes_one_file_twice() {
    let first = tempfile::tempdir().expect("temp dir");
    let second = tempfile::tempdir().expect("temp dir");
    let soundfont = common::fake_soundfont(&first.path().join("chosen.sf2"));
    let a = render_through(
        first.path(),
        &[FIXTURE],
        Some(&soundfont),
        common::fake_fluidsynth(first.path()),
    );
    let b = render_through(
        second.path(),
        &[FIXTURE],
        Some(&soundfont),
        common::fake_fluidsynth(second.path()),
    );
    assert!(a.output.status.success() && b.output.status.success());
    let without_temporary_names = |argv: &[String]| {
        let mut argv = argv.to_vec();
        argv.truncate(7);
        argv.remove(4);
        argv
    };
    assert_eq!(
        without_temporary_names(&a.argv),
        without_temporary_names(&b.argv)
    );
    assert_eq!(
        std::fs::read(&a.handed).unwrap(),
        std::fs::read(&b.handed).unwrap()
    );
    assert_eq!(
        std::fs::read(&a.handed_bank).unwrap(),
        std::fs::read(&b.handed_bank).unwrap()
    );
    assert_eq!(a.rendered(), b.rendered());
}

/// The Rig is stated as `play` states it, and the file is said to be unheard.
/// Stdout carries the output's path and nothing else.
#[test]
fn states_the_rig_and_that_nobody_has_heard_it_on_stderr() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rendered = render(dir.path(), &[FIXTURE]);
    assert!(rendered.output.status.success());

    let stderr = rendered.stderr();
    assert!(
        stderr.contains(&format!("rig: {}", rendered.soundfont.display())),
        "{stderr}"
    );
    assert!(stderr.contains("not heard"), "{stderr}");
    assert_eq!(rendered.stdout(), format!("{}\n", rendered.wav.display()));
}

#[test]
fn the_json_payload_carries_the_rig_and_the_attribution() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rendered = render(dir.path(), &[FIXTURE, "--json"]);
    assert!(rendered.output.status.success());

    let document: serde_json::Value =
        serde_json::from_slice(&rendered.output.stdout).expect("render --json is JSON");
    assert_eq!(document["take"], FIXTURE);
    assert_eq!(document["bars"], serde_json::Value::Null);
    assert_eq!(document["rig"], rendered.soundfont.to_str().unwrap());
    assert_eq!(document["output"], rendered.wav.to_str().unwrap());
    let attribution = &document["attribution"];
    assert_eq!(attribution["battuta"], env!("CARGO_PKG_VERSION"));
    assert_eq!(attribution["take_sha256"], sha256(Path::new(FIXTURE)));
    assert_eq!(attribution["soundfont"], "chosen.sf2");
    assert_eq!(attribution["soundfont_sha256"], sha256(&rendered.soundfont));
    assert_eq!(attribution["fluidsynth"], FAKE_FLUIDSYNTH_VERSION);
}

/// No Rig, no render, in the words `play` uses — and nothing written.
#[test]
fn render_keeps_synthesiser_output_out_of_the_json_document() {
    let dir = tempfile::tempdir().unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let fake = common::chatty_fake_fluidsynth(dir.path());
    let rendering = render_through(dir.path(), &[FIXTURE, "--json"], Some(&rig), fake);
    assert!(rendering.output.status.success(), "{}", rendering.stderr());
    let json: serde_json::Value = serde_json::from_str(&rendering.stdout()).unwrap();
    assert_eq!(json["rig"], serde_json::json!(rig));
    assert!(rendering.stderr().contains("fixture-config-ready"));
}

#[test]
fn refuses_to_render_with_no_rig_configured() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rendered = render_through(
        dir.path(),
        &[FIXTURE],
        None,
        common::fake_fluidsynth(dir.path()),
    );
    let played = mid()
        .args(["play", FIXTURE])
        .env("PATH", common::empty_path(dir.path()))
        .output()
        .expect("mid runs");

    assert!(!rendered.output.status.success());
    assert!(
        rendered.argv.is_empty(),
        "fluidsynth was reached without a Rig"
    );
    assert_eq!(rendered.stderr(), String::from_utf8_lossy(&played.stderr));
    assert_eq!(
        listing(rendered.wav.parent().unwrap()),
        Vec::<String>::new()
    );
}

/// Not finding FluidSynth is its own failure, as it is for `play`.
#[test]
fn a_missing_fluidsynth_is_a_different_failure_from_a_missing_rig() {
    let dir = tempfile::tempdir().expect("temp dir");
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let wav = dir.path().join("take.wav");

    let output = mid()
        .args(["render", FIXTURE, "-o"])
        .arg(&wav)
        .arg("--rig")
        .arg(&soundfont)
        .env("PATH", common::empty_path(dir.path()))
        .output()
        .expect("mid runs");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("fluidsynth is not on PATH"), "{stderr}");
    assert!(!wav.exists());
}

/// A FluidSynth that does not say which version it is cannot be attributed,
/// so nothing is rendered.
#[test]
fn a_fluidsynth_that_states_no_version_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("fluidsynth");
    std::fs::write(&fake, "#!/bin/sh\necho 'something else'\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let wav = dir.path().join("take.wav");

    let output = mid()
        .args(["render", FIXTURE, "-o"])
        .arg(&wav)
        .arg("--rig")
        .arg(&soundfont)
        .env("PATH", &bin)
        .output()
        .expect("mid runs");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("something else"), "{stderr}");
    assert!(!wav.exists());
}

/// `-o` naming the Take, or the soundfont, by any of its names is refused
/// before FluidSynth is reached, and the file keeps its bytes.
#[test]
fn never_writes_over_the_take_or_the_soundfont() {
    let dir = tempfile::tempdir().expect("temp dir");
    let take = dir.path().join("take.mid");
    std::fs::copy(FIXTURE, &take).unwrap();
    let take_link = dir.path().join("take-link.mid");
    std::fs::hard_link(&take, &take_link).unwrap();
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let soundfont_link = dir.path().join("sf-link.wav");
    std::os::unix::fs::symlink(&soundfont, &soundfont_link).unwrap();

    for output in [&take, &take_link, &soundfont, &soundfont_link] {
        let fake = common::fake_fluidsynth(dir.path());
        std::fs::write(&fake.renders, wave(SAMPLES)).unwrap();
        let _ = std::fs::remove_file(&fake.log);
        let before_take = std::fs::read(&take).unwrap();
        let before_soundfont = std::fs::read(&soundfont).unwrap();

        let result = mid()
            .arg("render")
            .arg(&take)
            .arg("-o")
            .arg(output)
            .arg("--rig")
            .arg(&soundfont)
            .env("PATH", &fake.dir)
            .output()
            .expect("mid runs");

        assert!(!result.status.success(), "-o {output:?} was accepted");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("never writes over what it reads"),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!fake.log.exists(), "-o {output:?} reached fluidsynth");
        assert_eq!(std::fs::read(&take).unwrap(), before_take);
        assert_eq!(std::fs::read(&soundfont).unwrap(), before_soundfont);
    }
}

/// A FluidSynth that fails leaves the destination as it was, and nothing
/// temporary beside it.
#[test]
fn a_failed_render_leaves_the_destination_as_it_was() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("take.wav"), b"what was here before").unwrap();
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));

    let rendered = render_through(
        dir.path(),
        &[FIXTURE],
        Some(&soundfont),
        common::failing_fake_fluidsynth(dir.path()),
    );

    assert!(!rendered.output.status.success());
    assert!(
        rendered.stderr().contains("fluidsynth failed"),
        "{}",
        rendered.stderr()
    );
    assert_eq!(rendered.rendered(), b"what was here before");
    assert_eq!(listing(&out), vec!["take.wav"]);
}

fn fake_with_diagnostic(dir: &Path, diagnostic: &str) -> common::FakeFluidsynth {
    let fake = common::fake_fluidsynth(dir);
    let executable = fake.dir.join("fluidsynth");
    let script = std::fs::read_to_string(&executable).unwrap();
    let before_exit = script.strip_suffix("exit 0\n").unwrap();
    std::fs::write(
        executable,
        format!("{before_exit}printf '%s\\n' '{diagnostic}' >&2\nexit 0\n"),
    )
    .unwrap();
    fake
}

#[test]
fn library_render_keeps_the_stderr_inherited_at_synthesiser_start() {
    use std::os::fd::AsRawFd;
    use std::process::Command;

    const SCRATCH: &str = "BATTUTA_TEST_LIBRARY_RENDER_STDERR";
    const CLOSED: &str = "BATTUTA_TEST_LIBRARY_RENDER_STDERR_CLOSED";
    const DIAGNOSTIC: &str = "fluidsynth: warning: Ignoring unrecognized meta event type 0x21";
    if let Some(scratch) = std::env::var_os(SCRATCH) {
        let scratch = PathBuf::from(scratch);
        let later = std::fs::File::create(scratch.join("later.log")).unwrap();
        if std::env::var_os(CLOSED).is_some() {
            // SAFETY: this subprocess owns the inherited descriptor.
            assert_eq!(unsafe { libc::close(libc::STDERR_FILENO) }, 0);
        }
        battuta::render::render(
            Path::new(FIXTURE),
            None,
            Some(scratch.join("chosen.sf2")),
            &scratch.join("rendered.wav"),
            &mut |_| {
                // SAFETY: the test redirects stderr only in its disposable subprocess.
                let fd = unsafe { libc::dup2(later.as_raw_fd(), libc::STDERR_FILENO) };
                assert_eq!(fd, libc::STDERR_FILENO);
            },
        )
        .unwrap();
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let fake = fake_with_diagnostic(dir.path(), DIAGNOSTIC);
    std::fs::write(&fake.renders, wave(&[1, 2, 3, 4])).unwrap();
    for closed in [false, true] {
        let mut host = Command::new(std::env::current_exe().unwrap());
        host.args([
            "--exact",
            "library_render_keeps_the_stderr_inherited_at_synthesiser_start",
        ])
        .env(SCRATCH, dir.path())
        .env("PATH", &fake.dir);
        if closed {
            host.env(CLOSED, "1");
        }
        let output = host.output().unwrap();
        assert!(
            output.status.success(),
            "closed stderr {closed}: {output:?}"
        );
        let original = String::from_utf8(output.stderr).unwrap();
        let later = std::fs::read_to_string(dir.path().join("later.log")).unwrap();
        let expected = if closed {
            String::new()
        } else {
            format!("{DIAGNOSTIC}\n")
        };
        assert_eq!(original, expected, "later log: {later:?}");
        assert!(later.is_empty(), "{later:?}");
    }
}

#[test]
fn a_reported_audio_write_failure_does_not_publish_a_valid_wav_prefix() {
    let diagnostic = "fluidsynth: error: Audio file write error: System error : File too large.";
    let complete = wave(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let prefix = wave(&[1, 2, 3, 4]);

    for args in [&[FIXTURE][..], &[FIXTURE, "--json"][..]] {
        for existing in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let out = dir.path().join("out");
            let wav = out.join("take.wav");
            std::fs::create_dir(&out).unwrap();
            if existing {
                std::fs::write(&wav, &complete).unwrap();
            }
            let original_digest = existing.then(|| sha256(&wav));
            let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
            let rendered = render_writing(
                dir.path(),
                args,
                Some(&rig),
                fake_with_diagnostic(dir.path(), diagnostic),
                prefix.clone(),
            );

            assert!(!rendered.output.status.success(), "{}", rendered.stderr());
            assert!(rendered.stderr().contains(diagnostic));
            assert!(!rendered.stderr().contains("not heard"));
            assert!(rendered.stdout().is_empty());
            if let Some(digest) = original_digest {
                assert_eq!(sha256(&wav), digest);
                assert_eq!(listing(&out), ["take.wav"]);
            } else {
                assert!(listing(&out).is_empty());
            }
        }
    }
}

#[test]
fn an_unrelated_diagnostic_allows_a_short_complete_wav_to_be_published() {
    let diagnostic = "fluidsynth: error: Unknown command: Audio file write error";
    let dir = tempfile::tempdir().unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let rendered = render_writing(
        dir.path(),
        &[FIXTURE, "--json"],
        Some(&rig),
        fake_with_diagnostic(dir.path(), diagnostic),
        wave(&[1, 2, 3, 4]),
    );

    assert!(rendered.output.status.success(), "{}", rendered.stderr());
    assert!(rendered.stderr().contains(diagnostic));
    let receipt: serde_json::Value = serde_json::from_str(&rendered.stdout()).unwrap();
    assert_eq!(receipt["output"], rendered.wav.to_str().unwrap());
    assert_eq!(
        info(&rendered.rendered(), b"ICMT").unwrap(),
        expected_attribution(Path::new(FIXTURE), "all", &rig)
    );
}

/// A FluidSynth that succeeds without writing a WAV has rendered nothing that
/// can be attributed; nothing is renamed onto the destination.
#[test]
fn a_render_that_wrote_no_wav_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("take.wav"), b"what was here before").unwrap();
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));

    let rendered = render_writing(
        dir.path(),
        &[FIXTURE],
        Some(&soundfont),
        common::fake_fluidsynth(dir.path()),
        b"not a wave file".to_vec(),
    );

    assert!(!rendered.output.status.success());
    assert!(
        rendered.stderr().contains("did not write a WAV file"),
        "{}",
        rendered.stderr()
    );
    assert_eq!(rendered.rendered(), b"what was here before");
    assert_eq!(listing(&out), vec!["take.wav"]);
}

fn handoff(
    command: &str,
    bars: bool,
    take: &Path,
    rig: &Path,
    path: &Path,
    wav: &Path,
) -> std::process::Output {
    let mut run = mid();
    run.args([command, "--json"])
        .arg(take)
        .arg("--rig")
        .arg(rig)
        .env("PATH", path);
    if command == "render" {
        run.arg("-o").arg(wav);
    }
    if bars {
        run.args(["--bars", "1:1"]);
    }
    run.output().unwrap()
}

#[test]
fn the_rig_receives_events_in_tick_order_with_written_order_at_ties() {
    use common::{control_change, program_change, release, strike, tempo};
    use midly::{MetaMessage, Smf, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let fake = common::fake_fluidsynth(dir.path());
    let wav = dir.path().join("out.wav");
    std::fs::write(&fake.renders, wave(&[1, 2, 3, 4])).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let metre = (0, Meta(MetaMessage::TimeSignature(4, 2, 24, 8)));
    let pulse = tempo(0, 500_000);
    let bank = control_change(479, 0, 1);
    let program = program_change(480, 40);
    let expression = control_change(480, 11, 80);
    let on = strike(480, 60);
    let off = release(960, 60);
    let take = common::build_state_tracks(
        &dir.path().join("parallel.mid"),
        &[vec![metre, pulse, program, expression], vec![bank, on, off]],
    );
    let mut smf = Smf::parse(&std::fs::read(&take).unwrap())
        .unwrap()
        .to_static();
    smf.tracks[0].last_mut().unwrap().delta = midly::num::u28::new(0);
    smf.save(&take).unwrap();
    let original = std::fs::read(&take).unwrap();
    for command in ["play", "render"] {
        for bars in [false, true] {
            let result = handoff(command, bars, &take, &rig, &fake.dir, &wav);
            assert!(result.status.success(), "{command}, {bars}: {result:?}");
            let handed = std::fs::read(&fake.handed).unwrap();
            let smf = Smf::parse(&handed).unwrap();
            let [track] = smf.tracks.as_slice() else {
                panic!("{command}, {bars}: the Rig can read tracks out of order");
            };
            let actual: Vec<_> = track
                .iter()
                .scan(0, |tick, event| {
                    *tick += event.delta.as_int();
                    Some((*tick, event.kind))
                })
                .collect();
            assert_eq!(
                actual,
                [
                    metre,
                    pulse,
                    bank,
                    program,
                    expression,
                    on,
                    off,
                    (1920, Meta(MetaMessage::EndOfTrack))
                ],
                "{command}, {bars}"
            );
            assert_eq!(std::fs::read(&take).unwrap(), original);
        }
    }
}

#[test]
fn render_preserves_the_ports_of_strikes_and_releases_and_attributes_the_original() {
    use common::{control_change, release, strike};
    use midly::{MetaMessage, Smf, TrackEventKind};

    let dir = tempfile::tempdir().unwrap();
    let take_path = dir.path().join("bass.mid");
    let fake = common::fake_fluidsynth(dir.path());
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let wav = dir.path().join("out.wav");
    std::fs::write(&fake.renders, wave(&[1, 2, 3, 4])).unwrap();
    let a1 = strike(0, 33);
    let a1_release = release(239, 33);
    let e2 = strike(480, 40);
    let e2_release = release(599, 40);
    let level = control_change(0, 7, 80);
    let expression = control_change(239, 11, 75);
    let declare = |port| (0, TrackEventKind::Meta(MetaMessage::MidiPort(port)));

    for (bass_port, control_port) in [(Some(1), Some(0)), (Some(1), Some(1)), (None, None)] {
        let mut bass = vec![(
            0,
            TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
        )];
        bass.extend(bass_port.map(|port| declare(port.into())));
        bass.extend([a1, a1_release, e2, e2_release]);
        let mut controls = Vec::new();
        controls.extend(control_port.map(|port| declare(port.into())));
        controls.extend([level, expression]);
        let take = common::build_state_tracks(&take_path, &[bass, controls]);

        for bars in [false, true] {
            let result = handoff("render", bars, &take, &rig, &fake.dir, &wav);
            assert!(result.status.success(), "{result:?}");
            let bytes = std::fs::read(&fake.handed).unwrap();
            let smf = Smf::parse(&bytes).unwrap();
            assert_eq!(smf.header.format, midly::Format::SingleTrack);
            assert_eq!(smf.tracks.len(), 1);
            let mut tick = 0;
            let mut port = None;
            let mut addressed = Vec::new();
            for event in &smf.tracks[0] {
                tick += event.delta.as_int();
                match event.kind {
                    TrackEventKind::Meta(MetaMessage::MidiPort(value)) => {
                        port = Some(value.as_int())
                    }
                    TrackEventKind::Midi { .. } => addressed.push(((tick, event.kind), port)),
                    _ => {}
                }
            }
            assert_eq!(
                addressed,
                [
                    (a1, bass_port),
                    (level, control_port),
                    (a1_release, bass_port),
                    (expression, control_port),
                    (e2, bass_port),
                    (e2_release, bass_port),
                ],
                "bars {bars}"
            );
            let receipt: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(receipt["attribution"]["take_sha256"], sha256(&take));
            let audio = std::fs::read(&wav).unwrap();
            let bars = if bars { "1:1" } else { "all" };
            assert_eq!(
                info(&audio, b"ICMT").unwrap(),
                expected_attribution(&take, bars, &rig)
            );
        }
    }
}

#[test]
fn the_measured_rig_discloses_a_latched_note_at_the_sostenuto_lift_in_the_tail() {
    use common::{build_take_setting, control_change};

    let dir = tempfile::tempdir().unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let wav = dir.path().join("out.wav");
    let take = |name, latch| {
        build_take_setting(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &[
                control_change(latch, 66, 127),
                control_change(1680, 64, 127),
                control_change(2160, 66, 0),
                control_change(3360, 64, 0),
            ],
            &[(1560, 240, 60)],
        )
    };
    let latched = take("latched.mid", 1600);
    let unlatched = take("unlatched.mid", 1520);
    for version in ["2.6.0", "2.6.1"] {
        let fake = common::versioned_fake_fluidsynth(&dir.path().join(version), version);
        std::fs::write(&fake.renders, wave(&[1, 2, 3, 4])).unwrap();
        for command in ["play", "render"] {
            for (source, bars) in [(&latched, true), (&unlatched, true), (&latched, false)] {
                let result = handoff(command, bars, source, &rig, &fake.dir, &wav);
                assert!(result.status.success(), "{command}, {bars}: {result:?}");
                let text = String::from_utf8(result.stderr).unwrap();
                let receipt: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
                if source == &latched && bars && version == "2.6.0" {
                    assert!(
                        text.contains("FluidSynth 2.6.0")
                            && text.contains("tick 2160")
                            && text.contains("CC66")
                            && text.contains("damper"),
                        "{text}"
                    );
                    assert_eq!(
                        receipt["passage_rig_limits"],
                        serde_json::json!({
                            "fluidsynth": "2.6.0",
                            "sites": [{
                                "kind": "sostenuto_lift_under_damper",
                                "track": 1,
                                "tick": 2160,
                                "channel": 0,
                                "pitches": [60],
                            }],
                        })
                    );
                } else {
                    assert!(!text.contains("CC66"), "{text}");
                    assert!(receipt.get("passage_rig_limits").is_none(), "{receipt}");
                }
            }
        }
    }
}

#[test]
fn the_measured_rig_discloses_a_same_value_sostenuto_restatement_while_a_key_is_held() {
    use common::{build_take_setting, control_change};

    let dir = tempfile::tempdir().unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let wav = dir.path().join("out.wav");
    let fake = common::versioned_fake_fluidsynth(dir.path(), "2.6.0");
    std::fs::write(&fake.renders, wave(&[1, 2, 3, 4])).unwrap();
    let no_version = common::versioned_fake_fluidsynth(&dir.path().join("no-version"), "");
    let cc66 = |tick, value| control_change(tick, 66, value);
    let take = |name, switches: &[_]| {
        let mut events = switches.to_vec();
        events.push(cc66(2160, 0));
        build_take_setting(
            &dir.path().join(name),
            480,
            &[(0, 4, 4)],
            &events,
            &[(600, 720, 64)],
        )
    };
    let held = take("held.mid", &[cc66(240, 127), cc66(960, 127)]);
    let controls = [
        take("before-strike.mid", &[cc66(240, 127), cc66(480, 127)]),
        take("first-press.mid", &[cc66(960, 127)]),
        take("distinct-value.mid", &[cc66(240, 127), cc66(960, 100)]),
        take("both-up.mid", &[cc66(240, 0), cc66(960, 0)]),
        take(
            "after-reset.mid",
            &[cc66(240, 127), control_change(720, 121, 0), cc66(960, 127)],
        ),
    ];

    for command in ["play", "render"] {
        let result = handoff(command, true, &held, &rig, &fake.dir, &wav);
        assert!(result.status.success(), "{command}: {result:?}");
        let text = String::from_utf8(result.stderr).unwrap();
        assert!(
            text.contains("FluidSynth 2.6.0")
                && text.contains("tick 960")
                && text.contains("CC66")
                && text.contains("restatement"),
            "{text}"
        );
        let receipt: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            receipt["passage_rig_limits"],
            serde_json::json!({
                "fluidsynth": "2.6.0",
                "sites": [{
                    "kind": "sostenuto_restatement_while_key_held",
                    "track": 1,
                    "tick": 960,
                    "channel": 0,
                    "pitches": [64],
                }],
            })
        );
        for source in &controls {
            let result = handoff(command, true, source, &rig, &fake.dir, &wav);
            assert!(result.status.success(), "{command}, {source:?}: {result:?}");
            let text = String::from_utf8(result.stderr).unwrap();
            assert!(!text.contains("CC66"), "{command}, {source:?}: {text}");
            let receipt: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            assert!(receipt.get("passage_rig_limits").is_none(), "{receipt}");
        }
    }
    let unknown = handoff("play", true, &held, &rig, &no_version.dir, &wav);
    assert!(unknown.status.success(), "{unknown:?}");
    assert!(!String::from_utf8(unknown.stderr).unwrap().contains("CC66"));
    let receipt: serde_json::Value = serde_json::from_slice(&unknown.stdout).unwrap();
    assert!(receipt.get("passage_rig_limits").is_none(), "{receipt}");
}

/// Two notes in a single Bar, with another track carrying its time signature.
fn one_bar(path: &Path) -> PathBuf {
    common::build_state_tracks(
        path,
        &[
            vec![(
                0,
                midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(4, 2, 24, 8)),
            )],
            vec![
                common::strike(120, 60),
                common::release(480, 60),
                common::strike(960, 67),
                common::release(1440, 67),
            ],
            vec![],
        ],
    )
}

fn riff_midi(bytes: &[u8]) -> Vec<u8> {
    let len = bytes.len() as u32;
    let mut rmid = b"RIFF".to_vec();
    rmid.extend((12 + len + len % 2).to_le_bytes());
    rmid.extend(b"RMIDdata");
    rmid.extend(len.to_le_bytes());
    rmid.extend(bytes);
    if len % 2 != 0 {
        rmid.push(0);
    }
    rmid
}

#[test]
fn wrapped_and_extended_take_headers_reach_the_rig_as_a_standard_header() {
    use midly::{Format, Header, MetaMessage, Smf, Timing, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let fake = common::fake_fluidsynth(dir.path());
    let wav = dir.path().join("take.wav");
    std::fs::write(&fake.renders, wave(&[1, 2, 3, 4])).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let plain = one_bar(&dir.path().join("plain.mid"));
    let bare = std::fs::read(&plain).unwrap();
    let mut extended = bare.clone();
    extended[4..8].copy_from_slice(&8u32.to_be_bytes());
    extended.splice(14..14, [0, 0]);
    let wrapped_path = dir.path().join("wrapped.mid");
    let extended_path = dir.path().join("extended.mid");
    std::fs::write(&wrapped_path, riff_midi(&bare)).unwrap();
    std::fs::write(&extended_path, extended).unwrap();

    let expected = [
        (0, Meta(MetaMessage::TimeSignature(4, 2, 24, 8))),
        common::strike(120, 60),
        common::release(480, 60),
        common::strike(960, 67),
        common::release(1440, 67),
        (1920, Meta(MetaMessage::EndOfTrack)),
    ];

    for name in ["play", "render"] {
        for bars in [false, true] {
            for take in [&plain, &wrapped_path, &extended_path] {
                let result = handoff(name, bars, take, &rig, &fake.dir, &wav);
                assert!(
                    result.status.success(),
                    "{name}, {take:?}, {bars}: {result:?}"
                );
                let handed = std::fs::read(&fake.handed).unwrap();
                assert_eq!(&handed[..8], b"MThd\0\0\0\x06");
                let smf = Smf::parse(&handed).unwrap();
                assert_eq!(
                    smf.header,
                    Header::new(Format::SingleTrack, Timing::Metrical(480.into()))
                );
                let [track] = smf.tracks.as_slice() else {
                    panic!("{name}, {take:?}, {bars}: expected a single track");
                };
                let events: Vec<_> = track
                    .iter()
                    .scan(0, |tick, event| {
                        *tick += event.delta.as_int();
                        Some((*tick, event.kind))
                    })
                    .collect();
                assert_eq!(events, expected, "{name}, {take:?}, {bars}");
                if name == "render" {
                    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
                    assert_eq!(json["attribution"]["take_sha256"], sha256(take));
                    let audio = std::fs::read(&wav).unwrap();
                    assert!(info(&audio, b"ICMT").unwrap().contains(&sha256(take)));
                }
            }
        }
    }
}

#[test]
fn a_midi_file_named_as_a_soundfont_does_not_reach_fluidsynth() {
    let dir = tempfile::tempdir().unwrap();
    let take = one_bar(&dir.path().join("notes.mid"));
    let disguised = dir.path().join("not-a-bank.sf2");
    std::fs::copy(&take, &disguised).unwrap();
    let synth = common::empty_path(dir.path());
    let wav = dir.path().join("existing.wav");
    let original = wave(&[1, 2, 3, 4]);
    std::fs::write(&wav, &original).unwrap();

    for rig in [&take, &disguised] {
        for name in ["play", "render"] {
            let result = handoff(name, false, &take, rig, &synth, &wav);
            assert!(!result.status.success(), "{result:?}");
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                stderr.contains("MIDI file") && stderr.contains(rig.to_str().unwrap()),
                "{stderr}"
            );
        }
    }
    assert_eq!(std::fs::read(&wav).unwrap(), original);
}

#[test]
fn the_rig_refuses_the_same_defects_whole_and_by_bar() {
    use midly::{num::u28, Fps, MetaMessage, Smf, Timing, TrackEvent, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let control = one_bar(&dir.path().join("control.mid"));
    let bytes = std::fs::read(&control).unwrap();
    let fake = common::fake_fluidsynth(dir.path());
    let wav = dir.path().join("existing.wav");
    let original = wave(&[1, 2, 3, 4]);
    std::fs::write(&fake.renders, &original).unwrap();
    std::fs::write(&wav, &original).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let empty_path = common::empty_path(dir.path());

    let mut undercount = bytes.clone();
    undercount[10..12].copy_from_slice(&2u16.to_be_bytes());
    let mut smpte = Smf::parse(&bytes).unwrap();
    smpte.header.timing = Timing::Timecode(Fps::Fps25, 40);
    let mut early_end = Smf::parse(&bytes).unwrap();
    early_end.tracks[1].insert(
        2,
        TrackEvent {
            delta: u28::new(0),
            kind: Meta(MetaMessage::EndOfTrack),
        },
    );
    let mut bad_event = Smf::parse(&bytes).unwrap();
    bad_event.tracks[1].insert(
        2,
        TrackEvent {
            delta: u28::new(0),
            kind: Meta(MetaMessage::Unknown(0x59, &[0])),
        },
    );

    let undercount_path = dir.path().join("undercount.mid");
    std::fs::write(&undercount_path, undercount).unwrap();
    let smpte_path = dir.path().join("smpte.mid");
    smpte.save(&smpte_path).unwrap();
    let early_end_path = dir.path().join("early-end.mid");
    early_end.save(&early_end_path).unwrap();
    let bad_event_path = dir.path().join("bad-event.mid");
    bad_event.save(&bad_event_path).unwrap();

    for name in ["play", "render"] {
        for bars in [false, true] {
            let result = handoff(name, bars, &control, &rig, &fake.dir, &wav);
            assert!(result.status.success(), "{name}, {bars}: {result:?}");
            let previous = std::fs::read(&wav).unwrap();
            for (take, message) in [
                (&undercount_path, "declares 2 tracks and contains 3"),
                (&smpte_path, "SMPTE timecode division"),
                (&early_end_path, "track 1, tick 480"),
                (&bad_event_path, "malformed MIDI event"),
            ] {
                let result = handoff(name, bars, take, &rig, &empty_path, &wav);
                assert!(
                    !result.status.success(),
                    "{name}, {take:?}, {bars}: {result:?}"
                );
                let stderr = String::from_utf8_lossy(&result.stderr);
                assert!(
                    stderr.contains(message),
                    "{name}, {take:?}, {bars}: {stderr}"
                );
                assert_eq!(std::fs::read(&wav).unwrap(), previous);
            }
        }
    }
}

#[test]
fn the_rig_accepts_127_128_and_129_source_tracks_through_one_track() {
    use midly::{num::u28, Format, MetaMessage, Smf, TrackEvent, TrackEventKind::Meta};

    let dir = tempfile::tempdir().unwrap();
    let control = one_bar(&dir.path().join("control.mid"));
    let bytes = std::fs::read(control).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let fake = common::versioned_fake_fluidsynth(dir.path(), "2.6.0");
    let wav = dir.path().join("out.wav");
    std::fs::write(&fake.renders, wave(SAMPLES)).unwrap();
    let expected = [
        (0, Meta(MetaMessage::TimeSignature(4, 2, 24, 8))),
        common::strike(120, 60),
        common::release(480, 60),
        common::strike(960, 67),
        common::release(1440, 67),
        (1920, Meta(MetaMessage::EndOfTrack)),
    ];

    for count in [127, 128, 129] {
        let mut take = Smf::parse(&bytes).unwrap();
        let end = TrackEvent {
            delta: u28::new(0),
            kind: Meta(MetaMessage::EndOfTrack),
        };
        take.tracks.resize(count, vec![end]);
        take.tracks.swap(1, count - 1);
        let path = dir.path().join(format!("tracks-{count}.mid"));
        take.save(&path).unwrap();
        let original_digest = sha256(&path);

        for name in ["play", "render"] {
            for bars in [false, true] {
                let result = handoff(name, bars, &path, &rig, &fake.dir, &wav);
                assert!(
                    result.status.success(),
                    "{name}, {bars}, {count}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
                let handed = std::fs::read(&fake.handed).unwrap();
                std::fs::remove_file(&fake.handed).unwrap();
                assert_eq!(&handed[10..12], &1u16.to_be_bytes());
                let smf = Smf::parse(&handed).unwrap();
                assert_eq!(smf.header.format, Format::SingleTrack);
                let [track] = smf.tracks.as_slice() else {
                    panic!("{name}, {bars}, {count}: expected a single track");
                };
                let events: Vec<_> = track
                    .iter()
                    .scan(0, |tick, event| {
                        *tick += event.delta.as_int();
                        Some((*tick, event.kind))
                    })
                    .collect();
                assert_eq!(events, expected, "{name}, {bars}, {count}");

                let receipt: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
                assert_eq!(receipt["take"], path.to_str().unwrap());
                assert_eq!(receipt["bars"], serde_json::json!(bars.then_some("1:1")));
                if name == "render" {
                    assert_eq!(receipt["attribution"]["take_sha256"], original_digest);
                    let audio = std::fs::read(&wav).unwrap();
                    assert!(info(&audio, b"ICMT").unwrap().contains(&original_digest));
                    std::fs::remove_file(&wav).unwrap();
                }
            }
        }
    }
}

#[test]
fn a_wav_with_a_short_data_chunk_is_not_published() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let existing = wave(&[1, 2, 3, 4]);
    std::fs::write(out.join("take.wav"), &existing).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let mut short = wave(&[5, 6, 7, 8]);
    short.truncate(short.len() - 2);
    let riff_size = (short.len() - 8) as u32;
    short[4..8].copy_from_slice(&riff_size.to_le_bytes());

    let rendered = render_writing(
        dir.path(),
        &[FIXTURE],
        Some(&rig),
        common::fake_fluidsynth(dir.path()),
        short,
    );
    assert!(!rendered.output.status.success());
    assert!(rendered.stderr().contains("incomplete WAV"));
    assert_eq!(rendered.rendered(), existing);
    assert_eq!(listing(&out), ["take.wav"]);
}

/// One parser, one message: a Bar range `render` cannot honour is refused in
/// the words `inspect` uses, with or without a Rig, and nothing is reached or
/// written.
#[test]
fn a_bar_range_that_cannot_be_honoured_is_refused_as_inspect_refuses_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    for range in ["9:9", "0:4", "8:5", "nonsense"] {
        let inspected = mid()
            .args(["inspect", FIXTURE, "--bars", range])
            .output()
            .expect("mid runs");
        let refusal = String::from_utf8_lossy(&inspected.stderr).into_owned();
        let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));

        for rig in [Some(soundfont.as_path()), None] {
            let rendered = render_through(
                dir.path(),
                &[FIXTURE, "--bars", range],
                rig,
                common::fake_fluidsynth(dir.path()),
            );
            assert!(!rendered.output.status.success(), "--bars {range} accepted");
            assert!(
                rendered.argv.is_empty(),
                "--bars {range} reached fluidsynth"
            );
            assert_eq!(rendered.stderr(), refusal, "--bars {range}");
            assert!(!rendered.wav.exists());
            let _ = std::fs::remove_file(dir.path().join("fluidsynth-argv"));
        }
    }
}

/// Interrupted mid-render, `mid` takes both of its temporary files with it —
/// the passage it handed over and the WAV FluidSynth was writing — and leaves
/// the destination unmade.
#[test]
fn an_interrupt_takes_the_temporary_files_with_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = common::lingering_fake_fluidsynth(dir.path());
    std::fs::write(&fake.renders, wave(SAMPLES)).unwrap();
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let wav = out.join("take.wav");

    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("mid"))
        .args(["render", FIXTURE, "--bars", "5:8", "-o"])
        .arg(&wav)
        .arg("--rig")
        .arg(&soundfont)
        .env("PATH", &fake.dir)
        .env_remove(battuta::rig::SOUNDFONT_ENV)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("mid runs");

    let argv = (0..600)
        .find_map(|_| {
            let lines: Vec<String> = std::fs::read_to_string(&fake.log)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect();
            if lines.len() == 9 {
                return Some(lines);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            None
        })
        .expect("the fake never recorded what it was given");
    let writing = PathBuf::from(&argv[4]);
    let soundfont_copy = Path::new(&argv[7]);
    let passage = PathBuf::from(argv.last().unwrap());
    assert!(
        writing.exists() && passage.exists() && soundfont_copy.exists(),
        "missing a temporary file in flight"
    );

    // SAFETY: `kill` on a child this test spawned and has not yet reaped.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
    let status = child.wait().expect("mid exits");

    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGINT));
    assert!(!writing.exists(), "the WAV in progress was left behind");
    assert!(!passage.exists(), "the passage was left behind");
    assert!(
        !soundfont_copy.exists(),
        "the SoundFont copy was left behind"
    );
    assert_eq!(listing(&out), Vec::<String>::new());
}

#[test]
fn independent_sequences_are_refused_before_the_rig_is_started() {
    let dir = tempfile::tempdir().unwrap();
    let take = dir.path().join("independent.mid");
    let mut bytes = std::fs::read(FIXTURE).unwrap();
    bytes[8..10].copy_from_slice(&[0, 2]);
    std::fs::write(&take, bytes).unwrap();
    let existing = dir.path().join("existing.wav");
    let original = b"previous output";
    std::fs::write(&existing, original).unwrap();

    use std::os::unix::fs::PermissionsExt;
    let ran = dir.path().join("ran");
    let synth = dir.path().join("fluidsynth");
    std::fs::write(&synth, "#!/bin/sh\nprintf ran > \"$MARKER\"\nexit 0\n").unwrap();
    std::fs::set_permissions(&synth, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));

    for name in ["render", "play"] {
        let mut command = mid();
        command
            .arg(name)
            .arg(&take)
            .arg("--rig")
            .arg(&rig)
            .env("PATH", dir.path())
            .env("MARKER", &ran);
        if name == "render" {
            command.arg("-o").arg(&existing);
        }
        let result = command.output().unwrap();
        assert!(
            !result.status.success(),
            "{name} accepted independent sequences"
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("independent") && stderr.contains("format 2"),
            "{stderr}"
        );
        assert!(!ran.exists(), "{name} invoked FluidSynth");
        assert_eq!(std::fs::read(&existing).unwrap(), original);
    }
}

#[test]
fn terminating_mid_reaps_the_synthesiser_before_removing_its_files() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::ExitStatusExt;
    use std::time::Duration;

    for name in ["render", "play"] {
        let dir = tempfile::tempdir().unwrap();
        let synth = dir.path().join("fluidsynth");
        std::fs::write(
            &synth,
            r#"#!/bin/sh
if [ "$1" = --version ]; then echo "FluidSynth runtime version 2.6.0"; exit 0; fi
for last do :; done
wav=''
if [ "$4" = -F ]; then wav=$5; fi
printf '%s\n%s\n%s\n' "$$" "$last" "$wav" > "$MARKER"
while :; do
    if [ -n "$wav" ] && [ ! -f "$wav" ]; then printf 'still writing' > "$wav"; fi
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&synth, std::fs::Permissions::from_mode(0o755)).unwrap();

        let wav = dir.path().join("existing.wav");
        let original = b"previous output";
        std::fs::write(&wav, original).unwrap();
        let marker = dir.path().join("ready");
        let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));
        let mut command = std::process::Command::new(assert_cmd::cargo::cargo_bin("mid"));
        command
            .args([name, FIXTURE, "--bars", "5:8", "--rig"])
            .arg(&rig)
            .env("PATH", dir.path())
            .env("MARKER", &marker)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if name == "render" {
            command.arg("-o").arg(&wav);
        }
        let mut mid = command.spawn().unwrap();
        let ready = (0..600)
            .find_map(|_| {
                let result = std::fs::read_to_string(&marker)
                    .ok()
                    .filter(|text| text.lines().count() == 3 && text.ends_with('\n'));
                if result.is_none() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                result
            })
            .unwrap_or_else(|| {
                let _ = mid.kill();
                let _ = mid.wait();
                panic!("{name} never started FluidSynth")
            });
        let mut lines = ready.lines();
        let pid: libc::pid_t = lines.next().unwrap().parse().unwrap();
        let passage = PathBuf::from(lines.next().unwrap());
        let writing = lines
            .next()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);

        // The signal is sent to mid alone. The fake is a separate process.
        assert_eq!(
            unsafe { libc::kill(mid.id() as libc::pid_t, libc::SIGTERM) },
            0
        );
        let status = mid.wait().unwrap();
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        if alive {
            // Keep the failing baseline from leaving an orphan or scratch writes.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        assert_eq!(status.signal(), Some(libc::SIGTERM), "{name}");
        assert!(!alive, "{name} left the synthesiser running");
        assert!(!passage.exists(), "{name} left its temporary Take");
        if let Some(writing) = writing {
            assert!(!writing.exists(), "render left its temporary WAV");
        }
        assert_eq!(std::fs::read(&wav).unwrap(), original);
    }
}

#[test]
fn an_incomplete_take_never_reaches_the_rig_or_replaces_the_wav() {
    let dir = tempfile::tempdir().unwrap();
    let take = dir.path().join("missing-track.mid");
    let original = std::fs::read("fixtures/orchestrated.mid").unwrap();
    std::fs::write(&take, &original[..149]).unwrap();
    let wav = dir.path().join("existing.wav");
    let existing = wave(SAMPLES);
    std::fs::write(&wav, &existing).unwrap();
    let fake = common::fake_fluidsynth(dir.path());
    std::fs::write(
        fake.dir.join("fluidsynth"),
        "#!/bin/sh\n: > \"$BATTUTA_TEST_SYNTH_CALLED\"\n",
    )
    .unwrap();
    let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));

    for name in ["play", "render"] {
        for bars in [false, true] {
            let mut command = mid();
            command
                .arg(name)
                .arg(&take)
                .arg("--rig")
                .arg(&rig)
                .env("PATH", &fake.dir)
                .env("BATTUTA_TEST_SYNTH_CALLED", &fake.log);
            if name == "render" {
                command.arg("-o").arg(&wav);
            }
            if bars {
                command.args(["--bars", "2:2"]);
            }
            command
                .assert()
                .failure()
                .stderr(predicates::str::contains("missing track"));
            assert!(!fake.log.exists(), "FluidSynth was invoked");
            assert_eq!(std::fs::read(&wav).unwrap(), existing);
        }
    }

    let mut complete = original[..149].to_vec();
    complete[10..12].copy_from_slice(&3u16.to_be_bytes());
    std::fs::write(&take, complete).unwrap();
    let rendered = render(dir.path(), &[take.to_str().unwrap(), "--bars", "2:2"]);
    assert!(rendered.output.status.success(), "{}", rendered.stderr());
}

#[test]
fn a_path_replaced_during_render_cannot_split_the_digest_from_the_pcm() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let a = common::build_note_event_take(
        &dir.path().join("source-a.mid"),
        &[vec![(0, 0x90, 60, 96), (480, 0x80, 60, 0)]],
    );
    let b = common::build_note_event_take(
        &dir.path().join("source-b.mid"),
        &[vec![(0, 0x90, 67, 96), (480, 0x80, 67, 0)]],
    );
    let input = dir.path().join("working.mid");
    let wave_a = dir.path().join("a.wav");
    let wave_b = dir.path().join("b.wav");
    std::fs::write(&wave_a, wave(&[1, 2, 3, 4])).unwrap();
    std::fs::write(&wave_b, wave(&[5, 6, 7, 8])).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("rig.sf2"));
    let synth = dir.path().join("fluidsynth");
    std::fs::write(
        &synth,
        r#"#!/bin/sh
if [ "$1" = --version ]; then
    if [ -n "$BATTUTA_TEST_REPLACE" ]; then
        /bin/cp "$BATTUTA_TEST_B" "$BATTUTA_TEST_INPUT.next" || exit 1
        /bin/mv "$BATTUTA_TEST_INPUT.next" "$BATTUTA_TEST_INPUT" || exit 1
    fi
    echo "FluidSynth runtime version 2.6.0"
    exit 0
fi
if /usr/bin/cmp -s "$9" "$BATTUTA_TEST_A"; then
    /bin/cp "$BATTUTA_TEST_WAVE_A" "$5"
elif /usr/bin/cmp -s "$9" "$BATTUTA_TEST_B"; then
    /bin/cp "$BATTUTA_TEST_WAVE_B" "$5"
else
    exit 1
fi
"#,
    )
    .unwrap();
    std::fs::set_permissions(&synth, std::fs::Permissions::from_mode(0o755)).unwrap();

    let render = |take: &Path, name: &str, replace: bool| {
        let output = dir.path().join(name);
        let mut command = mid();
        command
            .arg("render")
            .arg(take)
            .arg("--rig")
            .arg(&rig)
            .arg("-o")
            .arg(&output)
            .env("PATH", dir.path())
            .env("BATTUTA_TEST_A", &a)
            .env("BATTUTA_TEST_B", &b)
            .env("BATTUTA_TEST_INPUT", &input)
            .env("BATTUTA_TEST_WAVE_A", &wave_a)
            .env("BATTUTA_TEST_WAVE_B", &wave_b);
        if replace {
            command.env("BATTUTA_TEST_REPLACE", "1");
        }
        command.assert().success();
        std::fs::read(output).unwrap()
    };

    let baseline_a = render(&a, "baseline-a.wav", false);
    let baseline_b = render(&b, "baseline-b.wav", false);
    assert_ne!(chunks(&baseline_a)[1], chunks(&baseline_b)[1]);
    std::fs::copy(&a, &input).unwrap();
    let raced = render(&input, "during-save.wav", true);
    assert_eq!(sha256(&input), sha256(&b), "the original path must change");
    assert_eq!(chunks(&raced)[1], chunks(&baseline_a)[1]);
    assert!(info(&raced, b"ICMT").unwrap().contains(&sha256(&a)));
}

#[test]
fn a_render_checks_f7_through_the_carried_tail() {
    use midly::{MetaMessage, Smf, TrackEventKind};

    for (duration, reaches_escape) in [(480, false), (2400, true)] {
        let dir = tempfile::tempdir().unwrap();
        let source = common::build_take_setting(
            &dir.path().join("source.mid"),
            480,
            &[(0, 4, 4)],
            &[
                (2400, TrackEventKind::Escape(&[0xf8])),
                (3840, TrackEventKind::Meta(MetaMessage::Marker(b"end"))),
            ],
            &[(240, duration, 60)],
        );
        let input = source.to_str().unwrap();
        let selected = render(dir.path(), &[input, "--bars", "1:1"]);
        assert_eq!(
            selected.output.status.success(),
            !reaches_escape,
            "{}",
            selected.stderr()
        );
        if reaches_escape {
            assert!(selected.stderr().contains("passage track 1, tick 2400"));
            assert!(selected.stderr().contains("cannot read MIDI event F7"));
            assert!(!selected.handed.exists());
        } else {
            let bytes = std::fs::read(selected.handed).unwrap();
            let handoff = Smf::parse(&bytes).unwrap();
            assert!(handoff
                .tracks
                .iter()
                .flatten()
                .all(|event| { !matches!(event.kind, TrackEventKind::Escape(_)) }));
        }
    }
}

#[test]
fn f7_events_are_refused_before_starting_the_rig() {
    use midly::{MetaMessage, Smf, TrackEvent, TrackEventKind};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let fixture = std::fs::read(FIXTURE).unwrap();
    let wav = dir.path().join("existing.wav");
    let existing = wave(SAMPLES);
    std::fs::write(&wav, &existing).unwrap();
    let ran = dir.path().join("ran");
    let synth = dir.path().join("fluidsynth");
    std::fs::write(&synth, "#!/bin/sh\n: > \"$MARKER\"\n").unwrap();
    std::fs::set_permissions(&synth, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rig = common::fake_soundfont(&dir.path().join("chosen.sf2"));

    for (file, messages) in [
        (
            "continued.mid",
            vec![
                (
                    400,
                    TrackEventKind::SysEx(&[0x7f, 0x7f, 0x08, 0x08, 0x00, 0x00, 0x01]),
                ),
                (
                    800,
                    TrackEventKind::Escape(&[64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 0xf7]),
                ),
            ],
        ),
        ("escape.mid", vec![(1200, TrackEventKind::Escape(&[0xf8]))]),
    ] {
        let mut smf = Smf::parse(&fixture).unwrap();
        let track = smf.tracks.len();
        let mut messages: Vec<_> = messages
            .into_iter()
            .map(|(delta, kind)| TrackEvent {
                delta: midly::num::u28::new(delta),
                kind,
            })
            .collect();
        messages.push(TrackEvent {
            delta: 0.into(),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });
        smf.tracks.push(messages);
        let take = dir.path().join(file);
        smf.save(&take).unwrap();

        for name in ["play", "render"] {
            for bars in [None, Some("1:2")] {
                let mut command = mid();
                command
                    .arg(name)
                    .arg(&take)
                    .arg("--rig")
                    .arg(&rig)
                    .env("PATH", dir.path())
                    .env("MARKER", &ran);
                if name == "render" {
                    command.arg("-o").arg(&wav);
                }
                if let Some(bars) = bars {
                    command.args(["--bars", bars]);
                }
                command
                    .assert()
                    .failure()
                    .stderr(predicates::str::contains(format!(
                        "track {track}, tick 1200"
                    )))
                    .stderr(predicates::str::contains(
                        "current Rig cannot read MIDI event F7",
                    ));
                assert!(!ran.exists(), "{name} invoked FluidSynth");
                assert_eq!(std::fs::read(&wav).unwrap(), existing);
            }
        }
    }
}
