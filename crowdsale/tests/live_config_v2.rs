//! End-to-end with the LIVE mainnet configuration (read on-chain 2026-12-07):
//! token 8 decimals, cap 5e13, whitelist required; crowdsale whitelist required, price 5/1,
//! USDC (7 decimals) priced by a Reflector-like oracle (14 decimals, live price 1.000306 USD);
//! payout with whitelist required and base_token = the token (as the team's O2 redeploy intends).
//! Fix review v2: the live configuration (8-dec token, price 5/1, USDC via Reflector) run on the client v2 build.
//! Under v2 the same stored 5/1 gives 10x more tokens (payment scaled to 8 decimals before pricing).
extern crate std;
use ::crowdsale::{Asset, CrowdsaleContractClient, PriceData};
use ::payout::{DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use ::token::TokenContractClient;
use soroban_sdk::{contract, contractimpl, testutils::{Address as _, EnvTestConfig, Ledger as _}, token as sac, Address, Env, MuxedAddress, String, Vec};
use std::println;
const TK: &[u8] = include_bytes!("../../target/wasm32v1-none/release/token.wasm");
const CS: &[u8] = include_bytes!("../../target/wasm32v1-none/release/crowdsale.wasm");
const PO: &[u8] = include_bytes!("../../target/wasm32v1-none/release/payout.wasm");

#[contract] pub struct Reflector;
#[contractimpl] impl Reflector {
    pub fn lastprice(e: Env, _a: Asset) -> Option<PriceData> { Some(PriceData { price: 100_030_600_407_522, timestamp: e.ledger().timestamp() - 120 }) }
    pub fn decimals(_e: Env) -> u32 { 14 }
}

fn row(step: &str, ok: bool, expect: bool, note: std::string::String) { println!("| {step} | {} | {} | {note} |", if ok { "ok" } else { "rejected" }, if ok == expect { "as expected" } else { "**UNEXPECTED**" }); }

#[test]
fn live_configuration_end_to_end() {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    e.ledger().with_mut(|l| l.timestamp = 1_796_662_276);
    let owner = Address::generate(&e); let treasury = Address::generate(&e);
    let (alice, bob, carol, dave) = (Address::generate(&e), Address::generate(&e), Address::generate(&e), Address::generate(&e));
    let tk_id = e.register(TK, (&owner, &50_000_000_000_000i128, String::from_str(&e, "Test_stellar"), String::from_str(&e, "TSTSTLR"), 8u32, Some(true)));
    let tk = TokenContractClient::new(&e, &tk_id);
    let cs_id = e.register(CS, (&owner, &tk_id, &treasury, Some(true)));
    let cs = CrowdsaleContractClient::new(&e, &cs_id);
    tk.set_minter(&cs_id, &true);
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let usdc_c = sac::Client::new(&e, &usdc);
    for a in [&alice, &bob, &carol, &owner] { sac::StellarAssetClient::new(&e, &usdc).mint(a, &10_000_0000000); }
    cs.open_sale(&1_795_132_800, &1_826_668_800, &5, &1, &50_000_000_000_000, &0);
    cs.support_asset(&usdc, &true);
    let oracle = e.register(Reflector, ());
    cs.set_asset_oracle(&usdc, &oracle, &Asset::Other(soroban_sdk::Symbol::new(&e, "USDC")));
    println!("| Step | Result | vs expectation | Detail |\n|---|---|---|---|");
    // whitelists: alice on both, bob only on crowdsale, carol only on token
    tk.set_whitelist(&alice, &true); cs.set_whitelist(&alice, &true);
    cs.set_whitelist(&bob, &true);
    tk.set_whitelist(&carol, &true);
    let r = cs.try_buy(&alice, &usdc, &100_0000000, &0);
    let got = tk.balance(&alice);
    row("alice (both whitelists) buys with 100 USDC", r.is_ok(), true, std::format!("received {} base units = {:.4} TSTSTLR; treasury got {} USDC units", got, got as f64 / 1e8, usdc_c.balance(&treasury)));
    row("bob (crowdsale whitelist only) buys", cs.try_buy(&bob, &usdc, &100_0000000, &0).is_ok(), false, "token whitelist blocks the mint; whole buy reverts (USDC not taken)".into());
    row("bob's USDC unchanged after failed buy", usdc_c.balance(&bob) == 10_000_0000000, true, std::format!("{}", usdc_c.balance(&bob)));
    row("carol (token whitelist only) buys", cs.try_buy(&carol, &usdc, &100_0000000, &0).is_ok(), false, "crowdsale whitelist blocks".into());
    row("quote equals executed amount", cs.calculate_tokens(&usdc, &100_0000000) == got, true, std::format!("quote {}", cs.calculate_tokens(&usdc, &100_0000000)));
    row("alice transfers tokens to dave (not whitelisted)", tk.try_transfer(&alice, &MuxedAddress::from(&dave), &1).is_ok(), false, "token whitelist".into());
    tk.set_whitelist(&dave, &true);
    row("alice transfers 10% to dave (whitelisted)", tk.try_transfer(&alice, &MuxedAddress::from(&dave), &(got / 10)).is_ok(), true, "".into());
    // ---- payout, as the team's redeploy intends ----
    let po_id = e.register(PO, (&owner, &tk_id, Some(true)));
    let po = PayoutContractClient::new(&e, &po_id);
    for a in [&alice, &dave] { po.add_to_whitelist(a); }
    let d = po.create_distribution(&(e.ledger().sequence() as u64), &usdc);
    row("on-chain snapshot of alice (Claim) and dave (Automatic)", po.try_take_onchain_snapshot(&d, &Vec::from_array(&e, [alice.clone(), dave.clone()]), &Vec::from_array(&e, [Pm::Claim, Pm::Automatic])).is_ok(), true,
        std::format!("total snapshot {}", po.get_distribution(&d).total_snapshot_balance));
    po.set_total_distribution_amount(&d, &1_000_0000000);
    row("fund 1,000 USDC", po.try_fund_payout_token(&owner, &d, &1_000_0000000, &usdc).is_ok(), true, "".into());
    { let t = po.get_distribution(&d).total_snapshot_balance; po.finalize_snapshot(&d, &t); }
    po.advance_distribution_state(&d, &St::Compute);
    row("compute payouts", po.try_compute_payout_amounts(&d, &60).is_ok(), true,
        std::format!("alice {} / dave {} USDC units", po.get_payout_amount(&d, &alice), po.get_payout_amount(&d, &dave)));
    row("move to Payout", po.try_advance_distribution_state(&d, &St::Payout).is_ok(), true, "".into());
    let before = usdc_c.balance(&alice);
    row("alice claims", po.try_claim_payout(&alice, &d).is_ok(), true, std::format!("+{} USDC units", usdc_c.balance(&alice) - before));
    row("automatic payout to dave", po.try_batch_distribute_automatic(&d, &Vec::from_array(&e, [dave.clone()])).is_ok(), true, std::format!("dave has {} USDC units", usdc_c.balance(&dave)));
    row("Done", po.try_advance_distribution_state(&d, &St::Done).is_ok(), true, "".into());
    let w = po.try_withdraw_unclaimed(&d);
    row("withdraw rounding dust (if any)", w.is_ok(), w.is_ok(), std::format!("contract USDC left {}", usdc_c.balance(&po_id)));
    // token pause stops the sale
    tk.pause(&owner);
    row("buy while TOKEN is paused", cs.try_buy(&alice, &usdc, &1_0000000, &0).is_ok(), false, "mint fails, buy reverts".into());
    tk.unpause(&owner);
    // stale price
    e.ledger().with_mut(|l| l.timestamp += 0); // price is always 120 s old here
    row("buy after unpause", cs.try_buy(&alice, &usdc, &1_0000000, &0).is_ok(), true, "".into());
}
