# Contract ABI fixtures

These ABIs are served as `__contract_abi` by the mock RPC in
[`tests/contract_abi.rs`](../../contract_abi.rs). They describe made-up contracts.

- `*.min.json` is the embedded form. cargo-near embeds compact JSON.
- `*.json` is the file that `near contract download-abi` should save.

`v04` is a hand-written ABI 0.4 contract that uses modifiers, docs, callbacks, Borsh parameters
and nested definitions. It was round-tripped through `near-abi` 0.4.4, so its bytes are what
near-abi serializes. `v04.min.json` is `serde_json::to_vec` output, the form cargo-near embeds.
`v04.json` is byte-identical to the file the v0.32.0 release saves for that contract.

`v05_mixed` is the ABI that cargo-near embedded in a small test contract, built with near-sdk 5.33.0,
cargo-near-build 0.11.5 and the unreleased near-abi from
[near/near-abi-rs#47](https://github.com/near/near-abi-rs/pull/47) at `4a392de`, merged with near-abi 0.4.6.
It has named-argument methods and a whole-body method, `execute`, that uses `params.body_schema`.
near-sdk has no `#[args]` macro yet, so the contract registers the ABI entry for `execute` by hand.
Regenerate it once near-abi, near-sdk and cargo-near release ABI 0.5.
