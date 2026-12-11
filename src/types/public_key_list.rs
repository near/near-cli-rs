use interactive_clap::ToCli;

#[derive(Debug, Clone)]
pub struct PublicKeyList(Vec<near_crypto::PublicKey>);

impl std::fmt::Display for PublicKeyList {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let keys: Vec<String> = self.0.iter().map(|key| key.to_string()).collect();
        write!(f, "{}", keys.join(","))
    }
}

impl std::str::FromStr for PublicKeyList {
    type Err = color_eyre::eyre::ErrReport;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let keys: Vec<near_crypto::PublicKey> = s
            .split(',')
            .map(|str| str.trim().parse())
            .collect::<Result<Vec<near_crypto::PublicKey>, _>>()?;
        Ok(Self(keys))
    }
}

impl From<PublicKeyList> for Vec<near_crypto::PublicKey> {
    fn from(item: PublicKeyList) -> Self {
        item.0
    }
}

impl From<Vec<near_crypto::PublicKey>> for PublicKeyList {
    fn from(item: Vec<near_crypto::PublicKey>) -> Self {
        Self(item)
    }
}

impl ToCli for PublicKeyList {
    type CliVariant = PublicKeyList;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKeyHandleList(pub std::collections::BTreeSet<near_crypto::PublicKeyHandle>);

impl std::fmt::Display for PublicKeyHandleList {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let keys: Vec<String> = self.0.iter().map(ToString::to_string).collect();
        write!(f, "{}", keys.join(","))
    }
}

impl std::str::FromStr for PublicKeyHandleList {
    type Err = color_eyre::eyre::ErrReport;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            color_eyre::eyre::bail!("Access keys list must not be empty");
        }
        let keys = trimmed
            .split(',')
            .map(|item| {
                let item = item.trim();
                if item.is_empty() {
                    color_eyre::eyre::bail!("Access keys list contains an empty entry");
                }
                item.parse::<crate::types::public_key::PublicKeyOrKeyHandle>()
                    .map(|key| key.0)
                    .map_err(color_eyre::eyre::ErrReport::from)
            })
            .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
        Ok(Self(keys))
    }
}

impl From<PublicKeyHandleList> for std::collections::BTreeSet<near_crypto::PublicKeyHandle> {
    fn from(item: PublicKeyHandleList) -> Self {
        item.0
    }
}

impl From<std::collections::BTreeSet<near_crypto::PublicKeyHandle>> for PublicKeyHandleList {
    fn from(item: std::collections::BTreeSet<near_crypto::PublicKeyHandle>) -> Self {
        Self(item)
    }
}

impl ToCli for PublicKeyHandleList {
    type CliVariant = PublicKeyHandleList;
}

#[cfg(test)]
mod tests {
    use super::PublicKeyHandleList;

    #[test]
    fn parses_mixed_full_keys_and_handles() {
        let ed = near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "a").public_key();
        let mldsa =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::MLDSA65, "b").public_key();
        let mldsa_handle = near_crypto::PublicKeyHandle::from(&mldsa);
        let input = format!("{ed}, {mldsa}");
        let parsed: PublicKeyHandleList = input.parse().unwrap();
        assert_eq!(parsed.0.len(), 2);
        assert!(parsed.0.contains(&near_crypto::PublicKeyHandle::from(&ed)));
        assert!(parsed.0.contains(&mldsa_handle));

        let roundtrip: PublicKeyHandleList = parsed.to_string().parse().unwrap();
        assert_eq!(roundtrip, parsed);
    }

    #[test]
    fn rejects_empty_input_and_empty_segments() {
        assert!("".parse::<PublicKeyHandleList>().is_err());
        assert!("   ".parse::<PublicKeyHandleList>().is_err());
        let ed = near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "a").public_key();
        assert!(format!("{ed},").parse::<PublicKeyHandleList>().is_err());
        assert!(format!(",{ed}").parse::<PublicKeyHandleList>().is_err());
    }
}
