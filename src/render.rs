//! A Take turned into a WAV file, with what it was made from written inside.
//!
//! `play` discloses the Rig at the moment it runs. A file has no such moment:
//! it outlives the command and the terminal, and may be heard anywhere, by
//! anyone, long after. So the attribution travels in the file — a RIFF
//! `LIST`/`INFO` chunk, in `ICMT` — and names what it was made from by digest
//! and version, never by a path that means something on one machine only.
//!
//! The attribution is a claim, not evidence. Any tool may strip it, and the
//! check is to render again from it and compare. What it does not cover is
//! stated in `mid render --help`, and why it does not is #70.

use crate::bars::BarRange;
use crate::edit::same_file;
use crate::error::{Error, Result};
use crate::passage::{pedal_tail::sostenuto_sites, PassageNoteOverlap};
use crate::rig::{
    fluidsynth_version, take_for_rig, PassageDisclosure, PassageRigLimits, Rig, FLUIDSYNTH_2_6_0,
};
use crate::temporary::{Synthesiser, TemporaryFile, TemporaryTake};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// One rendering: which Take, how much of it, through which Rig, into which
/// file, and what that file says it was made from.
///
/// Not an `Audition`. Nobody has heard a rendered file until somebody does,
/// and the type is kept apart so that no caller can file one as the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rendering {
    pub take: PathBuf,
    /// The passage rendered, when one was asked for; the whole Take otherwise.
    pub bars: Option<BarRange>,
    pub rig: PathBuf,
    pub output: PathBuf,
    pub attribution: Attribution,
}

/// What a rendered file is attributed to, as written into it.
///
/// Every field is something another machine can check: a digest of a file it
/// can obtain, or a version it can install. The soundfont is named by its file
/// name beside its digest, because a name helps a reader find the bank and the
/// digest is what says it is the same one; the path it was read from is in
/// `Rendering::rig` and deliberately not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Attribution {
    /// The `battuta` that rendered it, which fixes the command line FluidSynth
    /// was handed and so every setting not otherwise named here.
    pub battuta: String,
    pub take_sha256: String,
    pub soundfont: String,
    pub soundfont_sha256: String,
    /// FluidSynth's runtime version, as it states it.
    pub fluidsynth: String,
}

/// The whole of `mid render`: resolve the Rig as `play` does, have FluidSynth
/// write the audio, write the attribution into it, and rename it onto
/// `output`.
///
/// `disclose` is handed the resolved Rig at the moment `play` hands it over:
/// once FluidSynth has started, so it names the Rig that *was* used.
///
/// `output` is never written through. The audio goes to a file beside it and is
/// renamed on, so it holds what it held before or the whole of the new file,
/// and a path that also names the Take or the soundfont is refused before
/// anything is rendered.
pub fn render(
    take: &Path,
    bars: Option<BarRange>,
    rig: Option<PathBuf>,
    output: &Path,
    disclose: &mut dyn FnMut(&Rig),
) -> Result<Rendering> {
    render_with_note_overlaps(take, bars, rig, output, None, disclose, &mut |_| {})
}

/// Render and disclose overlapping events omitted by the passage after rendering starts (#136).
///
/// The consumer can supply the synthesiser's stdout destination (#132).
/// With no destination it inherits the caller's stdout.
pub fn render_with_note_overlaps(
    take: &Path,
    bars: Option<BarRange>,
    rig: Option<PathBuf>,
    output: &Path,
    stdout: Option<OwnedFd>,
    disclose: &mut dyn FnMut(&Rig),
    disclose_overlaps: &mut dyn FnMut(&[PassageNoteOverlap]),
) -> Result<Rendering> {
    render_with_passage_disclosure(take, bars, rig, output, stdout, disclose, &mut |passage| {
        disclose_overlaps(passage.note_overlaps);
    })
}

/// Render and disclose the passage's note overlaps and measured Rig limits (#136, #145).
pub fn render_with_passage_disclosure(
    take: &Path,
    bars: Option<BarRange>,
    rig: Option<PathBuf>,
    output: &Path,
    stdout: Option<OwnedFd>,
    disclose: &mut dyn FnMut(&Rig),
    disclose_passage: &mut dyn FnMut(PassageDisclosure<'_>),
) -> Result<Rendering> {
    if same_file(take, output) {
        return Err(Error::RenderOverInput {
            output: output.to_path_buf(),
            input: take.to_path_buf(),
        });
    }
    let (parsed, passage) = take_for_rig(take, bars)?;
    let selected = passage.as_ref().map(|passage| &passage.take);
    let rig = Rig::select(rig)?;
    if same_file(&rig.soundfont, output) {
        return Err(Error::RenderOverInput {
            output: output.to_path_buf(),
            input: rig.soundfont.clone(),
        });
    }

    let soundfont = rig.snapshot()?;
    let snapshot_rig = Rig {
        soundfont: soundfont.path().to_path_buf(),
    };
    let version = fluidsynth_version()?;
    let rig_limits = if let Some(passage) = passage.as_ref().filter(|_| version == FLUIDSYNTH_2_6_0)
    {
        PassageRigLimits::measured(&version, sostenuto_sites(passage)?)
    } else {
        None
    };
    let attribution = Attribution {
        battuta: env!("CARGO_PKG_VERSION").to_string(),
        take_sha256: format!("{:x}", Sha256::digest(parsed.bytes())),
        soundfont: rig
            .soundfont
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        soundfont_sha256: sha256_of(soundfont.path())?,
        fluidsynth: version,
    };

    let input = TemporaryTake::holding(&parsed, selected)?;

    let written = |source: std::io::Error| Error::Write {
        path: output.to_path_buf(),
        source,
    };
    let wav = TemporaryFile::beside(output, ".wav").map_err(written)?;

    // Keep the stderr FluidSynth would inherit at spawn, including across disclosure (#153).
    let diagnostics = match io::stderr().as_fd().try_clone_to_owned() {
        Ok(fd) => Some(File::from(fd)),
        Err(error) if error.raw_os_error() == Some(libc::EBADF) => None,
        Err(error) => return Err(Error::FluidsynthUnusable(error)),
    };
    let mut child = Synthesiser::spawn(
        Synthesiser::command(
            snapshot_rig.fluidsynth_render_args(input.path(), wav.path()),
            stdout,
        )
        .stderr(Stdio::piped()),
    )?;
    let mut captured = OwnedFd::from(child.stderr().expect("FluidSynth stderr is piped"));
    // A pipe can occupy a closed standard descriptor that the callback will replace.
    if captured.as_raw_fd() <= libc::STDERR_FILENO {
        captured = captured.try_clone().map_err(Error::FluidsynthUnusable)?;
    }
    disclose(&rig);
    if let Some(passage) = passage.as_ref() {
        disclose_passage(PassageDisclosure::new(passage, rig_limits.as_ref()));
    }
    let audio_write_failed = reported_audio_write_failure(File::from(captured), diagnostics)
        .map_err(Error::FluidsynthUnusable)?;
    let status = child.wait().map_err(Error::FluidsynthUnusable)?;
    if !status.success() {
        return Err(Error::FluidsynthFailed(status));
    }
    if audio_write_failed {
        return Err(Error::FluidsynthAudioWriteFailed(output.to_path_buf()));
    }

    let rendering = Rendering {
        take: take.to_path_buf(),
        bars,
        rig: rig.soundfont,
        output: output.to_path_buf(),
        attribution,
    };

    let audio = std::fs::read(wav.path()).map_err(written)?;
    let attributed = with_attribution(audio, &rendering)?;
    std::fs::write(wav.path(), attributed).map_err(written)?;
    {
        use std::os::unix::fs::PermissionsExt;
        // Created private to its owner, as every temporary file is; a rendered
        // file is meant to be opened by something else.
        std::fs::set_permissions(wav.path(), std::fs::Permissions::from_mode(0o644))
            .map_err(written)?;
    }
    wav.persist(output).map_err(written)?;
    Ok(rendering)
}

/// Forward diagnostics as they arrive and recognise FluidSynth's audio write error (#153).
fn reported_audio_write_failure(stderr: File, mut diagnostics: Option<File>) -> io::Result<bool> {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    let mut failed = false;
    while reader.read_until(b'\n', &mut line)? != 0 {
        failed |= line.starts_with(b"fluidsynth: error: Audio file write error:");
        if let Some(sink) = &mut diagnostics {
            // Keep checking the stream if the diagnostic sink stops accepting bytes.
            let _ = sink.write_all(&line);
        }
        line.clear();
    }
    Ok(failed)
}

/// The text written into `ICMT`: one fact a line, each as `name value`.
///
/// The passage is always stated, `all` included: a line that is absent reads
/// as a field nobody filled in, and a whole Take is a fact about this file.
/// No timestamp, so that rendering one Take twice writes one file twice.
pub fn attribution_text(rendering: &Rendering) -> String {
    let attribution = &rendering.attribution;
    let bars = rendering
        .bars
        .map_or_else(|| "all".to_string(), |bars| bars.to_string());
    format!(
        "rendered by battuta {}\n\
         take sha256:{}\n\
         bars {}\n\
         soundfont {} sha256:{}\n\
         fluidsynth {}",
        attribution.battuta,
        attribution.take_sha256,
        bars,
        attribution.soundfont,
        attribution.soundfont_sha256,
        attribution.fluidsynth,
    )
}

/// `audio` with a `LIST`/`INFO` chunk after everything it already holds, and
/// the RIFF size made to count it, after checking the incoming chunk lengths.
///
/// Appended rather than inserted, so that every byte FluidSynth wrote stays
/// where FluidSynth wrote it. `ISFT` names the software, and is the field other
/// tools overwrite with their own; the attribution is in `ICMT`, which they
/// carry over.
fn with_attribution(mut audio: Vec<u8>, rendering: &Rendering) -> Result<Vec<u8>> {
    if audio.len() < 12 || &audio[0..4] != b"RIFF" || &audio[8..12] != b"WAVE" {
        return Err(Error::RenderNotWav(rendering.output.clone()));
    }
    check_wave_chunks(&audio, &rendering.output)?;
    // A final odd chunk gets its pad before another chunk follows it.
    if audio.len() % 2 == 1 {
        audio.push(0);
    }
    let mut info = b"INFO".to_vec();
    info.extend(info_field(
        b"ISFT",
        &format!("battuta {}", rendering.attribution.battuta),
    ));
    info.extend(info_field(b"ICMT", &attribution_text(rendering)));
    audio.extend(b"LIST");
    audio.extend((info.len() as u32).to_le_bytes());
    audio.extend(info);
    let riff_size = u32::try_from(audio.len() - 8)
        .map_err(|_| Error::RenderNotWav(rendering.output.clone()))?;
    audio[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok(audio)
}

/// Check the RIFF extent and the payload of each chunk before appending INFO (#132).
fn check_wave_chunks(audio: &[u8], output: &Path) -> Result<()> {
    let incomplete = || Error::RenderIncompleteWav(output.to_path_buf());
    let declared = u32::from_le_bytes(audio[4..8].try_into().expect("RIFF size"));
    if declared as usize != audio.len() - 8 {
        return Err(incomplete());
    }
    let mut chunks = &audio[12..];
    let mut has_format = false;
    let mut has_audio = false;
    while !chunks.is_empty() {
        let (header, body) = chunks.split_first_chunk::<8>().ok_or_else(incomplete)?;
        let size = u32::from_le_bytes(header[4..].try_into().expect("chunk size")) as usize;
        let (payload, rest) = body.split_at_checked(size).ok_or_else(incomplete)?;
        match &header[..4] {
            b"fmt " => has_format |= payload.len() >= 16,
            b"data" => has_audio = true,
            b"LIST" => has_audio |= payload.starts_with(b"wavl"),
            _ => {}
        }
        let pad = usize::from(size % 2 != 0 && !rest.is_empty());
        chunks = &rest[pad..];
    }
    if !has_format || !has_audio {
        return Err(Error::RenderNotWav(output.to_path_buf()));
    }
    Ok(())
}

/// One `INFO` sub-chunk: its text NUL-terminated, padded to an even length.
fn info_field(id: &[u8; 4], text: &str) -> Vec<u8> {
    let mut data = text.as_bytes().to_vec();
    data.push(0);
    let size = data.len() as u32;
    if data.len() % 2 == 1 {
        data.push(0);
    }
    let mut field = id.to_vec();
    field.extend(size.to_le_bytes());
    field.extend(data);
    field
}

/// A file's SHA-256, in lower-case hex: what `shasum -a 256` prints.
fn sha256_of(path: &Path) -> Result<String> {
    let read = |source: std::io::Error| Error::Read {
        path: path.to_path_buf(),
        source,
    };
    let mut file = std::fs::File::open(path).map_err(read)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(read)?;
    Ok(format!("{:x}", hasher.finalize()))
}
