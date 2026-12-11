//! Read the program's past from the ledger: every transaction that called it, oldest first, and in
//! each the program's instructions with their accounts named.
//!
//!   backfill --program ID [--rpc URL] [--out FILE]
//!
//! A request account is gone once closed, but the transactions that created, committed, released,
//! settled and closed it stay in the ledger, so its life can be read back even if no watcher ran
//! at the time. Each instruction is one JSON line in FILE; a transaction already in FILE is not
//! read again, so a second run only adds what is new. Instruction names and account lists come from
//! `layouts.json`, generated from the wire crate (`scripts/gen-layouts.sh`).

use pqtlsn_explorer_indexer::rpc::{call, Res};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, Write};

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
    let program = arg("--program").ok_or("usage: backfill --program ID [--rpc URL] [--out FILE]")?;
    let rpc = arg("--rpc").unwrap_or_else(|| "http://127.0.0.1:18899".into());
    let out = arg("--out").unwrap_or_else(|| "history.jsonl".into());
    let layouts: Value = serde_json::from_str(LAYOUTS).map_err(|e| e.to_string())?;

    let seen = read_seen(&out)?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&out).map_err(|e| format!("{out}: {e}"))?;

    // Signatures come newest first, a page of up to 1000 at a time; stop at the first page that
    // reaches transactions already kept.
    let mut sigs: Vec<Value> = Vec::new();
    let mut before: Option<String> = None;
    loop {
        let mut cfg = json!({ "limit": 1000, "commitment": "confirmed" });
        if let Some(b) = &before {
            cfg["before"] = json!(b);
        }
        let page = call(&rpc, "getSignaturesForAddress", json!([program, cfg]))?;
        let page = page.as_array().ok_or("getSignaturesForAddress: not a list")?.clone();
        std::thread::sleep(PAUSE);
        let n = page.len();
        let mut reached_kept = false;
        for s in page {
            if seen.contains(s["signature"].as_str().unwrap_or("")) {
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
    eprintln!("{} transactions to read ({} already kept)", sigs.len(), seen.len());

    let (mut n_tx, mut n_ix) = (0, 0);
    for s in &sigs {
        let sig = s["signature"].as_str().ok_or("signature without signature")?;
        let tx = call(&rpc, "getTransaction", json!([sig, { "encoding": "json", "commitment": "confirmed", "maxSupportedTransactionVersion": 1 }]))?;
        std::thread::sleep(PAUSE);
        if tx.is_null() {
            eprintln!("{sig}: not available from this endpoint");
            continue;
        }
        n_tx += 1;
        for ix in program_instructions(&tx, &program, &layouts) {
            let line = json!({
                "slot": tx["slot"],
                "block_time": tx["blockTime"],
                "signature": sig,
                "err": tx["meta"]["err"],
                "ix": ix.name,
                "tag": ix.tag,
                "accounts": ix.accounts,
            });
            writeln!(file, "{line}").map_err(|e| e.to_string())?;
            let subject = ix.accounts.get("request").or_else(|| ix.accounts.get("seat")).and_then(Value::as_str).unwrap_or("");
            let failed = if tx["meta"]["err"].is_null() { "" } else { "  (failed)" };
            println!("slot {:>10}  {:<16} {subject}{failed}", tx["slot"], ix.name);
            n_ix += 1;
        }
    }
    eprintln!("read {n_tx} transactions, kept {n_ix} instructions in {out}");
    Ok(())
}

struct Ix {
    name: String,
    tag: u8,
    accounts: serde_json::Map<String, Value>,
}

/// The program's instructions in a transaction, top-level and inner (a CPI from another program),
/// in order, each with its accounts named by the wire crate's list for its tag.
fn program_instructions(tx: &Value, program: &str, layouts: &Value) -> Vec<Ix> {
    let msg = &tx["transaction"]["message"];
    let mut keys: Vec<&str> = msg["accountKeys"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    for k in ["writable", "readonly"] {
        keys.extend(tx["meta"]["loadedAddresses"][k].as_array().into_iter().flatten().filter_map(Value::as_str));
    }
    let top = msg["instructions"].as_array().into_iter().flatten();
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

/// The signatures already in FILE.
fn read_seen(path: &str) -> Res<HashSet<String>> {
    let Ok(f) = std::fs::File::open(path) else { return Ok(HashSet::new()) };
    let mut seen = HashSet::new();
    for line in std::io::BufReader::new(f).lines() {
        let line = line.map_err(|e| e.to_string())?;
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if let Some(s) = v["signature"].as_str() {
                seen.insert(s.to_string());
            }
        }
    }
    Ok(seen)
}
