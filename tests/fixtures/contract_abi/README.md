# Contract ABI fixtures

These are synthetic ABIs served as `__contract_abi` by the mock RPC in
[`tests/contract_abi.rs`](../../contract_abi.rs). They describe made-up contracts, not output of a cargo-near build.

- `*.min.json` is the embedded form. cargo-near embeds compact JSON.
- `*.json` is the file that `near contract download-abi` should save.

`v04` is a hand-written ABI 0.4 contract that uses modifiers, docs, callbacks, Borsh parameters
and nested definitions. It was round-tripped through `near-abi` 0.4.4, so its bytes are what
near-abi serializes. `v04.min.json` is `serde_json::to_vec` output, the form cargo-near embeds.
`v04.json` is byte-identical to the file the v0.32.0 release saves for that contract.

`v05_mixed` follows the ABI 0.5 shape proposed in
[near/near-abi-rs#45](https://github.com/near/near-abi-rs/issues/45). It has a named-argument
method and a whole-body (`#[args]`) method that uses `params.body_schema`. That proposal is not
implemented yet. Once near-abi and cargo-near produce 0.5, replace this file with real cargo-near
output.
