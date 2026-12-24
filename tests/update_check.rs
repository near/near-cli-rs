#![cfg(feature = "self-update")]

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Runs `near <args>` with an HTTPS proxy that accepts connections but never answers. Returns the
/// output and the hosts it was asked for.
fn run_with_stalled_proxy(args: &[&str]) -> (Output, Vec<String>) {
    let home = tempfile::tempdir().unwrap();
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());

    let mut near = Command::new(env!("CARGO_BIN_EXE_near"))
        .args(args)
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("APPDATA", home.path())
        .env("TMPDIR", home.path())
        .env("HTTPS_PROXY", &proxy_url)
        .env("https_proxy", &proxy_url)
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(20);
    while near.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            near.kill().unwrap();
            panic!("`near {}` did not exit", args.join(" "));
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    proxy.set_nonblocking(true).unwrap();
    let hosts = std::iter::from_fn(|| proxy.accept().ok())
        .map(|(stream, _)| requested_host(stream))
        .collect();
    (near.wait_with_output().unwrap(), hosts)
}

fn requested_host(stream: TcpStream) -> String {
    stream.set_nonblocking(false).unwrap();
    let mut request_line = String::new();
    let _ = BufReader::new(stream).read_line(&mut request_line);
    request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn offline_mode_does_not_check_for_updates() {
    let (output, hosts) = run_with_stalled_proxy(&["--offline", "config", "show-connections"]);
    assert!(output.status.success(), "{output:?}");
    assert!(hosts.is_empty(), "unexpected connections: {hosts:?}");
}

#[test]
fn exit_does_not_wait_for_the_update_check() {
    let (output, _) = run_with_stalled_proxy(&["config", "show-connections"]);
    assert!(output.status.success(), "{output:?}");
}
