//! Replays LIVE Reflector values (read on-chain 2026-12-07, see Reflector-Oracle-Check.md)
//! through the compiled crowdsale + token Wasm, to show what buyers would receive today.
//! Fix review v2: buy takes min_tokens_out (0 = no floor).
extern crate std;
use ::crowdsale::{Asset, CrowdsaleContractClient, PriceData};
use ::token::TokenContractClient;
use soroban_sdk::{contract, contractimpl, contracttype, testutils::{Address as _, EnvTestConfig, Ledger as _}, token as sac, Address, Env, String};
use std::println;

const TK: &[u8] = include_bytes!("../../target/wasm32v1-none/release/token.wasm");
const CS: &[u8] = include_bytes!("../../target/wasm32v1-none/release/crowdsale.wasm");

#[contracttype] enum K { P, D }
#[contract] pub struct LiveOracle;
#[contractimpl] impl LiveOracle {
    pub fn set(e: Env, price: i128, decimals: u32) { e.storage().instance().set(&K::P, &price); e.storage().instance().set(&K::D, &decimals); }
    pub fn lastprice(e: Env, _a: Asset) -> Option<PriceData> {
        Some(PriceData { price: e.storage().instance().get(&K::P).unwrap(), timestamp: e.ledger().timestamp() - 76 }) // live age was 76 s
    }
    pub fn decimals(e: Env) -> u32 { e.storage().instance().get(&K::D).unwrap() }
}

fn fmt7(x: i128) -> std::string::String { std::format!("{}.{:07}", x / 10_000_000, (x % 10_000_000).abs()) }

#[test]
fn live_reflector_values() {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths();
    e.cost_estimate().budget().reset_unlimited();
    e.ledger().with_mut(|l| l.timestamp = 1_796_662_276); // live mainnet close time
    let owner = Address::generate(&e); let buyer = Address::generate(&e); let treasury = Address::generate(&e);
    let tk_id = e.register(TK, (&owner, &i128::MAX, String::from_str(&e, "SALE"), String::from_str(&e, "SALE"), 7u32, Some(false)));
    let tk = TokenContractClient::new(&e, &tk_id);
    let cs_id = e.register(CS, (&owner, &tk_id, &treasury, Some(false)));
    let cs = CrowdsaleContractClient::new(&e, &cs_id);
    tk.set_minter(&cs_id, &true);
    let t = e.ledger().timestamp();
    cs.open_sale(&t, &(t + 86_400), &1, &1, &i128::MAX, &0); // 1 sale token per 1 unit of the oracle's base currency
    // (label, live price, decimals, amount paid in 7-decimal units, payment value in base currency × 1e7)
    let cases: [(&str, i128, u32, i128); 4] = [
        ("mainnet XLM (Stellar SAC), base USDC", 12_320_114_044_621, 14, 100_0000000),
        ("mainnet USDC (= base asset)",           100_000_000_000_000, 14, 100_0000000),
        ("testnet USDC (Other), base USD",        100_030_819_342_665, 14, 100_0000000),
        ("testnet BTC (Other), base USD",   4_747_999_365_192_631_120, 14, 100_000), // 0.01 BTC
    ];
    println!("| Feed (live value) | Paid | Worth | Tokens received (code) | Correct tokens | Error |");
    println!("|---|---|---|---|---|---|");
    for (label, price, dec, paid) in cases {
        let pay = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
        let oracle = e.register(LiveOracle, ());
        LiveOracleClient::new(&e, &oracle).set(&price, &dec);
        cs.support_asset(&pay, &true);
        cs.set_asset_oracle(&pay, &oracle, &Asset::Stellar(pay.clone()));
        sac::StellarAssetClient::new(&e, &pay).mint(&buyer, &paid);
        let before = tk.balance(&buyer);
        cs.buy(&buyer, &pay, &paid, &0);
        let got = tk.balance(&buyer) - before;
        let correct = paid * price / 10i128.pow(dec); // value in base currency, 7 decimals; 1 token per 1 base unit
        let ratio = got as f64 / correct as f64;
        println!("| {label} ({:.6}) | {} | {} | {} | {} | {} |", price as f64 / 1e14, fmt7(paid), fmt7(correct), fmt7(got), fmt7(correct),
            if (ratio - 1.0).abs() < 1e-9 { "none".into() } else if (ratio - 1.0).abs() < 0.01 { std::format!("{:+.3}%", (ratio - 1.0) * 100.0) } else if ratio > 1.0 { std::format!("{ratio:.1}× too many") } else { std::format!("{:.0}× too few", 1.0 / ratio) });
    }
}
