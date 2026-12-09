use color_eyre::eyre::Context;
use near_crypto::PublicKeyHandle;
use near_primitives::action::GlobalContractIdentifier;
use near_primitives::types::AccountId;
use near_primitives::universal_state_init::{
    RawStateInit, UniversalStateInit, UniversalStateInitV1,
};
use std::collections::{BTreeMap, BTreeSet};

pub fn parse_borsh_universal_state_init(
    bytes: &[u8],
) -> color_eyre::eyre::Result<UniversalStateInit> {
    let raw = RawStateInit(bytes.to_vec());
    UniversalStateInit::from_raw_strict(&raw).map_err(|err| {
        color_eyre::eyre::eyre!("Failed to borsh-deserialize universal state init: {err}")
    })
}

pub fn parse_json_universal_state_init(
    input: &str,
) -> color_eyre::eyre::Result<UniversalStateInit> {
    serde_json::from_str::<UniversalStateInit>(input)
        .wrap_err("Failed to parse JSON-serialized UniversalStateInit")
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
    }
}
