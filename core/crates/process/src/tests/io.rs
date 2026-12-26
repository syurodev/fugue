use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use super::support::*;
use crate::{
    default_allowlist, filter_env, kind_of, Event, FrameTap, Kind, LineReader, Options, ReadError, RingBuffer, Stream, MAX_FRAME_SIZE,
    STDERR_RING_CAPACITY,
};

async fn spawn_error(options: Options) -> Option<Kind> {
    host().spawn(options).await.err().and_then(|err| kind_of(&err))
}

#[tokio::test]
async fn spawn_distinguishes_failures() {
    let argv = |program: &str| Options { argv: vec![OsString::from(program)], ..Options::default() };
    assert_eq!(spawn_error(argv("/nonexistent/binary/surely_missing")).await, Some(Kind::BinaryNotFound));
    assert_eq!(spawn_error(argv("fugue-surely-missing-binary")).await, Some(Kind::BinaryNotFound));
    let dir = TempDir::new();
    let plain = dir.0.join("plain.bin");
    write(&plain, "#!/bin/sh\n");
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(spawn_error(argv(plain.to_str().unwrap())).await, Some(Kind::NotExecutable));
    assert_eq!(spawn_error(argv(dir.0.to_str().unwrap())).await, Some(Kind::NotExecutable));
    let mut lost = vendor(SLEEP);
    lost.cwd = Some("/nonexistent/directory".into());
    assert_eq!(spawn_error(lost).await, Some(Kind::StartFailed));
    let err = host().spawn(Options::default()).await.err().unwrap();
    assert_eq!(err.code(), fugue_platform::errcode::Code::InvalidArgument);
}

#[tokio::test]
async fn nothing_is_inherited_and_no_value_is_debugged() {
    let mut options = vendor("echo \"${HOME:-unset} $ONLY\"; echo READY");
    options.env = env(&[("ONLY", "s3cret")]);
    assert!(!format!("{:?}", options.env).contains("s3cret"));
    let proc = host().spawn(options).await.unwrap();
    let mut stdout = proc.take_stdout().unwrap();
    assert_eq!(line(&mut stdout).await, "unset s3cret");
    assert_eq!(proc.options.env, crate::env::Env::default(), "the host kept a copy of the child's environment");
    stop(&proc).await;
}

#[test]
fn env_is_the_allowlist_with_a_dumb_term() {
    let base = ["PATH=/usr/bin", "HOME=/home/a", "LANG=en", "TERM=xterm", "FUGUE_SECRET_KEY=x", "AWS_ACCESS_KEY_ID=y"];
    let base = base.map(|entry| entry.split_once('=').unwrap()).map(|(k, v)| (OsString::from(k), OsString::from(v)));
    let homes = [("CLAUDE_CONFIG_DIR", "/custom/claude"), ("CODEX_HOME", "")];
    let got = filter_env(base, default_allowlist(), homes, [("PROFILE_EXTRA", "active"), ("LANG", "C")]);
    let got: Vec<String> = got.iter().map(|(k, v)| format!("{}={}", k.to_str().unwrap(), v.to_str().unwrap())).collect();
    let want = ["CLAUDE_CONFIG_DIR=/custom/claude", "HOME=/home/a", "LANG=C", "PATH=/usr/bin", "PROFILE_EXTRA=active", "TERM=dumb"];
    assert_eq!(got, want);
}

#[test]
fn ring_keeps_the_tail() {
    let ring = RingBuffer::new(8);
    ring.write(b"abcdef");
    ring.write(b"ghij");
    assert_eq!(ring.tail(), b"cdefghij");
    ring.write(b"0123456789");
    assert_eq!(ring.tail(), b"23456789");
}

#[tokio::test]
async fn frames_are_split_trimmed_and_bounded() {
    let mut reader = LineReader::new(&b"a\r\nContent-Length: 3\r\n\r\nabcrest\nlast"[..], 64);
    assert_eq!(reader.read_line().await.unwrap(), b"a");
    assert_eq!(reader.read_line().await.unwrap(), b"Content-Length: 3");
    assert_eq!(reader.read_line().await.unwrap(), b"");
    assert_eq!(reader.read_exact_frame(3).await.unwrap(), b"abc");
    assert_eq!(reader.read_line().await.unwrap(), b"rest");
    assert_eq!(reader.read_line().await.unwrap(), b"last");
    assert!(matches!(reader.read_line().await, Err(ReadError::End)));
    assert_eq!(reader.frames(), 5);

    let long = [b'x'; 100];
    assert!(matches!(LineReader::new(&long[..], 64).read_line().await, Err(ReadError::TooLarge)));
    assert!(matches!(LineReader::new(&long[..], 64).read_exact_frame(65).await, Err(ReadError::TooLarge)));
    assert!(matches!(LineReader::new(&long[..10], 64).read_exact_frame(11).await, Err(ReadError::UnexpectedEnd)));
    let large = vec![b'y'; 200_000];
    assert_eq!(LineReader::new(&large[..], MAX_FRAME_SIZE).read_exact_frame(200_000).await.unwrap(), large);
}

#[tokio::test]
async fn a_frame_cut_by_a_canceled_read_is_not_lost() {
    let (mut write, read) = tokio::io::duplex(64);
    let mut reader = LineReader::new(read, 64);
    tokio::io::AsyncWriteExt::write_all(&mut write, b"half").await.unwrap();
    tokio::select! {
        biased;
        _ = reader.read_line() => panic!("no newline yet"),
        () = std::future::ready(()) => {}
    }
    tokio::io::AsyncWriteExt::write_all(&mut write, b" done\n").await.unwrap();
    assert_eq!(reader.read_line().await.unwrap(), b"half done");
}

#[derive(Default)]
struct Tapped(Mutex<Vec<(Stream, Vec<u8>)>>);

impl FrameTap for Tapped {
    fn tap(&self, stream: Stream, data: &[u8]) {
        self.0.lock().unwrap().push((stream, data.to_vec()));
    }
}

#[tokio::test]
async fn lines_are_written_read_and_tapped() {
    let tap = Arc::new(Tapped::default());
    let mut options = vendor(ECHO);
    options.frame_tap = Some(tap.clone());
    let proc = host().spawn(options).await.unwrap();
    let mut stdout = proc.take_stdout().unwrap();
    assert!(proc.take_stdout().is_none());
    assert_eq!(line(&mut stdout).await, "READY");
    proc.write_line(br#"{"hello":"world"}"#).await.unwrap();
    assert_eq!(line(&mut stdout).await, r#"{"hello":"world"}"#);
    proc.write_line(b"second line\n").await.unwrap();
    assert_eq!(line(&mut stdout).await, "second line");
    proc.write_raw(b"Content-Length: 3\r\n\r\nabc\n").await.unwrap();
    for want in ["Content-Length: 3", "", "abc"] {
        assert_eq!(line(&mut stdout).await, want);
    }
    for invalid in [&b"hello\nworld"[..], b"hello\nworld\n", b"\nhello"] {
        assert_eq!(kind_of(&proc.write_line(invalid).await.unwrap_err()), Some(Kind::InvalidFrame));
    }
    let oversized = vec![b'a'; MAX_FRAME_SIZE + 1];
    assert_eq!(kind_of(&proc.write_line(&oversized).await.unwrap_err()), Some(Kind::FrameTooLarge));
    assert_eq!(kind_of(&proc.write_raw(&oversized).await.unwrap_err()), Some(Kind::FrameTooLarge));
    proc.close_stdin().await;
    proc.close_stdin().await;
    assert_eq!(kind_of(&proc.write_line(b"late").await.unwrap_err()), Some(Kind::StdinClosed));
    drain(stdout);
    assert!(proc.wait().await.unwrap().success());
    stop(&proc).await;
    let tapped = tap.0.lock().unwrap();
    assert!(tapped.contains(&(Stream::Stdin, b"second line\n".to_vec())));
    assert!(tapped.contains(&(Stream::Stdout, b"READY".to_vec())));
}

#[tokio::test]
async fn a_blocked_write_ends_when_stdin_is_closed_or_the_leader_exits() {
    for close in [true, false] {
        let (proc, owned) = ready(&host(), vendor(SLEEP)).await;
        let writer = proc.stdin();
        let write = tokio::spawn(async move { writer.write_raw(&vec![b'a'; 4 * 1024 * 1024]).await });
        tokio::task::yield_now().await;
        if close {
            proc.close_stdin().await;
        } else {
            owned.kill();
        }
        let written = tokio::time::timeout(std::time::Duration::from_secs(20), write).await.unwrap().unwrap();
        assert_eq!(kind_of(&written.unwrap_err()), Some(Kind::StdinClosed));
        stop(&proc).await;
    }
}

#[tokio::test]
async fn an_abandoned_write_closes_stdin() {
    let (proc, _owned) = ready(&host(), vendor(SLEEP)).await;
    let big = vec![b'a'; 4 * 1024 * 1024];
    tokio::select! {
        biased;
        _ = proc.write_raw(&big) => panic!("the vendor reads nothing"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(kind_of(&proc.write_line(b"next").await.unwrap_err()), Some(Kind::StdinClosed));
    stop(&proc).await;
}

#[tokio::test]
async fn stderr_is_drained_into_the_ring() {
    let (host, events) = host_with(true);
    let (proc, _owned) = ready(&host, vendor("head -c 262144 /dev/zero | tr '\\0' E >&2; echo READY; exec sleep 1000")).await;
    stop(&proc).await;
    assert_eq!(proc.stderr_ring().len(), STDERR_RING_CAPACITY);
    proc.wait().await.unwrap();
    let events = events.lock().unwrap();
    assert!(events.iter().any(|event| matches!(event, Event::Spawned { .. })));
    assert!(events.iter().any(|event| matches!(event, Event::Exited { stderr_bytes: 262_144, stdout_frames: 1, signal: Some(2), .. })));
}

#[tokio::test]
async fn stderr_can_be_read_as_lines() {
    let mut options = vendor("echo oops >&2; echo READY");
    options.stderr_lines = true;
    let (proc, _owned) = ready(&host(), options).await;
    let mut stderr = proc.take_stderr().unwrap();
    assert_eq!(line(&mut stderr).await, "oops");
    drain(stderr);
    assert!(stop(&proc).await.is_clean());
}

#[tokio::test]
async fn final_lines_survive_an_immediate_exit() {
    let script = "i=0; while [ $i -lt 499 ]; do echo \"line $i\"; i=$((i+1)); done; \
                  printf 'line 499 '; head -c 65536 /dev/zero | tr '\\0' Z; echo";
    let host = host();
    for _ in 0..20 {
        let proc = host.spawn(vendor(script)).await.unwrap();
        let mut stdout = proc.take_stdout().unwrap();
        let mut lines = 0;
        let mut last = Vec::new();
        while let Ok(frame) = stdout.read_line().await {
            (lines, last) = (lines + 1, frame);
        }
        assert_eq!(lines, 500);
        assert!(last.starts_with(b"line 499 "));
        assert!(proc.wait().await.unwrap().success());
    }
}

#[tokio::test]
async fn the_stdout_limit_only_lowers_the_cap() {
    for (limit, over) in [(4, true), (0, false), (MAX_FRAME_SIZE * 2, false)] {
        let mut options = vendor(SLEEP);
        options.stdout_frame_limit = limit;
        let proc = host().spawn(options).await.unwrap();
        let mut stdout = proc.take_stdout().unwrap();
        assert_eq!(matches!(stdout.read_line().await, Err(ReadError::TooLarge)), over);
        drain(stdout);
        stop(&proc).await;
    }
}
