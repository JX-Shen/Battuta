use crate::bars::BarRange;
use crate::error::{Error, Result};
use crate::passage::{pedal_tail::sostenuto_sites, PassageNoteOverlap, PreparedPassage};
use crate::take::Take;
use crate::temporary::{Synthesiser, TemporaryFile, TemporaryTake};
use crate::track::invalid_track_ends;
use serde::Serialize;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use crate::passage::pedal_tail::{SostenutoSite, SostenutoSiteKind};

pub(crate) const FLUIDSYNTH_2_6_0: &str = "2.6.0";
// The audited FluidSynth 2.6.0 build loses the track count at 128 (#132).
const FLUIDSYNTH_2_6_0_MAX_TRACKS: usize = 127;

/// The apparatus a Take is heard through. In V0 that is one soundfont for the
/// whole Piece; the name is `Rig` rather than `Soundfont` because V1's named
/// Rigs will carry more and must not need a rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rig {
    pub soundfont: PathBuf,
}

/// The environment variable that names a Rig when `--rig` does not.
pub const SOUNDFONT_ENV: &str = "BATTUTA_SOUNDFONT";

impl Rig {
    /// `--rig`, then `BATTUTA_SOUNDFONT`, then fail. The Rig is never chosen implicitly (`CHARTER.md`).
    ///
    /// There is no third step. Falling back to a system soundfont would make an
    /// audition unattributable, and an unattributable audition is an aesthetic
    /// judgement that is wrong without anyone being able to tell.
    pub fn resolve(flag: Option<PathBuf>) -> Result<Rig> {
        let rig = Self::select(flag)?;
        rig.open_soundfont()?;
        Ok(rig)
    }

    pub(crate) fn select(flag: Option<PathBuf>) -> Result<Rig> {
        let soundfont = flag
            .or_else(|| std::env::var_os(SOUNDFONT_ENV).map(PathBuf::from))
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or(Error::NoRig)?;
        if !soundfont.exists() {
            return Err(Error::RigMissing(soundfont));
        }
        Ok(Rig { soundfont })
    }

    fn open_soundfont(&self) -> Result<impl Read> {
        let read = |source| Error::Read {
            path: self.soundfont.clone(),
            source,
        };
        let mut file = File::open(&self.soundfont).map_err(read)?;
        let mut header = Vec::new();
        (&mut file)
            .take(12)
            .read_to_end(&mut header)
            .map_err(read)?;
        if header.starts_with(b"MThd")
            || (header.starts_with(b"RIFF") && header.get(8..12) == Some(b"RMID"))
        {
            return Err(Error::SoundfontIsMidi(self.soundfont.clone()));
        }
        Ok(Cursor::new(header).chain(file))
    }

    pub(crate) fn snapshot(&self) -> Result<TemporaryFile> {
        let mut source = self.open_soundfont()?;
        let unwritable = |source| Error::SoundfontSnapshot {
            path: self.soundfont.clone(),
            source,
        };
        let (snapshot, mut writer) =
            TemporaryFile::private("battuta-soundfont-", ".sf2").map_err(unwritable)?;
        io::copy(&mut source, &mut writer).map_err(unwritable)?;
        Ok(snapshot)
    }

    /// The command line handed to FluidSynth — the whole of what playback does.
    /// The suite observes it through a fake `fluidsynth` on the child's PATH
    /// rather than through this function, so that the real lookup stays in the
    /// tested path.
    pub fn fluidsynth_args(&self, take: &Path) -> Vec<PathBuf> {
        vec![
            PathBuf::from("-i"), // no interactive shell
            PathBuf::from("-n"), // no MIDI input
            PathBuf::from("-q"), // no banner on stdout
            self.soundfont.clone(),
            take.to_path_buf(),
        ]
    }

    /// What `mid render` hands FluidSynth: exactly what `play` hands it, and
    /// the two things writing a file instead of sounding one needs. Nothing
    /// else is pinned, so a rendered file and a played Take go through one
    /// apparatus — see #70.
    pub fn fluidsynth_render_args(&self, take: &Path, wav: &Path) -> Vec<PathBuf> {
        let mut args = self.fluidsynth_args(take);
        // Options before the soundfont, which is where `fluidsynth_args` puts
        // its own.
        let at = args.len() - 2;
        args.splice(
            at..at,
            [
                PathBuf::from("-F"), // write to this file, as fast as it renders
                wav.to_path_buf(),
                PathBuf::from("-T"), // as a WAV, whatever its name ends in
                PathBuf::from("wav"),
            ],
        );
        args
    }
}

/// One audition: which Take was heard, how much of it, and through which Rig.
///
/// Attribution is the whole point of this type. A comparison made today is only
/// still meaningful tomorrow if the Rig it was heard through is on the record —
/// and so is the passage, because an opinion formed about four Bars, filed
/// against the whole Piece, is a record of a judgement nobody made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Audition {
    pub take: PathBuf,
    /// The passage heard, when one was asked for; the whole Take otherwise.
    pub bars: Option<BarRange>,
    pub rig: PathBuf,
}

/// Where the measured receiver can depart from the passage's written pedal behaviour (#145).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PassageRigLimits {
    pub fluidsynth: String,
    pub sites: Vec<SostenutoSite>,
}

impl PassageRigLimits {
    pub(crate) fn measured(version: &str, sites: Vec<SostenutoSite>) -> Option<Self> {
        (version == FLUIDSYNTH_2_6_0 && !sites.is_empty()).then(|| Self {
            fluidsynth: version.to_string(),
            sites,
        })
    }
}

/// Facts the consumer receives once the Rig starts playing or rendering a passage.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PassageDisclosure<'a> {
    pub note_overlaps: &'a [PassageNoteOverlap],
    pub rig_limits: Option<&'a PassageRigLimits>,
}

impl<'a> PassageDisclosure<'a> {
    pub(crate) fn new(
        passage: &'a PreparedPassage,
        rig_limits: Option<&'a PassageRigLimits>,
    ) -> Self {
        Self {
            note_overlaps: &passage.note_overlaps,
            rig_limits,
        }
    }
}

/// Validate the source and prepare any requested passage before resolving the Rig.
pub(crate) fn take_for_rig(
    path: &Path,
    bars: Option<BarRange>,
) -> Result<(Take, Option<PreparedPassage>, usize)> {
    let take = Take::read(path)?;
    take.require_complete()?;
    take.require_shared_timeline()?;
    let smf = take.smf()?;
    let declared = take.declared_track_count()?;
    let actual = smf.tracks.len();
    if actual != declared {
        return Err(Error::RigTrackCount {
            path: path.to_path_buf(),
            declared,
            actual,
        });
    }
    if matches!(smf.header.timing, midly::Timing::Timecode(..)) {
        return Err(Error::NotMetrical {
            path: path.to_path_buf(),
        });
    }
    if let Some((track, tick)) = invalid_track_ends(&smf).next() {
        return Err(Error::InvalidTrackEnd {
            path: path.to_path_buf(),
            track,
            tick,
        });
    }
    let passage = bars.map(|bars| take.prepare_passage(bars)).transpose()?;
    check_rig_escapes(&take, passage.as_ref().map(|passage| &passage.take))?;
    Ok((take, passage, actual))
}

/// FluidSynth refuses SMF F7 events, including continuations in its actual input (#109, #136).
fn check_rig_escapes(source: &Take, passage: Option<&Take>) -> Result<()> {
    let smf = passage.unwrap_or(source).smf()?;
    for (track, events) in smf.tracks.iter().enumerate() {
        let mut tick = 0;
        for event in events {
            tick += event.delta.as_int();
            if matches!(event.kind, midly::TrackEventKind::Escape(_)) {
                let path = source.described_path();
                return Err(if passage.is_some() {
                    Error::RigCannotReadPassageF7 { path, track, tick }
                } else {
                    Error::RigCannotReadF7 { path, track, tick }
                });
            }
        }
    }
    Ok(())
}

pub(crate) fn check_track_count(path: &Path, tracks: usize, version: &str) -> Result<()> {
    if version == FLUIDSYNTH_2_6_0 && tracks > FLUIDSYNTH_2_6_0_MAX_TRACKS {
        return Err(Error::RigCannotReadTrackCount {
            path: path.to_path_buf(),
            tracks,
            version: version.to_string(),
        });
    }
    Ok(())
}

/// The whole of `mid play`: resolve the Rig, hand the Take to FluidSynth, and
/// disclose which Rig was used.
///
/// Synthesis is not this project's problem (ADR-0001), so `mid` locates
/// `fluidsynth` on PATH and shells out. Not finding it and not having a Rig are
/// two different failures with two different remedies, and are never merged
/// into one "playback failed".
///
/// `disclose` is handed the resolved Rig once, at the only moment it can
/// truthfully be handed it: after FluidSynth has started, so it names the Rig
/// that *was* used rather than the one that would have been, and before the
/// audio ends, so an audition somebody interrupts has still been disclosed.
///
/// That moment is the library's, and so is the obligation — a caller cannot
/// reach an `Audition` without being told what it was heard through. The
/// sentence is not: `CHARTER.md` gives it to the binary, in as many words
/// ("`mid play` always states which Rig it used"), and a consumer that is not
/// `mid` has its own product to answer for. See ADR-0005.
pub fn play(
    take: &Path,
    bars: Option<BarRange>,
    rig: Option<PathBuf>,
    disclose: &mut dyn FnMut(&Rig),
) -> Result<Audition> {
    play_with_note_overlaps(take, bars, rig, None, disclose, &mut |_| {})
}

/// Play and disclose overlapping events omitted by the passage after playback starts (#136).
///
/// The consumer can supply the synthesiser's stdout destination (#132).
/// With no destination it inherits the caller's stdout.
pub fn play_with_note_overlaps(
    take: &Path,
    bars: Option<BarRange>,
    rig: Option<PathBuf>,
    stdout: Option<OwnedFd>,
    disclose: &mut dyn FnMut(&Rig),
    disclose_overlaps: &mut dyn FnMut(&[PassageNoteOverlap]),
) -> Result<Audition> {
    play_with_passage_disclosure(take, bars, rig, stdout, disclose, &mut |passage| {
        disclose_overlaps(passage.note_overlaps);
    })
}

/// Play and disclose the passage's note overlaps and measured Rig limits (#136, #145).
pub fn play_with_passage_disclosure(
    take: &Path,
    bars: Option<BarRange>,
    rig: Option<PathBuf>,
    stdout: Option<OwnedFd>,
    disclose: &mut dyn FnMut(&Rig),
    disclose_passage: &mut dyn FnMut(PassageDisclosure<'_>),
) -> Result<Audition> {
    let (parsed, passage, tracks) = take_for_rig(take, bars)?;
    let selected = passage.as_ref().map(|passage| &passage.take);
    let rig = Rig::select(rig)?;
    let input = TemporaryTake::holding(&parsed, selected)?;
    let soundfont = rig.snapshot()?;
    let sites = passage
        .as_ref()
        .map(sostenuto_sites)
        .transpose()?
        .unwrap_or_default();
    let needs_track_check = tracks > FLUIDSYNTH_2_6_0_MAX_TRACKS;
    let rig_limits = if needs_track_check || !sites.is_empty() {
        match fluidsynth_version() {
            Ok(version) => {
                check_track_count(take, tracks, &version)?;
                PassageRigLimits::measured(&version, sites)
            }
            Err(Error::FluidsynthVersionUnreadable(_)) => None,
            Err(error) if needs_track_check => return Err(error),
            Err(_) => None,
        }
    } else {
        None
    };
    let snapshot_rig = Rig {
        soundfont: soundfont.path().to_path_buf(),
    };
    let mut child = Synthesiser::start(snapshot_rig.fluidsynth_args(input.path()), stdout)?;

    // Disclosed only once FluidSynth has actually started, so what the caller
    // is told is which Rig was used rather than which one would have been.
    disclose(&rig);
    if let Some(passage) = passage.as_ref() {
        disclose_passage(PassageDisclosure::new(passage, rig_limits.as_ref()));
    }

    let status = child.wait().map_err(Error::FluidsynthUnusable)?;
    if !status.success() {
        return Err(Error::FluidsynthFailed(status));
    }

    // The receipt names the original Take and Rig.
    Ok(Audition {
        take: take.to_path_buf(),
        bars,
        rig: rig.soundfont,
    })
}

/// The version FluidSynth states for itself at run time.
///
/// The runtime version named by the synthesiser on PATH.
pub(crate) fn fluidsynth_version() -> Result<String> {
    let mut child = Synthesiser::spawn(
        Command::new("fluidsynth")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let mut answered = Vec::new();
    child
        .stdout()
        .expect("FluidSynth stdout is piped")
        .read_to_end(&mut answered)
        .map_err(Error::FluidsynthUnusable)?;
    child.wait().map_err(Error::FluidsynthUnusable)?;
    let text = String::from_utf8_lossy(&answered).into_owned();
    text.lines()
        .find_map(|line| line.split_once("runtime version "))
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(str::to_string)
        .ok_or(Error::FluidsynthVersionUnreadable(text))
}
