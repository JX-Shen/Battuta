//! Files written where nothing will find them afterwards.
//!
//! A synthesiser reads private copies of its Take and SoundFont. A render
//! writes its WAV to a separate file until it is ready to publish.
//! Each file is an implementation detail of its command: it is never presented
//! as anybody's file, and it must not exist once the command is over. Not after
//! success, not after a failure, and not after the Ctrl-C that — because `play`
//! blocks for as long as the audio lasts — is the ordinary way to stop it part
//! way through, rather than an edge case.
//!
//! Drop covers the first two. The third needs a signal handler; a signal
//! handler may only reach a global; so this module owns both, and they are here
//! rather than in `rig` because what must not be left behind is a fact about
//! the file, not about playback.
//!
//! Unix only, like everything else in this project that touches a process.

use crate::error::{Error, Result};
use crate::take::Take;
use crate::track::with_delta_times;
use midly::{Format, MetaMessage, Smf, TrackEventKind};
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering};
use std::sync::Once;

/// A file on disk that removes itself: when this value drops, and when the
/// process is killed by a signal it is allowed to catch.
pub(crate) struct TemporaryFile {
    path: PathBuf,
    /// Where this path sits in `TO_REMOVE`, when it found room there.
    slot: Option<usize>,
}

impl TemporaryFile {
    /// Take responsibility for the going of a file that `tempfile` created.
    ///
    /// Registered before anything is written to it: the file exists from the
    /// moment it is created, so that is the moment it becomes something to
    /// clean up. Removal becomes this type's own job rather than
    /// `NamedTempFile`'s, so that one owner decides when it happens and in what
    /// order.
    fn owning(file: tempfile::NamedTempFile) -> io::Result<(TemporaryFile, File)> {
        let (file, path) = file.keep().map_err(|failed| failed.error)?;
        let temporary = TemporaryFile {
            slot: remember(&path),
            path,
        };
        Ok((temporary, file))
    }

    /// A private file and its writer, registered before any data is written.
    pub(crate) fn private(prefix: &str, suffix: &str) -> io::Result<(TemporaryFile, File)> {
        install();
        let file = tempfile::Builder::new()
            .prefix(prefix)
            .suffix(suffix)
            .tempfile()?;
        Self::owning(file)
    }

    /// An empty file beside `destination`, for something to be written into
    /// and then renamed onto it.
    ///
    /// Beside it, because a rename across two filesystems is not a rename and
    /// not atomic. Named so that one left behind by a process that could not
    /// catch its death does not read as somebody's file.
    pub(crate) fn beside(destination: &Path, suffix: &str) -> std::io::Result<TemporaryFile> {
        install();
        let directory = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let file = tempfile::Builder::new()
            .prefix(".battuta-writing-")
            .suffix(suffix)
            .tempfile_in(directory)?;
        Self::owning(file).map(|(temporary, _)| temporary)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Rename this file onto `destination`, which then holds either what it
    /// held before or the whole of this.
    ///
    /// The registration outlives the rename by the length of `Drop`. A signal
    /// landing in between unlinks a name that no longer exists, which is
    /// harmless; deregistering first would leave a window where it is neither.
    pub(crate) fn persist(self, destination: &Path) -> std::io::Result<()> {
        std::fs::rename(&self.path, destination)
    }
}

/// A Take written where nothing will find it afterwards.
pub(crate) struct TemporaryTake {
    file: TemporaryFile,
}

impl TemporaryTake {
    /// Encode the checked event stream as a bare SMF for the Rig (#132, #145).
    pub(crate) fn holding(take: &Take, passage: Option<&Take>) -> Result<TemporaryTake> {
        let failed = |source| match passage {
            Some(_) => Error::PassageUnwritable(source),
            None => Error::TakeSnapshotUnwritable {
                path: take.described_path(),
                source,
            },
        };
        let mut smf = passage.unwrap_or(take).smf()?;
        if smf.tracks.len() > 1 {
            interleave_tracks(&mut smf)?;
        }
        let (file, writer) = TemporaryFile::private("battuta-take-", ".mid").map_err(failed)?;
        // Write into the registered file so an interruption removes it.
        smf.write_std(writer).map_err(failed)?;
        Ok(TemporaryTake { file })
    }

    pub(crate) fn path(&self) -> &Path {
        self.file.path()
    }
}

/// Hand due events to the Rig in Tick order, with one end at the latest track end (#145).
fn interleave_tracks(smf: &mut Smf<'_>) -> Result<()> {
    let end_of_track = TrackEventKind::Meta(MetaMessage::EndOfTrack);
    let mut events = Vec::new();
    let mut end = 0;
    for track in &smf.tracks {
        let mut tick = 0;
        let mut track_port = None;
        for event in track {
            tick += event.delta.as_int();
            let channel_port = match event.kind {
                TrackEventKind::Meta(MetaMessage::EndOfTrack) => continue,
                TrackEventKind::Meta(MetaMessage::MidiPort(port)) => {
                    track_port = Some(port);
                    None
                }
                TrackEventKind::Midi { .. } => track_port,
                _ => None,
            };
            events.push((tick, event.kind, channel_port));
        }
        end = end.max(tick);
    }
    // Stable sorting keeps the input's track order and each track's written order at ties.
    events.sort_by_key(|(tick, _, _)| *tick);
    let mut written_port = None;
    let mut handed_port = None;
    let addressed = events.into_iter().flat_map(|(tick, kind, channel_port)| {
        let declaration = if let TrackEventKind::Meta(MetaMessage::MidiPort(port)) = kind {
            written_port = Some(port);
            handed_port = Some(port);
            None
        } else {
            // Restore the interleaved stream's written port for other events (#154).
            channel_port
                .or(written_port)
                .filter(|&port| Some(port) != handed_port)
                .map(|port| {
                    handed_port = Some(port);
                    (tick, TrackEventKind::Meta(MetaMessage::MidiPort(port)))
                })
        };
        declaration.into_iter().chain([(tick, kind)])
    });
    smf.header.format = Format::SingleTrack;
    smf.tracks = vec![with_delta_times(addressed.chain([(end, end_of_track)]))?];
    Ok(())
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        // The file goes first and the registration second, never the other way
        // round. A signal landing between the two must find the path either
        // already gone or still on the list — never neither, which is the one
        // ordering that leaves the file behind.
        let _ = std::fs::remove_file(&self.path);
        if let Some(slot) = self.slot {
            let path = TO_REMOVE[slot].swap(ptr::null_mut(), Ordering::AcqRel);
            if !path.is_null() {
                // SAFETY: this is the `CString` `remember` leaked into the
                // slot, and clearing the slot first means no handler can be
                // looking at it any more.
                unsafe { drop(CString::from_raw(path)) };
            }
        }
    }
}

/// How many concurrent synthesisers a consenting consumer can start (#4).
const SYNTHESISER_SLOTS: usize = 8;

/// One render can hold a Take, a SoundFont and an unfinished WAV (#132).
const FILE_SLOTS: usize = SYNTHESISER_SLOTS * 3;

/// The paths a signal handler has to remove.
///
/// A fixed array of raw pointers, because a handler may not allocate, may not
/// take a lock, and may not read a `Vec` another thread might be growing.
static TO_REMOVE: [AtomicPtr<libc::c_char>; FILE_SLOTS] =
    [const { AtomicPtr::new(ptr::null_mut()) }; FILE_SLOTS];

/// Put a path where the handler can see it, if there is room.
fn remember(path: &Path) -> Option<usize> {
    let text = CString::new(path.as_os_str().as_bytes()).ok()?;
    let raw = text.into_raw();
    for (index, slot) in TO_REMOVE.iter().enumerate() {
        if slot
            .compare_exchange(ptr::null_mut(), raw, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return Some(index);
        }
    }
    // SAFETY: nothing else ever saw this pointer, so taking it back is safe.
    unsafe { drop(CString::from_raw(raw)) };
    None
}

/// Remove what is registered, then die of the signal rather than of this.
///
/// Re-raising with the default disposition restored is what makes a shell say
/// the command was interrupted, instead of reporting some exit code invented
/// here. The signal is blocked for the length of this handler, so the raise
/// lands the moment it returns.
extern "C" fn remove_and_die(signal: libc::c_int) {
    if STOPPING.swap(true, Ordering::SeqCst) {
        return;
    }
    stop_synthesisers();
    for slot in &TO_REMOVE {
        let path = slot.swap(ptr::null_mut(), Ordering::AcqRel);
        if !path.is_null() {
            // SAFETY: `unlink` is async-signal-safe, and the pointer is a
            // leaked NUL-terminated string that nothing frees while it is here.
            unsafe { libc::unlink(path) };
        }
    }
    // SAFETY: both calls are async-signal-safe.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

static INSTALLED: Once = Once::new();

/// Whether the process has agreed to have its signals caught. Nothing is caught
/// until it has.
static CONSENTED: AtomicBool = AtomicBool::new(false);

/// Consent to `battuta` catching the signals that mean *stop*.
///
/// A temporary Take is removed on every route out of a command that runs a
/// destructor. A signal is the one route that does not, and covering it means
/// installing handlers for the signals that mean *stop*. Those are a
/// *process-global* resource, and a library has no business taking one
/// without being asked: a host application holding its own `SIGTERM` handler
/// for its own shutdown would lose it — permanently, because nothing here
/// restores it — the first time it auditioned a single passage, and would then
/// die where it used to shut down cleanly.
///
/// So it is asked for. `mid` consents in `main`, because `mid` owns its process.
/// A consumer that does not consent keeps its own handlers and still has its synthesiser stopped and
/// temporary files removed by `Drop`: on success, on failure, on an unwinding
/// panic. What it gives up is the signal alone, and only for the seconds an
/// audition is actually running.
///
/// Calling this more than once, or from several threads, is harmless. Handlers
/// are still installed lazily — when there is a temporary file or synthesiser to clean up —
/// so a process that consents and then never auditions anything has its signals
/// left alone as well. See ADR-0006.
/// Automatic SIGCHLD reaping and wildcard child reaping are unsupported because
/// Battuta needs to reap the synthesisers it starts.
pub fn clean_up_on_signals() {
    CONSENTED.store(true, Ordering::Release);
}

/// Catch the signals that mean *stop*, the first time there is anything to
/// clean up in a process that has agreed to it.
///
/// Lazily, so that a consumer of this library which never writes a temporary
/// Take never has its signals touched. A signal that is already being ignored
/// is left alone: that is a decision the process made before `battuta` was
/// called — usually because a shell put it in the background — and taking it
/// back would kill a job that asked not to be killed. So `SIGPIPE` is caught
/// only in a process that restored its default first (#74).
///
/// `SIGQUIT` is deliberately not caught. Its whole purpose is an abrupt abort
/// with a core dump, and a file left in the temporary directory is a smaller
/// harm than interfering with somebody debugging.
fn install() {
    // Read before the `Once` and not inside it, so that consent arriving after
    // the first temporary Take still installs the handlers at the next one.
    if !CONSENTED.load(Ordering::Acquire) {
        return;
    }
    INSTALLED.call_once(|| {
        for signal in STOP_SIGNALS {
            // SAFETY: `remove_and_die` calls only async-signal-safe functions.
            unsafe {
                let mut current: libc::sigaction = std::mem::zeroed();
                libc::sigaction(signal, ptr::null(), &mut current);
                if current.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                let mut ours: libc::sigaction = std::mem::zeroed();
                ours.sa_sigaction = remove_and_die as *const () as libc::sighandler_t;
                libc::sigemptyset(&mut ours.sa_mask);
                for blocked in STOP_SIGNALS {
                    libc::sigaddset(&mut ours.sa_mask, blocked);
                }
                libc::sigaction(signal, &ours, ptr::null_mut());
            }
        }
    });
}

/// A synthesiser process stays owned until it has been reaped (#103).
pub(crate) struct Synthesiser {
    child: Child,
    slot: Option<usize>,
    finished: bool,
}

impl Synthesiser {
    pub(crate) fn start(args: Vec<PathBuf>, stdout: Option<OwnedFd>) -> Result<Self> {
        Self::spawn(&mut Self::command(args, stdout))
    }

    pub(crate) fn command(args: Vec<PathBuf>, stdout: Option<OwnedFd>) -> Command {
        let mut command = Command::new("fluidsynth");
        command
            .args(args)
            .stdout(stdout.map_or_else(Stdio::inherit, Stdio::from));
        command
    }

    pub(crate) fn spawn(command: &mut Command) -> Result<Self> {
        install();
        let mut slot = None;
        let mut blocked = None;
        if CONSENTED.load(Ordering::Acquire) {
            let mask = StopSignals::block().map_err(Error::FluidsynthUnusable)?;
            let index = CHILDREN
                .iter()
                .position(|entry| {
                    entry
                        .compare_exchange(0, -1, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                })
                .ok_or_else(|| {
                    Error::FluidsynthUnusable(io::Error::other("too many synthesisers running"))
                })?;
            if STOPPING.load(Ordering::SeqCst) {
                CHILDREN[index].store(0, Ordering::SeqCst);
                return Err(Error::FluidsynthUnusable(io::ErrorKind::Interrupted.into()));
            }
            slot = Some(index);
            let previous = mask.0;
            // SAFETY: the forked child calls only async-signal-safe syscalls.
            unsafe {
                command.pre_exec(move || {
                    // A signal can already be pending here. Give it the
                    // disposition it would have after exec before unblocking
                    // it, since the child cannot clean up the parent's registry.
                    StopSignals::reset_handlers_in_child()?;
                    StopSignals::restore(&previous)
                });
            }
            blocked = Some(mask);
        }

        let child = command.spawn().map_err(|source| match source.kind() {
            io::ErrorKind::NotFound => Error::NoFluidsynth,
            _ => Error::FluidsynthUnusable(source),
        });
        if let Some(index) = slot {
            let pid = child.as_ref().map_or(0, |child| child.id() as libc::pid_t);
            CHILDREN[index].store(pid, Ordering::SeqCst);
        }
        drop(blocked);
        Ok(Self {
            child: child?,
            slot,
            finished: false,
        })
    }

    pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
        if self.slot.is_some() {
            // Leave the exited child waitable until the registration belongs
            // exclusively to this thread. Reaping first could recycle its PID
            // while the signal handler could still send it a signal.
            let mut info = std::mem::MaybeUninit::uninit();
            loop {
                // SAFETY: info points to writable storage and pid is our child.
                let result = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        self.child.id() as libc::id_t,
                        info.as_mut_ptr(),
                        libc::WEXITED | libc::WNOWAIT,
                    )
                };
                if result == 0 {
                    break;
                }
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    if error.raw_os_error() == Some(libc::ECHILD) {
                        return self.finish(false);
                    }
                    return Err(error);
                }
            }
        }
        self.finish(false)
    }

    pub(crate) fn stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub(crate) fn stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    fn finish(&mut self, terminate: bool) -> io::Result<ExitStatus> {
        let mut blocked = None;
        if let Some(index) = self.slot {
            blocked = Some(StopSignals::block()?);
            let pid = self.child.id() as libc::pid_t;
            // A negative slot belongs to a thread that has blocked the stop
            // signals. A handler on another thread waits for it to finish.
            if CHILDREN[index]
                .compare_exchange(pid, -pid, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                self.finished = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
        }
        if terminate && matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let status = self.child.wait();
        if let Some(index) = self.slot.take() {
            CHILDREN[index].store(0, Ordering::SeqCst);
        }
        drop(blocked);
        self.finished = true;
        status
    }
}

impl Drop for Synthesiser {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.finish(true);
        }
    }
}

const STOP_SIGNALS: [libc::c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGPIPE];
static STOPPING: AtomicBool = AtomicBool::new(false);
static CHILDREN: [AtomicI32; SYNTHESISER_SLOTS] = [const { AtomicI32::new(0) }; SYNTHESISER_SLOTS];

/// Block stop signals on this thread during registration or reaping, and
/// restore the caller's mask when the operation is finished.
struct StopSignals(libc::sigset_t);

impl StopSignals {
    fn block() -> io::Result<Self> {
        // SAFETY: both masks have valid storage and are filled by libc.
        unsafe {
            let mut signals = std::mem::zeroed();
            let mut previous = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            for signal in STOP_SIGNALS {
                libc::sigaddset(&mut signals, signal);
            }
            let error = libc::pthread_sigmask(libc::SIG_BLOCK, &signals, &mut previous);
            if error == 0 {
                Ok(Self(previous))
            } else {
                Err(io::Error::from_raw_os_error(error))
            }
        }
    }

    fn reset_handlers_in_child() -> io::Result<()> {
        // SAFETY: every sigaction has valid storage. All stop signals are
        // blocked on this thread until its inherited mask is restored.
        unsafe {
            for signal in STOP_SIGNALS {
                let mut disposition: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, ptr::null(), &mut disposition) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if disposition.sa_sigaction != remove_and_die as *const () as libc::sighandler_t {
                    continue;
                }
                disposition.sa_sigaction = libc::SIG_DFL;
                disposition.sa_flags = 0;
                libc::sigemptyset(&mut disposition.sa_mask);
                if libc::sigaction(signal, &disposition, ptr::null_mut()) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }

    fn restore(mask: &libc::sigset_t) -> io::Result<()> {
        // SAFETY: mask is valid and no previous mask is requested.
        let error = unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, mask, ptr::null_mut()) };
        if error == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(error))
        }
    }
}

impl Drop for StopSignals {
    fn drop(&mut self) {
        let _ = Self::restore(&self.0);
    }
}

fn stop_synthesisers() {
    for entry in &CHILDREN {
        loop {
            let pid = entry.load(Ordering::SeqCst);
            if pid == 0 {
                break;
            }
            if pid < 0 {
                std::hint::spin_loop();
                continue;
            }
            if entry
                .compare_exchange(pid, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                // Reap an already exited child without sending it a signal.
                // A PID that is no longer a child is never signalled here.
                if reap_child(pid, libc::WNOHANG) == 0 {
                    // SAFETY: the child is still ours to reap, and the
                    // handler now owns its registration.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                    reap_child(pid, 0);
                }
                break;
            }
        }
    }
}

fn reap_child(pid: libc::pid_t, flags: libc::c_int) -> libc::pid_t {
    loop {
        // SAFETY: pid is a child PID and the exit status is discarded.
        let result = unsafe { libc::waitpid(pid, ptr::null_mut(), flags) };
        if result >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return result;
        }
    }
}
