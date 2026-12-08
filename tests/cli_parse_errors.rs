#![cfg(unix)]

use std::process::Command;

fn near_error(args: &[&str]) -> String {
    let temp = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_near"))
        .args(args)
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("XDG_CONFIG_HOME", temp.path())
        .env("PATH", temp.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn native_mode_flags_do_not_hide_invalid_transaction_values() {
    for flag in ["--quiet", "--offline", "--teach-me"] {
        let error = near_error(&[flag, "transaction", "print-transaction", "signed", "###"]);
        assert!(
            error.contains("base64 transaction sequence is invalid"),
            "{error}"
        );
    }
}

#[test]
fn unknown_command_with_a_mode_flag_uses_the_extension_diagnostic() {
    let error = near_error(&["--quiet", "unknown-subcommand-for-test"]);
    assert!(
        error.contains("unknown-subcommand-for-test command or near-unknown-subcommand-for-test extension does not exist"),
        "{error}"
    );
}

#[test]
fn leading_mode_flags_launch_the_extension_with_its_arguments() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let extension = temp.path().join("near-extension-for-test");
    std::fs::write(&extension, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
    std::fs::set_permissions(&extension, std::fs::Permissions::from_mode(0o755)).unwrap();

    for flags in [
        &["--quiet"][..],
        &["--offline"],
        &["--teach-me"],
        &["--offline", "--quiet"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_near"))
            .args(flags)
            .args(["extension-for-test", "--quiet", "first", "two words"])
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", temp.path())
            .env("PATH", temp.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{flags:?}: {output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "--quiet\nfirst\ntwo words\n",
            "{flags:?}"
        );
    }
}

#[test]
fn legacy_commands_rejecting_a_mode_flag_do_not_launch_an_extension() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    for name in ["send", "send-near"] {
        let extension = temp.path().join(format!("near-{name}"));
        std::fs::write(&extension, "#!/bin/sh\necho extension-ran\n").unwrap();
        std::fs::set_permissions(&extension, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    for args in [
        &["send", "alice.testnet", "bob.testnet", "1", "--quiet"][..],
        &[
            "send-near",
            "alice.testnet",
            "bob.testnet",
            "1",
            "--offline",
        ],
        &["--quiet", "send", "alice.testnet", "bob.testnet", "1"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_near"))
            .args(args)
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", temp.path())
            .env("PATH", temp.path())
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("unexpected argument"), "{args:?}: {error}");
    }
}
