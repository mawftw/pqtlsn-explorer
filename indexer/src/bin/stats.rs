//! What the index says about the program: request volume, how requests ended, how reliable each
//! seat is, and the fees settlements paid.
//!
//!   stats [--db FILE]
//!
//! Reads only the index (`backfill` and `watch` fill it); asks no RPC node.

use pqtlsn_explorer_indexer::{db, rpc::Res};
use rusqlite::Connection;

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
    let e = |e: rusqlite::Error| e.to_string();

    let (n_tx, first, last): (i64, Option<i64>, Option<i64>) =
        db.query_row("SELECT COUNT(*), MIN(block_time), MAX(block_time) FROM tx", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)?;
    println!("{n_tx} transactions, {} to {}", day(&db, first)?, day(&db, last)?);

    println!("\nRequests created per day");
    rows(&db, "SELECT date(created, 'unixepoch'), COUNT(*) FROM req WHERE created IS NOT NULL GROUP BY 1 ORDER BY 1", |r| {
        Ok(format!("  {}  {:>4}", r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;

    println!("\nHow requests ended");
    rows(
        &db,
        "SELECT CASE WHEN NOT settled THEN 'not settled yet'
                     WHEN released THEN 'proved, released by the seat'
                     WHEN sealed THEN 'sealed, never released by the seat'
                     ELSE 'settled without a proof' END, COUNT(*)
         FROM req GROUP BY 1 ORDER BY 2 DESC",
        |r| Ok(format!("  {:>4}  {}", r.get::<_, i64>(1)?, r.get::<_, String>(0)?)),
    )?;

    println!("\nSeats: of the settled requests a response was sealed for, how many the seat released");
    rows(
        &db,
        "SELECT req.seat, COALESCE(json_extract(c.accounts, '$.owner'), '?'), COUNT(*), SUM(released)
         FROM req LEFT JOIN ix c ON c.name = 'CREATE_SEAT' AND c.seat = req.seat
         WHERE settled AND sealed AND req.seat IS NOT NULL
         GROUP BY req.seat ORDER BY 3 DESC",
        |r| {
            let (sealed, released): (i64, i64) = (r.get(2)?, r.get(3)?);
            Ok(format!("  {}  owner {}  {released}/{sealed} released ({}%)", r.get::<_, String>(0)?, r.get::<_, String>(1)?, released * 100 / sealed.max(1)))
        },
    )?;

    // A settlement's token accounts by role; an account that fills two roles in one settlement
    // (a requester that is its own prover) cannot be split, and is left out.
    println!("\nFees paid at settlement (token balance changes; an account with two roles in one settlement is left out)");
    rows(
        &db,
        "WITH s AS (SELECT ix.tx, accounts FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'SETTLE'),
         r AS (SELECT tx, 'prover' AS role, json_extract(accounts, '$.prover_token') AS account FROM s
               UNION ALL SELECT tx, 'seat owner', json_extract(accounts, '$.seat_owner_token') FROM s
               UNION ALL SELECT tx, 'builder', json_extract(accounts, '$.builder_token') FROM s
               UNION ALL SELECT tx, 'requester refund', json_extract(accounts, '$.requester_token') FROM s),
         single AS (SELECT * FROM r WHERE (tx, account) IN (SELECT tx, account FROM r GROUP BY 1, 2 HAVING COUNT(*) = 1))
         SELECT role, c.mint, c.decimals, COUNT(*), SUM(c.delta)
         FROM single JOIN token_change c USING (tx, account) WHERE c.delta > 0
         GROUP BY role, c.mint ORDER BY 5 DESC",
        |r| {
            let (decimals, n, sum): (u32, i64, i64) = (r.get(2)?, r.get(3)?, r.get(4)?);
            let units = sum as f64 / 10f64.powi(decimals as i32);
            Ok(format!("  {:<17} {units:>14.2}  in {n:>3} settlements  (mint {})", r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        },
    )?;

    // Every transaction a request took, failed ones too (a failed transaction still pays its fee),
    // by who paid for it: the prover (whoever committed the response), the requester (whoever paid
    // for its creation), both (a request proved by its own requester), or someone else (anyone may
    // open, settle or close). Rent a party put down and got back nets out of its SOL change.
    println!("\nWhat a request cost each party in SOL (average per request the party took part in)");
    rows(
        &db,
        "WITH parts AS (SELECT DISTINCT i.request, t.id, t.payer, t.fee, t.compute_units, t.payer_delta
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
         SELECT role, COUNT(*), AVG(txs), AVG(fees), AVG(net), AVG(cu) FROM per GROUP BY role ORDER BY 2 DESC",
        |r| {
            let (n, txs, fees, net, cu): (i64, f64, f64, f64, f64) = (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
            Ok(format!(
                "  {:<25} in {n:>3} requests: {txs:>4.1} transactions, fees {:.6} SOL, net SOL change {:+.6} (rent included), {cu:>7.0} compute units",
                r.get::<_, String>(0)?,
                fees / 1e9,
                net / 1e9
            ))
        },
    )?;
    Ok(())
}

fn rows(db: &Connection, sql: &str, line: impl Fn(&rusqlite::Row) -> rusqlite::Result<String>) -> Res<()> {
    let mut q = db.prepare(sql).map_err(|e| e.to_string())?;
    let lines = q.query_map([], |r| line(r)).map_err(|e| e.to_string())?;
    let mut any = false;
    for l in lines {
        println!("{}", l.map_err(|e| e.to_string())?);
        any = true;
    }
    if !any {
        println!("  (none)");
    }
    Ok(())
}

fn day(db: &Connection, t: Option<i64>) -> Res<String> {
    let Some(t) = t else { return Ok("?".into()) };
    db.query_row("SELECT datetime(?1, 'unixepoch')", [t], |r| r.get(0)).map_err(|e| e.to_string())
}
