#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use near_cli_rs::config::Config;
use serde_json::{Value, json};

const BLOCK_HASH: &str = "11111111111111111111111111111111";
const BLOCK_HEIGHT: u64 = 10;

/// A staking pool where the unstaked balance is locked at `BLOCK_HEIGHT` and
/// available for withdrawal at every other block.
struct StakingPoolRpc {
    address: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<Value>>>,
    stopping: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl StakingPoolRpc {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stopping = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let requests = requests.clone();
            let stopping = stopping.clone();
            move || {
                for connection in listener.incoming() {
                    let mut connection = connection.unwrap();
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    let request = read_json_body(&connection);
                    let params = &request["params"];
                    let value = match params["method_name"].as_str().unwrap() {
                        "get_account_staked_balance" => json!("9991000000000000000000000"),
                        "get_account_unstaked_balance" => json!("1000000000000000000000001"),
                        "get_account_total_balance" => json!("10991000000000000000000001"),
                        "is_account_unstaked_balance_available" => {
                            json!(params["block_id"] != BLOCK_HEIGHT)
                        }
                        method => panic!("unexpected view method: {method}"),
                    };
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": request["id"],
                        "result": {
                            "result": serde_json::to_vec(&value).unwrap(),
                            "logs": [],
                            "block_height": BLOCK_HEIGHT,
                            "block_hash": BLOCK_HASH,
                        },
                    })
                    .to_string();
                    requests.lock().unwrap().push(request);
                    write!(connection, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                }
            }
        });
        Self {
            address,
            requests,
            stopping,
            worker: Some(worker),
        }
    }
}

impl Drop for StakingPoolRpc {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        let _ = self.worker.take().unwrap().join();
    }
}

fn read_json_body(connection: &TcpStream) -> Value {
    connection
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(connection);
    let mut content_length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = length.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn view_balance(rpc: &StakingPoolRpc, block: &[&str]) -> Output {
    let temp = tempfile::tempdir().unwrap();
    let config_dir = if cfg!(target_os = "macos") {
        temp.path().join("Library/Application Support/near-cli")
    } else {
        temp.path().join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    let mut config = Config {
        credentials_home_dir: temp.path().join("credentials"),
        ..Config::default()
    };
    let mut network = config.network_connection.remove("mainnet").unwrap();
    network.rpc_url = format!("http://{}/", rpc.address).parse().unwrap();
    config.network_connection.clear();
    config
        .network_connection
        .insert("mainnet".to_string(), network);
    std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        toml::to_string(&config.into_latest_version()).unwrap(),
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("XDG_CONFIG_HOME", temp.path())
        .env("TMPDIR", temp.path())
        .env("NO_COLOR", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .args([
            "staking",
            "delegation",
            "delegator.near",
            "view-balance",
            "pool.near",
            "network-config",
            "mainnet",
        ])
        .args(block)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn stdout_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn prints_exact_balances() {
    let rpc = StakingPoolRpc::new();
    assert_eq!(
        stdout_lines(&view_balance(&rpc, &["now"])),
        [
            "Delegated stake balance with validator <pool.near> by <delegator.near>:",
            "Staked balance: 9.991 NEAR",
            "Unstaked balance: 1.000000000000000000000001 NEAR (available for withdrawal)",
            "Total balance: 10.991000000000000000000001 NEAR",
        ]
    );
    for request in rpc.requests.lock().unwrap().iter() {
        assert_eq!(request["params"]["finality"], "final", "{request}");
    }
}

#[test]
fn checks_withdrawal_availability_at_the_requested_block() {
    let rpc = StakingPoolRpc::new();
    let output = view_balance(&rpc, &["at-block-height", &BLOCK_HEIGHT.to_string()]);
    let requests = rpc.requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    for request in requests.iter() {
        assert_eq!(request["params"]["block_id"], BLOCK_HEIGHT, "{request}");
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("(not available for withdrawal in the current epoch)"),
        "{stdout}"
    );
}
