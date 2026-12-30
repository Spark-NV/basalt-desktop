//! Commands without a network, while the user blocks the internet.
//!
//! Linux: they run in a network namespace of their own, which holds only its own loopback. All of them share it, so a
//! server one command starts answers the next one. The sockets through which other programs would run something for them
//! outside it (the session bus, Docker) are covered. This holds back a model that goes to the internet, not a program
//! written to break out. Elsewhere there is no such thing: the command is refused, never run with a network.
use tokio::process::Command;

/// What a command says that failed while the internet is blocked.
pub const NOTE: &str = "(The user blocked internet access: this command ran without a network.)";

#[cfg(not(target_os = "linux"))]
pub fn cut_off(_: &mut Command) -> Result<(), String> {
    Err("the user blocked internet access, and commands cannot run without a network on this system: do without it"
        .into())
}

/// Start `cmd` without a network.
#[cfg(target_os = "linux")]
pub fn cut_off(cmd: &mut Command) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let spaces = linux::spaces().map_err(|e| {
        format!("the user blocked internet access, and a command cannot be kept off the network here: {e}")
    })?;
    let (user, net) = (spaces.user.as_raw_fd(), spaces.net.as_raw_fd());
    // SAFETY: only system calls on numbers and static strings, all async-signal-safe. The files stay open for good.
    unsafe {
        cmd.pre_exec(move || linux::enter(user, net));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CStr;
    use std::fs::File;
    use std::io::{Error, Result, Write};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    pub struct Spaces {
        pub user: File,
        pub net: File,
    }

    /// Where programs outside take orders.
    const COVERED: [&CStr; 5] = [c"/run/user", c"/run/dbus", c"/run/docker", c"/run/podman", c"/run/containerd"];
    const DOCKER: &CStr = c"/run/docker.sock";

    fn done(result: libc::c_int) -> Result<()> {
        if result < 0 {
            Err(Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// The namespaces, made once. A failure is not kept: the user may allow them meanwhile.
    pub fn spaces() -> Result<&'static Spaces> {
        static MADE: Mutex<Option<&'static Spaces>> = Mutex::new(None);
        let mut made = MADE.lock().unwrap();
        if let Some(spaces) = *made {
            return Ok(spaces);
        }
        // a process holds them until they are open here
        let mut cmd = Command::new("cat");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: getuid(2) and getgid(2) touch no memory.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let maps = [
            (c"/proc/self/setgroups", "deny".to_string()),
            (c"/proc/self/uid_map", format!("{uid} {uid} 1")),
            (c"/proc/self/gid_map", format!("{gid} {gid} 1")),
        ];
        // SAFETY: only system calls, on memory made before the fork.
        unsafe {
            cmd.pre_exec(move || {
                done(libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET))?;
                for (path, text) in &maps {
                    let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                    done(fd)?;
                    let wrote = libc::write(fd, text.as_ptr().cast(), text.len());
                    done(if wrote < 0 { -1 } else { 0 })?;
                    libc::close(fd);
                }
                loopback()
            });
        }
        let mut holder = cmd.spawn()?;
        let open = |name| File::open(format!("/proc/{}/ns/{name}", holder.id()));
        let opened = open("user").and_then(|user| Ok(Spaces { user, net: open("net")? }));
        if let Some(mut stdin) = holder.stdin.take() {
            let _ = stdin.flush();
        }
        holder.wait()?;
        Ok(made.insert(Box::leak(Box::new(opened?))))
    }

    /// Servers and their clients meet on 127.0.0.1.
    fn loopback() -> Result<()> {
        // SAFETY: an all-zero ifreq is valid, and the calls get it whole.
        unsafe {
            let socket = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
            done(socket)?;
            let mut lo: libc::ifreq = std::mem::zeroed();
            lo.ifr_name[0] = b'l' as libc::c_char;
            lo.ifr_name[1] = b'o' as libc::c_char;
            lo.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
            let up = done(libc::ioctl(socket, libc::SIOCSIFFLAGS, &lo));
            libc::close(socket);
            up
        }
    }

    /// Between fork and exec: go into the namespaces, and cover the ways out.
    pub fn enter(user: libc::c_int, net: libc::c_int) -> Result<()> {
        // SAFETY: system calls on numbers and static strings.
        unsafe {
            done(libc::setns(user, libc::CLONE_NEWUSER))?;
            done(libc::setns(net, libc::CLONE_NEWNET))?;
            done(libc::unshare(libc::CLONE_NEWNS))?;
            let null = std::ptr::null();
            done(libc::mount(null, c"/".as_ptr(), null, libc::MS_REC | libc::MS_PRIVATE, std::ptr::null()))?;
            for dir in COVERED {
                if libc::access(dir.as_ptr(), libc::F_OK) == 0 {
                    let kind = c"tmpfs".as_ptr();
                    done(libc::mount(kind, dir.as_ptr(), kind, 0, std::ptr::null()))?;
                }
            }
            if libc::access(DOCKER.as_ptr(), libc::F_OK) == 0 {
                done(libc::mount(c"/dev/null".as_ptr(), DOCKER.as_ptr(), null, libc::MS_BIND, std::ptr::null()))?;
            }
        }
        Ok(())
    }
}
