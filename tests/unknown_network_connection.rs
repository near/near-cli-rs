//! A connection name that is not in the config must be reported as an error.
#![cfg(unix)]

use std::process::{Command, Output, Stdio};

const CONFIG: &str = r#"version = "5"
credentials_home_dir = "/nonexistent"

[network_connection.known]
network_name = "known"
rpc_url = "http://127.0.0.1:1/"
wallet_url = "http://127.0.0.1:1/"
explorer_transaction_url = "http://127.0.0.1:1/transactions/"
"#;

/// Runs `near` with `CONFIG` and returns its output and the config it leaves behind.
fn near(args: &[&str]) -> (Output, String) {
    let home = tempfile::tempdir().unwrap();
    let config_dir = if cfg!(target_os = "macos") {
        home.path().join("Library/Application Support/near-cli")
    } else {
        home.path().join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    let config_path = config_dir.join("config.toml");
    std::fs::write(&config_path, CONFIG).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("TMPDIR", home.path())
        .env("NO_COLOR", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .stdin(Stdio::null())
        .args(args)
        .output()
        .unwrap();
    (output, std::fs::read_to_string(config_path).unwrap())
}

#[test]
fn reports_an_unknown_connection() {
    let private_key =
        near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "test").to_string();
    for (args, error) in [
        (
            &[
                "config",
                "edit-connection",
                "unknown",
                "--key",
                "rpc_url",
                "--value",
                "http://127.0.0.1:2/",
            ][..],
            "Network connection \"unknown\" not found",
        ),
        (
            &["config", "delete-connection", "unknown"],
            "Network connection \"unknown\" not found",
        ),
        (
            &[
                "transaction",
                "view-status",
                "11111111111111111111111111111111",
                "network-config",
                "unknown",
            ],
            "Failed to get network config!",
        ),
        (
            &[
                "account",
                "import-account",
                "using-private-key",
                &private_key,
                "alice.near",
                "network-config",
                "unknown",
                "--check-account-id",
            ],
            "Failed to get network config!",
        ),
    ] {
        let (output, config) = near(args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(stderr.contains(error), "{args:?}: {stderr}");
        assert!(!stderr.contains("successfully"), "{args:?}: {stderr}");
        assert_eq!(config, CONFIG, "{args:?}");
    }
}

#[test]
fn edits_and_deletes_a_known_connection() {
    let (output, config) = near(&[
        "config",
        "edit-connection",
        "known",
        "--key",
        "rpc_url",
        "--value",
        "http://127.0.0.1:2/",
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("was successfully updated"), "{stderr}");
    assert!(
        config.contains(r#"rpc_url = "http://127.0.0.1:2/""#),
        "{config}"
    );

    let (output, config) = near(&["config", "delete-connection", "known"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("was successfully removed"), "{stderr}");
    assert!(!config.contains("network_connection.known"), "{config}");
}
