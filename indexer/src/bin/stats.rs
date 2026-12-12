//! What the index says about the program: request volume, how requests ended, how reliable each
//! seat is, the fees settlements paid, and what a request cost each party.
//!
//!   stats [--db FILE] [--json]
//!
//! Reads only the index (`backfill` and `watch` fill it); asks no RPC node. With `--json`, prints
//! the same numbers as one JSON object (what the stats page reads) instead of text.

use pqtlsn_explorer_indexer::{db, rpc::Res};
use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Map, Value};

/// Per request, from its successful instructions: when it was created and in which transaction,
/// its terms, which seat it named, whether it was sealed (a response committed), released (the seat
/// signed) and settled, and so how it ended.
const REQUESTS: &str = "
WITH steps AS (
    SELECT i.request, i.name, i.seat, i.fields, i.accounts, i.tx, t.block_time
    FROM ix i JOIN tx t ON t.id = i.tx
    WHERE t.ok AND i.request IS NOT NULL
),
r AS (
    SELECT request,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN block_time END) AS created,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN tx END) AS create_tx,
           MAX(CASE WHEN name = 'SETTLE' THEN tx END) AS settle_tx,
           MAX(CASE WHEN name = 'SETTLE' THEN block_time END) AS settled_time,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN fields END) AS fields,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN json_extract(accounts, '$.mint') END) AS mint,
           MAX(seat) AS seat,
           MAX(name = 'SEAL') AS sealed,
           MAX(name = 'RELEASE') AS released,
           MAX(name = 'SETTLE') AS settled
    FROM steps GROUP BY request
),
-- Outcomes in upstream's words (its explorer's `stateWords`). A released request is opened later to
-- its conclusion (fulfilled, unanswered, no answer, faulted), which only the request account holds:
-- the ledger does not log it, so it is not told apart here.
-- A seat is silent only where the program says so: its `pqtlsn/silent` event, logged at settlement
-- for a committed request the seat never released. A request settled before any commit expired
-- without a release, and is not the seat's fault.
quiet AS (SELECT DISTINCT s.request FROM silent s JOIN tx t ON t.id = s.tx WHERE t.ok)
SELECT r.*, r.request IN (SELECT request FROM quiet) AS silent,
       CASE WHEN NOT settled THEN 'not settled yet'
            WHEN released THEN 'released: the seat released the key'
            WHEN r.request IN (SELECT request FROM quiet) THEN 'expired: the seat stayed silent'
            ELSE 'expired without a release' END AS outcome
FROM r
";

const SUMMARY: &str = "
SELECT (SELECT COUNT(*) FROM tx) AS transactions, (SELECT COUNT(*) FROM req) AS requests,
       (SELECT COUNT(DISTINCT seat) FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'CREATE_SEAT') AS seats,
       (SELECT GROUP_CONCAT(DISTINCT program) FROM tx) AS program,
       (SELECT MIN(block_time) FROM tx) AS first_time, (SELECT MAX(block_time) FROM tx) AS last_time,
       (SELECT MAX(slot) FROM tx) AS last_slot
";

const PER_DAY: &str = "
SELECT date(created, 'unixepoch') AS day, COUNT(*) AS requests
FROM req WHERE created IS NOT NULL GROUP BY 1 ORDER BY 1
";

const OUTCOMES: &str = "SELECT outcome, COUNT(*) AS requests FROM req GROUP BY 1 ORDER BY 2 DESC";

/// The newest requests, each with what is needed to check it: its terms (where the wire crate
/// decodes them), and the transactions that created and settled it.
const REQUEST_LIST: &str = "
SELECT r.request, r.created, r.outcome, r.seat,
       json_extract(r.fields, '$.url') AS url, json_extract(r.fields, '$.mode') AS mode,
       json_extract(r.fields, '$.prover_fee') AS prover_fee, json_extract(r.fields, '$.seat_fee') AS seat_fee,
       (SELECT decimals FROM token_change c WHERE c.mint = r.mint LIMIT 1) AS decimals,
       (SELECT signature FROM tx WHERE id = r.create_tx) AS create_signature,
       (SELECT signature FROM tx WHERE id = r.settle_tx) AS settle_signature
FROM req r ORDER BY r.created IS NULL, r.created DESC LIMIT 200
";

/// Of the settled requests the seat answered for (it released, or the program logged it silent),
/// how many it released. The owner comes
/// from the seat's own (successful) CREATE_SEAT: anyone can send a failing one that names it.
/// Each seat's owner: the account that created it (a successful CreateSeat; a failed one can name any
/// seat). An owner key is what the ledger shows; one operator may hold several.
const OWNER_OF: &str = "
SELECT seat, MAX(json_extract(accounts, '$.owner')) AS owner
FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'CREATE_SEAT' GROUP BY seat
";

const SEATS: &str = "
SELECT req.seat AS seat, owners.owner AS owner, COUNT(*) AS sealed, SUM(released) AS released
FROM req LEFT JOIN owners ON owners.seat = req.seat
WHERE settled AND (released OR silent) AND req.seat IS NOT NULL
GROUP BY req.seat ORDER BY 3 DESC, 1
";

/// Seats grouped by owner: how many it created, how many answered a request, and their combined
/// record (as in SEATS). Upstream's trust model: combining seats helps only across operators.
const OWNERS: &str = "
WITH answered AS (
    SELECT seat, COUNT(*) AS n, SUM(released) AS released FROM req
    WHERE settled AND (released OR silent) AND seat IS NOT NULL GROUP BY seat
)
SELECT o.owner AS owner, COUNT(*) AS seats, COUNT(a.seat) AS seats_answering,
       COALESCE(SUM(a.n), 0) AS answered, COALESCE(SUM(a.released), 0) AS released
FROM owners o LEFT JOIN answered a ON a.seat = o.seat
GROUP BY o.owner ORDER BY 2 DESC, 4 DESC, 1
";

/// Each seat's last 30 days (counted back from the newest transaction), by the day a request
/// settled: how many requests the seat released, and how many the program logged it silent for.
const SEAT_DAYS: &str = "
SELECT seat, date(settled_time, 'unixepoch') AS day, SUM(released) AS released, SUM(silent) AS silent
FROM req
WHERE settled AND (released OR silent) AND seat IS NOT NULL
  AND settled_time > (SELECT MAX(block_time) FROM tx) - 30 * 86400
GROUP BY 1, 2 ORDER BY 1, 2
";

/// A settlement's token accounts by role; an account that fills two roles in one settlement (a
/// requester that is its own prover) cannot be split, and is left out.
const FEES: &str = "
WITH s AS (SELECT ix.tx, accounts FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'SETTLE'),
r AS (SELECT tx, 'prover' AS role, json_extract(accounts, '$.prover_token') AS account FROM s
      UNION ALL SELECT tx, 'seat owner', json_extract(accounts, '$.seat_owner_token') FROM s
      UNION ALL SELECT tx, 'builder', json_extract(accounts, '$.builder_token') FROM s
      UNION ALL SELECT tx, 'requester refund', json_extract(accounts, '$.requester_token') FROM s),
single AS (SELECT * FROM r WHERE (tx, account) IN (SELECT tx, account FROM r GROUP BY 1, 2 HAVING COUNT(*) = 1))
SELECT role, c.mint AS mint, c.decimals AS decimals, COUNT(*) AS settlements, SUM(c.delta) AS amount
FROM single JOIN token_change c USING (tx, account) WHERE c.delta > 0
GROUP BY role, c.mint ORDER BY 5 DESC
";

/// Every transaction a request took, failed ones too (a failed transaction still pays its fee), by
/// who paid for it: the prover (whoever committed the response), the requester (who owns the request,
/// whoever paid for its creation), both (a request proved by its own requester), or someone else (anyone may open,
/// settle or close). Rent a party put down and got back nets out of its SOL change.
const COSTS: &str = "
-- Failed transactions count (they cost their payer), but only for a request that exists: one that
-- a successful instruction named.
WITH parts AS (SELECT DISTINCT i.request, t.id, t.payer, t.fee, t.compute_units, t.payer_delta
               FROM ix i JOIN tx t ON t.id = i.tx WHERE i.request IN (SELECT request FROM req)),
prover AS (SELECT i.request, MAX(json_extract(i.accounts, '$.submitter')) AS who
           FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name = 'COMMIT' GROUP BY 1),
-- The requester owns the request; a sponsor may pay for its creation (CreateRequest's `payer`).
requester AS (SELECT i.request, MAX(json_extract(i.accounts, '$.requester')) AS who
              FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name = 'CREATE_REQUEST' GROUP BY 1),
per AS (SELECT p.request,
               CASE WHEN p.payer = pr.who AND p.payer = rq.who THEN 'requester proving itself'
                    WHEN p.payer = pr.who THEN 'prover'
                    WHEN p.payer = rq.who THEN 'requester'
                    ELSE 'someone else' END AS role,
               COUNT(*) AS txs, SUM(p.fee) AS fees, SUM(p.payer_delta) AS net, SUM(p.compute_units) AS cu
        FROM parts p LEFT JOIN prover pr USING (request) LEFT JOIN requester rq USING (request)
        GROUP BY 1, 2)
SELECT role, COUNT(*) AS requests, AVG(txs) AS transactions, AVG(fees) AS fee_lamports,
       AVG(net) AS net_lamports, AVG(cu) AS compute_units
FROM per GROUP BY role ORDER BY 2 DESC
";

/// Compute units per program instruction, the cost of each step on the chain.
/// A transaction's compute units are those of all its instructions together, so a step is measured
/// only on successful transactions that hold it alone (RELEASE and OPEN often go together).
const STEPS: &str = "
SELECT name AS step, COUNT(*) AS count, AVG(compute_units) AS compute_units
FROM ix JOIN tx ON tx.id = ix.tx
WHERE ok AND (SELECT COUNT(*) FROM ix j WHERE j.tx = ix.tx) = 1
GROUP BY name ORDER BY 3 DESC
";

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.iter().position(|a| a == "--db").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "index.db".into());
    let (summary, sections) = compute(&db::open(&path)?)?;

    if args.iter().any(|a| a == "--json") {
        let mut out = Map::new();
        out.insert("summary".into(), Value::Object(summary));
        for (name, r) in sections {
            out.insert(name.into(), Value::Array(r.into_iter().map(Value::Object).collect()));
        }
        println!("{}", Value::Object(out));
        return Ok(());
    }

    let s = |k: &str| summary.get(k).cloned().unwrap_or(Value::Null);
    println!("{} transactions, {} requests, {} seats, slot {}", s("transactions"), s("requests"), s("seats"), s("last_slot"));
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    let num = |v: &Value| v.as_f64().unwrap_or(0.0);
    let int = |v: &Value| v.as_i64().unwrap_or(0);
    for (name, r) in &sections {
        println!();
        match *name {
            "per_day" => println!("Requests created per day"),
            "outcomes" => println!("How requests ended"),
            "requests" => println!("Newest requests (up to 200)"),
            "seats" => println!("Seats: of the settled requests the seat answered for, how many it released (the rest the program logged as silent)"),
            "owners" => println!("Seats by owner (the key that created them; one operator may hold several): seats, seats that answered a request, released of the settled requests they answered"),
            "seat_days" => println!("Seats by day (last 30 days): released / left silent"),
            "fees" => println!("Fees paid at settlement (token balance changes; an account with two roles in one settlement is left out)"),
            "costs" => println!("What a request cost each party in SOL (average per request the party took part in)"),
            _ => println!("Compute units per step"),
        }
        if r.is_empty() {
            println!("  (none)");
        }
        for row in r {
            let g = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
            match *name {
                "per_day" => println!("  {}  {:>4}", text(&g("day")), int(&g("requests"))),
                "outcomes" => println!("  {:>4}  {}", int(&g("requests")), text(&g("outcome"))),
                "requests" => {
                    let when = g("created").as_i64().map_or_else(|| "?".to_string(), |t| t.to_string());
                    let url = g("url").as_str().unwrap_or("(older layout, terms not decoded)").to_string();
                    println!("  {}  {when}  {:<34}  {url}", text(&g("request")), text(&g("outcome")));
                }
                "seats" => {
                    let (sealed, released) = (num(&g("sealed")), num(&g("released")));
                    let owner = g("owner").as_str().unwrap_or("?").to_string();
                    println!("  {}  owner {owner}  {released}/{sealed} released ({:.0}%)", text(&g("seat")), released * 100.0 / sealed.max(1.0));
                }
                "owners" => println!(
                    "  {}  {:>3} seats, {:>3} answering  {}/{} released",
                    text(&g("owner")),
                    int(&g("seats")),
                    int(&g("seats_answering")),
                    int(&g("released")),
                    int(&g("answered"))
                ),
                "seat_days" => println!("  {}  {}  {} / {}", text(&g("seat")), text(&g("day")), int(&g("released")), int(&g("silent"))),
                "fees" => {
                    let units = num(&g("amount")) / 10f64.powf(num(&g("decimals")));
                    println!("  {:<17} {units:>14.2}  in {:>3} settlements  (mint {})", text(&g("role")), int(&g("settlements")), text(&g("mint")));
                }
                "costs" => println!(
                    "  {:<25} in {:>3} requests: {:>4.1} transactions, fees {:.6} SOL, net SOL change {:+.6} (rent included), {:>7.0} compute units",
                    text(&g("role")),
                    int(&g("requests")),
                    num(&g("transactions")),
                    num(&g("fee_lamports")) / 1e9,
                    num(&g("net_lamports")) / 1e9,
                    num(&g("compute_units"))
                ),
                _ => println!("  {:<16} {:>4}x  {:>8.0} compute units", text(&g("step")), int(&g("count")), num(&g("compute_units"))),
            }
        }
    }
    Ok(())
}

type Rows = Vec<Map<String, Value>>;

/// The summary and every section, each a list of rows.
fn compute(db: &Connection) -> Res<(Map<String, Value>, Vec<(&'static str, Rows)>)> {
    db.execute_batch(&format!("CREATE TEMP VIEW IF NOT EXISTS req AS {REQUESTS}; CREATE TEMP VIEW IF NOT EXISTS owners AS {OWNER_OF}")).map_err(|e| e.to_string())?;
    let summary = rows(db, SUMMARY)?.into_iter().next().unwrap_or_default();
    let mut sections = Vec::new();
    for (name, sql) in [("per_day", PER_DAY), ("outcomes", OUTCOMES), ("requests", REQUEST_LIST), ("seats", SEATS), ("owners", OWNERS), ("seat_days", SEAT_DAYS), ("fees", FEES), ("costs", COSTS), ("steps", STEPS)] {
        sections.push((name, rows(db, sql)?));
    }
    Ok((summary, sections))
}

/// A query's rows as JSON objects keyed by column name.
fn rows(db: &Connection, sql: &str) -> Res<Rows> {
    let mut q = db.prepare(sql).map_err(|e| e.to_string())?;
    let names: Vec<String> = q.column_names().into_iter().map(String::from).collect();
    let mut out = Vec::new();
    let mut r = q.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = r.next().map_err(|e| e.to_string())? {
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            let v = match row.get_ref(i).map_err(|e| e.to_string())? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(x) => json!(x),
                ValueRef::Real(x) => json!(x),
                ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                ValueRef::Blob(_) => Value::Null,
            };
            m.insert(n.clone(), v);
        }
        out.push(m);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pqtlsn_explorer_indexer::db::{add_tx, Ix, Silent, TokenChange, Tx};

    const MINT: &str = "mint";

    /// One transaction holding one program instruction with the given named accounts.
    fn tx(db: &mut Connection, n: u32, ok: bool, payer: &str, name: &str, accounts: &[(&str, &str)], tokens: &[(&str, i64)]) {
        let sig = format!("sig{n}");
        let t = Tx { signature: &sig, program: "prog", slot: u64::from(n), block_time: Some(86_400 + i64::from(n)), ok, payer, fee: 5000, compute_units: Some(1000), payer_delta: -5000 };
        let fields = (name == "CREATE_REQUEST").then(|| json!({ "url": format!("https://example.org/{n}"), "seat_fee": 1 }));
        let ix = Ix { name: name.into(), tag: 0, accounts: accounts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields };
        let tokens: Vec<TokenChange> = tokens.iter().map(|(a, d)| TokenChange { account: a.to_string(), mint: MINT.into(), decimals: 6, delta: *d }).collect();
        // A settlement whose seat never released carries the program's silent event.
        let silent: Vec<Silent> = accounts.iter().any(|(k, _)| *k == "silent").then(|| Silent { request: ix.accounts["request"].as_str().unwrap().into(), seat: "S".into() }).into_iter().collect();
        add_tx(db, &t, &[ix], &tokens, &silent).unwrap();
    }

    fn section<'a>(s: &'a [(&str, Rows)], name: &str) -> &'a Rows {
        &s.iter().find(|(n, _)| *n == name).unwrap().1
    }

    /// Five requests under one seat: released, left silent by the seat (a failed release does not
    /// count), expired without a release (twice) and still open.
    #[test]
    fn outcomes_seat_rates_and_fees_follow_the_instructions() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0;
        let mut step = |db: &mut Connection, ok: bool, payer: &str, name: &str, acc: &[(&str, &str)], tok: &[(&str, i64)]| {
            n += 1;
            tx(db, n, ok, payer, name, acc, tok);
        };
        step(&mut db, true, "op", "CREATE_SEAT", &[("owner", "op"), ("seat", "S")], &[]);
        // Anyone can send a transaction that fails: one naming the seat with another owner, one
        // naming a seat that does not exist, one naming a request that does not exist. None counts.
        step(&mut db, false, "evil", "CREATE_SEAT", &[("owner", "evil"), ("seat", "S")], &[]);
        step(&mut db, false, "evil", "CREATE_SEAT", &[("owner", "evil"), ("seat", "Fake")], &[]);
        step(&mut db, false, "evil", "SETTLE", &[("request", "Z"), ("seat", "S")], &[]);
        for r in ["A", "B", "C", "D", "E"] {
            // D's creation is paid by a sponsor: the requester (who owns the request) signs, but does not pay.
            let payer = if r == "D" { "sp" } else { "rq" };
            step(&mut db, true, payer, "CREATE_REQUEST", &[("payer", payer), ("requester", "rq"), ("request", r), ("seat", "S")], &[]);
        }
        for r in ["A", "B", "E"] {
            step(&mut db, true, "pv", "COMMIT", &[("submitter", "pv"), ("request", r), ("seat", "S")], &[]);
            step(&mut db, true, "pv", "SEAL", &[("submitter", "pv"), ("request", r)], &[]);
        }
        step(&mut db, true, "x", "RELEASE", &[("payer", "x"), ("request", "A"), ("seat", "S")], &[]);
        step(&mut db, false, "x", "RELEASE", &[("payer", "x"), ("request", "B"), ("seat", "S")], &[]);
        let settle = |r: &'static str| -> Vec<(&'static str, &'static str)> {
            vec![("request", r), ("escrow", "E"), ("seat", "S"), ("prover_token", "PT"), ("requester_token", "RT"), ("seat_owner_token", "OT"), ("builder_token", "BT")]
        };
        step(&mut db, true, "x", "SETTLE", &settle("A"), &[("E", -3_000_000), ("PT", 2_000_000), ("OT", 1_000_000)]);
        // B's seat never released: the program logs it as silent.
        let silent_b: Vec<_> = settle("B").into_iter().chain([("silent", "S")]).collect();
        step(&mut db, true, "x", "SETTLE", &silent_b, &[("E", -1_000_000), ("RT", 1_000_000)]);
        step(&mut db, true, "x", "SETTLE", &settle("C"), &[]);
        // E was sealed and never released, but the program did not log the seat as silent: no
        // proof, and not counted against the seat.
        step(&mut db, true, "x", "SETTLE", &settle("E"), &[]);

        // One transaction holding two steps (as RELEASE + OPEN often do): its compute units are the
        // two together, so neither step's average may count them.
        let both = Tx { signature: "bundle", program: "prog", slot: 999, block_time: Some(86_999), ok: true, payer: "x", fee: 5000, compute_units: Some(900_000), payer_delta: -5000 };
        let ix = |name: &str| Ix { name: name.into(), tag: 0, accounts: [("request".to_string(), json!("A"))].into_iter().collect(), fields: None };
        add_tx(&mut db, &both, &[ix("RELEASE"), ix("OPEN")], &[], &[]).unwrap();

        let (summary, s) = compute(&db).unwrap();
        assert_eq!(summary["requests"], json!(5));
        let steps = section(&s, "steps");
        let cu = |step: &str| steps.iter().find(|r| r["step"] == json!(step)).map(|r| r["compute_units"].clone());
        assert_eq!(cu("RELEASE"), Some(json!(1000.0)));
        assert_eq!(cu("OPEN"), None);
        assert_eq!(summary["seats"], json!(1));

        let outcome = |o: &str| section(&s, "outcomes").iter().find(|r| r["outcome"] == json!(o)).map(|r| r["requests"].clone());
        assert_eq!(outcome("released: the seat released the key"), Some(json!(1)));
        assert_eq!(outcome("expired: the seat stayed silent"), Some(json!(1)));
        assert_eq!(outcome("expired without a release"), Some(json!(2)));
        assert_eq!(outcome("not settled yet"), Some(json!(1)));

        let seats = section(&s, "seats");
        assert_eq!(seats.len(), 1);
        assert_eq!((&seats[0]["seat"], &seats[0]["owner"], &seats[0]["sealed"], &seats[0]["released"]), (&json!("S"), &json!("op"), &json!(2), &json!(1)));

        // By day: the seat released A and left B silent, both settled on the same day.
        let days = section(&s, "seat_days");
        assert_eq!(days.len(), 1);
        assert_eq!((&days[0]["seat"], &days[0]["day"], &days[0]["released"], &days[0]["silent"]), (&json!("S"), &json!("1970-01-02"), &json!(1), &json!(1)));

        let fee = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| r["amount"].clone());
        assert_eq!(fee("prover"), Some(json!(2_000_000)));
        assert_eq!(fee("seat owner"), Some(json!(1_000_000)));
        assert_eq!(fee("requester refund"), Some(json!(1_000_000)));
        assert_eq!(fee("builder"), None);

        // Each request is listed with its outcome, its terms and the transactions behind it.
        let list = section(&s, "requests");
        assert_eq!(list.len(), 5);
        let a = list.iter().find(|r| r["request"] == json!("A")).unwrap();
        assert_eq!(a["outcome"], json!("released: the seat released the key"));
        assert!(a["url"].as_str().unwrap().starts_with("https://example.org/"));
        assert_eq!(a["create_signature"], json!("sig5"));
        assert!(a["settle_signature"].as_str().is_some());
        let d = list.iter().find(|r| r["request"] == json!("D")).unwrap();
        assert_eq!(d["settle_signature"], Value::Null);

        // The prover paid for COMMIT and SEAL of A, B and E: two transactions per request.
        let prover = section(&s, "costs").iter().find(|r| r["role"] == json!("prover")).unwrap().clone();
        assert_eq!((&prover["requests"], &prover["transactions"]), (&json!(3), &json!(2.0)));
        // Someone else paid for the release and settlement of A, B, C and E, and the sponsor for the
        // creation of D; nobody for the made-up Z.
        let role = |name: &str| section(&s, "costs").iter().find(|r| r["role"] == json!(name)).unwrap().clone();
        assert_eq!(role("someone else")["requests"], json!(5));
        assert_eq!(role("requester")["requests"], json!(4));
    }

    /// Seats grouped by the owner that created them: a seat with no answered request still counts as
    /// the owner's, and a failed CreateSeat naming someone else's seat changes nothing.
    #[test]
    fn owners_group_their_seats_and_the_seats_record() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0;
        let mut step = |db: &mut Connection, ok: bool, name: &str, acc: &[(&str, &str)]| {
            n += 1;
            tx(db, n, ok, "x", name, acc, &[]);
        };
        step(&mut db, true, "CREATE_SEAT", &[("owner", "op"), ("seat", "S")]);
        step(&mut db, true, "CREATE_SEAT", &[("owner", "op"), ("seat", "T")]);
        step(&mut db, true, "CREATE_SEAT", &[("owner", "solo"), ("seat", "U")]);
        step(&mut db, false, "CREATE_SEAT", &[("owner", "evil"), ("seat", "S")]);
        // S answers A (released) and B (silent); U answers C (released); nobody asks T.
        for (r, seat) in [("A", "S"), ("B", "S"), ("C", "U")] {
            step(&mut db, true, "CREATE_REQUEST", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "COMMIT", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "SEAL", &[("request", r)]);
        }
        step(&mut db, true, "RELEASE", &[("request", "A"), ("seat", "S")]);
        step(&mut db, true, "RELEASE", &[("request", "C"), ("seat", "U")]);
        step(&mut db, true, "SETTLE", &[("request", "A"), ("seat", "S")]);
        step(&mut db, true, "SETTLE", &[("request", "B"), ("seat", "S"), ("silent", "S")]);
        step(&mut db, true, "SETTLE", &[("request", "C"), ("seat", "U")]);

        let (_, s) = compute(&db).unwrap();
        let owners = section(&s, "owners");
        let row = |o: &str| owners.iter().find(|r| r["owner"] == json!(o)).map(|r| (r["seats"].clone(), r["seats_answering"].clone(), r["answered"].clone(), r["released"].clone()));
        assert_eq!(owners.len(), 2);
        assert_eq!(owners[0]["owner"], json!("op"), "most seats first");
        assert_eq!(row("op"), Some((json!(2), json!(1), json!(2), json!(1))));
        assert_eq!(row("solo"), Some((json!(1), json!(1), json!(1), json!(1))));
        assert_eq!(row("evil"), None);
    }

    /// A token account that fills two roles in one settlement cannot be split, and is left out.
    #[test]
    fn a_token_account_with_two_roles_in_one_settlement_is_left_out_of_fees() {
        let mut db = db::open(":memory:").unwrap();
        tx(&mut db, 1, true, "rq", "CREATE_REQUEST", &[("payer", "rq"), ("request", "A"), ("seat", "S")], &[]);
        let acc = [("request", "A"), ("escrow", "E"), ("prover_token", "SAME"), ("requester_token", "SAME"), ("seat_owner_token", "OT")];
        tx(&mut db, 2, true, "x", "SETTLE", &acc, &[("E", -3), ("SAME", 2), ("OT", 1)]);
        let (_, s) = compute(&db).unwrap();
        let roles: Vec<&Value> = section(&s, "fees").iter().map(|r| &r["role"]).collect();
        assert_eq!(roles, vec![&json!("seat owner")]);
    }
}
