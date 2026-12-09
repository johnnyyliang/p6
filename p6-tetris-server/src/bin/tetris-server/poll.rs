use std::{io, os::fd::AsRawFd, time::Duration};

pub fn descriptor(socket: &impl AsRawFd, writable: bool) -> libc::pollfd {
    libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN | if writable { libc::POLLOUT } else { 0 },
        revents: 0,
    }
}

pub fn wait(fds: &mut [libc::pollfd], timeout: Duration) -> io::Result<()> {
    let millis = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
    // poll borrows exactly this initialized array for the duration of the call.
    let result = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, millis) };
    if result < 0 {
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
    Ok(())
}
