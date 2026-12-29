//! `contract inspect` and `contract download-abi` against a mock RPC that serves a
//! contract's embedded ABI. The fixtures are described in `tests/fixtures/contract_abi/README.md`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use near_cli_rs::config::Config;
use serde_json::{Value, json};

const HASH: &str = "11111111111111111111111111111111";
const ACCOUNT: &str = "abi-test.near";
/// A minimal Wasm module exporting `get_greeting`, `set_greeting` and `execute`.
const WASM: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
    0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type section: () -> ()
    0x03, 0x02, 0x01, 0x00, // function section
    0x07, 0x29, 0x03, // export section (41 bytes), 3 exports
    0x0c, b'g', b'e', b't', b'_', b'g', b'r', b'e', b'e', b't', b'i', b'n', b'g', 0x00, 0x00, 0x0c,
    b's', b'e', b't', b'_', b'g', b'r', b'e', b'e', b't', b'i', b'n', b'g', 0x00, 0x00, 0x07, b'e',
    b'x', b'e', b'c', b'u', b't', b'e', 0x00, 0x00, //
    0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b, // code section
];

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new("tests/fixtures/contract_abi").join(name)).unwrap()
}

/// Serves `view_account`, `view_code`, `view_access_key_list`, `contract_source_metadata`
/// and `__contract_abi`, which returns `abi_json` compressed with zstd.
struct RpcFixture {
    address: std::net::SocketAddr,
    stopping: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl RpcFixture {
    fn new(abi_json: &[u8]) -> Self {
        let abi = zstd::encode_all(abi_json, 0).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let stopping = stopping.clone();
            move || {
                for connection in listener.incoming() {
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    serve(connection.unwrap(), &abi);
                }
            }
        });
        Self {
            address,
            stopping,
            worker: Some(worker),
        }
    }
}

impl Drop for RpcFixture {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn serve(mut connection: TcpStream, abi: &[u8]) {
    connection
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(connection.try_clone().unwrap());
    let mut content_length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = length.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();
    let params = &request["params"];
    let block = json!({"block_height": 1, "block_hash": HASH});
    let call_result = |bytes: &[u8]| json!({"result": bytes, "logs": []});
    let result = match (
        params["request_type"].as_str(),
        params["method_name"].as_str(),
    ) {
        (Some("view_account"), _) => json!({
            "amount": "0", "locked": "0", "code_hash": HASH,
            "storage_usage": 1000, "storage_paid_at": 0,
        }),
        (Some("view_code"), _) => serde_json::to_value(near_primitives::views::ContractCodeView {
            code: WASM.to_vec(),
            hash: Default::default(),
        })
        .unwrap(),
        (Some("view_access_key_list"), _) => json!({"keys": []}),
        (Some("call_function"), Some("contract_source_metadata")) => {
            call_result(br#"{"version":"1.0.0","link":"https://example.invalid","standards":[]}"#)
        }
        (Some("call_function"), Some("__contract_abi")) => call_result(abi),
        _ => panic!("unexpected request: {request}"),
    };
    let mut result = result;
    result
        .as_object_mut()
        .unwrap()
        .extend(block.as_object().unwrap().clone());
    let response = json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string();
    write!(
        connection,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        response.len(),
        response
    )
    .unwrap();
}

/// Runs `near contract <args> network-config mocknet now` with a disposable config.
fn near(rpc: &RpcFixture, home: &Path, args: &[&str]) -> Output {
    let config_dir = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/near-cli")
    } else {
        home.join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    let mut config = Config {
        credentials_home_dir: home.join("credentials"),
        ..Config::default()
    };
    let mut network = config.network_connection.remove("mainnet").unwrap();
    network.rpc_url = format!("http://{}/", rpc.address).parse().unwrap();
    config.network_connection.clear();
    config
        .network_connection
        .insert("mocknet".to_string(), network);
    std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
    std::fs::write(config.credentials_home_dir.join("ft_contracts.json"), "[]").unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        toml::to_string(&config.into_latest_version()).unwrap(),
    )
    .unwrap();

    Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("APPDATA", home)
        .env("NO_COLOR", "1")
        // Keep the self-update version lookup off the network; the mock RPC stays reachable.
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .arg("contract")
        .args(args)
        .args(["network-config", "mocknet", "now"])
        .output()
        .unwrap()
}

fn download_abi(abi_json: &[u8], target: impl FnOnce(&Path) -> PathBuf) -> (Output, Vec<u8>) {
    let rpc = RpcFixture::new(abi_json);
    let home = tempfile::tempdir().unwrap();
    let path = target(home.path());
    let output = near(
        &rpc,
        home.path(),
        &[
            "download-abi",
            ACCOUNT,
            "save-to-file",
            path.to_str().unwrap(),
        ],
    );
    let saved = std::fs::read(&path).unwrap_or_default();
    (output, saved)
}

#[cfg(feature = "inspect_contract")]
fn inspect(abi_json: &[u8]) -> (String, Output) {
    let rpc = RpcFixture::new(abi_json);
    let home = tempfile::tempdir().unwrap();
    let output = near(&rpc, home.path(), &["inspect", ACCOUNT]);
    assert!(output.status.success(), "{output:?}");
    let ansi = regex::Regex::new("\x1b\\[[0-9;]*m").unwrap();
    let stdout = ansi
        .replace_all(&String::from_utf8_lossy(&output.stdout), "")
        .into_owned();
    (stdout, output)
}

fn new_file(home: &Path) -> PathBuf {
    home.join("abi.json")
}

#[test]
fn download_abi_saves_abi_0_4_as_before() {
    let (output, saved) = download_abi(&fixture("v04.min.json"), new_file);
    assert!(output.status.success(), "{output:?}");
    // Byte-identical to what the v0.32.0 release saves for the same contract.
    assert_eq!(
        String::from_utf8(saved).unwrap(),
        String::from_utf8(fixture("v04.json")).unwrap()
    );
}

#[test]
fn download_abi_saves_whole_body_input_in_original_order() {
    let (output, saved) = download_abi(&fixture("v05_mixed.min.json"), new_file);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(saved).unwrap(),
        String::from_utf8(fixture("v05_mixed.json")).unwrap()
    );
}

#[test]
fn download_abi_rejects_invalid_json_and_keeps_existing_file() {
    let (output, saved) = download_abi(b"not json{", |home| {
        let path = home.join("existing.json");
        std::fs::write(&path, "existing").unwrap();
        path
    });
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("The contract's NEAR ABI is not valid JSON"),
        "{stderr}"
    );
    assert!(
        stderr.contains("expected ident at line 1 column 2"),
        "{stderr}"
    );
    assert_eq!(saved, b"existing");
}

#[cfg(feature = "inspect_contract")]
#[test]
fn inspect_shows_abi_0_4_as_before() {
    let (stdout, _) = inspect(&fixture("v04.min.json"));
    for expected in [
        " NEAR ABI version           0.4.0 \n",
        // Modifiers and multi-line docs.
        "fn new(...) -> ... (read-write function - transcation required) init  \n  Creates the contract. \n",
        "fn deposit(...) -> ... (read-write function - transcation required) payable  \n  Deposits “funds” {with braces}, \"quotes\" and: colons. \n  Second line. \n",
        "fn on_transfer(...) -> ... (read-write function - transcation required) private  \n",
        "fn ping(...) -> ... (read-only function)  \n ... Arguments (JSON Schema):\n       No arguments needed\n ... Return Value (JSON Schema):\n       No return value\n",
        // Arguments keep the contract's key order, as before.
        "       {\n         \"serialization_type\": \"json\",\n         \"args\": [\n           {\n             \"name\": \"amount\",\n",
        // Borsh parameters.
        "       {\n         \"serialization_type\": \"borsh\",\n         \"args\": [\n           {\n             \"name\": \"pair\",\n             \"type_schema\": {\n               \"declaration\": \"Pair\",\n",
    ] {
        assert!(
            stdout.contains(expected),
            "missing {expected:?} in:\n{stdout}"
        );
    }
}

#[cfg(feature = "inspect_contract")]
#[test]
fn inspect_shows_whole_body_input_of_unknown_schema_version() {
    let (stdout, _) = inspect(&fixture("v05_mixed.min.json"));
    assert!(
        stdout.contains("0.5.0 (not a version this CLI was tested with; details are shown as is)"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("only function names are extracted"),
        "{stdout}"
    );
    assert!(
        stdout.contains("fn execute(...) -> ... (read-write function - transcation required)"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "       {\n         \"serialization_type\": \"json\",\n         \"body_schema\": {\n           \"$ref\": \"#/definitions/Request\"\n         }\n       }\n"
        ),
        "{stdout}"
    );
}

#[cfg(feature = "inspect_contract")]
#[test]
fn inspect_explains_why_it_cannot_read_the_abi() {
    let (stdout, _) = inspect(br#"{"schema_version":"0.4.0"}"#);
    assert!(
        stdout.contains("Failed to read the function list from NEAR ABI"),
        "{stdout}"
    );
    assert!(stdout.contains("missing field `body`"), "{stdout}");
    assert!(
        stdout.contains("only function names are extracted"),
        "{stdout}"
    );
    assert!(stdout.contains(" fn execute(...) -> ...\n"), "{stdout}");
}
