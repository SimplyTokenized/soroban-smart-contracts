//! Report v1.1 §11.1: the crowdsale upgrade steps, run in order from the LIVE Wasm to the CLI build of 2d72dd1.
//! Live-like settings: 8-decimal token, price 5/1, USDC priced by an oracle, EURC manual 5/1.
//! Setup: see README.md in this folder. Run: cargo test -p crowdsale --test runbook_v2 -- --nocapture
extern crate std;
use ::crowdsale::{Asset, CrowdsaleContractClient, PriceData};
use soroban_sdk::{contract, contractimpl, testutils::{Address as _, Ledger as _}, token as sac, Address, Env, String};
use std::println;
const TK1: &[u8] = include_bytes!("wasm/live/token.wasm");
const CS1: &[u8] = include_bytes!("wasm/live/crowdsale.wasm");
const TK2: &[u8] = include_bytes!("wasm/v2/token.wasm");
const CS2: &[u8] = include_bytes!("wasm/v2/crowdsale.wasm");
#[contract] pub struct Reflector;
#[contractimpl] impl Reflector {
    pub fn lastprice(e: Env, _a: Asset) -> Option<PriceData> { Some(PriceData { price: 100_000_000_000_000, timestamp: e.ledger().timestamp() - 60 }) }
    pub fn decimals(_e: Env) -> u32 { 14 }
}
fn run(num: i128, den: i128, want: i128) {
    let e = Env::default(); e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    e.ledger().with_mut(|l| l.timestamp = 1_796_662_276);
    let (owner, buyer, treasury) = (Address::generate(&e), Address::generate(&e), Address::generate(&e));
    let tk_id = e.register(TK1, (&owner, &50_000_000_000_000i128, String::from_str(&e, "T"), String::from_str(&e, "T"), 8u32, Some(false)));
    let tk = ::token::TokenContractClient::new(&e, &tk_id);
    let cs_id = e.register(CS1, (&owner, &tk_id, &treasury, Some(true))); let cs = CrowdsaleContractClient::new(&e, &cs_id);
    tk.set_minter(&cs_id, &true);
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let eurc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&buyer, &100_0000000);
    let t = e.ledger().timestamp(); cs.open_sale(&(t - 10), &(t + 10_000_000), &5, &1, &50_000_000_000_000, &0);
    cs.support_asset(&usdc, &true); cs.support_asset(&eurc, &true);
    cs.set_asset_oracle(&usdc, &e.register(Reflector, ()), &Asset::Stellar(usdc.clone())); cs.set_asset_rate(&eurc, &5, &1, &7);
    let before = (cs.calculate_tokens(&usdc, &1_0000000), cs.calculate_tokens(&eurc, &1_0000000));

    cs.pause(&owner);                                                                             // step 3
    let h = e.deployer().upload_contract_wasm(CS2); cs.upgrade(&h, &owner);                       // step 4
    let h = e.deployer().upload_contract_wasm(TK2); tk.upgrade(&h, &owner);
    let upgraded = (cs.calculate_tokens(&usdc, &1_0000000), cs.calculate_tokens(&eurc, &1_0000000));
    for a in [&usdc, &eurc] { cs.set_asset_rate(a, &num, &den, &7); }
    let still_oracle = cs.calculate_tokens(&usdc, &1_0000000); // set_asset_rate alone: USDC still uses the oracle and the old sale price
    assert_eq!(still_oracle, 500_000_000);
    cs.set_asset_manual(&usdc);
    let after = (cs.calculate_tokens(&usdc, &1_0000000), cs.calculate_tokens(&eurc, &1_0000000)); // step 5
    assert!(cs.try_buy(&buyer, &usdc, &1_0000000, &0).is_err());                                  // still paused
    cs.unpause(&owner);                                                                           // step 6
    assert!(cs.try_buy(&buyer, &usdc, &1_0000000, &0).is_err());                                  // not whitelisted yet
    cs.set_whitelist(&buyer, &true); cs.buy(&buyer, &usdc, &1_0000000, &want);
    println!("rate {num}/{den}: quotes for 1 USDC, 1 EURC: live {before:?}, upgraded {upgraded:?}, rates set {after:?}; buyer received {}", tk.balance(&buyer));
    assert_eq!(after, (want, want)); assert_eq!(tk.balance(&buyer), want); assert_eq!(sac::Client::new(&e, &usdc).balance(&treasury), 1_0000000);
}
#[test] fn runbook_five_tokens_per_usdc() { run(5, 1, 500_000_000); }
#[test] fn runbook_half_token_per_usdc() { run(1, 2, 50_000_000); }
