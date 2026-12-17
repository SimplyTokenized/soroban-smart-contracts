//! Authorization tests for every state-changing entry point of token, crowdsale and payout.
//! For each call: (1) with NO authorizations it must fail (same state and arguments as step 2, so the
//! only difference is the missing signature; Wasm surfaces the host Auth error as Error(Context, InvalidAction));
//! (2) with authorizations mocked it must succeed, and the set of addresses whose
//! require_auth() was exercised (env.auths()) must equal the expected signer set.
//! Contracts run as compiled Wasm.
//! Fix review (v2, commit 2d72dd1): adapted to the v2 API and extended with the new entry points.
extern crate std;
use ::crowdsale::{Asset, CrowdsaleContractClient, PriceData};
use ::payout::{DistributionMode, DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use ::token::TokenContractClient;
use soroban_sdk::{contract, contractimpl, testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, EnvTestConfig, Ledger as _}, token as sac, Address, Env, MuxedAddress, String, Vec};
use std::{format, println, string::String as S, vec::Vec as SV};

const TK: &[u8] = include_bytes!("../../target/wasm32v1-none/release/token.wasm");
const CS: &[u8] = include_bytes!("../../target/wasm32v1-none/release/crowdsale.wasm");
const PO: &[u8] = include_bytes!("../../target/wasm32v1-none/release/payout.wasm");

#[contract] pub struct Oracle;
#[contractimpl] impl Oracle {
    pub fn lastprice(e: Env, _a: Asset) -> Option<PriceData> { Some(PriceData { price: 10_000_000, timestamp: e.ledger().timestamp() }) }
    pub fn decimals(_e: Env) -> u32 { 7 }
}

struct Report { rows: SV<S>, fails: SV<S> }

fn tree(i: &AuthorizedInvocation) -> S {
    let name = match &i.function { AuthorizedFunction::Contract((_, f, _)) => f.to_string(), _ => "other".into() };
    if i.sub_invocations.is_empty() { name } else { format!("{name}[{}]", i.sub_invocations.iter().map(tree).collect::<SV<_>>().join(",")) }
}

macro_rules! case {
    ($rep:expr, $e:expr, $contract:expr, $name:expr, $labels:expr, [$($signer:expr),*], $call:expr) => {{
        let e: &Env = &$e;
        e.set_auths(&[]);
        let neg = $call;
        let neg_s = format!("{:?}", neg);
        let neg_ok = neg.is_err(); // same state & args as the positive call; only the signatures differ
        e.mock_all_auths();
        let pos = $call;
        let pos_ok = pos.is_ok();
        let auths = e.auths();
        let expected: SV<Address> = SV::from([$($signer.clone()),*]);
        let got: SV<Address> = auths.iter().map(|(a, _)| a.clone()).collect();
        let same = got.len() == expected.len() && expected.iter().all(|x| got.contains(x));
        let label = |a: &Address| -> S { $labels.iter().find(|(x, _): &&(Address, &str)| x == a).map(|(_, n)| n.to_string()).unwrap_or("?".into()) };
        let got_s: SV<S> = auths.iter().map(|(a, i)| format!("{} → {}", label(a), tree(i))).collect();
        let ok = neg_ok && pos_ok && same;
        $rep.rows.push(format!("| {} | `{}` | {} | {} | {} | {} |", $contract, $name,
            if neg_ok { "rejected" } else { "**NOT REJECTED**" },
            if pos_ok { "ok" } else { "**FAILED**" },
            if got_s.is_empty() { "—".into() } else { got_s.join("; ") },
            if ok { "✅" } else { "❌" }));
        if !ok { $rep.fails.push(format!("{} {}: neg={} ({}) pos={} ({:?}) signers={:?}", $contract, $name, neg_ok, neg_s, pos_ok, pos.err(), got_s)); }
    }};
}

#[test]
fn authorization_matrix() {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.cost_estimate().budget().reset_unlimited();
    e.mock_all_auths();
    let owner = Address::generate(&e); let new_owner = Address::generate(&e); let attacker = Address::generate(&e);
    let alice = Address::generate(&e); let bob = Address::generate(&e); let spender = Address::generate(&e);
    let minter = Address::generate(&e); let treasury = Address::generate(&e); let funder = Address::generate(&e);
    let inv1 = Address::generate(&e); let inv2 = Address::generate(&e); let inv3 = Address::generate(&e);
    let labels: SV<(Address, &str)> = SV::from([(owner.clone(), "owner"), (new_owner.clone(), "new_owner"), (attacker.clone(), "attacker"),
        (alice.clone(), "alice"), (bob.clone(), "bob"), (spender.clone(), "spender"), (minter.clone(), "minter"), (treasury.clone(), "treasury"),
        (funder.clone(), "funder"), (inv1.clone(), "inv1"), (inv2.clone(), "inv2"), (inv3.clone(), "inv3")]);
    let mut rep = Report { rows: SV::new(), fails: SV::new() };
    let live = e.ledger().sequence() + 1000;

    // ---------------- TOKEN ----------------
    let tk_id = e.register(TK, (&owner, &1_000_000_000i128, String::from_str(&e, "T"), String::from_str(&e, "T"), 7u32, Some(false)));
    let tk = TokenContractClient::new(&e, &tk_id);
    let tk_hash = e.deployer().upload_contract_wasm(TK);
    case!(rep, e, "token", "set_minter", labels, [owner], tk.try_set_minter(&minter, &true));
    case!(rep, e, "token", "mint (caller = owner)", labels, [owner], tk.try_mint(&owner, &alice, &1_000));
    case!(rep, e, "token", "mint (caller = minter)", labels, [minter], tk.try_mint(&minter, &alice, &1_000));
    { e.mock_all_auths(); let r = tk.try_mint(&attacker, &alice, &1); let ok = r.is_err();
      rep.rows.push(format!("| token | `mint` (caller = attacker, signed, not a minter) | — | {} | role check | {} |", if ok { "rejected" } else { "**ACCEPTED**" }, if ok { "✅" } else { "❌" }));
      if !ok { rep.fails.push("token mint by non-minter accepted".into()); } }
    case!(rep, e, "token", "set_cap", labels, [owner], tk.try_set_cap(&2_000_000_000i128));
    case!(rep, e, "token", "set_whitelist", labels, [owner], tk.try_set_whitelist(&alice, &true));
    case!(rep, e, "token", "set_whitelist_required", labels, [owner], tk.try_set_whitelist_required(&false));
    case!(rep, e, "token", "approve", labels, [alice], tk.try_approve(&alice, &spender, &500, &live));
    case!(rep, e, "token", "transfer", labels, [alice], tk.try_transfer(&alice, &MuxedAddress::from(&bob), &10));
    case!(rep, e, "token", "transfer_from", labels, [spender], tk.try_transfer_from(&spender, &alice, &bob, &10));
    case!(rep, e, "token", "burn", labels, [alice], tk.try_burn(&alice, &10));
    case!(rep, e, "token", "burn_from", labels, [spender], tk.try_burn_from(&spender, &alice, &10));
    case!(rep, e, "token", "pause (caller arg = attacker)", labels, [owner], tk.try_pause(&attacker));
    case!(rep, e, "token", "unpause (caller arg = attacker)", labels, [owner], tk.try_unpause(&attacker));
    case!(rep, e, "token", "upgrade (operator arg = attacker)", labels, [owner], tk.try_upgrade(&tk_hash, &attacker));

    // ---------------- CROWDSALE ----------------
    let cs_id = e.register(CS, (&owner, &tk_id, &treasury, Some(false)));
    let cs = CrowdsaleContractClient::new(&e, &cs_id);
    let cs_hash = e.deployer().upload_contract_wasm(CS);
    e.mock_all_auths(); tk.set_minter(&cs_id, &true);
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&alice, &1_000_000);
    let oracle = e.register(Oracle, ());
    let t0 = e.ledger().timestamp();
    case!(rep, e, "crowdsale", "open_sale", labels, [owner], cs.try_open_sale(&t0, &(t0 + 10_000), &1, &1, &1_000_000_000, &0));
    case!(rep, e, "crowdsale", "support_asset", labels, [owner], cs.try_support_asset(&usdc, &true));
    case!(rep, e, "crowdsale", "set_asset_rate", labels, [owner], cs.try_set_asset_rate(&usdc, &1, &1, &7));
    case!(rep, e, "crowdsale", "set_asset_oracle", labels, [owner], cs.try_set_asset_oracle(&usdc, &oracle, &Asset::Stellar(usdc.clone())));
    case!(rep, e, "crowdsale", "set_asset_manual", labels, [owner], cs.try_set_asset_manual(&usdc));
    case!(rep, e, "crowdsale", "remove_asset_rate", labels, [owner], cs.try_remove_asset_rate(&usdc));
    case!(rep, e, "crowdsale", "set_whitelist", labels, [owner], cs.try_set_whitelist(&alice, &true));
    case!(rep, e, "crowdsale", "set_whitelist_required", labels, [owner], cs.try_set_whitelist_required(&false));
    case!(rep, e, "crowdsale", "set_user_cap", labels, [owner], cs.try_set_user_cap(&alice, &1_000_000));
    case!(rep, e, "crowdsale", "update_treasury", labels, [owner], cs.try_update_treasury(&treasury));
    e.mock_all_auths(); cs.set_asset_rate(&usdc, &1, &1, &7); // v2: no global-price fallback after remove_asset_rate (L-15)
    case!(rep, e, "crowdsale", "buy", labels, [alice], cs.try_buy(&alice, &usdc, &100, &0));
    case!(rep, e, "crowdsale", "pause (caller arg = attacker)", labels, [owner], cs.try_pause(&attacker));
    // v2: reset requires the contract to be paused and takes a reason (L-02)
    case!(rep, e, "crowdsale", "emergency_reset_sale (paused, reason)", labels, [owner], cs.try_emergency_reset_sale(&String::from_str(&e, "test")));
    case!(rep, e, "crowdsale", "unpause (caller arg = attacker)", labels, [owner], cs.try_unpause(&attacker));
    case!(rep, e, "crowdsale", "upgrade (operator arg = attacker)", labels, [owner], cs.try_upgrade(&cs_hash, &attacker));

    // ---------------- PAYOUT ----------------
    let base = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &base).mint(&inv3, &100);
    let ptok = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &ptok).mint(&funder, &1_000_000);
    let po_id = e.register(PO, (&owner, &base, Some(false)));
    let po = PayoutContractClient::new(&e, &po_id);
    let po_hash = e.deployer().upload_contract_wasm(PO);
    let seq = e.ledger().sequence() as u64;
    let v = |xs: &[Address]| { let mut out = Vec::new(&e); for x in xs { out.push_back(x.clone()); } out };
    case!(rep, e, "payout", "create_distribution", labels, [owner], po.try_create_distribution(&seq, &ptok));
    case!(rep, e, "payout", "create_distribution_with_mode", labels, [owner], po.try_create_distribution_with_mode(&seq, &ptok, &DistributionMode::Manual));
    // ids: each successful positive call created one distribution; negatives created none -> ids 1 and 2
    let (d1, d2) = (1u64, 2u64);
    case!(rep, e, "payout", "set_investor_balance", labels, [owner], po.try_set_investor_balance(&d1, &inv1, &100, &Pm::Claim));
    case!(rep, e, "payout", "set_investor_balances", labels, [owner], po.try_set_investor_balances(&d1, &v(&[inv2.clone()]), &Vec::from_array(&e, [100i128]), &Vec::from_array(&e, [Pm::Automatic])));
    case!(rep, e, "payout", "take_onchain_snapshot", labels, [owner], po.try_take_onchain_snapshot(&d1, &v(&[inv3.clone()]), &Vec::from_array(&e, [Pm::Bank])));
    e.mock_all_auths(); po.set_investor_balance(&d2, &inv1, &100, &Pm::Claim); // v2: manual amounts only for registered investors (L-11)
    case!(rep, e, "payout", "set_manual_payout_amounts", labels, [owner], po.try_set_manual_payout_amounts(&d2, &v(&[inv1.clone()]), &Vec::from_array(&e, [50i128])));
    case!(rep, e, "payout", "set_total_distribution_amount", labels, [owner], po.try_set_total_distribution_amount(&d1, &300));
    case!(rep, e, "payout", "fund_payout_token (funder ≠ owner)", labels, [owner, funder], po.try_fund_payout_token(&funder, &d1, &300, &ptok));
    case!(rep, e, "payout", "finalize_snapshot (v2)", labels, [owner], po.try_finalize_snapshot(&d1, &300));
    case!(rep, e, "payout", "advance_distribution_state → Compute", labels, [owner], po.try_advance_distribution_state(&d1, &St::Compute));
    case!(rep, e, "payout", "compute_payout_amounts", labels, [owner], po.try_compute_payout_amounts(&d1, &60));
    case!(rep, e, "payout", "advance_distribution_state → Payout", labels, [owner], po.try_advance_distribution_state(&d1, &St::Payout));
    // FR-09: the deadline is capped at ~1 year — u64::MAX is no longer valid input.
    case!(rep, e, "payout", "set_payout_deadline (v2)", labels, [owner], po.try_set_payout_deadline(&d1, &(e.ledger().timestamp() + 30 * 86_400)));
    // expire_payout on a separate distribution d3 (inv1 Claim, unpaid, deadline passed)
    { e.mock_all_auths();
      let d3 = po.create_distribution(&seq, &ptok);
      po.set_investor_balance(&d3, &inv1, &100, &Pm::Claim); po.set_total_distribution_amount(&d3, &100);
      po.finalize_snapshot(&d3, &100); po.advance_distribution_state(&d3, &St::Compute);
      po.fund_payout_token(&funder, &d3, &100, &ptok); po.compute_payout_amounts(&d3, &60);
      po.advance_distribution_state(&d3, &St::Payout);
      // v3 (FR-01): a deadline must leave the minimum claim period (7 days) —
      // set it, then let time pass so expire_payout applies.
      let dl = e.ledger().timestamp() + 7 * 86_400;
      po.set_payout_deadline(&d3, &dl); e.ledger().set_timestamp(dl);
      case!(rep, e, "payout", "expire_payout (v2)", labels, [owner], po.try_expire_payout(&d3, &inv1)); }
    // FR-08: forfeit_payout resolves one named investor (inv2) without a transfer
    case!(rep, e, "payout", "forfeit_payout (FR-08)", labels, [owner], po.try_forfeit_payout(&d1, &inv2));
    case!(rep, e, "payout", "add_to_whitelist", labels, [owner], po.try_add_to_whitelist(&inv1));
    case!(rep, e, "payout", "remove_from_whitelist", labels, [owner], po.try_remove_from_whitelist(&inv1));
    case!(rep, e, "payout", "update_whitelist_requirement", labels, [owner], po.try_update_whitelist_requirement(&false));
    case!(rep, e, "payout", "claim_payout", labels, [inv1], po.try_claim_payout(&inv1, &d1));
    case!(rep, e, "payout", "batch_distribute_automatic", labels, [owner], po.try_batch_distribute_automatic(&d1, &v(&[inv2.clone()])));
    case!(rep, e, "payout", "batch_mark_payout_as_paid", labels, [owner], po.try_batch_mark_payout_as_paid(&d1, &v(&[inv3.clone()])));
    case!(rep, e, "payout", "advance_distribution_state → Done", labels, [owner], po.try_advance_distribution_state(&d1, &St::Done));
    case!(rep, e, "payout", "withdraw_unclaimed", labels, [owner], po.try_withdraw_unclaimed(&d1));
    case!(rep, e, "payout", "pause (caller arg = attacker)", labels, [owner], po.try_pause(&attacker));
    case!(rep, e, "payout", "unpause (caller arg = attacker)", labels, [owner], po.try_unpause(&attacker));
    case!(rep, e, "payout", "upgrade (operator arg = attacker)", labels, [owner], po.try_upgrade(&po_hash, &attacker));

    // ---------------- OWNERSHIP (OpenZeppelin Ownable, all three) ----------------
    for (name, id) in [("token", tk_id.clone()), ("crowdsale", cs_id.clone()), ("payout", po_id.clone())] {
        let c = TokenContractClient::new(&e, &id); // Ownable functions share signatures across contracts
        case!(rep, e, name, "transfer_ownership", labels, [owner], c.try_transfer_ownership(&new_owner, &live));
        case!(rep, e, name, "accept_ownership", labels, [new_owner], c.try_accept_ownership());
        // v2: renounce_ownership is disabled in all three (L-08): must be rejected even when signed
        { e.mock_all_auths(); let ok = c.try_renounce_ownership().is_err();
          rep.rows.push(format!("| {name} | `renounce_ownership` (signed by owner) | — | {} | disabled in v2 | {} |", if ok { "rejected" } else { "**ACCEPTED**" }, if ok { "✅" } else { "❌" }));
          if !ok { rep.fails.push(format!("{name} renounce accepted")); } }
    }

    println!("| Contract | Function | No signatures | With signatures | Signers required (auth tree) | Result |");
    println!("|---|---|---|---|---|---|");
    for r in &rep.rows { println!("{r}"); }
    println!("\n{} checks, {} failures", rep.rows.len(), rep.fails.len());
    for f in &rep.fails { println!("FAIL: {f}"); }
    assert!(rep.fails.is_empty());
}

#[test]
fn rejection_root_cause_is_auth() {
    // Sample: confirm the underlying host error for unsigned calls is an Auth error.
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths();
    let owner = Address::generate(&e); let alice = Address::generate(&e);
    let tk_id = e.register(TK, (&owner, &1_000_000i128, String::from_str(&e, "T"), String::from_str(&e, "T"), 7u32, Some(false)));
    let tk = TokenContractClient::new(&e, &tk_id);
    tk.mint(&owner, &alice, &100);
    let po_id = e.register(PO, (&owner, &tk_id, Some(false)));
    let po = PayoutContractClient::new(&e, &po_id);
    e.set_auths(&[]);
    let mut n = 0;
    for (name, f) in [
        ("token.set_cap", std::boxed::Box::new(|| { tk.set_cap(&5_000_000); }) as std::boxed::Box<dyn Fn()>),
        ("token.transfer", std::boxed::Box::new(|| { tk.transfer(&alice, &MuxedAddress::from(&owner), &1); })),
        ("payout.create_distribution", std::boxed::Box::new(|| { po.create_distribution(&0, &tk_id); })),
    ] {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f()));
        let msg = match r { Err(p) => p.downcast_ref::<S>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default(), Ok(_) => "NO PANIC".into() };
        let is_auth = msg.contains("Error(Auth, InvalidAction)");
        println!("{name}: underlying error is Auth? {is_auth}");
        if is_auth { n += 1; }
    }
    assert_eq!(n, 3);
}
