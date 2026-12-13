//! Reading one transaction from the ledger (an RPC `getTransaction` result, JSON encoding): who paid
//! what, the program's instructions with their accounts named, and the token balance changes.

use crate::db::{Ix, RequestEvent, SolChange, Unreleased, TokenChange};
use base64::Engine;
use pqtlsn_sol_wire::{account::{event, request::{EXPIRED, EXPIRED_UNRELEASED_BY_SEAT, MODE_POOL}}, ix as wire};
use serde_json::{json, Value};

/// Instruction tags and account lists, generated from the wire crate by `scripts/gen-layouts.sh`.
pub const LAYOUTS: &str = include_str!("../layouts.json");

/// What the index keeps of one transaction.
pub struct Read {
    pub slot: u64,
    /// The transaction's place in its block.
    pub position: Option<u64>,
    pub block_time: Option<i64>,
    pub ok: bool,
    pub payer: String,
    pub fee: u64,
    pub compute_units: Option<u64>,
    /// The fee payer's whole SOL change: fee plus rent put down or returned.
    pub payer_delta: i64,
    pub ixs: Vec<Ix>,
    pub tokens: Vec<TokenChange>,
    pub sol: Vec<SolChange>,
    /// The program's own record of a seat that did not release (its `pqtlsn/unreleased` event).
    pub unreleased: Vec<Unreleased>,
    /// The program's own record of how requests concluded and settled (its `pqtlsn/request` events).
    pub requests: Vec<RequestEvent>,
    /// The node cut the log short (it keeps about 10 kB a transaction), so an event may be missing.
    pub log_cut: bool,
}

/// Whether the endpoint sent the transaction with all that `read` takes from its record. A node may leave parts of it
/// out (`null`); read so, the transaction would pass for one that cost, moved and logged nothing.
pub fn whole(tx: &Value) -> bool {
    let meta = &tx["meta"];
    meta.get("err").is_some() && ["logMessages", "innerInstructions", "preBalances", "postBalances", "preTokenBalances", "postTokenBalances"].iter().all(|part| meta[part].is_array())
}

pub fn read(tx: &Value, program: &str, layouts: &Value) -> Read {
    let keys = account_keys(tx);
    let meta = &tx["meta"];
    let (events, units) = own_log(tx, program);
    let requests: Vec<RequestEvent> = events.iter().filter_map(|(pos, e)| request_event(*pos, e)).collect();
    let mut unreleased: Vec<Unreleased> = events.iter().filter_map(|(_, e)| unreleased_event(e, layouts)).collect();
    // A settlement logs its own event before the one against the seat: where the log was cut between the two, the
    // first still says that the seat did not release.
    for e in requests.iter().filter(|e| e.settled && (e.state, e.code) == (EXPIRED, EXPIRED_UNRELEASED_BY_SEAT)) {
        if let (Some(seat), false) = (&e.seat, unreleased.iter().any(|u| u.request == e.request)) {
            unreleased.push(Unreleased { request: e.request.clone(), seat: seat.clone() });
        }
    }
    let mut ixs = program_instructions(tx, &keys, program, layouts);
    for (ix, units) in ixs.iter_mut().zip(units) {
        ix.units = units;
    }
    Read {
        slot: tx["slot"].as_u64().unwrap_or(0),
        position: tx["transactionIndex"].as_u64(),
        block_time: tx["blockTime"].as_i64(),
        ok: meta["err"].is_null(),
        // The fee payer is the first account key.
        payer: keys.first().copied().unwrap_or("").to_string(),
        fee: meta["fee"].as_u64().unwrap_or(0),
        compute_units: meta["computeUnitsConsumed"].as_u64(),
        payer_delta: meta["postBalances"][0].as_i64().zip(meta["preBalances"][0].as_i64()).map_or(0, |(post, pre)| post - pre),
        ixs,
        tokens: token_changes(tx, &keys),
        sol: sol_changes(tx, &keys),
        unreleased,
        requests,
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

/// One event: the parts of one `sol_log_data`.
type Event = Vec<Vec<u8>>;

/// What the log says of the program's own calls: the events it wrote (the `Program data:` lines written while it,
/// not a program it called or that called it, is running), each with the call that wrote it, and the compute units each of its calls used, in the
/// order they began. A failed transaction's events never happened.
fn own_log(tx: &Value, program: &str) -> (Vec<(usize, Event)>, Vec<Option<u64>>) {
    let b64 = base64::engine::general_purpose::STANDARD;
    // Each running program, and for ours which of its calls it is.
    let mut running: Vec<(&str, usize)> = Vec::new();
    let (mut events, mut units) = (Vec::new(), Vec::new());
    for line in tx["meta"]["logMessages"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let words: Vec<&str> = line.split(' ').collect();
        let top = running.last().copied();
        match words.as_slice() {
            // What a program prints (`Program log: ...`) is its own words, whatever they say.
            ["Program", "log:", ..] => {}
            ["Program", id, "invoke", _] => {
                running.push((id, units.len()));
                if *id == program {
                    units.push(None);
                }
            }
            ["Program", id, "consumed", used, "of", ..] if *id == program && top.is_some_and(|t| t.0 == program) => units[top.unwrap().1] = used.parse().ok(),
            ["Program", id, "success"] | ["Program", id, "failed:", ..] if top.is_some_and(|t| t.0 == *id) => {
                running.pop();
            }
            ["Program", "data:", parts @ ..] if top.is_some_and(|t| t.0 == program) => events.extend(parts.iter().map(|p| b64.decode(p).ok()).collect::<Option<Event>>().map(|e| (top.unwrap().1, e))),
            _ => {}
        }
    }
    if !tx["meta"]["err"].is_null() {
        events.clear();
    }
    (events, units)
}

/// `[unreleased tag, request (32), seat (32)]`.
fn unreleased_event(parts: &[Vec<u8>], layouts: &Value) -> Option<Unreleased> {
    let [tag, request, seat] = parts else { return None };
    let ours = layouts["unreleased_event"].as_str().filter(|t| !t.is_empty())?;
    (tag == ours.as_bytes()).then_some(())?;
    Some(Unreleased { request: crate::json::b58(request[..].try_into().ok()?), seat: crate::json::b58(seat[..].try_into().ok()?) })
}

/// `[event::REQUEST_TAG, body]`, the body as the wire crate lays it out; `None` when it is of another length
/// than it says, or of a kind the wire crate does not know. `pos`: which of the program's calls logged it.
fn request_event(pos: usize, parts: &[Vec<u8>]) -> Option<RequestEvent> {
    use event::request as at;
    let [tag, body] = parts else { return None };
    if tag != event::REQUEST_TAG || body.len() < at::VALUE || body.len() > at::MAX_LEN || body.len() != at::VALUE + usize::from(body[at::RESULT_LEN]) {
        return None;
    }
    let settled = match body[at::KIND] {
        event::CONCLUDED => false,
        event::SETTLED => true,
        _ => return None,
    };
    let key = |from: usize| -> Option<[u8; 32]> { body.get(from..from + 32)?.try_into().ok() };
    let named = |from: usize| key(from).filter(|k| *k != [0; 32]).map(|k| crate::json::b58(&k));
    Some(RequestEvent {
        pos,
        settled,
        state: body[at::STATE],
        code: u32::from_le_bytes(body[at::CODE..at::CODE + 4].try_into().ok()?),
        request: crate::json::b58(&key(at::REQUEST)?),
        seat: named(at::SEAT),
        submitter: named(at::SUBMITTER),
        value: body[at::VALUE..].to_vec(),
    })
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

/// Every account whose SOL the transaction changed, by how much (lamports).
fn sol_changes(tx: &Value, keys: &[&str]) -> Vec<SolChange> {
    let balance = |k: &str, i: usize| tx["meta"][k][i].as_i64();
    let change = |(i, account): (usize, &&str)| Some(SolChange { account: account.to_string(), delta: balance("postBalances", i)? - balance("preBalances", i)? });
    keys.iter().enumerate().filter_map(change).filter(|c| c.delta != 0).collect()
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
            let name = layouts["tags"].as_object()?.iter().find(|(_, v)| is_tag(v)).map(|(k, _)| k.clone()).or_else(|| crate::attest_name(tag).map(String::from));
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
            Some(Ix { name: name.unwrap_or_else(|| format!("tag {tag}")), tag, accounts, fields, units: None })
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
            "prover_pay": c.prover_pay,
            "check": c.check,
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
        assert_eq!(r.sol.iter().find(|c| c.account == r.payer).unwrap().delta, r.payer_delta);
        // Released: no such event.
        assert!(r.unreleased.is_empty());
    }

    /// An attested seat's instruction takes its name from the wire crate, and one that no list has keeps its tag.
    #[test]
    fn an_instruction_outside_the_generated_list_is_named_only_where_upstream_names_it() {
        let name = |tag: u8| {
            let mut tx: Value = serde_json::from_str(include_str!("../tests/fixtures/settle.json")).unwrap();
            for ix in tx["transaction"]["message"]["instructions"].as_array_mut().unwrap() {
                ix["data"] = json!(bs58::encode([tag]).into_string());
            }
            read(&tx, PROGRAM, &serde_json::from_str(LAYOUTS).unwrap()).ixs[0].name.clone()
        };
        assert_eq!([name(45), name(12), name(200)], ["TDX_BUFFER_POST", "SETTLE", "tag 200"]);
    }

    /// Each event stands at the instruction that logged it, and a transaction with a part of its record missing is not read.
    #[test]
    fn a_real_settlement_s_event_is_its_settle_s() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let mut ends = Vec::new();
        for tx in &reopened() {
            assert!(whole(tx));
            let r = read(tx, PROGRAM, &layouts);
            // SOL only moves, so every account's change is here: together they come to the fee.
            assert_eq!(r.sol.iter().map(|c| c.delta).sum::<i64>(), -i64::try_from(r.fee).unwrap());
            ends.extend(r.requests.iter().map(|e| (r.ixs[e.pos].name.clone(), e.settled, r.ixs[e.pos].accounts["request"] == json!(e.request))));
        }
        assert_eq!(ends, [("OPEN".to_string(), false, true), ("SETTLE".to_string(), true, true)]);
        let tx = &reopened()[0];
        for part in ["err", "logMessages", "innerInstructions", "preBalances", "postTokenBalances"] {
            let mut tx = tx.clone();
            tx["meta"].as_object_mut().unwrap().remove(part);
            assert!(!whole(&tx), "{part}");
        }
        assert!(!whole(&json!({ "meta": null })));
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

    /// The same request's own events: concluded with its answer, then settled, both with the seat and the key
    /// of the attempt that was released.
    #[test]
    fn a_real_request_logs_its_conclusion_and_its_settlement() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let txs: Vec<Read> = reopened().iter().map(|tx| read(tx, PROGRAM, &layouts)).collect();
        let commit = txs.iter().flat_map(|r| &r.ixs).filter(|i| i.name == "COMMIT").last().unwrap();
        let events: Vec<&RequestEvent> = txs.iter().flat_map(|r| &r.requests).collect();
        assert_eq!(events.iter().map(|e| e.settled).collect::<Vec<_>>(), [false, true]);
        for e in events {
            assert_eq!((crate::state_name(e.state), e.code), ("FULFILLED", 0));
            assert_eq!((json!(e.request), json!(e.seat), json!(e.submitter)), (commit.accounts["request"].clone(), commit.accounts["seat"].clone(), commit.accounts["submitter"].clone()));
            assert!(!e.value.is_empty());
        }
        // A request nothing committed names no seat and no key.
        let mut body = vec![0u8; event::request::VALUE];
        body[event::request::KIND] = event::SETTLED;
        let e = request_event(0, &[event::REQUEST_TAG.to_vec(), body]).unwrap();
        assert_eq!((e.seat, e.submitter, e.value), (None, None, vec![]));
    }

    /// The log of one transaction, read: `lines` as a node would give them.
    fn logged(lines: &[String], err: Value) -> Read {
        read(&json!({ "slot": 1, "meta": { "err": err, "logMessages": lines } }), PROGRAM, &serde_json::from_str(LAYOUTS).unwrap())
    }

    /// The two events as the program writes them: one `pqtlsn/unreleased`, one `pqtlsn/request` with `value`.
    fn event_lines(value: &[u8]) -> [String; 2] {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let mut body = vec![7u8; event::request::VALUE];
        body[event::request::KIND] = event::CONCLUDED;
        body[event::request::RESULT_LEN] = value.len() as u8;
        body.extend(value);
        [format!("Program data: {} {} {}", b64(event::UNRELEASED_TAG), b64(&[1; 32]), b64(&[2; 32])), format!("Program data: {} {}", b64(event::REQUEST_TAG), b64(&body))]
    }

    /// Any program can write the same bytes into the log: around its call to ours, or called by ours. Only
    /// what ours wrote counts, or a stranger could charge a seat with a missing release, or make up an answer.
    #[test]
    fn only_the_program_itself_can_log_its_events() {
        const EVIL: &str = "Evi1111111111111111111111111111111111111111";
        let [a, b] = event_lines(b"x");
        let (enter, leave) = (|id: &str, n: u32| format!("Program {id} invoke [{n}]"), |id: &str| format!("Program {id} success"));
        let count = |lines: &[String]| { let r = logged(lines, Value::Null); (r.unreleased.len(), r.requests.len()) };
        assert_eq!(count(&[enter(PROGRAM, 1), a.clone(), b.clone(), leave(PROGRAM)]), (1, 1));
        // Before, between and after the program's own run, and inside a program it called.
        assert_eq!(count(&[enter(EVIL, 1), a.clone(), b.clone(), enter(PROGRAM, 2), leave(PROGRAM), a.clone(), b.clone(), leave(EVIL)]), (0, 0));
        assert_eq!(count(&[enter(PROGRAM, 1), enter(EVIL, 2), a.clone(), b.clone(), leave(EVIL), leave(PROGRAM)]), (0, 0));
        assert_eq!(count(&[a.clone(), b.clone()]), (0, 0));
        // Printed words are no calls: these neither start the program, nor end it, nor hide what it writes next.
        let say = |s: &str| format!("Program log: {s}");
        let fake = [say(&enter(PROGRAM, 1)), say("invoke [1]"), say(&format!("{PROGRAM} invoke [1]")), say(&a), say(&b), format!("Program log: x\n{}", enter(PROGRAM, 1))];
        assert_eq!(count(&[&[enter(EVIL, 1)][..], &fake, &[a.clone(), b.clone(), leave(EVIL)]].concat()), (0, 0));
        assert_eq!(count(&[&[enter(EVIL, 1)][..], &fake, &[enter(PROGRAM, 2), say("success"), a.clone(), b.clone(), leave(PROGRAM), leave(EVIL)]].concat()), (1, 1));
        // A printed "invoke" inside the program's own run does not take its place.
        assert_eq!(count(&[enter(PROGRAM, 1), say("invoke [1]"), a.clone(), b.clone(), leave(PROGRAM)]), (1, 1));
        // A failed transaction is undone, whatever it logged on the way.
        let failed = logged(&[enter(PROGRAM, 1), a, b, leave(PROGRAM)], json!({ "InstructionError": [1, "Custom"] }));
        assert_eq!((failed.unreleased.len(), failed.requests.len()), (0, 0));
    }

    /// The settlement's own event comes before the one against the seat: a log cut between them still tells.
    #[test]
    fn a_log_cut_after_the_settlement_s_event_still_names_the_seat() {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let line = |state: u8, code: u32| {
            let mut body = vec![0u8; event::request::VALUE];
            (body[event::request::KIND], body[event::request::STATE]) = (event::SETTLED, state);
            body[event::request::CODE..event::request::CODE + 4].copy_from_slice(&code.to_le_bytes());
            body[event::request::REQUEST..event::request::REQUEST + 32].copy_from_slice(&[1; 32]);
            body[event::request::SEAT..event::request::SEAT + 32].copy_from_slice(&[2; 32]);
            format!("Program data: {} {}", b64(event::REQUEST_TAG), b64(&body))
        };
        let [unreleased, _] = event_lines(b"");
        let count = |lines: &[String]| logged(&[&[format!("Program {PROGRAM} invoke [1]")][..], lines].concat(), Value::Null).unreleased.len();
        assert_eq!(count(&[line(EXPIRED, EXPIRED_UNRELEASED_BY_SEAT), "Log truncated".into()]), 1);
        // Both there: one missing release, not two.
        assert_eq!(count(&[line(EXPIRED, EXPIRED_UNRELEASED_BY_SEAT), unreleased]), 1);
        // Expired for another reason, or not expired: nothing against the seat.
        assert_eq!(count(&[line(EXPIRED, 1), "Log truncated".into()]), 0);
        assert_eq!(count(&[line(EXPIRED + 1, EXPIRED_UNRELEASED_BY_SEAT)]), 0);
    }

    /// A step's compute units are its own call's, with what it called, not the transaction's.
    #[test]
    fn each_call_has_its_own_compute_units() {
        let r = fixture("settle");
        assert_eq!(r.ixs.iter().map(|i| i.units).collect::<Vec<_>>(), [Some(17_102)]);
        assert_eq!(r.compute_units, Some(17_252), "with the compute budget instruction beside it");
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let last = read(reopened().last().unwrap(), PROGRAM, &layouts);
        assert_eq!(last.ixs.iter().map(|i| i.units).collect::<Vec<_>>(), [Some(14_793), Some(13_031), Some(2_033), Some(4_717)]);
    }

    /// An event of another shape is not guessed at, and an answer is kept as it is, whatever its bytes.
    #[test]
    fn malformed_events_are_refused_and_any_answer_is_kept() {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let one = |line: String| { let r = logged(&[format!("Program {PROGRAM} invoke [1]"), line, format!("Program {PROGRAM} success")], Value::Null); (r.unreleased.len(), r.requests) };
        for value in [&b""[..], b"0.0421", b"<img src=x onerror=alert(1)>\0\n", &[0xff; 128]] {
            let [_, line] = event_lines(value);
            let (_, got) = one(line.clone());
            assert_eq!(got.iter().map(|e| e.value.as_slice()).collect::<Vec<_>>(), [value]);
            let body = base64::engine::general_purpose::STANDARD.decode(line.rsplit(' ').next().unwrap()).unwrap();
            let refused = |b: &[u8]| one(format!("Program data: {} {}", b64(event::REQUEST_TAG), b64(b))).1.is_empty();
            for n in 0..body.len() {
                assert!(refused(&body[..n]), "cut to {n}");
            }
            assert!(refused(&[&body[..], &[0]].concat()));
            for kind in [0, 3, 255] {
                assert!(refused(&[&[kind], &body[1..]].concat()), "kind {kind}");
            }
        }
        // A value longer than the program can log, its length honest.
        let mut long = vec![0u8; event::request::VALUE + 129];
        (long[event::request::KIND], long[event::request::RESULT_LEN]) = (event::CONCLUDED, 129);
        assert!(one(format!("Program data: {} {}", b64(event::REQUEST_TAG), b64(&long))).1.is_empty());
        // Keys of another length, a part missing, a part too many, a part that is not base64.
        let (tag, key) = (b64(event::UNRELEASED_TAG), b64(&[1; 32]));
        for parts in [format!("{tag} {key} {}", b64(&[1; 31])), format!("{tag} {} {key}", b64(&[1; 33])), format!("{tag} {key}"), format!("{tag} {key} {key} {key}"), format!("{tag} !! {key} {key}"), format!("{} {key} {key}", b64(b"pqtlsn/silent"))] {
            assert_eq!(one(format!("Program data: {parts}")).0, 0, "{parts}");
        }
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
        // A transaction of an earlier deployment: it names that program among its accounts, and calls others.
        const EARLIER: &str = "GV2fcXGfYYjG7nfPVyQz5EHHRdMXstRqwWJTjTEkZjA3";
        let text = include_str!("../tests/fixtures/no_program_ix.json");
        assert!(text.contains(EARLIER));
        let r = read(&serde_json::from_str(text).unwrap(), EARLIER, &serde_json::from_str(LAYOUTS).unwrap());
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
