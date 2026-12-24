// On Windows, the config directory can't be changed through the environment.
#![cfg(all(unix, feature = "self-update"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use near_cli_rs::config::Config;

/// Runs `near <args>` with an HTTPS proxy that accepts connections but never answers. Returns the
/// output and the hosts the proxy was asked for.
fn run_with_stalled_proxy(args: &[&str]) -> (Output, Vec<String>) {
    let home = tempfile::tempdir().unwrap();
    let rpc_url = start_slow_rpc();
    write_config(home.path(), &rpc_url);
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());

    let mut near = Command::new(env!("CARGO_BIN_EXE_near"))
        .args(args)
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("TMPDIR", home.path())
        .env("HTTPS_PROXY", &proxy_url)
        .env("https_proxy", &proxy_url)
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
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

/// Starts an RPC that takes a second to answer, and rejects every request.
fn start_slow_rpc() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::sleep(Duration::from_secs(1));
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        }
    });
    url
}

fn write_config(home: &std::path::Path, rpc_url: &str) {
    let mut config = Config {
        credentials_home_dir: home.join("credentials"),
        ..Config::default()
    };
    let mut testnet = config.network_connection.remove("testnet").unwrap();
    testnet.rpc_url = rpc_url.parse().unwrap();
    testnet.rpc_api_key = None;
    config.network_connection.clear();
    config
        .network_connection
        .insert("testnet".to_owned(), testnet);
    let config_dir = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/near-cli")
    } else {
        home.join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        toml::to_string(&config.into_latest_version()).unwrap(),
    )
    .unwrap();
}

#[test]
fn update_check_runs_only_online() {
    // The query fails, but it takes longer than the update check needs to connect.
    let slow_command = [
        "account",
        "list-keys",
        "account.testnet",
        "network-config",
        "testnet",
        "now",
    ];
    let (_, hosts) = run_with_stalled_proxy(&slow_command);
    assert_eq!(hosts, ["api.github.com:443"]);

    let (_, hosts) = run_with_stalled_proxy(&[&["--offline"][..], &slow_command].concat());
    assert!(hosts.is_empty(), "unexpected connections: {hosts:?}");
}

#[test]
fn exit_does_not_wait_for_the_update_check() {
    let (output, _) = run_with_stalled_proxy(&["config", "show-connections"]);
    assert!(output.status.success(), "{output:?}");
}
