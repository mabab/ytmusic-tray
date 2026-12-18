//! Starts a helper program as its own responsible process. Otherwise macOS counts a child as part
//! of the app that started it, and the app's privacy grants, Full Disk Access above all, reach it
//! and everything it starts in turn: yt-dlp, and the deno it runs.

use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct Output {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// A started program. Its stdin is /dev/null; stdout and stderr are read by `wait_with_output`.
pub struct Child {
    pid: libc::pid_t,
    stdout: File,
    stderr: File,
    reaped: Arc<Mutex<bool>>,
}

/// Kills the program when dropped, unless it has already been waited for: the kill is decided under
/// the same lock as the wait, so it never reaches a process that reused the id.
pub struct KillOnDrop {
    pid: libc::pid_t,
    reaped: Arc<Mutex<bool>>,
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let reaped = self.reaped.lock().unwrap();
        if !*reaped {
            // SAFETY: kill only sends a signal to a child that has not been reaped yet.
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
        }
    }
}

/// Runs `program` with exactly `args` and `env`, nothing inherited.
pub fn spawn(program: &Path, args: &[OsString], env: &[(OsString, OsString)]) -> std::io::Result<Child> {
    let program = c_string(program.as_os_str())?;
    let mut argv = vec![program.clone()];
    for arg in args {
        argv.push(c_string(arg)?);
    }
    let mut envp = Vec::new();
    for (name, value) in env {
        let mut pair = name.clone();
        pair.push("=");
        pair.push(value);
        envp.push(c_string(&pair)?);
    }
    let argv_ptrs = null_terminated(&argv);
    let envp_ptrs = null_terminated(&envp);
    let (stdout_read, stdout_write) = pipe()?;
    let (stderr_read, stderr_write) = pipe()?;
    let null = c"/dev/null";

    // SAFETY: the attribute and file-action objects are initialised before use and destroyed on
    // every path; every pointer handed to posix_spawn outlives the call.
    unsafe {
        let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
        let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
        check(libc::posix_spawnattr_init(&mut attr))?;
        let result = (|| -> std::io::Result<libc::pid_t> {
            check(libc::posix_spawn_file_actions_init(&mut actions))?;
            check(libc::posix_spawn_file_actions_addopen(&mut actions, 0, null.as_ptr(), libc::O_RDONLY, 0))?;
            check(libc::posix_spawn_file_actions_adddup2(&mut actions, raw(&stdout_write), 1))?;
            check(libc::posix_spawn_file_actions_adddup2(&mut actions, raw(&stderr_write), 2))?;
            // Only the three descriptors above stay open in the child; the app ignores SIGPIPE,
            // and an ignored signal would otherwise stay ignored across exec.
            let mut default_signals: libc::sigset_t = 0;
            libc::sigemptyset(&mut default_signals);
            libc::sigaddset(&mut default_signals, libc::SIGPIPE);
            let mut no_mask: libc::sigset_t = 0;
            libc::sigemptyset(&mut no_mask);
            check(libc::posix_spawnattr_setsigdefault(&mut attr, &default_signals))?;
            check(libc::posix_spawnattr_setsigmask(&mut attr, &no_mask))?;
            let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT | libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK;
            check(libc::posix_spawnattr_setflags(&mut attr, flags as libc::c_short))?;
            if let Some(disclaim) = disclaim_function() {
                check(disclaim(&mut attr, 1))?;
            }
            let mut pid: libc::pid_t = 0;
            check(libc::posix_spawn(&mut pid, program.as_ptr(), &actions, &attr, argv_ptrs.as_ptr(), envp_ptrs.as_ptr()))?;
            Ok(pid)
        })();
        if !actions.is_null() {
            libc::posix_spawn_file_actions_destroy(&mut actions);
        }
        libc::posix_spawnattr_destroy(&mut attr);
        let pid = result?;
        drop((stdout_write, stderr_write));
        Ok(Child { pid, stdout: File::from(stdout_read), stderr: File::from(stderr_read), reaped: Arc::new(Mutex::new(false)) })
    }
}

impl Child {
    pub fn pid(&self) -> u32 {
        self.pid as u32
    }

    pub fn kill_on_drop(&self) -> KillOnDrop {
        KillOnDrop { pid: self.pid, reaped: Arc::clone(&self.reaped) }
    }

    /// Reads both outputs to the end, then waits for the program to exit. Blocking.
    pub fn wait_with_output(mut self) -> std::io::Result<Output> {
        let mut stderr_pipe = self.stderr.try_clone()?;
        let stderr = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr_pipe.read_to_end(&mut bytes);
            bytes
        });
        let mut stdout = Vec::new();
        let _ = self.stdout.read_to_end(&mut stdout);
        let stderr = stderr.join().unwrap_or_default();
        let status = self.reap()?;
        Ok(Output { success: libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0, stdout, stderr })
    }

    /// Waits without reaping first, so `KillOnDrop` cannot signal a reused id in between.
    fn reap(&mut self) -> std::io::Result<libc::c_int> {
        loop {
            // SAFETY: waitid writes only into `info`, which lives on this stack frame.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let waited = unsafe { libc::waitid(libc::P_PID, self.pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) };
            if waited == 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        let mut reaped = self.reaped.lock().unwrap();
        let mut status = 0;
        // SAFETY: the child has exited and is still unreaped, so this returns at once.
        unsafe { libc::waitpid(self.pid, &mut status, 0) };
        *reaped = true;
        Ok(status)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        if !*self.reaped.lock().unwrap() {
            // SAFETY: the child is not reaped yet, so the id is still ours.
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
            let _ = self.reap();
        }
    }
}

type Disclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;

/// `responsibility_spawnattrs_setdisclaim` is not in the public SDK, so it is looked up at run
/// time: should macOS drop it, the helper still starts, as it did before.
fn disclaim_function() -> Option<Disclaim> {
    // SAFETY: dlsym with a static symbol name; the symbol has this signature in every macOS since 10.14.
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_spawnattrs_setdisclaim".as_ptr()) };
    (!symbol.is_null()).then(|| unsafe { std::mem::transmute::<*mut libc::c_void, Disclaim>(symbol) })
}

fn c_string(value: &OsStr) -> std::io::Result<CString> {
    CString::new(value.as_bytes()).map_err(|_| std::io::Error::other("a NUL byte in an argument"))
}

fn null_terminated(strings: &[CString]) -> Vec<*mut libc::c_char> {
    strings.iter().map(|s| s.as_ptr() as *mut libc::c_char).chain(std::iter::once(std::ptr::null_mut())).collect()
}

fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: pipe writes two descriptors into `fds`, which this function then owns.
    check(unsafe { libc::pipe(fds.as_mut_ptr()) })?;
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in [&read, &write] {
        // SAFETY: sets a flag on a descriptor this function owns.
        check(unsafe { libc::fcntl(raw(fd), libc::F_SETFD, libc::FD_CLOEXEC) })?;
    }
    Ok((read, write))
}

fn raw(fd: &OwnedFd) -> libc::c_int {
    use std::os::fd::AsRawFd;
    fd.as_raw_fd()
}

/// posix_spawn functions return the error; pipe and fcntl return -1 and set errno.
fn check(result: libc::c_int) -> std::io::Result<()> {
    match result {
        0 => Ok(()),
        -1 => Err(std::io::Error::last_os_error()),
        code => Err(std::io::Error::from_raw_os_error(code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(program: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let env: Vec<(OsString, OsString)> = env.iter().map(|(k, v)| (k.into(), v.into())).collect();
        spawn(Path::new(program), &args, &env).unwrap().wait_with_output().unwrap()
    }

    #[test]
    fn outputs_and_exit_status_come_back() {
        let output = run("/bin/sh", &["-c", "echo out; echo err >&2; exit 3"], &[]);
        assert!(!output.success);
        assert_eq!(output.stdout, b"out\n");
        assert_eq!(output.stderr, b"err\n");
        assert!(run("/bin/cat", &[], &[]).success, "stdin is empty, so cat ends at once");
    }

    #[test]
    fn only_the_given_environment_is_passed() {
        assert_eq!(run("/usr/bin/env", &[], &[("ONLY", "this")]).stdout, b"ONLY=this\n");
    }

    #[test]
    fn the_child_is_its_own_responsible_process() {
        type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
        let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
        assert!(!symbol.is_null());
        let responsible = unsafe { std::mem::transmute::<*mut libc::c_void, Responsible>(symbol) };
        let child = spawn(Path::new("/bin/sleep"), &["5".into()], &[]).unwrap();
        let pid = child.pid() as libc::pid_t;
        assert_eq!(unsafe { responsible(pid) }, pid);
        drop(child.kill_on_drop());
        assert!(!child.wait_with_output().unwrap().success);
    }

    #[test]
    fn a_dropped_guard_stops_the_program() {
        let child = spawn(Path::new("/bin/sleep"), &["30".into()], &[]).unwrap();
        let started = std::time::Instant::now();
        drop(child.kill_on_drop());
        assert!(!child.wait_with_output().unwrap().success);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
