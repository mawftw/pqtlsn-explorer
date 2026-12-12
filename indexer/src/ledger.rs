//! Reading one transaction from the ledger (an RPC `getTransaction` result, JSON encoding): who paid
//! what, the program's instructions with their accounts named, and the token balance changes.

use crate::db::{Ix, Unreleased, TokenChange};
use base64::Engine;
use pqtlsn_sol_wire::{account::request::MODE_POOL, ix as wire};
use serde_json::{json, Value};

/// Instruction tags and account lists, generated from the wire crate by `scripts/gen-layouts.sh`.
pub const LAYOUTS: &str = include_str!("../layouts.json");

/// What the index keeps of one transaction.
pub struct Read {
    pub slot: u64,
    pub block_time: Option<i64>,
    pub ok: bool,
    pub payer: String,
    pub fee: u64,
    pub compute_units: Option<u64>,
    /// The fee payer's whole SOL change: fee plus rent put down or returned.
    pub payer_delta: i64,
    pub ixs: Vec<Ix>,
    pub tokens: Vec<TokenChange>,
    /// The program's own record of a seat that did not release (its `pqtlsn/unreleased` event).
    pub unreleased: Vec<Unreleased>,
    /// The node cut the log short (it keeps about 10 kB a transaction), so an event may be missing.
    pub log_cut: bool,
}

pub fn read(tx: &Value, program: &str, layouts: &Value) -> Read {
    let keys = account_keys(tx);
    let meta = &tx["meta"];
    Read {
        slot: tx["slot"].as_u64().unwrap_or(0),
        block_time: tx["blockTime"].as_i64(),
        ok: meta["err"].is_null(),
        // The fee payer is the first account key.
        payer: keys.first().copied().unwrap_or("").to_string(),
        fee: meta["fee"].as_u64().unwrap_or(0),
        compute_units: meta["computeUnitsConsumed"].as_u64(),
        payer_delta: meta["postBalances"][0].as_i64().zip(meta["preBalances"][0].as_i64()).map_or(0, |(post, pre)| post - pre),
        ixs: program_instructions(tx, &keys, program, layouts),
        tokens: token_changes(tx, &keys),
        unreleased: unreleased_events(tx, program, layouts),
        // The validator's own line; a program's lines always start with `Program `.
        log_cut: meta["logMessages"].as_array().into_iter().flatten().any(|l| l == "Log truncated"),
    }
}

/// Whether the transaction deployed another build at the program's address: the upgradeable loader's
/// `Upgrade` (tag 3, a u32; the program is its second account), sent directly or through a multisig.
/// Anyone may extend a program, which is no new build.
pub fn upgrades(tx: &Value, program: &str) -> bool {
    let keys = account_keys(tx);
    let key = |i: &Value| i.as_u64().and_then(|i| keys.get(i as usize)).copied();
    tx["meta"]["err"].is_null()
        && instructions(tx).any(|ix| {
            key(&ix["programIdIndex"]) == Some("BPFLoaderUpgradeab1e11111111111111111111111")
                && key(&ix["accounts"][1]) == Some(program)
                && ix["data"].as_str().and_then(|d| bs58::decode(d).into_vec().ok()).is_some_and(|d| d.starts_with(&3u32.to_le_bytes()))
        })
}

/// Every instruction of a transaction in the order they ran: each top-level one, then those it called.
fn instructions(tx: &Value) -> impl Iterator<Item = &Value> {
    let inner = tx["meta"]["innerInstructions"].as_array();
    tx["transaction"]["message"]["instructions"].as_array().into_iter().flatten().enumerate().flat_map(move |(n, top)| {
        let called = inner.into_iter().flatten().filter(move |i| i["index"].as_u64() == Some(n as u64)).flat_map(|i| i["instructions"].as_array().into_iter().flatten());
        std::iter::once(top).chain(called)
    })
}

/// The program's `[unreleased tag, request (32), seat (32)]` events: `Program data:` lines logged while
/// the program itself, not one it called or that called it, is running.
fn unreleased_events(tx: &Value, program: &str, layouts: &Value) -> Vec<Unreleased> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let tag = layouts["unreleased_event"].as_str().unwrap_or_default().as_bytes();
    let mut running: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for line in tx["meta"]["logMessages"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["Program", id, "invoke", _] => running.push(id),
            ["Program", id, "success"] | ["Program", id, "failed:", ..] if running.last() == Some(id) => {
                running.pop();
            }
            ["Program", "data:", parts @ ..] if running.last() == Some(&program) => {
                let parts: Vec<Vec<u8>> = parts.iter().filter_map(|p| b64.decode(p).ok()).collect();
                if let [t, request, seat] = parts.as_slice() {
                    if let (false, true, Ok(request), Ok(seat)) = (tag.is_empty(), t == tag, <&[u8; 32]>::try_from(&request[..]), <&[u8; 32]>::try_from(&seat[..])) {
                        out.push(Unreleased { request: crate::json::b58(request), seat: crate::json::b58(seat) });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The transaction's account keys in index order: the message's, then those loaded from lookup tables.
fn account_keys(tx: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = tx["transaction"]["message"]["accountKeys"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    for k in ["writable", "readonly"] {
        keys.extend(tx["meta"]["loadedAddresses"][k].as_array().into_iter().flatten().filter_map(Value::as_str));
    }
    keys
}

/// Every token account whose balance the transaction changed, by how much (base units).
fn token_changes(tx: &Value, keys: &[&str]) -> Vec<TokenChange> {
    let balances = |k: &str| -> Vec<(usize, String, u8, i128)> {
        tx["meta"][k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                let amount = &b["uiTokenAmount"];
                Some((b["accountIndex"].as_u64()? as usize, b["mint"].as_str()?.to_string(), amount["decimals"].as_u64()? as u8, amount["amount"].as_str()?.parse().ok()?))
            })
            .collect()
    };
    let (pre, post) = (balances("preTokenBalances"), balances("postTokenBalances"));
    let mut out: Vec<TokenChange> = Vec::new();
    for (i, mint, decimals, _) in pre.iter().chain(&post) {
        let Some(account) = keys.get(*i) else { continue };
        if out.iter().any(|c| c.account == *account) {
            continue;
        }
        let amount = |l: &[(usize, String, u8, i128)]| l.iter().find(|b| b.0 == *i).map_or(0, |b| b.3);
        let delta = amount(&post) - amount(&pre);
        if delta != 0 {
            out.push(TokenChange { account: account.to_string(), mint: mint.clone(), decimals: *decimals, delta: i64::try_from(delta).unwrap_or(i64::MAX) });
        }
    }
    out
}

/// The program's instructions in a transaction, top-level and inner (a CPI from another program),
/// in order, each with its accounts named by the wire crate's list for its tag.
fn program_instructions(tx: &Value, keys: &[&str], program: &str, layouts: &Value) -> Vec<Ix> {
    instructions(tx)
        .filter(|ix| ix["programIdIndex"].as_u64().and_then(|i| keys.get(i as usize)) == Some(&program))
        .filter_map(|ix| {
            let data = bs58::decode(ix["data"].as_str()?).into_vec().ok()?;
            let tag = *data.first()?;
            let is_tag = |v: &Value| v.as_u64() == Some(u64::from(tag));
            let name = layouts["tags"].as_object()?.iter().find(|(_, v)| is_tag(v)).map(|(k, _)| k.clone());
            let create = name.as_deref() == Some("CREATE_REQUEST");
            let terms = if create { wire::CreateRequest::parse(&data[1..]).map(|(terms, _)| terms) } else { None };
            let indices = ix["accounts"].as_array()?;
            let names = name.as_ref().map_or_else(Vec::new, |n| account_names(&layouts["accounts"][n], terms.as_ref(), indices.len()));
            let mut accounts = serde_json::Map::new();
            for (i, idx) in indices.iter().enumerate() {
                let key = keys.get(idx.as_u64()? as usize)?;
                let label = names.get(i).cloned().unwrap_or_else(|| format!("account_{i}"));
                accounts.insert(label, json!(key));
            }
            let fields = create.then(|| create_request_fields(terms));
            Some(Ix { name: name.unwrap_or_else(|| format!("tag {tag}")), tag, accounts, fields })
        })
        .collect()
}

/// The names of an instruction's first `n` accounts, from the wire crate's list for it. CreateRequest takes
/// some accounts only under some terms, and ends with one or more seats (`seat`, `seat_2`, ...): what
/// follows an account whose condition is not known stays without a name, rather than under a wrong one.
fn account_names(list: &Value, terms: Option<&wire::CreateRequest>, n: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
        match (entry.split_once('(').map(|(_, when)| when), terms) {
            (None, _) => {}
            (Some("pool only)"), Some(t)) => if t.mode != MODE_POOL { continue },
            (Some("more than one request only)"), Some(t)) => if t.n_requests < 2 { continue },
            _ => break,
        }
        let name = entry.split(' ').next().unwrap_or_default();
        match name.strip_suffix("...") {
            Some(many) => out.extend((out.len()..n).enumerate().map(|(k, _)| if k == 0 { many.to_string() } else { format!("{many}_{}", k + 1) })),
            None => out.push(name.to_string()),
        }
    }
    out
}

/// A CreateRequest's terms, decoded by the wire crate; `{}` when it does not parse.
fn create_request_fields(terms: Option<wire::CreateRequest>) -> Value {
    match terms {
        Some(c) => json!({
            "url": String::from_utf8_lossy(c.url),
            "server_name": String::from_utf8_lossy(c.server_name),
            "mode": crate::mode_name(c.mode),
            "prover_fee": c.prover_fee,
            "seat_fee": c.seat_fee,
            "deadline_slot": c.deadline_slot,
        }),
        None => json!({}),
    }
}

#[cfg(test)]
mod tests {
    //! Fixtures are real devnet transactions of program `PROGRAM` (public chain data), saved from
    //! `getTransaction` at `finalized`.
    use super::*;

    const PROGRAM: &str = "aQTLjz5u3FJMd2y1qZiMadaHktSoXUfqzrMCMX7cQwS";

    fn fixture(name: &str) -> Read {
        let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let tx: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        read(&tx, PROGRAM, &serde_json::from_str(LAYOUTS).unwrap())
    }

    #[test]
    fn a_settlement_names_its_accounts_and_moves_tokens_without_creating_any() {
        let r = fixture("settle");
        assert!(r.ok);
        assert_eq!(r.ixs.len(), 1);
        let ix = &r.ixs[0];
        assert_eq!((ix.name.as_str(), ix.tag), ("SETTLE", 12));
        for role in ["request", "escrow", "seat", "prover_token", "requester_token", "seat_owner_token", "mint"] {
            assert!(ix.accounts.contains_key(role), "{role} not named");
        }
        // A settlement only moves tokens out of the escrow: per mint, the changes add up to zero.
        assert!(!r.tokens.is_empty());
        assert_eq!(r.tokens.iter().map(|c| c.delta).sum::<i64>(), 0);
        let escrow = ix.accounts["escrow"].as_str().unwrap();
        assert!(r.tokens.iter().any(|c| c.account == escrow && c.delta < 0));
        assert!(r.fee > 0 && r.compute_units.unwrap() > 0);
        // Released: no such event.
        assert!(r.unreleased.is_empty());
    }

    /// The transactions of one devnet request whose first seat did not release (only the uploads are left out).
    fn reopened() -> Vec<Value> {
        serde_json::from_str(include_str!("../tests/fixtures/reopened.json")).unwrap()
    }

    /// The seat the program logs at a Reopen is the one the request was committed to. An event under another
    /// name, as `pqtlsn/silent` was until upstream renamed it, would be lost without a word: this fails then.
    #[test]
    fn a_reopen_carries_the_program_s_event_against_the_seat_that_did_not_release() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let txs: Vec<Read> = reopened().iter().map(|tx| read(tx, PROGRAM, &layouts)).collect();
        let step = |name: &str| txs.iter().find(|r| r.ixs.iter().any(|i| i.name == name)).unwrap();
        let commit = step("COMMIT").ixs.iter().find(|i| i.name == "COMMIT").unwrap();
        let logged = &step("REOPEN").unreleased;
        assert_eq!(logged.len(), 1);
        assert_eq!((json!(logged[0].request), json!(logged[0].seat)), (commit.accounts["request"].clone(), commit.accounts["seat"].clone()));
        // Nothing else in the request's life logs one: the second seat released.
        assert_eq!(txs.iter().map(|r| r.unreleased.len()).sum::<usize>(), 1);
    }

    /// A transaction of one CreateRequest as upstream's own encoder writes it, with `seats` seats:
    /// for the terms no devnet request has.
    fn create(mode: u8, n_requests: u8, seats: usize) -> Value {
        let terms = wire::CreateRequest {
            nonce: 1, prover_fee: 2, seat_fee: 3, deadline_slot: 900, mode, prover_pay: 0, check: 0, engines: 0, answer: 0, suite: 0, recipient: [0; 32], n_requests,
            max_response_records: 0, max_response_bytes: 0, provers: &[[9; 32]], spki_sha256: [0; 32], server_name: b"example.org",
            template: [0; 32], url: b"https://example.org/x", query: b"q",
        };
        let mut data = vec![0; terms.len()];
        assert_eq!(terms.encode(wire::RequestBumps::default(), &mut data), Some(data.len()));
        let mut keys = vec![PROGRAM.to_string()];
        keys.extend(["payer", "requester", "request", "escrow", "requester_token", "mint", "token_program", "system", "builder_token"].map(String::from));
        if mode == MODE_POOL { keys.push("template".into()); }
        if n_requests > 1 { keys.push("results".into()); }
        keys.extend((1..=seats).map(|k| if k == 1 { "seat".into() } else { format!("seat_{k}") }));
        let accounts: Vec<usize> = (1..keys.len()).collect();
        json!({ "slot": 800, "meta": { "err": null }, "transaction": { "message": { "accountKeys": keys,
            "instructions": [{ "programIdIndex": 0, "accounts": accounts, "data": bs58::encode(&data).into_string() }] } } })
    }

    /// Which accounts a CreateRequest takes depends on its terms: each must get its own name, the seats
    /// above all, or a request would be put down to another account.
    #[test]
    fn a_create_request_s_terms_are_decoded_and_its_accounts_named() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        for (mode, n_requests, seats) in [(0, 1, 1), (0, 1, 4), (0, 3, 2), (1, 1, 1), (1, 2, 3)] {
            let tx = create(mode, n_requests, seats);
            let r = read(&tx, PROGRAM, &layouts);
            let ix = &r.ixs[0];
            assert_eq!(ix.name, "CREATE_REQUEST");
            // Each key is the name its account must get.
            assert_eq!(ix.accounts.len(), tx["transaction"]["message"]["accountKeys"].as_array().unwrap().len() - 1);
            assert!(ix.accounts.iter().all(|(name, key)| key == name), "{:?}", ix.accounts);
            let f = ix.fields.as_ref().expect("fields");
            assert_eq!((&f["url"], &f["server_name"]), (&json!("https://example.org/x"), &json!("example.org")));
            assert_eq!((&f["prover_fee"], &f["seat_fee"], &f["deadline_slot"]), (&json!(2), &json!(3), &json!(900)));
            assert_eq!(f["mode"], json!(crate::mode_name(mode)));
        }
        // Terms that do not parse: no seat is named, for which account it is is not known.
        let mut tx = create(0, 1, 1);
        tx["transaction"]["message"]["instructions"][0]["data"] = json!(bs58::encode([wire::CREATE_REQUEST, 0]).into_string());
        let r = read(&tx, PROGRAM, &layouts);
        let names: Vec<&str> = r.ixs[0].accounts.keys().map(String::as_str).filter(|n| n.starts_with("account_")).collect();
        assert_eq!((names, r.ixs[0].accounts.len()), (vec!["account_10", "account_9"], 11));
        assert_eq!(r.ixs[0].fields, Some(json!({})));
    }

    /// Devnet's own: a pool request, whose template is uploaded in the same transaction, and one its requester
    /// proves. Each names the seat that took its Commit later.
    #[test]
    fn a_real_create_request_is_read_with_its_terms_and_its_seat() {
        for (name, mode, prover_fee, seat_fee) in [("create_pool", "pool", 92_200_000, 90_200_000), ("create_self", "self", 0, 67_000_000)] {
            let r = fixture(name);
            let ix = r.ixs.iter().find(|i| i.name == "CREATE_REQUEST").expect("a CreateRequest");
            let f = ix.fields.as_ref().expect("fields");
            assert_eq!((&f["url"], &f["server_name"], &f["mode"]), (&json!("https://api.kraken.com/0/public/Time"), &json!("api.kraken.com"), &json!(mode)));
            assert_eq!((&f["prover_fee"], &f["seat_fee"]), (&json!(prover_fee), &json!(seat_fee)));
            assert!(f["deadline_slot"].as_u64().unwrap() > r.slot);
            assert!(!ix.accounts.keys().any(|k| k.starts_with("account_")), "{:?}", ix.accounts);
            assert_eq!(ix.accounts["seat"], json!("4v8NQk8sTnjFBDBncGNHsPL9TaWpNFaXR9e6fRbeZCnY"));
            // Other instructions carry no fields.
            assert!(r.ixs.iter().filter(|i| i.name != "CREATE_REQUEST").all(|i| i.fields.is_none()));
        }
    }

    /// A node that cuts a log ends it with its own line, and the events after the cut are gone. A program
    /// that logs the same words does not count as a cut: its lines start with `Program log:`.
    #[test]
    fn a_cut_log_is_marked_and_a_program_cannot_fake_one() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let mut tx = reopened().into_iter().find(|tx| read(tx, PROGRAM, &layouts).ixs.iter().any(|i| i.name == "REOPEN")).unwrap();
        let whole = read(&tx, PROGRAM, &layouts);
        assert_eq!((whole.unreleased.len(), whole.log_cut), (1, false));
        tx["meta"]["logMessages"] = json!(["Program log: Log truncated"]);
        assert!(!read(&tx, PROGRAM, &layouts).log_cut);
        tx["meta"]["logMessages"] = json!([format!("Program {PROGRAM} invoke [1]"), "Log truncated"]);
        let cut = read(&tx, PROGRAM, &layouts);
        assert_eq!((cut.unreleased.len(), cut.log_cut), (0, true));
    }

    /// Real transactions of a local validator: an upgrade of upstream's program, and an extension, which
    /// anyone can send and which must not stop the index.
    #[test]
    fn an_upgrade_is_told_from_an_extension_and_a_failed_or_foreign_one() {
        const LOCAL: &str = "3Z3nepTZo7odvh3ne8jeYszjm4KsSH9f7CcjrxbLAsym";
        let load = |name: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap() };
        let up = load("upgrade");
        assert!(upgrades(&up, LOCAL));
        assert!(!upgrades(&up, PROGRAM), "another program's upgrade");
        assert!(!upgrades(&load("extend"), LOCAL));
        let mut failed = up.clone();
        failed["meta"]["err"] = json!({});
        assert!(!upgrades(&failed, LOCAL));
        // Sent by a multisig: the same instruction, called by another.
        let mut called = up.clone();
        let ixs = called["transaction"]["message"]["instructions"].take();
        called["transaction"]["message"]["instructions"] = json!([{ "programIdIndex": 0, "accounts": [], "data": "" }]);
        assert!(!upgrades(&called, LOCAL));
        called["meta"]["innerInstructions"] = json!([{ "index": 0, "instructions": ixs }]);
        assert!(upgrades(&called, LOCAL));
    }

    /// What an instruction called comes right after it, before the next top-level one.
    #[test]
    fn instructions_are_in_the_order_they_ran() {
        let ix = |n: u32| json!({ "n": n });
        let tx = json!({ "transaction": { "message": { "instructions": [ix(0), ix(3), ix(4)] } },
                         "meta": { "innerInstructions": [{ "index": 2, "instructions": [ix(5)] }, { "index": 0, "instructions": [ix(1), ix(2)] }] } });
        assert_eq!(instructions(&tx).map(|i| i["n"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_transaction_that_only_mentions_the_program_has_no_instruction_of_it() {
        let r = fixture("no_program_ix");
        assert!(r.ixs.is_empty());
    }

    #[test]
    fn a_failed_transaction_is_kept_as_failed_with_its_fee() {
        let r = fixture("failed");
        assert!(!r.ok);
        assert!(r.fee > 0);
        assert_eq!(r.payer_delta, -(r.fee as i64));
    }

    /// Anyone can send the program any bytes: whatever an instruction's data and accounts are, reading
    /// the transaction must not panic, or one transaction would stop the index for good.
    #[test]
    fn any_instruction_data_is_read_without_a_panic() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let tx = create(0, 2, 2);
        let at = 0;
        let real = bs58::decode(tx["transaction"]["message"]["instructions"][at]["data"].as_str().unwrap()).into_vec().unwrap();
        // A fixed seed: a failure repeats.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        for n in 0..3_000u64 {
            let mut data = match n % 3 {
                // The CreateRequest, cut short or with bytes changed.
                0 => real[..(rnd() as usize) % (real.len() + 1)].to_vec(),
                1 => real.clone(),
                // Every tag, with random bytes behind it.
                _ => { let len = (rnd() % 600) as usize; std::iter::once((n % 256) as u8).chain((0..len).map(|_| rnd() as u8)).collect() }
            };
            if n % 3 == 1 {
                for _ in 0..1 + rnd() % 4 { let i = (rnd() as usize) % data.len(); data[i] = rnd() as u8; }
            }
            let mut t = tx.clone();
            t["transaction"]["message"]["instructions"][at]["data"] = json!(bs58::encode(&data).into_string());
            if n % 5 == 0 { t["transaction"]["message"]["instructions"][at]["accounts"] = json!([rnd() % 300, 0, rnd()]); }
            t["meta"]["logMessages"] = json!([format!("Program {PROGRAM} invoke [1]"), "Program data: cHF0bHNuL3VucmVsZWFzZWQ= AA== !!", "Program", "", format!("Program {PROGRAM} success")]);
            let r = read(&t, PROGRAM, &layouts);
            assert!(r.unreleased.is_empty());
        }
    }
}
