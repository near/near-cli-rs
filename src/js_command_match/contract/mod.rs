pub mod call;
pub mod deploy;
pub mod storage;
pub mod view;

/// Formats gas units as an exact Tgas amount. `NearGas::as_tgas` drops the fraction and its
/// `Display` rounds up, so neither preserves the amount.
fn format_exact_tgas(gas: u64) -> String {
    const ONE_TGAS: u64 = near_gas::NearGas::from_tgas(1).as_gas();

    let tgas = format!("{}.{:012}", gas / ONE_TGAS, gas % ONE_TGAS);
    format!("{} Tgas", tgas.trim_end_matches('0').trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::super::JsCmd;
    use clap::Parser;

    #[test]
    fn prepaid_gas_round_trips() {
        for gas in [
            0,
            1,
            999_999_999_999,
            1_000_000_000_000,
            1_000_000_000_001,
            2_500_000_000_000,
            300_000_000_000_001,
            1_000_000_000_000_001,
            u64::MAX,
        ] {
            for input in [
                format!("near call contract.testnet new --useAccount bob.testnet --gas {gas}"),
                format!(
                    "near deploy contract.testnet contract.wasm --initFunction new --initGas {gas}"
                ),
            ] {
                let command = JsCmd::parse_from(input.split_whitespace()).rust_command_generation();
                let position = command
                    .iter()
                    .position(|arg| arg == "prepaid-gas")
                    .expect("prepaid-gas must be present");
                let prepaid_gas: crate::common::NearGas = command[position + 1]
                    .parse()
                    .expect("prepaid gas must be accepted by the parser");
                assert_eq!(prepaid_gas.as_gas(), gas, "{input}");
            }
        }
    }
}
