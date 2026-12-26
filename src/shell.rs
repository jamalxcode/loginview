//! Runs system tools directly, never through a shell, with a time limit.
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Output {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

pub fn run(tool: &str, args: &[&str], limit: Duration) -> Output { run_with(tool, args, "", limit) }
/// `input` goes to the tool's standard input, which other programs can't see.
pub fn run_with(tool: &str, args: &[&str], input: &str, limit: Duration) -> Output {
    let child = Command::new(tool)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(if input.is_empty() { Stdio::null() } else { Stdio::piped() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return Output { ok: false, out: String::new(), err: e.to_string() },
    };
    if let Some(mut i) = child.stdin.take() { let _ = i.write_all(input.as_bytes()); }
    let mut o = child.stdout.take().expect("piped");
    let mut e = child.stderr.take().expect("piped");
    let read_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = o.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let read_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = e.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let end = Instant::now() + limit;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    Output { ok, out: read_out.join().unwrap_or_default(), err: read_err.join().unwrap_or_default() }
}

pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
