//! Passing a running terminal's PTY to a newer host: the descriptors travel over the
//! control socket as SCM_RIGHTS, so the shells and Agents behind them never notice.
use crate::local;
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
};

/// Most descriptors a single handoff can carry across all batches.
pub const MAX_FDS: usize = 1024;
/// Descriptors carried per `SCM_RIGHTS` control message: comfortably below Linux's
/// `SCM_MAX_FD` (253) and macOS's mbuf control-buffer ceiling, while keeping <= 64
/// terminals wire-identical to single-message builds.
const BATCH_FDS: usize = 64;
/// Largest single `SCM_RIGHTS` batch accepted from a peer (allows receiving a single
/// 200-FD message from an older host build).
const MAX_RECV_BATCH: usize = 253;

/// Sends `fds` in batches of at most [`BATCH_FDS`] descriptors per `SCM_RIGHTS` message.
pub fn send_fds(stream: &local::Stream, fds: &[RawFd]) -> io::Result<()> {
    if fds.len() > MAX_FDS {
        return Err(io::Error::other("too many terminals to hand over"));
    }
    if fds.is_empty() {
        return send_batch(stream, &[]);
    }
    for chunk in fds.chunks(BATCH_FDS) {
        send_batch(stream, chunk)?;
    }
    Ok(())
}

fn send_batch(stream: &local::Stream, fds: &[RawFd]) -> io::Result<()> {
    let byte = [fds.len() as u8];
    let mut iov = libc::iovec {
        iov_base: byte.as_ptr() as *mut _,
        iov_len: 1,
    };
    let space = unsafe { libc::CMSG_SPACE(std::mem::size_of_val(fds) as u32) } as usize;
    let mut control = vec![0u8; space.max(1)];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    if !fds.is_empty() {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        // SAFETY: the control buffer is CMSG_SPACE bytes for exactly these descriptors.
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&msg);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(fds) as u32) as _;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr(),
                libc::CMSG_DATA(header).cast::<RawFd>(),
                fds.len(),
            );
        }
    }
    // macOS fails a send carrying descriptors with EMSGSIZE, instead of blocking, while
    // the peer's buffer holds exactly a full buffer of unread bytes; here those are the
    // snapshots just sent, which the new host is reading. Wait for it to make room.
    let deadline = std::time::Instant::now() + SEND_PATIENCE;
    loop {
        // SAFETY: msg points at live buffers for the duration of the call.
        if unsafe { libc::sendmsg(stream.as_raw_fd(), &msg, 0) } >= 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        let full = matches!(err.raw_os_error(), Some(libc::EMSGSIZE | libc::ENOBUFS))
            || err.kind() == io::ErrorKind::WouldBlock;
        if !full || std::time::Instant::now() >= deadline {
            return Err(err);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// How long the descriptors wait for room behind unread snapshots.
const SEND_PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Receives the descriptors `send_fds` sent (one or more batches); exactly `count`
/// descriptors or an error.
pub fn recv_fds(stream: &local::Stream, count: usize) -> io::Result<Vec<OwnedFd>> {
    if count > MAX_FDS {
        return Err(io::Error::other("too many terminals offered"));
    }
    if count == 0 {
        let got = recv_batch(stream, 0)?;
        if !got.is_empty() {
            return Err(io::Error::other("handed-over terminals arrived incomplete"));
        }
        return Ok(got);
    }
    let mut fds = Vec::with_capacity(count);
    while fds.len() < count {
        let remaining = count - fds.len();
        let batch = recv_batch(stream, remaining.min(MAX_RECV_BATCH))?;
        if batch.is_empty() || batch.len() > remaining {
            return Err(io::Error::other("handed-over terminals arrived incomplete"));
        }
        fds.extend(batch);
    }
    Ok(fds)
}

fn recv_batch(stream: &local::Stream, max_fds: usize) -> io::Result<Vec<OwnedFd>> {
    let mut byte = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let space =
        unsafe { libc::CMSG_SPACE((max_fds * std::mem::size_of::<RawFd>()) as u32) } as usize;
    let mut control = vec![0u8; space.max(1)];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    // SAFETY: msg points at live buffers for the duration of the call.
    let n = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut msg, 0) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    if n == 0 {
        return Err(io::Error::other("the old host closed before handing over"));
    }
    let mut fds = Vec::new();
    // SAFETY: walking the control messages the kernel just filled in.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&msg);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                let len = (*header).cmsg_len as usize - (data as usize - header as usize);
                for i in 0..len / std::mem::size_of::<RawFd>() {
                    let fd = *data.add(i);
                    // SCM_RIGHTS does not carry close-on-exec, and macOS has no
                    // MSG_CMSG_CLOEXEC: without this every program the new host starts
                    // would hold every handed-over terminal's master.
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                    fds.push(OwnedFd::from_raw_fd(fd));
                }
            }
            header = libc::CMSG_NXTHDR(&msg, header);
        }
    }
    if msg.msg_flags & libc::MSG_CTRUNC != 0 || usize::from(byte[0]) != fds.len() {
        return Err(io::Error::other("handed-over terminals arrived incomplete"));
    }
    Ok(fds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn descriptors_survive_the_trip() {
        let (a, b) = local::Stream::pair().unwrap();
        let (mut left, right) = local::Stream::pair().unwrap();
        send_fds(&a, &[right.as_raw_fd()]).unwrap();
        drop(right);
        let fds = recv_fds(&b, 1).unwrap();
        let mut received = std::os::unix::net::UnixStream::from(fds.into_iter().next().unwrap());
        left.write_all(b"ok").unwrap();
        let mut buf = [0; 2];
        received.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ok");
    }

    /// The snapshots go out just before the descriptors: while the new host is still
    /// reading them, the descriptors must wait for room, not fail (macOS answers a send
    /// with descriptors that does not fit right now with EMSGSIZE instead of blocking).
    #[test]
    fn descriptors_wait_behind_unread_snapshots() {
        let (mut a, b) = local::Stream::pair().unwrap();
        let (_left, right) = local::Stream::pair().unwrap();
        // Exactly one socket buffer unread: macOS then has no room left at all.
        const UNREAD: usize = 8192;
        let reader = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let mut sink = vec![0u8; UNREAD];
            (&b).read_exact(&mut sink).unwrap();
            recv_fds(&b, 1).unwrap().len()
        });
        a.write_all(&[7u8; UNREAD]).unwrap();
        send_fds(&a, &[right.as_raw_fd()]).unwrap();
        assert_eq!(reader.join().unwrap(), 1);
    }

    /// Descriptors received in a takeover do not leak into the programs the new host
    /// starts: SCM_RIGHTS drops FD_CLOEXEC.
    #[test]
    fn received_descriptors_are_close_on_exec() {
        let (a, b) = local::Stream::pair().unwrap();
        let (_left, right) = local::Stream::pair().unwrap();
        unsafe { libc::fcntl(right.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        send_fds(&a, &[right.as_raw_fd()]).unwrap();
        let fds = recv_fds(&b, 1).unwrap();
        let flags = unsafe { libc::fcntl(fds[0].as_raw_fd(), libc::F_GETFD) };
        assert!(flags & libc::FD_CLOEXEC != 0, "received fd is inheritable");
    }

    #[test]
    fn more_than_a_single_batch_of_descriptors_survive_the_trip() {
        let (a, b) = local::Stream::pair().unwrap();
        let total = BATCH_FDS * 2 + 5;
        let files: Vec<std::fs::File> = (0..total)
            .map(|_| std::fs::File::open("/dev/null").unwrap())
            .collect();
        let raw: Vec<RawFd> = files.iter().map(|f| f.as_raw_fd()).collect();
        let sender = std::thread::spawn(move || {
            send_fds(&a, &raw).unwrap();
            drop(files);
        });
        let received = recv_fds(&b, total).unwrap();
        sender.join().unwrap();
        assert_eq!(received.len(), total);
        for fd in &received {
            let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
            assert!(flags & libc::FD_CLOEXEC != 0, "batched fd lost FD_CLOEXEC");
        }
    }
}
