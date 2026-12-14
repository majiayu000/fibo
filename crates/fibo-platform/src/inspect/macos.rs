use std::io;

/// KERN_PROCARGS2 also returns the environment, after the arguments. Only ever read through
/// `argv_start`, and never kept.
fn procargs(pid: u32) -> io::Result<Vec<u8>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut len = 0;
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut bytes = vec![0u8; len];
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    bytes.truncate(len);
    Ok(bytes)
}

/// argc and the offset of argv[0], past the executable path and its padding.
fn argv_start(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.len() < 4 {
        return None;
    }
    let argc = i32::from_ne_bytes(bytes[..4].try_into().unwrap()).max(0) as usize;
    let end = bytes[4..].iter().position(|b| *b == 0)?;
    let mut pos = 4 + end;
    while bytes.get(pos) == Some(&0) {
        pos += 1;
    }
    Some((argc, pos))
}

pub fn argv(pid: u32) -> io::Result<Vec<String>> {
    let bytes = procargs(pid)?;
    let Some((argc, mut pos)) = argv_start(&bytes) else {
        return Ok(vec![]);
    };
    let mut args = Vec::new();
    for _ in 0..argc {
        let Some(end) = bytes[pos..].iter().position(|b| *b == 0) else {
            break;
        };
        args.push(String::from_utf8_lossy(&bytes[pos..pos + end]).into_owned());
        pos += end + 1;
    }
    Ok(args)
}

fn env_value(bytes: &[u8], key: &str) -> Option<String> {
    let (argc, pos) = argv_start(bytes)?;
    bytes[pos..]
        .split(|b| *b == 0)
        .skip(argc)
        .find_map(|e| e.strip_prefix(key.as_bytes())?.strip_prefix(b"="))
        .map(|v| String::from_utf8_lossy(v).into_owned())
}

pub fn env_var(pid: u32, name: &str) -> Option<String> {
    env_value(&procargs(pid).ok()?, name)
}

pub fn cwd(pid: u32) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    // SAFETY: the kernel writes at most `size` bytes into the zeroed buffer.
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let path = unsafe { std::ffi::CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast()) };
    Some(path.to_string_lossy().into_owned()).filter(|p| !p.is_empty())
}

pub fn children(pid: u32) -> io::Result<Vec<u32>> {
    let gone_or = |error: io::Error| match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(vec![]),
        _ => Err(error),
    };
    let count = unsafe { libc::proc_listchildpids(pid as i32, std::ptr::null_mut(), 0) };
    if count < 0 {
        return gone_or(io::Error::last_os_error());
    }
    let mut children = vec![0i32; count as usize + 32];
    let count = unsafe {
        libc::proc_listchildpids(
            pid as i32,
            children.as_mut_ptr().cast(),
            (children.len() * std::mem::size_of::<i32>()) as i32,
        )
    };
    if count < 0 {
        return gone_or(io::Error::last_os_error());
    }
    if count as usize >= children.len() {
        return Err(io::Error::other(
            "process tree changed during enumeration; retry on next event",
        ));
    }
    Ok(children[..count as usize]
        .iter()
        .filter(|p| **p > 0)
        .map(|p| *p as u32)
        .collect())
}

pub fn started_micros(pid: u32) -> Option<u64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (n == size).then_some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

/// proc_pid_rusage counts in Mach absolute time, which on Apple Silicon is not nanoseconds.
#[allow(deprecated)] // libc's binding is enough; no extra dependency for one call.
fn mach_time(ticks: u64) -> std::time::Duration {
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    if unsafe { libc::mach_timebase_info(&mut base) } != 0 || base.denom == 0 {
        return std::time::Duration::from_nanos(ticks);
    }
    let nanos = u128::from(ticks) * u128::from(base.numer) / u128::from(base.denom);
    std::time::Duration::from_nanos(nanos as u64)
}

pub fn usage(pid: u32) -> Option<super::Usage> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    // SAFETY: the kernel fills the struct the flavor names.
    let read = unsafe {
        libc::proc_pid_rusage(
            pid as libc::c_int,
            libc::RUSAGE_INFO_V4,
            (&raw mut info).cast(),
        )
    };
    if read != 0 {
        return None;
    }
    let mut task: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&task) as i32;
    // SAFETY: the kernel writes at most `size` bytes.
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            (&raw mut task).cast(),
            size,
        )
    };
    Some(super::Usage {
        cpu: mach_time(info.ri_user_time + info.ri_system_time),
        disk_read: info.ri_diskio_bytesread,
        disk_written: info.ri_diskio_byteswritten,
        instructions: info.ri_instructions,
        syscalls: if n == size {
            u64::from(task.pti_syscalls_unix as u32)
        } else {
            0
        },
    })
}

/// `net.inet.ip.portrange.first`, whose default nobody changes.
pub fn first_handed_out_port() -> u16 {
    49152
}

pub fn all_pids() -> Vec<u32> {
    let mut buf = vec![0i32; 8192];
    let bytes = (buf.len() * std::mem::size_of::<i32>()) as i32;
    let n = unsafe { libc::proc_listallpids(buf.as_mut_ptr().cast(), bytes) };
    buf[..n.max(0) as usize]
        .iter()
        .filter(|p| **p > 0)
        .map(|p| *p as u32)
        .collect()
}

pub fn name(pid: u32) -> Option<String> {
    let mut buf = [0u8; 256];
    let n = unsafe { libc::proc_name(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    Some(String::from_utf8_lossy(&buf[..n.max(0) as usize]).into_owned())
}

pub fn executable(pid: u32) -> io::Result<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if n <= 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).map_err(io::Error::other)
}

const EMPTY_FD: libc::proc_fdinfo = libc::proc_fdinfo {
    proc_fd: -1,
    proc_fdtype: 0,
};

// A process can exit, close a file, or change the type or visibility of a descriptor
// between calls. Preserve the rest of the batch. Propagate unexpected failures.
fn fd_result(value: i32) -> io::Result<usize> {
    if value >= 0 {
        return Ok(value as usize);
    }
    match -value {
        libc::ESRCH | libc::ENOENT | libc::EBADF | libc::ENOTSOCK | libc::EACCES | libc::EPERM => {
            Ok(0)
        }
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

fn list_fds(pid: u32, fds: &mut [libc::proc_fdinfo]) -> io::Result<usize> {
    let size = std::mem::size_of_val(fds) as i32;
    // SAFETY: this thread owns its errno and the kernel may write at most the slice size.
    // libproc returns zero both on failure and for a live process with no descriptors.
    let bytes = unsafe {
        *libc::__error() = 0;
        let n = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            size,
        );
        if n <= 0 { -*libc::__error() } else { n }
    };
    Ok(fd_result(bytes)? / std::mem::size_of::<libc::proc_fdinfo>())
}

pub fn stdin_is_a_channel(pid: u32) -> bool {
    let mut fds = [EMPTY_FD; 64];
    let count = list_fds(pid, &mut fds).unwrap_or_default();
    fds[..count].iter().any(|fd| {
        fd.proc_fd == 0
            && matches!(
                fd.proc_fdtype as i32,
                libc::PROX_FDTYPE_SOCKET | libc::PROX_FDTYPE_PIPE
            )
    })
}

/// Activity Monitor's Memory column. Only our own user's processes answer; root and system
/// daemons return EPERM.
pub fn memory(pid: u32) -> Option<u64> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            pid as libc::c_int,
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        )
    };
    (result == 0).then_some(info.ri_phys_footprint)
}

unsafe extern "C" {
    fn fibo_vnode_path(pid: i32, fd: i32, path: *mut u8, capacity: usize) -> i32;
    fn fibo_tcp_port(pid: i32, fd: i32, listening: *mut bool) -> i32;
}

fn each_fd(
    pids: &[u32],
    kind: i32,
    mut visit: impl FnMut(u32, i32) -> io::Result<()>,
) -> io::Result<()> {
    let mut fds = vec![EMPTY_FD; 64];
    // Shells can share descendants. Inspect the same process only once per batch.
    let mut seen = std::collections::HashSet::new();
    for &pid in pids {
        if pids.len() > 1 && !seen.insert(pid) {
            continue;
        }
        let mut count = list_fds(pid, &mut fds)?;
        // A full buffer may omit later descriptors. Re-read before visiting any entry.
        while count == fds.len() {
            fds.resize(fds.len() * 2, EMPTY_FD);
            count = list_fds(pid, &mut fds)?;
        }
        for fd in &fds[..count] {
            if fd.proc_fdtype == kind as u32 {
                visit(pid, fd.proc_fd)?;
            }
        }
    }
    Ok(())
}

pub fn tcp_sockets(pids: &[u32]) -> io::Result<super::TcpSockets> {
    let mut out = super::TcpSockets::default();
    each_fd(pids, libc::PROX_FDTYPE_SOCKET, |pid, fd| {
        let mut listening = false;
        // SAFETY: the output is a writable bool for the duration of this call.
        let port = fd_result(unsafe { fibo_tcp_port(pid as i32, fd, &mut listening) })?;
        if port > 0 {
            let ports = if listening {
                &mut out.listening
            } else {
                &mut out.connected
            };
            ports.push((pid, port as u16));
        }
        Ok(())
    })?;
    Ok(out)
}

pub fn open_files(pids: &[u32]) -> io::Result<std::collections::HashMap<u32, Vec<String>>> {
    let mut files: std::collections::HashMap<u32, Vec<String>> = Default::default();
    let mut path = [0u8; libc::PATH_MAX as usize];
    each_fd(pids, libc::PROX_FDTYPE_VNODE, |pid, fd| {
        // SAFETY: the SDK helper checks the destination capacity before copying.
        let len =
            fd_result(unsafe { fibo_vnode_path(pid as i32, fd, path.as_mut_ptr(), path.len()) })?;
        if len > 0 {
            files
                .entry(pid)
                .or_default()
                .push(String::from_utf8_lossy(&path[..len]).into_owned());
        }
        Ok(())
    })?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::{env_value, memory};

    #[test]
    fn a_late_open_file_keeps_its_whole_path_until_closed() {
        let me = std::process::id();
        let _earlier: Vec<_> = (0..70)
            .map(|_| std::fs::File::open("/dev/null").unwrap())
            .collect();
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("fibo-{me}-记录\n2.jsonl"));
        let file = std::fs::File::create_new(&path).unwrap();
        let held = super::open_files(&[me]);
        drop(file);
        let closed = super::open_files(&[me]);
        std::fs::remove_file(&path).unwrap();
        let name = path.into_os_string().into_string().unwrap();
        assert!(held.unwrap()[&me].contains(&name));
        assert!(!closed.unwrap()[&me].contains(&name));
    }

    #[test]
    fn overlapping_process_trees_report_a_live_ipv6_listener_once() {
        use std::net::{TcpListener, TcpStream, UdpSocket};
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        child.wait().unwrap();
        let me = std::process::id();
        let pids = [child.id(), me, me];
        let udp = UdpSocket::bind(("::1", 0)).unwrap();
        assert!(
            !super::tcp_sockets(&pids)
                .unwrap()
                .listening
                .contains(&(me, udp.local_addr().unwrap().port()))
        );
        let server = TcpListener::bind(("::1", 0)).unwrap();
        let address = server.local_addr().unwrap();
        let client = TcpStream::connect(address).unwrap();
        let (_stream, _) = server.accept().unwrap();
        let found = super::tcp_sockets(&pids).unwrap();
        assert_eq!(
            found
                .listening
                .iter()
                .filter(|&&entry| entry == (me, address.port()))
                .count(),
            1
        );
        assert!(found.connected.contains(&(me, address.port())));
        assert!(
            found
                .connected
                .contains(&(me, client.local_addr().unwrap().port()))
        );
        assert!(!super::open_files(&pids).unwrap().contains_key(&child.id()));
    }

    #[test]
    fn an_unexpected_descriptor_error_is_not_an_empty_inventory() {
        assert_eq!(super::fd_result(-libc::EBADF).unwrap(), 0);
        assert_eq!(
            super::fd_result(-libc::EIO).unwrap_err().raw_os_error(),
            Some(libc::EIO)
        );
    }

    #[test]
    fn launchd_belongs_to_root_so_its_memory_is_not_ours_to_read() {
        assert_eq!(memory(1), None);
    }

    fn procargs_of(argv: &[&str], env: &[&str]) -> Vec<u8> {
        let mut b = (argv.len() as i32).to_ne_bytes().to_vec();
        b.extend(b"/usr/bin/nono\0\0\0");
        for a in argv.iter().chain(env) {
            b.extend(a.as_bytes());
            b.push(0);
        }
        b.extend(b"\0executable_path=/usr/bin/nono\0");
        b
    }

    #[test]
    fn a_variable_is_read_only_from_the_environment_tail() {
        let key = "MOORING_AGENT";
        let b = procargs_of(
            &["nono", "MOORING_AGENT=codex"],
            &["HOME=/x", "MOORING_AGENT=Claude"],
        );
        assert_eq!(env_value(&b, key).as_deref(), Some("Claude"));
        for (argv, env) in [
            (&["nono", "MOORING_AGENT=1"][..], &["HOME=/u"][..]),
            (&["nono"], &["MOORING_AGENT_X=1"]),
            (&["nono"], &[]),
        ] {
            assert_eq!(env_value(&procargs_of(argv, env), key), None);
        }
        assert_eq!(env_value(b"\0\0", key), None);
    }
}
