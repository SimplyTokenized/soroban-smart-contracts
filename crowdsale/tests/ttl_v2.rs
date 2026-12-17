//! Storage expiry (TTL) with mainnet's settings: min persistent TTL 2,073,600 ledgers (~120 days),
//! max 3,110,400. Ledgers ~5 s => 17,280 ledgers/day. The test environment reports access to an
//! expired (archived) entry as an error; on mainnet such entries are restored automatically when a
//! transaction includes them (protocol 23+), for an extra fee. So "FAILS" below means
//! "needs a restore (extra fee and a restore-aware client)", not "data lost".
//! Fix review v2: adapted to the v2 API (explicit USDC rate, finalize_snapshot, compute count, min_tokens_out).
//! v2 rate meaning: tokens = (payment scaled to the 8-decimal token) * 1/2 = the same 5 base units per USDC base unit as v1.
//! v3 (L-06 re-fix): every touched entry renews to max TTL, so the payout-claim
//! column now survives past the ~day-120 boundary that failed under v2.
extern crate std;
use ::crowdsale::CrowdsaleContractClient;
use ::payout::{DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use ::token::TokenContractClient;
use soroban_sdk::{testutils::{Address as _, Deployer as _, EnvTestConfig, Ledger as _}, token as sac, Address, Env, MuxedAddress, String, Vec};
use std::println;
const TK: &[u8] = include_bytes!("../../target/wasm32v1-none/release/token.wasm");
const CS: &[u8] = include_bytes!("../../target/wasm32v1-none/release/crowdsale.wasm");
const PO: &[u8] = include_bytes!("../../target/wasm32v1-none/release/payout.wasm");
const DAY: u32 = 17_280;

fn ok<T, E>(r: &Result<T, E>) -> &'static str { if r.is_ok() { "ok" } else { "**FAILS**" } }

struct W { e: Env, tk: Address, cs: Address, po: Address, usdc: Address, buyer: Address, inv: Address, d: u64 }

fn setup() -> W {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    e.ledger().with_mut(|l| { l.sequence_number = 1_000; l.timestamp = 1_000_000; l.min_persistent_entry_ttl = 2_073_600; l.min_temp_entry_ttl = 17_280; l.max_entry_ttl = 3_110_400; });
    let owner = Address::generate(&e); let buyer = Address::generate(&e); let treasury = Address::generate(&e); let inv = Address::generate(&e);
    let tk_id = e.register(TK, (&owner, &50_000_000_000_000i128, String::from_str(&e, "T"), String::from_str(&e, "T"), 8u32, Some(true)));
    let tk = TokenContractClient::new(&e, &tk_id);
    let cs_id = e.register(CS, (&owner, &tk_id, &treasury, Some(true)));
    let cs = CrowdsaleContractClient::new(&e, &cs_id);
    tk.set_minter(&cs_id, &true);
    for a in [&buyer, &inv, &treasury] { tk.set_whitelist(a, &true); }
    cs.set_whitelist(&buyer, &true);
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&buyer, &1_000_000_0000000);
    sac::StellarAssetClient::new(&e, &usdc).mint(&owner, &1_000_000_0000000);
    cs.open_sale(&0, &(1_000_000 + 400 * 86_400), &5, &1, &50_000_000_000_000, &0);
    cs.support_asset(&usdc, &true);
    cs.set_asset_rate(&usdc, &1, &2, &7); // v2: no global-price fallback (L-15)
    cs.buy(&buyer, &usdc, &10_0000000, &0);
    tk.mint(&owner, &inv, &1_000);
    let po_id = e.register(PO, (&owner, &tk_id, Some(true)));
    let po = PayoutContractClient::new(&e, &po_id);
    po.add_to_whitelist(&inv);
    let d = po.create_distribution(&(e.ledger().sequence() as u64), &usdc);
    po.take_onchain_snapshot(&d, &Vec::from_array(&e, [inv.clone()]), &Vec::from_array(&e, [Pm::Claim]));
    po.set_total_distribution_amount(&d, &500); po.fund_payout_token(&owner, &d, &500, &usdc);
    po.finalize_snapshot(&d, &1_000);
    po.advance_distribution_state(&d, &St::Compute); po.compute_payout_amounts(&d, &60); po.advance_distribution_state(&d, &St::Payout);
    W { e, tk: tk_id, cs: cs_id, po: po_id, usdc, buyer, inv, d }
}

fn jump(e: &Env, to_day: u32) { e.ledger().with_mut(|l| { let t = 1_000 + to_day * DAY; l.timestamp += ((t - l.sequence_number) as u64) * 5; l.sequence_number = t; }); }

fn check(w: &W) -> [&'static str; 3] {
    let e = &w.e;
    let tk = TokenContractClient::new(e, &w.tk); let cs = CrowdsaleContractClient::new(e, &w.cs); let po = PayoutContractClient::new(e, &w.po);
    [ok(&tk.try_transfer(&w.buyer, &MuxedAddress::from(&w.inv), &1)), ok(&cs.try_buy(&w.buyer, &w.usdc, &1_0000000, &0)), ok(&po.try_claim_payout(&w.inv, &w.d))]
}

#[test]
fn ttl_expiry_mainnet_settings() {
    println!("\n### No activity between setup and the check (fresh deployment per row)\n");
    println!("| Day | token transfer | crowdsale buy | payout claim (owed since day 0) |\n|---|---|---|---|");
    for day in [30u32, 90, 119, 121, 150, 181, 240] { let w = setup(); jump(&w.e, day); let r = check(&w); println!("| {day} | {} | {} | {} |", r[0], r[1], r[2]); }
    println!("\n### Active sale: one buy every 30 days; resources of each buy vs mainnet per-transaction limits\n");
    println!("| Day | buy ok (limits off) | write bytes (limit 132,096) | disk-read bytes (limit 200,000) | Within mainnet limits? |\n|---|---|---|---|---|");
    let w = setup();
    let cs = CrowdsaleContractClient::new(&w.e, &w.cs);
    w.e.cost_estimate().disable_resource_limits();
    for day in (30u32..=270).step_by(30) {
        jump(&w.e, day);
        let r = cs.try_buy(&w.buyer, &w.usdc, &1_0000000, &0);
        let res = w.e.cost_estimate().resources();
        let within = res.write_bytes <= 132_096 && res.disk_read_bytes <= 200_000;
        println!("| {day} | {} | {} | {} | {} |", ok(&r), res.write_bytes, res.disk_read_bytes, if within { "yes" } else { "**NO: fails on mainnet**" });
    }
}

#[test]
fn ttl_diagnostics() {
    let w = setup();
    let e = &w.e;
    let show = |label: &str| {
        let seq = e.ledger().sequence();
        let f = |id: &Address| (e.deployer().get_contract_instance_ttl(id), e.deployer().get_contract_code_ttl(id));
        let (ti, tc) = f(&w.tk); let (ci, cc) = f(&w.cs); let (pi, pc) = f(&w.po);
        println!("{label}: seq {seq} | TTL left (ledgers): token inst {ti} code {tc} | crowdsale inst {ci} code {cc} | payout inst {pi} code {pc}");
    };
    show("after setup");
    let cs = CrowdsaleContractClient::new(e, &w.cs);
    jump(e, 60); let r = cs.try_buy(&w.buyer, &w.usdc, &1_0000000, &0); println!("day 60 buy ok? {}", r.is_ok()); show("day 60 after buy");
    jump(e, 121);
    e.cost_estimate().disable_resource_limits();
    let r = cs.try_buy(&w.buyer, &w.usdc, &1_0000000, &0);
    let res = e.cost_estimate().resources();
    println!("day 121 buy ok? {}  write_bytes={} disk_read_bytes={} write_entries={} restored? see TTLs", r.is_ok(), res.write_bytes, res.disk_read_bytes, res.write_entries);
    show("day 121 after buy");
}
