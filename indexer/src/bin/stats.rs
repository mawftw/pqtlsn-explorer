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

/// Per request, from its successful instructions: when it was created, which seat it named, and
/// whether it was sealed (a response committed), released (the seat signed) and settled.
const REQUESTS: &str = "
WITH steps AS (
    SELECT i.request, i.name, i.seat, t.block_time
    FROM ix i JOIN tx t ON t.id = i.tx
    WHERE t.ok AND i.request IS NOT NULL
)
SELECT request,
       MAX(CASE WHEN name = 'CREATE_REQUEST' THEN block_time END) AS created,
       MAX(seat) AS seat,
       MAX(name IN ('SEAL', 'POST_FACT')) AS sealed,
       MAX(name IN ('RELEASE', 'FACT_RELEASE')) AS released,
       MAX(name = 'SETTLE') AS settled
FROM steps GROUP BY request
";

const SUMMARY: &str = "
SELECT (SELECT COUNT(*) FROM tx) AS transactions, (SELECT COUNT(*) FROM req) AS requests,
       (SELECT COUNT(DISTINCT seat) FROM ix WHERE name = 'CREATE_SEAT') AS seats,
       (SELECT GROUP_CONCAT(DISTINCT program) FROM tx) AS program,
       (SELECT MIN(block_time) FROM tx) AS first_time, (SELECT MAX(block_time) FROM tx) AS last_time,
       (SELECT MAX(slot) FROM tx) AS last_slot
";

const PER_DAY: &str = "
SELECT date(created, 'unixepoch') AS day, COUNT(*) AS requests
FROM req WHERE created IS NOT NULL GROUP BY 1 ORDER BY 1
";

const OUTCOMES: &str = "
SELECT CASE WHEN NOT settled THEN 'not settled yet'
            WHEN released THEN 'proved, released by the seat'
            WHEN sealed THEN 'sealed, never released by the seat'
            ELSE 'settled without a proof' END AS outcome, COUNT(*) AS requests
FROM req GROUP BY 1 ORDER BY 2 DESC
";

/// Of the settled requests a response was sealed for, how many the seat released.
const SEATS: &str = "
SELECT req.seat AS seat, json_extract(c.accounts, '$.owner') AS owner, COUNT(*) AS sealed, SUM(released) AS released
FROM req LEFT JOIN ix c ON c.name = 'CREATE_SEAT' AND c.seat = req.seat
WHERE settled AND sealed AND req.seat IS NOT NULL
GROUP BY req.seat ORDER BY 3 DESC, 1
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
/// who paid for it: the prover (whoever committed the response), the requester (whoever paid for its
/// creation), both (a request proved by its own requester), or someone else (anyone may open,
/// settle or close). Rent a party put down and got back nets out of its SOL change.
const COSTS: &str = "
WITH parts AS (SELECT DISTINCT i.request, t.id, t.payer, t.fee, t.compute_units, t.payer_delta
               FROM ix i JOIN tx t ON t.id = i.tx WHERE i.request IS NOT NULL),
prover AS (SELECT i.request, MAX(json_extract(i.accounts, '$.submitter')) AS who
           FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name = 'COMMIT' GROUP BY 1),
requester AS (SELECT i.request, MAX(json_extract(i.accounts, '$.payer')) AS who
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
const STEPS: &str = "
SELECT name AS step, COUNT(*) AS count, AVG(compute_units) AS compute_units
FROM ix JOIN tx ON tx.id = ix.tx WHERE ok GROUP BY name ORDER BY 3 DESC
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
    let db = db::open(&path)?;
    db.execute_batch(&format!("CREATE TEMP VIEW req AS {REQUESTS}")).map_err(|e| e.to_string())?;

    let summary = rows(&db, SUMMARY)?.into_iter().next().unwrap_or_default();
    let sections = [
        ("per_day", rows(&db, PER_DAY)?),
        ("outcomes", rows(&db, OUTCOMES)?),
        ("seats", rows(&db, SEATS)?),
        ("fees", rows(&db, FEES)?),
        ("costs", rows(&db, COSTS)?),
        ("steps", rows(&db, STEPS)?),
    ];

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
            "seats" => println!("Seats: of the settled requests a response was sealed for, how many the seat released"),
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
                "seats" => {
                    let (sealed, released) = (num(&g("sealed")), num(&g("released")));
                    let owner = g("owner").as_str().unwrap_or("?").to_string();
                    println!("  {}  owner {owner}  {released}/{sealed} released ({:.0}%)", text(&g("seat")), released * 100.0 / sealed.max(1.0));
                }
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

/// A query's rows as JSON objects keyed by column name.
fn rows(db: &Connection, sql: &str) -> Res<Vec<Map<String, Value>>> {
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
