//! What `battuta` does to a process that has not agreed to it.
//!
//! **This file holds one test, and it has to stay that way.** Signal
//! dispositions and the consent flag are both process-global, the test harness
//! runs a binary's tests in one process, and consent is one-way — so a second
//! test in this file that consented would decide the outcome of this one by
//! winning a race. Every test of the *consenting* side belongs in `play.rs`,
//! where the consumer is `mid` in a process of its own.

mod common;

use common::FIXTURE;
use std::ptr;

/// A handler that does nothing, existing only to be found again afterwards.
extern "C" fn a_consumers_own_handler(_signal: libc::c_int) {}

/// A library consumer keeps the signal handlers it installed.
///
/// Auditioning a passage writes a temporary Take, and removing that on a signal
/// means handlers for the signals that mean *stop* — a process-global resource
/// this library used to take on first use, permanently, without being asked. A
/// host application holding its own `SIGTERM` handler for its own shutdown lost
/// it the first time it played four Bars, and afterwards died where it used to
/// shut down cleanly.
///
/// So the audition below is a real one — a passage cut, written and handed to a
/// synthesiser — by a consumer that never consented. ADR-0006.
#[test]
fn a_consumer_that_does_not_consent_keeps_its_own_signal_handlers() {
    let caught = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGPIPE];
    let ours = a_consumers_own_handler as *const () as libc::sighandler_t;

    for signal in caught {
        let mut installing: libc::sigaction = unsafe { std::mem::zeroed() };
        installing.sa_sigaction = ours;
        // SAFETY: installing a handler that does nothing, on a signal this test
        // never raises.
        unsafe {
            libc::sigemptyset(&mut installing.sa_mask);
            libc::sigaction(signal, &installing, ptr::null_mut());
        }
    }

    // A real audition, through the library rather than through `mid`: the
    // passage is cut, written somewhere temporary, and handed over. Nothing here
    // calls `remove_temporary_takes_on_signals`.
    let dir = tempfile::tempdir().expect("temp dir");
    let fake = common::fake_fluidsynth(dir.path());
    let soundfont = common::fake_soundfont(&dir.path().join("chosen.sf2"));
    std::env::set_var("PATH", &fake.dir);
    std::env::remove_var(battuta::rig::SOUNDFONT_ENV);

    let bars: battuta::BarRange = "5:8".parse().expect("a Bar range");
    let audition = battuta::rig::play(
        std::path::Path::new(FIXTURE),
        Some(bars),
        Some(soundfont),
        &mut |_rig| {},
    )
    .expect("the passage is auditioned");
    // Without this the test would pass on an audition that never happened, and
    // so on handlers that were never in danger.
    assert_eq!(audition.bars, Some(bars), "no passage was heard");
    assert!(fake.handed.exists(), "the synthesiser was never reached");

    for signal in caught {
        let mut found: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: reading a disposition, changing nothing.
        unsafe { libc::sigaction(signal, ptr::null(), &mut found) };
        assert_eq!(
            found.sa_sigaction, ours,
            "battuta took signal {signal} from a consumer that never offered it"
        );
    }
    // Unwinding from the API's disclosure must also stop the child, without
    // ever asking for process-wide signal handlers.
    use std::os::unix::fs::PermissionsExt;
    let marker = dir.path().join("child-pid");
    let synth = fake.dir.join("fluidsynth");
    std::fs::write(
        &synth,
        "#!/bin/sh\nprintf '%s' \"$$\" > \"$MARKER\"\nwhile :; do :; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&synth, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("MARKER", &marker);
    let mut pid = None;
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = battuta::rig::play(
            std::path::Path::new(FIXTURE),
            None,
            Some(dir.path().join("chosen.sf2")),
            &mut |_| {
                pid = (0..600).find_map(|_| {
                    let pid = std::fs::read_to_string(&marker)
                        .ok()
                        .and_then(|value| value.parse::<libc::pid_t>().ok());
                    if pid.is_none() {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    pid
                });
                panic!("disclosure interrupted");
            },
        );
    }));
    assert!(unwind.is_err());
    let pid = pid.expect("disclosure held a running synthesiser");
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    if alive {
        // The mutant or old implementation must leave no child behind.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, ptr::null_mut(), 0);
        }
    }
    assert!(!alive, "the library left its synthesiser running");
}
