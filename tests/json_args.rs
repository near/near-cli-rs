//! JSON arguments must be signed as typed, and the transaction preview must
//! show the arguments that get signed.
#![cfg(unix)]

use std::process::{Command, Output, Stdio};

use near_cli_rs::types::transaction::TransactionAsBase64;
use near_primitives::action::Action;

const U128_MAX: &str = "340282366920938463463374607431768211455";

/// Builds an unsigned function call offline, so no RPC or key is involved.
fn call_function(args_type: &str, args: &str) -> Output {
    let home = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("TMPDIR", home.path())
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .args([
            "--offline",
            "contract",
            "call-function",
            "as-transaction",
            "contract.near",
            "mint",
            args_type,
            args,
            "prepaid-gas",
            "30 Tgas",
            "attached-deposit",
            "0 NEAR",
            "sign-as",
            "alice.near",
            "network-config",
            "testnet",
            "sign-later",
            "--signer-public-key",
            "ed25519:6E8sCci9badyRkXb3JoRpBj5p8C6Tw41ELDZoiihKEtp",
            "--nonce",
            "0",
            "--block-hash",
            "11111111111111111111111111111111",
            "display",
        ])
        .output()
        .unwrap()
}

fn args_to_sign(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let transaction = stdout
        .lines()
        .find_map(|line| line.parse::<TransactionAsBase64>().ok())
        .unwrap_or_else(|| panic!("no transaction in {output:?}"));
    let [Action::FunctionCall(action)] = transaction.inner.actions.as_slice() else {
        panic!("unexpected actions: {:?}", transaction.inner.actions);
    };
    String::from_utf8(action.args.clone()).unwrap()
}

/// The `args:` part of the preview, without the indentation of the preview.
fn previewed_args(output: &Output) -> Vec<String> {
    const COLUMN: usize = 38;
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .skip_while(|line| !line.contains("args:  "))
        .take_while(|line| !line.contains("gas:  "))
        .map(|line| line.chars().skip(COLUMN).collect())
        .collect()
}

#[test]
fn signs_and_previews_json_args_as_typed() {
    let args = format!(r#"{{"to": "bob.near", "amount":{U128_MAX}, "ids":[], "to":"\u0061"}}"#);
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), &args).unwrap();

    for (args_type, value) in [
        ("json-args", args.as_str()),
        ("file-args", file.path().to_str().unwrap()),
    ] {
        let output = call_function(args_type, value);
        assert!(output.status.success(), "{args_type}: {output:?}");
        assert_eq!(args_to_sign(&output), args, "{args_type}");
        assert_eq!(
            previewed_args(&output),
            [
                "{",
                r#"  "to": "bob.near","#,
                &format!(r#"  "amount": {U128_MAX},"#),
                r#"  "ids": [],"#,
                r#"  "to": "\u0061""#,
                "}",
            ],
            "{args_type}"
        );
    }
}

#[test]
fn rejects_invalid_json_args() {
    for args in [
        "",
        " ",
        "{bad",
        "{} {}",
        r#"{"a":1,}"#,
        "\u{feff}{}",
        r#"{"a":"\ud800"}"#,
        r#"{"a":1e999}"#,
    ] {
        let output = call_function("json-args", args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(
            stderr.contains("Data not in JSON format!"),
            "{args:?}: {stderr}"
        );
    }
}
