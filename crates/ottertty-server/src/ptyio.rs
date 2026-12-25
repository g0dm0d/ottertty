//! Reading and writing a PTY, each on its own thread.
//!
//! The PTY is non-blocking and both threads wait in `poll`, together with a pipe that is closed to
//! stop them. A blocking write wouldn't do: on Linux it can sleep forever once the program is gone.
use crate::conn::InputPermit;
use bytes::Bytes;
use crossbeam_channel::{Receiver, bounded};
use std::{
    fs::File,
    io::{self, ErrorKind, PipeReader, PipeWriter, Read, Write},
    mem,
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    thread::{self, JoinHandle},
};

/// Dropping it stops both threads.
pub struct PtyIo {
    pty: OwnedFd,
    queued: Arc<AtomicUsize>,
    /// The reader has taken bytes that aren't in the channel yet.
    reading: Arc<AtomicBool>,
    /// Closing it stops the reader.
    reader: Option<PipeWriter>,
    writer: Writer,
}

enum Writer {
    Running {
        input: mpsc::Sender<(Vec<u8>, InputPermit)>,
        /// Returns what the PTY hasn't taken.
        thread: JoinHandle<Vec<u8>>,
        stop: PipeWriter,
    },
    /// Input for later.
    Held(Vec<u8>),
}

/// Takes a duplicate of the PTY's master side.
pub fn start(pty: OwnedFd) -> io::Result<(PtyIo, Receiver<Bytes>)> {
    set_nonblocking(pty.as_fd())?;
    let (reading, queued) = (Arc::default(), Arc::default());
    let (reader, output) = read(&pty, &reading)?;
    let writer = write(&pty, &queued)?;
    Ok((PtyIo { pty, queued, reading, reader: Some(reader), writer }, output))
}

fn read(pty: &OwnedFd, reading: &Arc<AtomicBool>) -> io::Result<(PipeWriter, Receiver<Bytes>)> {
    let (stop, stopper) = io::pipe()?;
    // Bounded, so a fast program is slowed down instead of filling memory.
    let (out_tx, output) = bounded(16);
    let (mut file, stopped, busy) = (File::from(pty.try_clone()?), stop, reading.clone());
    thread::Builder::new().name("pty-read".into()).spawn(move || {
        let mut buf = vec![0; 64 << 10];
        while wait(file.as_fd(), libc::POLLIN, &stopped) {
            busy.store(true, SeqCst);
            let go_on = match file.read(&mut buf) {
                Ok(0) => false,
                Ok(n) => out_tx.send(Bytes::copy_from_slice(&buf[..n])).is_ok(),
                Err(e) => is_temporary(&e), // On Linux the end is EIO.
            };
            busy.store(false, SeqCst);
            if !go_on {
                return;
            }
        }
    })?;

    Ok((stopper, output))
}

fn write(pty: &OwnedFd, queued: &Arc<AtomicUsize>) -> io::Result<Writer> {
    let (stopped, stop) = io::pipe()?;
    let (input, rx) = mpsc::channel::<(Vec<u8>, InputPermit)>();
    let (mut file, left) = (File::from(pty.try_clone()?), queued.clone());
    let thread = thread::Builder::new().name("pty-write".into()).spawn(move || {
        let mut open = true;
        let mut unsent = vec![];
        // Once the PTY is closed the rest is still received, to return permits.
        for (bytes, _permit) in rx {
            let mut rest = &bytes[..];
            while open && !rest.is_empty() {
                open = wait(file.as_fd(), libc::POLLOUT, &stopped)
                    && match file.write(rest) {
                        Ok(n) => {
                            rest = &rest[n..];
                            true
                        }
                        Err(e) => is_temporary(&e),
                    };
            }
            unsent.extend_from_slice(rest);
            left.fetch_sub(bytes.len(), SeqCst);
        }
        unsent
    })?;
    Ok(Writer::Running { input, thread, stop })
}

impl PtyIo {
    pub fn send(&mut self, bytes: Vec<u8>, permit: InputPermit) {
        match &mut self.writer {
            Writer::Running { input, .. } => {
                self.queued.fetch_add(bytes.len(), SeqCst);
                let _ = input.send((bytes, permit));
            }
            Writer::Held(later) => later.extend(bytes),
        }
    }

    /// Reads nothing more from the program. The channel ends after what was read already.
    pub fn hold_output(&mut self) {
        self.reader = None;
    }

    /// Reads a little more in the middle of a hold, if something comes soon.
    pub fn read_held(&self) -> Option<Bytes> {
        if !poll(&mut [entry(self.pty.as_fd(), libc::POLLIN)], 20) {
            return None;
        }
        let mut buf = vec![0; 1 << 10];
        let n = File::from(self.pty.try_clone().ok()?).read(&mut buf).ok().filter(|n| *n > 0)?;
        buf.truncate(n);
        Some(buf.into())
    }

    /// Writes nothing more to the program, and keeps the rest and what is sent from now on.
    pub fn hold_input(&mut self) {
        if let Writer::Running { input, thread, stop } = mem::replace(&mut self.writer, Writer::Held(vec![])) {
            drop((input, stop));
            self.writer = Writer::Held(thread.join().unwrap_or_default());
        }
    }

    pub fn is_held(&self) -> bool {
        self.reader.is_none()
    }

    /// The input that was held so far.
    pub fn held_input(&self) -> &[u8] {
        match &self.writer {
            Writer::Held(later) => later,
            Writer::Running { .. } => &[],
        }
    }

    /// Ends both holds. Returns the channel for output from now on.
    pub fn go_on(&mut self) -> io::Result<Receiver<Bytes>> {
        let writer = write(&self.pty, &self.queued)?;
        if let Writer::Held(later) = mem::replace(&mut self.writer, writer)
            && !later.is_empty()
        {
            self.send(later, None);
        }
        let (reader, output) = read(&self.pty, &self.reading)?;
        self.reader = Some(reader);
        Ok(output)
    }

    /// Input that the PTY hasn't taken yet.
    pub fn queued(&self) -> usize {
        self.queued.load(SeqCst)
    }

    /// Whether output is on its way to the channel. If this is false and the channel is empty,
    /// everything the program has written so far was received. The order of checks matters.
    pub fn has_output(&self) -> bool {
        poll(&mut [entry(self.pty.as_fd(), libc::POLLIN)], 0) || self.reading.load(SeqCst)
    }
}

/// Tells the kernel, which tells the program.
pub fn resize(pty: BorrowedFd, (cols, rows): (u16, u16), (width, height): (u16, u16)) -> io::Result<()> {
    let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: width, ws_ypixel: height };
    // SAFETY: a plain call on an open descriptor, which reads `size`.
    match unsafe { libc::ioctl(pty.as_raw_fd(), libc::TIOCSWINSZ as _, &size) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn is_temporary(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

/// Waits until the PTY is ready. Returns false when told to stop.
fn wait(pty: BorrowedFd, events: i16, stop: &PipeReader) -> bool {
    loop {
        let mut fds = [entry(pty, events), entry(stop.as_fd(), libc::POLLIN)];
        if poll(&mut fds, -1) {
            return fds[1].revents == 0;
        }
    }
}

fn entry(fd: BorrowedFd, events: i16) -> libc::pollfd {
    libc::pollfd { fd: fd.as_raw_fd(), events, revents: 0 }
}

fn poll(fds: &mut [libc::pollfd], timeout: i32) -> bool {
    // SAFETY: the pointer and the length describe one valid slice.
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) > 0 }
}

fn set_nonblocking(fd: BorrowedFd) -> io::Result<()> {
    // SAFETY: plain calls on an open descriptor.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        if flags == -1 || libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
