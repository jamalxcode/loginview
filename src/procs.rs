//! Every running process, with enough identity to never confuse two that reuse a number.
use crate::shell;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub uid: u32,
    /// Start time exactly as `ps` prints it. With the pid, this identifies the process.
    pub started: String,
    /// The same moment in seconds since 1970, for sorting and display.
    pub epoch: i64,
    pub paused: bool,
    pub path: String,
    pub cpu: f64,
    pub memory: u64,
}

const FIELDS: &str = "pid=,ppid=,uid=,stat=,%cpu=,rss=,lstart=,comm=";

pub fn all() -> Vec<Proc> {
    let o = shell::run("/bin/ps", &["-axo", FIELDS], Duration::from_secs(10));
    o.out.lines().filter_map(parse).map(enrich).collect()
}

pub fn one(pid: i32) -> Option<Proc> {
    let o = shell::run("/bin/ps", &["-p", &pid.to_string(), "-o", FIELDS], Duration::from_secs(5));
    o.out.lines().find_map(parse).map(enrich)
}

pub fn still_same(p: &Proc) -> bool {
    one(p.pid).is_some_and(|n| n.started == p.started)
}

pub(crate) fn parse(line: &str) -> Option<Proc> {
    let mut rest = line.trim_start();
    let mut next = || {
        let end = rest.find(char::is_whitespace)?;
        let (a, b) = rest.split_at(end);
        rest = b.trim_start();
        Some(a)
    };
    let pid = next()?.parse().ok()?;
    let ppid = next()?.parse().ok()?;
    let uid = next()?.parse().ok()?;
    let stat = next()?;
    if stat.starts_with('Z') {
        return None;
    }
    let cpu = next()?.parse().unwrap_or(0.0);
    let rss: u64 = next()?.parse().unwrap_or(0);
    let mut when = Vec::with_capacity(5);
    for _ in 0..5 {
        when.push(next()?);
    }
    let started = when.join(" ");
    Some(Proc {
        pid, ppid, uid, cpu,
        epoch: epoch(&started),
        started,
        paused: stat.starts_with('T'),
        path: rest.trim_end().to_string(),
        memory: rss * 1024,
    })
}

fn epoch(text: &str) -> i64 {
    let Ok(c) = std::ffi::CString::new(text) else { return 0 };
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::strptime(c.as_ptr(), c"%a %b %d %H:%M:%S %Y".as_ptr(), &mut tm).is_null() {
            return 0;
        }
        tm.tm_isdst = -1;
        libc::mktime(&mut tm)
    }
}

fn enrich(mut p: Proc) -> Proc {
    // Programs can rename themselves in `ps`, so ask the kernel for the real file.
    let mut buf = [0u8; 4096];
    let n = unsafe { libc::proc_pidpath(p.pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n > 0 {
        p.path = String::from_utf8_lossy(&buf[..n as usize]).into_owned();
    }
    // Footprint leaves out shared memory, like Activity Monitor. Only readable for the user's own processes.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::proc_pid_rusage(p.pid, libc::RUSAGE_INFO_V4, (&raw mut info).cast()) };
    if r == 0 {
        p.memory = info.ri_phys_footprint;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_a_line_with_spaces_in_the_path() {
        let p = parse("  839     1     0 Ts     0.1  94672 Fri Dec 25 06:57:43 2026     /Applications/World Clock.app/x y").unwrap();
        assert_eq!((p.pid, p.ppid, p.uid, p.paused), (839, 1, 0, true));
        assert_eq!(p.started, "Fri Dec 25 06:57:43 2026");
        assert_eq!(p.path, "/Applications/World Clock.app/x y");
    }
    #[test]
    fn skips_finished_processes() {
        assert!(parse("1 1 0 Z 0.0 0 Fri Dec 25 06:57:43 2026 (x)").is_none());
    }
}
