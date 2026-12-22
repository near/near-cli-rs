use borsh::BorshDeserialize;
use color_eyre::owo_colors::OwoColorize;
use near_crypto::PublicKeyHandle;
use near_primitives::action::GlobalContractIdentifier;
use near_primitives::deterministic_account_id::{
    DeterministicAccountStateInit, DeterministicAccountStateInitV1,
};
use near_primitives::types::AccountId;
use near_primitives::universal_state_init::{
    RawStateInit, UniversalStateInit, UniversalStateInitV1,
};
use serde_with::{base64::Base64, serde_as};
use std::collections::{BTreeMap, BTreeSet};

const LEGACY_STATE_INIT_MIGRATION_HINT: &str = "Hint: this payload looks like a legacy deterministic StateInit (NEP-616 / `0s`). \
`state-init` now expects UniversalStateInit (NEP-655 / `0u`). \
Use the deprecated `deterministic-state-init` command to work with legacy `0s` payloads.";

// Strict CLI deserializers reject typos such as `accessKeys` instead of silently
// dropping unknown fields via `UniversalStateInitV1`'s serde defaults and deriving
// an unintended account ID.
#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum StrictUniversalStateInit {
    V1(StrictUniversalStateInitV1),
}

#[serde_as]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictUniversalStateInitV1 {
    #[serde(default)]
    code: Option<GlobalContractIdentifier>,
    #[serde_as(as = "BTreeMap<Base64, Base64>")]
    #[serde(default)]
    data: BTreeMap<Vec<u8>, Vec<u8>>,
    #[serde(default)]
    access_keys: BTreeSet<PublicKeyHandle>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
enum StrictDeterministicAccountStateInit {
    V1(StrictDeterministicAccountStateInitV1),
}

#[serde_as]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictDeterministicAccountStateInitV1 {
    code: GlobalContractIdentifier,
    #[serde_as(as = "BTreeMap<Base64, Base64>")]
    data: BTreeMap<Vec<u8>, Vec<u8>>,
}

pub fn warn_deprecated_deterministic_state_init(
    verbosity: crate::Verbosity,
    deprecated_cmd: &str,
    replacement_cmd: &str,
) {
    if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe = verbosity {
        let message = format!(
            "Warning: `{deprecated_cmd}` (legacy NEP-616 `0s` DeterministicStateInit) is deprecated and may be removed in a future release. Use `{replacement_cmd}` (NEP-655 `0u` UniversalStateInit) for new accounts."
        );
        eprintln!("\n{}\n", message.yellow());
    }
}

pub fn parse_borsh_universal_state_init(
    bytes: &[u8],
) -> color_eyre::eyre::Result<UniversalStateInit> {
    let raw = RawStateInit(bytes.to_vec());
    UniversalStateInit::from_raw_strict(&raw).map_err(|err| {
        if DeterministicAccountStateInit::try_from_slice(bytes).is_ok() {
            color_eyre::eyre::eyre!(
                "Failed to borsh-deserialize universal state init: {err}\n{LEGACY_STATE_INIT_MIGRATION_HINT}"
            )
        } else {
            color_eyre::eyre::eyre!("Failed to borsh-deserialize universal state init: {err}")
        }
    })
}

pub fn parse_json_deterministic_state_init(
    input: &str,
) -> color_eyre::eyre::Result<DeterministicAccountStateInit> {
    serde_json::from_str::<StrictDeterministicAccountStateInit>(input)
        .map(|StrictDeterministicAccountStateInit::V1(v1)| {
            DeterministicAccountStateInit::V1(DeterministicAccountStateInitV1 {
                code: v1.code,
                data: v1.data,
            })
        })
        .map_err(|err| color_eyre::eyre::eyre!("Failed to parse JSON-serialized StateInit: {err}"))
}

pub fn parse_json_universal_state_init(
    input: &str,
) -> color_eyre::eyre::Result<UniversalStateInit> {
    serde_json::from_str::<StrictUniversalStateInit>(input)
        .map(|StrictUniversalStateInit::V1(v1)| {
            UniversalStateInit::V1(UniversalStateInitV1 {
                code: v1.code,
                data: v1.data,
                access_keys: v1.access_keys,
            })
        })
        .map_err(|err| {
            if serde_json::from_str::<StrictDeterministicAccountStateInit>(input).is_ok() {
                color_eyre::eyre::eyre!(
                    "Failed to parse JSON-serialized UniversalStateInit: {err}\n{LEGACY_STATE_INIT_MIGRATION_HINT}"
                )
            } else {
                color_eyre::eyre::eyre!("Failed to parse JSON-serialized UniversalStateInit: {err}")
            }
        })
}

pub fn build_universal_state_init(
    code: Option<GlobalContractIdentifier>,
    data: BTreeMap<Vec<u8>, Vec<u8>>,
    access_keys: impl IntoIterator<Item = PublicKeyHandle>,
) -> UniversalStateInit {
    UniversalStateInit::V1(UniversalStateInitV1 {
        code,
        data,
        access_keys: access_keys.into_iter().collect::<BTreeSet<_>>(),
    })
}

pub fn build_key_only_universal_state_init(
    public_key: impl Into<PublicKeyHandle>,
) -> UniversalStateInit {
    build_universal_state_init(None, BTreeMap::new(), [public_key.into()])
}

pub fn derive_universal_account_id(state_init: &UniversalStateInit) -> AccountId {
    near_primitives::utils::derive_universal_account_id(&state_init.to_raw())
}

#[cfg(test)]
mod tests {
    use super::*;
    use near_crypto::MlDsa65PublicKeyHandle;
    use near_primitives::hash::CryptoHash;

    #[test]
    fn key_only_derivation_matches_known_answer_vector() {
        let state_init = build_key_only_universal_state_init(PublicKeyHandle::MlDsa65(
            MlDsa65PublicKeyHandle([0x11; 32]),
        ));
        assert_eq!(
            derive_universal_account_id(&state_init).as_str(),
            "0ux8te7g99f9kqzdtp9h4qnwt9aczpgayymmtbdc50w199rcw3at1g"
        );
    }

    #[test]
    fn contract_derivation_matches_known_answer_vector() {
        let state_init = build_universal_state_init(
            Some(GlobalContractIdentifier::CodeHash(CryptoHash([0x22; 32]))),
            BTreeMap::from([(b"key".to_vec(), b"value".to_vec())]),
            [],
        );
        assert_eq!(
            derive_universal_account_id(&state_init).as_str(),
            "0uzvdgbyea2rd8ywx0kw3cg4vc0ez1x5fc2gyks4fdz9ae0xxvzan0"
        );
    }

    #[test]
    fn parse_borsh_strict_rejects_malformed_and_non_canonical() {
        assert!(parse_borsh_universal_state_init(&[]).is_err());

        // Unsorted storage keys: "b" before "aa".
        let non_canonical =
            hex::decode("0000020000000100000062000000000200000061610000000000000000").unwrap();
        let err = parse_borsh_universal_state_init(&non_canonical).unwrap_err();
        assert!(err.to_string().contains("canonical"), "{err}");
        assert!(
            !err.to_string().contains("deterministic-state-init"),
            "{err}"
        );

        let valid = build_key_only_universal_state_init(PublicKeyHandle::MlDsa65(
            MlDsa65PublicKeyHandle([0x11; 32]),
        ));
        assert_eq!(
            parse_borsh_universal_state_init(&valid.to_raw().0).unwrap(),
            valid
        );
    }

    #[test]
    fn parse_json_roundtrips() {
        let state_init = build_universal_state_init(
            Some(GlobalContractIdentifier::AccountId(
                "code.near".parse().unwrap(),
            )),
            BTreeMap::from([(vec![0, 1, 2], vec![3, 4, 5])]),
            [PublicKeyHandle::MlDsa65(MlDsa65PublicKeyHandle([0x11; 32]))],
        );
        let json = serde_json::to_string(&state_init).unwrap();
        assert_eq!(parse_json_universal_state_init(&json).unwrap(), state_init);

        // Empty and explicit-default V1 payloads remain valid.
        let empty = build_universal_state_init(None, BTreeMap::new(), []);
        assert_eq!(
            parse_json_universal_state_init(r#"{"v1":{}}"#).unwrap(),
            empty
        );
        assert_eq!(
            parse_json_universal_state_init(r#"{"v1":{"code":null,"data":{},"access_keys":[]}}"#)
                .unwrap(),
            empty
        );

        let bad_err =
            parse_json_universal_state_init(r#"{"v1":{"code":"not-a-contract"}}"#).unwrap_err();
        assert!(
            !bad_err.to_string().contains("deterministic-state-init"),
            "{bad_err}"
        );

        // Unknown fields (e.g. camelCase `accessKeys`) must fail rather than silently dropping keys.
        let typo_err = parse_json_universal_state_init(
            r#"{"v1":{"accessKeys":["ed25519:GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB"]}}"#,
        )
        .unwrap_err();
        assert!(typo_err.to_string().contains("accessKeys"), "{typo_err}");
        assert!(
            !typo_err.to_string().contains("deterministic-state-init"),
            "{typo_err}"
        );

        // Mis-cased uppercase `V1` that carries `access_keys` is NOT a legacy 0s payload:
        // neither the universal migration hint nor the legacy parser may accept/drop `access_keys`.
        let miscased_universal = r#"{"V1":{"code":{"hash":"3JF3sEqM796hk5WFqA6EtmEwJQ9quALszsfJyvXNQKy3"},"data":{},"access_keys":["ed25519:GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB"]}}"#;
        let miscased_err = parse_json_universal_state_init(miscased_universal).unwrap_err();
        assert!(
            !miscased_err
                .to_string()
                .contains("deterministic-state-init"),
            "unexpected legacy hint on payload with access_keys: {miscased_err}"
        );
        let legacy_err = parse_json_deterministic_state_init(miscased_universal).unwrap_err();
        assert!(
            legacy_err.to_string().contains("access_keys"),
            "{legacy_err}"
        );
    }

    #[test]
    fn legacy_deterministic_payloads_produce_migration_hint() {
        use near_primitives::deterministic_account_id::DeterministicAccountStateInitV1;

        let cases = [
            DeterministicAccountStateInit::V1(DeterministicAccountStateInitV1 {
                code: GlobalContractIdentifier::CodeHash(CryptoHash([0u8; 32])),
                data: BTreeMap::new(),
            }),
            DeterministicAccountStateInit::V1(DeterministicAccountStateInitV1 {
                code: GlobalContractIdentifier::CodeHash(CryptoHash([0x22; 32])),
                data: BTreeMap::from([(vec![0, 1, 2], vec![3, 4, 5])]),
            }),
            DeterministicAccountStateInit::V1(DeterministicAccountStateInitV1 {
                code: GlobalContractIdentifier::AccountId("code.near".parse().unwrap()),
                data: BTreeMap::from([(b"key".to_vec(), b"value".to_vec())]),
            }),
        ];

        for legacy in cases {
            let json = serde_json::to_string(&legacy).unwrap();
            let json_err = parse_json_universal_state_init(&json).unwrap_err();
            let json_msg = json_err.to_string();
            assert!(json_msg.contains("NEP-616"), "{json_msg}");
            assert!(json_msg.contains("deterministic-state-init"), "{json_msg}");

            let borsh_bytes = borsh::to_vec(&legacy).unwrap();
            let borsh_err = parse_borsh_universal_state_init(&borsh_bytes).unwrap_err();
            let borsh_msg = borsh_err.to_string();
            assert!(borsh_msg.contains("NEP-616"), "{borsh_msg}");
            assert!(
                borsh_msg.contains("deterministic-state-init"),
                "{borsh_msg}"
            );
        }
    }
}
