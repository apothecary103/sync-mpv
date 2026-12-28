//! Starts the mpv process with one end of a socket pair.

use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::process::Stdio;

use tokio::net::UnixStream;
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::{Error, Launch};

/// The options that sync-mpv needs, whatever the user's `mpv.conf` says.
const REQUIRED: &[&str] = &[
    // Keep the window open without a file, so that it can show what happens.
    "--idle=yes",
    "--force-window=yes",
    // Keep a file open at its end, so that the room decides what comes next.
    "--keep-open=always",
    "--keep-open-pause=yes",
    // Exact seeks, so that the echo of a seek matches its target.
    "--hr-seek=yes",
    // The room decides where a file starts.
    "--resume-playback=no",
    "--save-position-on-quit=no",
    // Let sync-mpv load one file at a time.
    "--loop-playlist=no",
    "--loop-file=no",
];

/// Starts mpv and returns the socket to it, and a receiver that resolves when
/// mpv exits.
pub fn start(launch: &Launch) -> Result<(UnixStream, oneshot::Receiver<()>), Error> {
    let (ours, theirs) = StdUnixStream::pair().map_err(Error::Start)?;
    let theirs = OwnedFd::from(theirs);
    let descriptor = theirs.as_raw_fd();

    let mut command = Command::new(&launch.program);
    command
        .args(REQUIRED)
        .arg(format!("--input-ipc-client=fd://{descriptor}"))
        .arg(format!("--title={}", launch.title))
        .args(&launch.arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false);
    inherit::keep_open_in_child(&mut command, theirs.as_fd());

    let mut child = command.spawn().map_err(Error::Start)?;
    drop(theirs);

    let (exited, receiver) = oneshot::channel();
    tokio::spawn(async move {
        let _ = child.wait().await;
        let _ = exited.send(());
    });

    ours.set_nonblocking(true).map_err(Error::Start)?;
    let stream = UnixStream::from_std(ours).map_err(Error::Start)?;
    Ok((stream, receiver))
}

mod inherit {
    use std::os::fd::{AsRawFd, BorrowedFd};
    use std::os::unix::process::CommandExt;

    use tokio::process::Command;

    /// Lets the child process keep `descriptor` open across `exec`.
    ///
    /// Rust opens every descriptor with close-on-exec. The flag is cleared only
    /// in the child, after `fork`, so other programs that the app starts never
    /// get the socket.
    pub fn keep_open_in_child(command: &mut Command, descriptor: BorrowedFd<'_>) {
        let raw = descriptor.as_raw_fd();
        let hook = move || {
            // SAFETY: `raw` stays open in the child, because the parent keeps the
            // descriptor until `spawn` returns. `fcntl` is async-signal-safe, so it
            // may run between `fork` and `exec`. It does not allocate.
            let descriptor = unsafe { BorrowedFd::borrow_raw(raw) };
            rustix::io::fcntl_setfd(descriptor, rustix::io::FdFlags::empty())?;
            Ok(())
        };
        // SAFETY: the hook only clears one flag with one system call, which is
        // allowed after `fork` in a process that may have other threads.
        unsafe {
            command.as_std_mut().pre_exec(hook);
        }
    }
}
