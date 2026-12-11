//! Reading one transaction from the ledger (an RPC `getTransaction` result, JSON encoding): who paid
//! what, the program's instructions with their accounts named, and the token balance changes.

use crate::db::{Ix, Silent, TokenChange};
use base64::Engine;
use pqtlsn_sol_wire::ix as wire;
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
    /// The program's own record of a seat that never released (its `pqtlsn/silent` event).
    pub silent: Vec<Silent>,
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
        silent: silent_events(tx, program, layouts),
    }
}

/// The program's `[silent tag, request (32), seat (32)]` events: `Program data:` lines logged while
/// the program itself, not one it called or that called it, is running.
fn silent_events(tx: &Value, program: &str, layouts: &Value) -> Vec<Silent> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let tag = layouts["silent_event"].as_str().unwrap_or_default().as_bytes();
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
                        out.push(Silent { request: crate::json::b58(request), seat: crate::json::b58(seat) });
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
    let top = tx["transaction"]["message"]["instructions"].as_array().into_iter().flatten();
    let inner = tx["meta"]["innerInstructions"].as_array().into_iter().flatten().flat_map(|i| i["instructions"].as_array().into_iter().flatten());
    top.chain(inner)
        .filter(|ix| ix["programIdIndex"].as_u64().and_then(|i| keys.get(i as usize)) == Some(&program))
        .filter_map(|ix| {
            let data = bs58::decode(ix["data"].as_str()?).into_vec().ok()?;
            let tag = *data.first()?;
            let is_tag = |v: &Value| v.as_u64() == Some(u64::from(tag));
            // A retired CreateRequest tag (an older build's, without some fields) takes the same accounts.
            let retired_create = layouts["create_request_retired"].as_array().into_iter().flatten().any(|r| is_tag(&r["tag"]));
            let name = if retired_create {
                Some("CREATE_REQUEST".to_string())
            } else {
                layouts["tags"].as_object()?.iter().find(|(_, v)| is_tag(v)).map(|(k, _)| k.clone())
            };
            let names: Vec<&str> = name
                .as_ref()
                .and_then(|n| layouts["accounts"][n].as_array())
                .map(|l| l.iter().filter_map(|a| a.as_str()?.split(' ').next()).collect())
                .unwrap_or_default();
            let mut accounts = serde_json::Map::new();
            for (i, idx) in ix["accounts"].as_array()?.iter().enumerate() {
                let key = keys.get(idx.as_u64()? as usize)?;
                let label = names.get(i).map_or_else(|| format!("account_{i}"), |n| n.to_string());
                accounts.insert(label, json!(key));
            }
            let fields = (name.as_deref() == Some("CREATE_REQUEST")).then(|| create_request_fields(tag, &data[1..]));
            Some(Ix { name: name.unwrap_or_else(|| format!("tag {tag}")), tag, accounts, fields })
        })
        .collect()
}

/// A CreateRequest's terms, decoded by the wire crate; `{}` for a retired tag, which it does not
/// decode (and whose layout is not copied here by hand).
fn create_request_fields(tag: u8, data: &[u8]) -> Value {
    if tag != wire::CREATE_REQUEST {
        return json!({});
    }
    match wire::CreateRequest::parse(data) {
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

    const PROGRAM: &str = "6XuB9BsdVnwpGC8d8RdfE9yJ5n3ersiJExCHZDhQd55u";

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
        // Released: no silent seat.
        assert!(r.silent.is_empty());
    }

    #[test]
    fn a_settlement_of_a_silent_seat_carries_the_program_s_event() {
        let r = fixture("settle_silent");
        let ix = r.ixs.iter().find(|i| i.name == "SETTLE").expect("a settlement");
        assert_eq!(r.silent.len(), 1);
        assert_eq!(json!(r.silent[0].request), ix.accounts["request"]);
        assert_eq!(json!(r.silent[0].seat), ix.accounts["seat"]);
    }

    #[test]
    fn a_create_request_s_terms_are_decoded() {
        let r = fixture("create");
        let ix = r.ixs.iter().find(|i| i.name == "CREATE_REQUEST").expect("a CreateRequest");
        let f = ix.fields.as_ref().expect("fields");
        assert!(f["url"].as_str().unwrap().starts_with("https://"), "{f}");
        assert!(f["url"].as_str().unwrap().contains(f["server_name"].as_str().unwrap()), "{f}");
        // A pool request offered for free on devnet: fees can be zero, the deadline cannot.
        assert_eq!(f["mode"], json!("pool"));
        assert!(f["seat_fee"].is_u64() && f["prover_fee"].is_u64());
        assert!(f["deadline_slot"].as_u64().unwrap() > r.slot);
        // Other instructions carry no fields.
        assert!(r.ixs.iter().filter(|i| i.name != "CREATE_REQUEST").all(|i| i.fields.is_none()));
    }

    #[test]
    fn a_retired_create_request_tag_reads_as_create_request() {
        let r = fixture("create_retired");
        let ix = r.ixs.iter().find(|i| i.tag == 42).expect("a tag 42 instruction");
        assert_eq!(ix.name, "CREATE_REQUEST");
        assert_eq!(ix.fields, Some(json!({})));
        assert!(ix.accounts.contains_key("request") && ix.accounts.contains_key("seat"));
        // The payer put down the request account's rent: its SOL change is more than the fee.
        assert!(r.payer_delta < -(r.fee as i64));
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
}
