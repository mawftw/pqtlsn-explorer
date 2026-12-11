//! Read the program's past from the ledger: every transaction that called it, oldest first, and in
//! each the program's instructions with their accounts named.
//!
//!   backfill --program ID [--rpc URL] [--db FILE]
//!
//! A request account is gone once closed, but the transactions that created, committed, released,
//! settled and closed it stay in the ledger, so its life can be read back even if no watcher ran
//! at the time. Each transaction goes into the index (`db.rs`) with its program instructions and its
//! token balance changes; a transaction already there is not read again, so a second run only adds
//! what is new. Instruction names and account lists come from `layouts.json`, generated from the
//! wire crate (`scripts/gen-layouts.sh`).

use pqtlsn_explorer_indexer::db::{self, Ix, TokenChange, Tx};
use pqtlsn_explorer_indexer::rpc::{call, Res};
use serde_json::{json, Value};

const LAYOUTS: &str = include_str!("../../layouts.json");
/// A public endpoint limits how fast one address may ask: a short pause between calls.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(250);

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let program = arg("--program").ok_or("usage: backfill --program ID [--rpc URL] [--db FILE]")?;
    let rpc = arg("--rpc").unwrap_or_else(|| "http://127.0.0.1:18899".into());
    let path = arg("--db").unwrap_or_else(|| "index.db".into());
    let layouts: Value = serde_json::from_str(LAYOUTS).map_err(|e| e.to_string())?;
    let mut db = db::open(&path)?;

    // Signatures come newest first, a page of up to 1000 at a time; stop at the first page that
    // reaches transactions already kept.
    let mut sigs: Vec<Value> = Vec::new();
    let mut before: Option<String> = None;
    loop {
        // `finalized`, not `confirmed`: the index keeps a transaction for good, so only one that can no
        // longer be rolled back. The newest few seconds are read by the next run.
        let mut cfg = json!({ "limit": 1000, "commitment": "finalized" });
        if let Some(b) = &before {
            cfg["before"] = json!(b);
        }
        let page = call(&rpc, "getSignaturesForAddress", json!([program, cfg]))?;
        let page = page.as_array().ok_or("getSignaturesForAddress: not a list")?.clone();
        std::thread::sleep(PAUSE);
        let n = page.len();
        let mut reached_kept = false;
        for s in page {
            if db::has_tx(&db, s["signature"].as_str().unwrap_or(""))? {
                reached_kept = true;
            } else {
                sigs.push(s);
            }
        }
        if n < 1000 || reached_kept {
            break;
        }
        before = sigs.last().and_then(|s| s["signature"].as_str()).map(String::from);
    }
    sigs.reverse();
    eprintln!("{} transactions to read", sigs.len());

    let (mut n_tx, mut n_ix) = (0, 0);
    for s in &sigs {
        let sig = s["signature"].as_str().ok_or("signature without signature")?;
        let tx = call(&rpc, "getTransaction", json!([sig, { "encoding": "json", "commitment": "finalized", "maxSupportedTransactionVersion": 1 }]))?;
        std::thread::sleep(PAUSE);
        if tx.is_null() {
            eprintln!("{sig}: not available from this endpoint");
            continue;
        }
        let keys = account_keys(&tx);
        let ixs = program_instructions(&tx, &keys, &program, &layouts);
        let ok = tx["meta"]["err"].is_null();
        let meta = &tx["meta"];
        // The fee payer is the first account key; its balance change is fee plus rent moved.
        let payer_delta = meta["postBalances"][0].as_i64().zip(meta["preBalances"][0].as_i64()).map_or(0, |(post, pre)| post - pre);
        let t = Tx {
            signature: sig,
            program: &program,
            slot: tx["slot"].as_u64().unwrap_or(0),
            block_time: tx["blockTime"].as_i64(),
            ok,
            payer: keys.first().copied().unwrap_or(""),
            fee: meta["fee"].as_u64().unwrap_or(0),
            compute_units: meta["computeUnitsConsumed"].as_u64(),
            payer_delta,
        };
        db::add_tx(&mut db, &t, &ixs, &token_changes(&tx, &keys))?;
        for ix in &ixs {
            let subject = ix.accounts.get("request").or_else(|| ix.accounts.get("seat")).and_then(Value::as_str).unwrap_or("");
            let failed = if ok { "" } else { "  (failed)" };
            println!("slot {:>10}  {:<16} {subject}{failed}", t.slot, ix.name);
        }
        n_tx += 1;
        n_ix += ixs.len();
    }
    eprintln!("read {n_tx} transactions, kept {n_ix} program instructions in {path}");
    Ok(())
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
            Some(Ix { name: name.unwrap_or_else(|| format!("tag {tag}")), tag, accounts })
        })
        .collect()
}
