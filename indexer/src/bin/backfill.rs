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
//! wire crate, for the registry sentry from `layouts-sentry.json` and for the lockfile attestation from `layouts-lockfile.json`
//! (`scripts/gen-layouts.sh`). One index file holds one program's transactions.
//!
//! For a program `indexer/deployment.json` names, it reads only what the build this decoder was made
//! for ran: at the transaction that deploys another at the same address it stops with an error, having
//! kept all before it (`docs/REDEPLOY.md`). A program it names but has no decoder for is refused.

use pqtlsn_explorer_indexer::db::{self, Tx};
use pqtlsn_explorer_indexer::deploy;
use pqtlsn_explorer_indexer::ledger::{self, LAYOUTS};
use pqtlsn_explorer_indexer::rpc::{call, Res};
use serde_json::{json, Value};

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
    // The slot our build was deployed in. Another program (a local validator's) has no expected deployment, and is read
    // as sol-pqtlsn.
    let (layouts, ours) = match deploy::deployment(&program)? {
        Some((name, deployment)) => {
            let layouts: Value = serde_json::from_str(ledger::layouts_of(&name).ok_or_else(|| format!("{name} ({program}): no decoder for it here"))?).map_err(|e| e.to_string())?;
            if deployment["rev"] != layouts["rev"] {
                return Err(format!("this decoder is for upstream's {}, the deployment in indexer/deployment.json runs {}", layouts["rev"], deployment["rev"]));
            }
            (layouts, Some(deployment["deploy_slot"].as_u64().ok_or("indexer/deployment.json: no deploy_slot")?))
        }
        None => (serde_json::from_str(LAYOUTS).map_err(|e| e.to_string())?, None),
    };
    let mut db = db::open(&path)?;
    // Its paging stops at a signature the file holds: another program's would end it early.
    let other: Option<String> = db.query_row("SELECT program FROM tx WHERE program <> ?1 LIMIT 1", [&program], |r| r.get(0)).ok();
    if let Some(other) = other {
        return Err(format!("{path} holds the transactions of {other}: one index file is of one program"));
    }
    if let Some(slot) = ours {
        db::set_build(&db, slot, layouts["rev"].as_str().ok_or("layouts.json: no rev")?)?;
    }

    // An index made before all we keep now was kept: read its transactions again, once.
    let older = db::to_reread(&db)?;
    if !older.is_empty() {
        eprintln!("{} transactions to read again for what an older index did not keep", older.len());
    }
    for sig in &older {
        if !read_into(&mut db, &rpc, &program, &layouts, ours, sig)? {
            return Err(format!("{sig}: not returned whole by the endpoint; run again to finish reading an older index's transactions"));
        }
    }

    // Signatures missed on an earlier run: try them again first.
    let missed = db::pending(&db)?;
    if !missed.is_empty() {
        eprintln!("{} transactions missed before: reading them again", missed.len());
    }
    let mut n_missed = 0;
    for sig in &missed {
        n_missed += usize::from(!read_into(&mut db, &rpc, &program, &layouts, ours, sig)?);
    }

    // Signatures come newest first, a page of up to 1000 at a time; stop at the first page that
    // reaches transactions already kept.
    let listed_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs() as i64;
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

    let mut n_tx = 0;
    for s in &sigs {
        let sig = s["signature"].as_str().ok_or("signature without signature")?;
        if read_into(&mut db, &rpc, &program, &layouts, ours, sig)? {
            n_tx += 1;
        } else {
            n_missed += 1;
        }
    }
    db::set_last_read(&db, listed_at)?;
    let n_pending = db::pending(&db)?.len();
    eprintln!("{n_tx} transactions read; {n_missed} not returned by the endpoint, {n_pending} left to read again");
    Ok(())
}

/// Read one transaction into the index. A finalized signature the endpoint does not return (yet)
/// is kept in `pending` and read again on the next run: `false`. One that is not for this decoder is
/// an error, and is not kept, so the next run stops there too (`ours`: the slot of our deployment).
fn read_into(db: &mut rusqlite::Connection, rpc: &str, program: &str, layouts: &Value, ours: Option<u64>, sig: &str) -> Res<bool> {
    let tx = call(rpc, "getTransaction", json!([sig, { "encoding": "json", "commitment": "finalized", "maxSupportedTransactionVersion": 1 }]))?;
    std::thread::sleep(PAUSE);
    if !ledger::whole(&tx) {
        // It may be the upgrade itself: go past it only while the chain still runs our build.
        if ours.is_some() && deploy::deploy_slot(rpc, program)? != ours {
            return Err(format!("{sig}: not returned by the endpoint, and {program} was deployed again, extended or closed since: run again later"));
        }
        eprintln!("{sig}: not returned whole by the endpoint; read again next run");
        db::add_pending(db, sig)?;
        return Ok(false);
    }
    let r = ledger::read(&tx, program, layouts);
    if let Some(why) = ours.and_then(|ours| deploy::refusal(ours, r.slot, ledger::upgrades(&tx, program))) {
        return Err(format!("{program}: {why} ({sig}); everything before it is kept. Follow docs/REDEPLOY.md"));
    }
    let t = Tx {
        signature: sig,
        program,
        slot: r.slot,
        block_time: r.block_time,
        ok: r.ok,
        payer: &r.payer,
        fee: r.fee,
        compute_units: r.compute_units,
        payer_delta: r.payer_delta,
        log_cut: r.log_cut,
        position: r.position,
    };
    db::add_tx(db, &t, &r.ixs, &r.tokens, &r.sol, &r.unreleased, &r.requests)?;
    for ix in &r.ixs {
        let subject = ix.accounts.get("request").or_else(|| ix.accounts.get("seat")).and_then(Value::as_str).unwrap_or("");
        let failed = if r.ok { "" } else { "  (failed)" };
        println!("slot {:>10}  {:<16} {subject}{failed}", t.slot, ix.name);
    }
    Ok(true)
}
