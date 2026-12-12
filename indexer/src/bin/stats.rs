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

/// Every instruction of a request, failed ones too, in the order the chain ran them (`n`). An address can be used
/// again: a successful CLOSE_REQUEST ends the request there, and what comes after it belongs to the next one created
/// at the address. The first request of an address goes by the address, the later ones by `address#2` and so on;
/// `address` is always the address.
///
/// Anyone may write or close a buffer of their own that names any address: only those of a buffer some request there
/// took count (its COMMIT's, or its CREATE_REQUEST's template or results). A buffer is closed after its request
/// was created, and may outlive it: its close goes with the last creation before it.
const STEP: &str = "
WITH named AS (
    SELECT i.*, i.request AS address, t.ok, t.slot, t.block_time, ROW_NUMBER() OVER (ORDER BY t.slot, t.position, i.tx, i.pos) AS n
    FROM ix i JOIN tx t ON t.id = i.tx WHERE i.request IS NOT NULL
),
taken AS (
    SELECT address, json_extract(accounts, '$.buffer') AS buffer FROM named WHERE ok AND name = 'COMMIT'
    UNION SELECT address, json_extract(accounts, '$.template') FROM named WHERE ok AND name = 'CREATE_REQUEST'
    UNION SELECT address, json_extract(accounts, '$.results') FROM named WHERE ok AND name = 'CREATE_REQUEST'
),
placed AS (
    SELECT *, SUM(ok AND name = 'CREATE_REQUEST') OVER (PARTITION BY address) AS created,
           SUM(ok AND name = 'CREATE_REQUEST') OVER before AS created_before, SUM(ok AND name = 'CLOSE_REQUEST') OVER before AS closed_before
    FROM named
    WINDOW before AS (PARTITION BY address ORDER BY n ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING)
),
lived AS (
    SELECT *, MAX(0, MIN(created - 1, COALESCE(CASE name WHEN 'CLOSE_BUFFER' THEN created_before - 1 ELSE closed_before END, 0))) AS life
    FROM placed
    WHERE name NOT IN ('WRITE', 'CLOSE_BUFFER')
       OR ((address, json_extract(accounts, '$.buffer')) IN (SELECT address, buffer FROM taken)
           -- Uploaded after the last close, for a request that was not created yet.
           AND NOT (name = 'WRITE' AND COALESCE(closed_before, 0) >= created))
)
SELECT n, tx, pos, name, seat, accounts, fields, ok, slot, block_time, address,
       address || CASE WHEN life > 0 THEN '#' || (life + 1) ELSE '' END AS request
FROM lived
";

/// Per request, from its successful instructions: when it was created and in which transaction,
/// its terms, the seat that served it last, whether it was released (the seat signed) and settled,
/// and so how it ended. A request can be tried more than once (upstream's `Reopen` ends an attempt
/// whose seat did not release): its outcome is the last attempt's, and each seat's record is kept by
/// attempt, in ANSWERS.
const REQUESTS: &str = "
WITH steps AS (SELECT * FROM step WHERE ok),
r AS (
    SELECT request, MAX(address) AS address,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN block_time END) AS created,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN tx END) AS create_tx,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN n END) AS create_n,
           MAX(CASE WHEN name = 'SETTLE' THEN tx END) AS settle_tx,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN fields END) AS fields,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN json_extract(accounts, '$.mint') END) AS mint,
           MAX(CASE WHEN name = 'CREATE_REQUEST' THEN seat END) AS asked_seat,
           MAX(name = 'RELEASE') AS released,
           MAX(name = 'SETTLE') AS settled
    FROM steps GROUP BY request
    -- Anyone may write or close a buffer for any address: only a creation makes a request.
    HAVING MAX(name = 'CREATE_REQUEST')
),
-- The last COMMIT's seat. Not SETTLE's: the program takes any account there for a request without one.
serving AS (
    SELECT request, seat FROM (
        SELECT request, seat, ROW_NUMBER() OVER (PARTITION BY request ORDER BY n DESC) AS last
        FROM steps WHERE name = 'COMMIT')
    WHERE last = 1
),
-- Whether the last attempt was committed: no REOPEN came after its COMMIT.
attempt AS (
    SELECT request, name = 'COMMIT' AS committed FROM (
        SELECT request, name, ROW_NUMBER() OVER (PARTITION BY request ORDER BY n DESC) AS last
        FROM steps WHERE name IN ('COMMIT', 'REOPEN'))
    WHERE last = 1
),
-- Outcomes in upstream's words (its explorer's `stateWords`). A released request is opened later to
-- its conclusion (fulfilled, unanswered, no answer, faulted; a sealed one concludes as it is released). The program logs it (`pqtlsn/request`); this
-- index does not read that event yet (PLAN.md 4.1), so it is not told apart here.
-- A missing release is the seat's only where the program says so: its `pqtlsn/unreleased` event, logged at settlement
-- for a committed request the seat did not release. A request settled before any commit expired
-- without a release, and is not the seat's fault. An event of an earlier attempt is not the request's
-- end. A node keeps a transaction's log only up to a length, and anyone may settle beside noisy
-- instructions: where the settlement's log was cut, whether the program logged the seat is not known.
logged AS (SELECT DISTINCT s.tx, s.request FROM unreleased s)
SELECT r.*, COALESCE(serving.seat, asked_seat) AS seat, COALESCE(committed, 0) AS committed,
       CASE WHEN NOT settled THEN 'not settled yet'
            WHEN released THEN 'released: the seat released the key'
            WHEN committed AND (r.settle_tx, r.address) IN (SELECT tx, request FROM logged) THEN 'expired: the seat did not release'
            WHEN committed AND (SELECT log_cut FROM tx WHERE id = r.settle_tx) THEN 'expired: reason not known (log cut)'
            ELSE 'expired without a release' END AS outcome
FROM r LEFT JOIN serving USING (request) LEFT JOIN attempt USING (request)
";

const SUMMARY: &str = "
SELECT (SELECT COUNT(*) FROM tx) AS transactions, (SELECT COUNT(*) FROM req) AS requests,
       (SELECT COUNT(DISTINCT seat) FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'CREATE_SEAT') AS seats,
       (SELECT GROUP_CONCAT(DISTINCT program) FROM tx) AS program,
       (SELECT MIN(block_time) FROM tx) AS first_time, (SELECT MAX(block_time) FROM tx) AS last_time,
       (SELECT MAX(slot) FROM tx) AS last_slot,
       (SELECT time FROM last_read) AS last_read, (SELECT COUNT(*) FROM pending) AS pending,
       -- Where an attempt ended and its log was cut: a missing release there would not be counted below.
       (SELECT COUNT(DISTINCT tx.id) FROM tx JOIN ix ON ix.tx = tx.id WHERE ok AND log_cut AND name IN ('SETTLE', 'REOPEN')) AS cut_logs,
       (SELECT rev FROM build ORDER BY from_slot DESC LIMIT 1) AS upstream
";

const PER_DAY: &str = "
SELECT date(created, 'unixepoch') AS day, COUNT(*) AS requests
FROM req WHERE created IS NOT NULL GROUP BY 1 ORDER BY 1
";

const OUTCOMES: &str = "SELECT outcome, COUNT(*) AS requests FROM req GROUP BY 1 ORDER BY 2 DESC";

/// The newest requests, each with what is needed to check it: its terms (where the wire crate
/// decodes them), and the transactions that created and settled it.
const REQUEST_LIST: &str = "
SELECT r.address AS request, r.created, r.outcome, r.seat,
       json_extract(r.fields, '$.url') AS url, json_extract(r.fields, '$.mode') AS mode,
       json_extract(r.fields, '$.prover_fee') AS prover_fee, json_extract(r.fields, '$.seat_fee') AS seat_fee,
       (SELECT decimals FROM token_change c WHERE c.mint = r.mint LIMIT 1) AS decimals,
       (SELECT signature FROM tx WHERE id = r.create_tx) AS create_signature,
       (SELECT signature FROM tx WHERE id = r.settle_tx) AS settle_signature
FROM req r ORDER BY r.created IS NULL, r.created DESC, r.create_n DESC LIMIT 200
";

/// What each seat did with each attempt it served: it released the key (its RELEASE), or the program
/// logged that it did not, when the attempt ended (at SETTLE, or at REOPEN, after which another seat may serve
/// the same request). One row an attempt.
const ANSWERS: &str = "
SELECT i.request, i.seat, t.block_time AS time, 1 AS released, 0 AS unreleased
FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name = 'RELEASE' AND i.seat IS NOT NULL
UNION ALL
SELECT s.request, s.seat, t.block_time, 0, 1 FROM unreleased s JOIN tx t ON t.id = s.tx WHERE t.ok
";

/// Each seat's owner: the account that created it (a successful CreateSeat; a failed one can name any
/// seat). An owner key is what the ledger shows; one operator may hold several.
const OWNER_OF: &str = "
SELECT seat, MAX(json_extract(accounts, '$.owner')) AS owner
FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'CREATE_SEAT' GROUP BY seat
";

/// Each request's provers: the submitters of its successful COMMITs, one an attempt. `last` marks the
/// one of the last attempt, the only one a release can belong to.
const PROVER_OF: &str = "
SELECT request, who, MAX(recent = 1) AS last
FROM (SELECT i.request, json_extract(i.accounts, '$.submitter') AS who,
             ROW_NUMBER() OVER (PARTITION BY i.request ORDER BY i.n DESC) AS recent
      FROM step i WHERE i.ok AND i.name = 'COMMIT')
GROUP BY 1, 2
";

/// Each request's requester, who owns it; a sponsor may pay for its creation (CreateRequest's `payer`).
const REQUESTER_OF: &str = "
SELECT i.request, MAX(json_extract(i.accounts, '$.requester')) AS who
FROM step i WHERE i.ok AND i.name = 'CREATE_REQUEST' GROUP BY 1
";

/// Each transaction of a request, once, and the request's even share of it: one transaction may serve several
/// requests, and its cost is paid once.
const PART: &str = "
SELECT s.request, t.id, t.payer, 1.0 / COUNT(*) OVER (PARTITION BY t.id) AS share, t.fee, t.payer_delta, t.compute_units
FROM (SELECT DISTINCT request, tx FROM step WHERE request IN (SELECT request FROM req)) s JOIN tx t ON t.id = s.tx
";

/// Of the attempts each seat answered for, how many it released.
const SEATS: &str = "
SELECT a.seat AS seat, owners.owner AS owner, COUNT(*) AS sealed, SUM(released) AS released
FROM answers a LEFT JOIN owners ON owners.seat = a.seat
GROUP BY a.seat ORDER BY 3 DESC, 1
";

/// Seats grouped by owner: how many it created, how many answered a request, and their combined
/// record (as in SEATS). Upstream's trust model: combining seats helps only across operators.
const OWNERS: &str = "
WITH answered AS (
    SELECT seat, COUNT(*) AS n, SUM(released) AS released FROM answers GROUP BY seat
)
SELECT o.owner AS owner, COUNT(*) AS seats, COUNT(a.seat) AS seats_answering,
       COALESCE(SUM(a.n), 0) AS answered, COALESCE(SUM(a.released), 0) AS released
FROM owners o LEFT JOIN answered a ON a.seat = o.seat
GROUP BY o.owner ORDER BY 2 DESC, 4 DESC, 1
";

/// Each seat's last 30 days (counted back from the newest transaction), by the day it released or was
/// logged as not having released: how many requests it released, and how many it did not.
const SEAT_DAYS: &str = "
SELECT seat, date(time, 'unixepoch') AS day, SUM(released) AS released, SUM(unreleased) AS unreleased
FROM answers
WHERE time > (SELECT MAX(block_time) FROM tx) - 30 * 86400
GROUP BY 1, 2 ORDER BY 1, 2
";

/// A settlement's token accounts by role; an account that fills two roles in one settlement (a requester that is its
/// own prover) cannot be split, and is left out. A request nothing was committed to pays its requester alone, whatever
/// accounts the settlement names beside it. What the escrow still held of a prover's bond is what its COMMITs put
/// in, less what a REOPEN gave back (a request is settled once, and a REOPEN returns the bond alone); the prover's payment
/// is that bond first, and the rest is its fee. A faulted prover's bond is the requester's, and is in its refund.
///
/// The ledger gives each account's change over a whole transaction. Where one transaction moves a request's escrow for
/// two reasons (created and committed, reopened and settled, settled and created again), which is which is not
/// known, and the settlement is left out.
///
/// Anyone may settle, and the program checks a role's token account only when it pays it. So a
/// settlement counts only in the mint it names (which the program does check), only if none of its
/// role accounts lost tokens, and only if they gained exactly what its escrow paid out: tokens moved
/// into a named account beside the settlement are not fees.
const FEES: &str = "
WITH mixed AS (SELECT address, tx FROM step WHERE ok GROUP BY 1, 2
               HAVING SUM(name = 'CREATE_REQUEST') + SUM(name = 'SETTLE') + MAX(name IN ('COMMIT', 'REOPEN')) > 1),
every AS (SELECT step.tx, step.request, accounts, json_extract(accounts, '$.escrow') AS escrow, json_extract(accounts, '$.mint') AS mint,
                 json_extract(accounts, '$.prover_token') AS account, COALESCE(req.committed, 1) AS committed
          FROM step LEFT JOIN req USING (request) WHERE ok AND name = 'SETTLE'),
s AS (SELECT * FROM every WHERE tx NOT IN (
          SELECT e.tx FROM every e JOIN step m ON m.request = e.request AND m.ok AND m.name IN ('COMMIT', 'REOPEN', 'SETTLE')
          WHERE (m.address, m.tx) IN (SELECT address, tx FROM mixed))),
moves AS (SELECT DISTINCT request, tx FROM step WHERE ok AND name IN ('COMMIT', 'REOPEN')),
-- One transaction may settle several requests: each bond goes with its own prover's account.
held AS (SELECT s.tx, s.account, SUM(c.delta) AS bond
         FROM s JOIN moves m ON m.request = s.request
         JOIN token_change c ON c.tx = m.tx AND c.account = s.escrow AND c.mint = s.mint
         GROUP BY s.tx, s.account),
r AS (SELECT tx, mint, role, account, COUNT(*) AS settlements FROM (
          SELECT tx, mint, 'prover' AS role, account FROM s WHERE committed
          UNION ALL SELECT tx, mint, 'seat owner', json_extract(accounts, '$.seat_owner_token') FROM s WHERE committed
          UNION ALL SELECT tx, mint, 'builder', json_extract(accounts, '$.builder_token') FROM s WHERE committed
          UNION ALL SELECT tx, mint, 'requester refund', json_extract(accounts, '$.requester_token') FROM s)
      GROUP BY 1, 2, 3, 4),
gained AS (SELECT tx, SUM(delta) AS total, MIN(delta) AS least
           FROM (SELECT DISTINCT tx, mint, account FROM r) JOIN token_change c USING (tx, mint, account) GROUP BY tx),
paid_out AS (SELECT tx, -SUM(delta) AS total
             FROM (SELECT DISTINCT tx, mint, escrow AS account FROM s) JOIN token_change c USING (tx, mint, account) GROUP BY tx),
sound AS (SELECT tx FROM gained JOIN paid_out USING (tx) WHERE gained.total = paid_out.total AND least > 0),
single AS (SELECT * FROM r WHERE tx IN (SELECT tx FROM sound)
           AND (tx, account) IN (SELECT tx, account FROM r GROUP BY 1, 2 HAVING COUNT(*) = 1)),
paid AS (SELECT role, mint, settlements, c.decimals, c.delta,
                CASE WHEN role = 'prover' THEN MIN(c.delta, MAX(0, COALESCE(held.bond, 0))) ELSE 0 END AS bond
         FROM single JOIN token_change c USING (tx, mint, account) LEFT JOIN held USING (tx, account))
SELECT role, mint, decimals, SUM(settlements) AS settlements, SUM(delta - bond) AS amount
FROM paid WHERE delta > bond GROUP BY role, mint
UNION ALL
SELECT 'prover''s bond, returned', mint, decimals, SUM(settlements), SUM(bond) FROM paid WHERE bond > 0 GROUP BY mint
ORDER BY 5 DESC
";

/// Every transaction a request took, failed ones too (a failed transaction still pays its fee), by
/// who paid for it: the prover (whoever committed the response), the requester (who owns the request,
/// whoever paid for its creation), both (a request proved by its own requester), or someone else (anyone may open,
/// settle or close). Rent a party put down and got back nets out of its SOL change.
/// Per prover: its requests, those it asked itself, how many the seat released, the prover fee it was
/// offered (CreateRequest's terms; none for its own requests), and per request what it paid in SOL
/// (the request's transactions it paid for, failed ones too: fees, and its net change with rent).
/// The fee is in the program's one mint (DREGG on devnet, which has no price): the two are not
/// compared here. What it was paid is not shown: a self-proving requester's token account is both
/// payer and payee, and a pool prover's bond comes back with its fee.
const PROVERS: &str = "
WITH spent AS (SELECT p.request, pr.who, SUM(share) AS txs, SUM(p.fee * share) AS fees, SUM(p.payer_delta * share) AS net, SUM(p.compute_units * share) AS cu
               FROM part p JOIN prover_of pr USING (request) WHERE p.payer = pr.who GROUP BY 1, 2)
SELECT pr.who AS prover, COUNT(*) AS requests, SUM(pr.who IS rq.who) AS self, SUM(req.released AND pr.last) AS released,
       SUM(CASE WHEN pr.who IS NOT rq.who THEN COALESCE(json_extract(req.fields, '$.prover_fee'), 0) ELSE 0 END) AS fee_offered,
       (SELECT MAX(decimals) FROM token_change c WHERE c.mint = MAX(req.mint)) AS decimals,
       AVG(s.txs) AS transactions, AVG(s.fees) AS fee_lamports, AVG(s.net) AS net_lamports, AVG(s.cu) AS compute_units
FROM prover_of pr JOIN req USING (request) LEFT JOIN requester_of rq USING (request) LEFT JOIN spent s USING (request, who)
GROUP BY pr.who ORDER BY 2 DESC, 1
";

const COSTS: &str = "
-- Failed transactions count (they cost their payer), but only for a request that exists.
WITH named AS (SELECT p.*, pr.who IS NOT NULL AS proved, rq.who AS asker
               FROM part p LEFT JOIN prover_of pr ON pr.request = p.request AND pr.who = p.payer LEFT JOIN requester_of rq ON rq.request = p.request),
per AS (SELECT p.request,
               CASE WHEN p.proved AND p.payer = asker THEN 'requester proving itself'
                    WHEN p.proved THEN 'prover'
                    WHEN p.payer = asker THEN 'requester'
                    ELSE 'someone else' END AS role,
               SUM(share) AS txs, SUM(p.fee * share) AS fees, SUM(p.payer_delta * share) AS net, SUM(p.compute_units * share) AS cu
        FROM named p
        GROUP BY 1, 2)
SELECT role, COUNT(*) AS requests, AVG(txs) AS transactions, AVG(fees) AS fee_lamports,
       AVG(net) AS net_lamports, AVG(cu) AS compute_units
FROM per GROUP BY role ORDER BY 2 DESC
";

/// Compute units per program instruction, the cost of each step on the chain: what the program's own call used,
/// with the programs it called, as the transaction's log says.
const STEPS: &str = "
SELECT name AS step, COUNT(*) AS count, AVG(units) AS compute_units
FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND units IS NOT NULL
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
            "seats" => println!("Seats: of the attempts the seat answered for, how many it released (the rest the program logged as unreleased)"),
            "owners" => println!("Seats by owner (the key that created them; one operator may hold several): seats, seats that answered a request, released of the attempts they answered"),
            "seat_days" => println!("Seats by day (last 30 days): released / unreleased"),
            "fees" => println!("Paid at settlement (token balance changes; an account with two roles in one settlement is left out)"),
            "provers" => println!("Provers (the COMMIT's submitter): requests, asked itself, released, prover fee offered, and per request the SOL it paid"),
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
                    let url = g("url").as_str().unwrap_or("(terms not decoded)").escape_debug().to_string();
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
                "seat_days" => println!("  {}  {}  {} / {}", text(&g("seat")), text(&g("day")), int(&g("released")), int(&g("unreleased"))),
                "fees" => {
                    let units = num(&g("amount")) / 10f64.powf(num(&g("decimals")));
                    println!("  {:<24} {units:>14.2}  in {:>3} settlements  (mint {})", text(&g("role")), int(&g("settlements")), text(&g("mint")));
                }
                "provers" => println!(
                    "  {}  {:>3} requests ({} its own), {:>3} released, offered {:.2}, per request {:.1} tx, fees {:.6} SOL, net {:+.6} SOL, {:.0} CU",
                    text(&g("prover")),
                    int(&g("requests")),
                    int(&g("self")),
                    int(&g("released")),
                    num(&g("fee_offered")) / 10f64.powf(num(&g("decimals"))),
                    num(&g("transactions")),
                    num(&g("fee_lamports")) / 1e9,
                    num(&g("net_lamports")) / 1e9,
                    num(&g("compute_units"))
                ),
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
    // Tables, not views: each is read many times, and a reading would work it out again. In this order: a later one reads
    // the earlier ones.
    for (name, sql) in [("step", STEP), ("req", REQUESTS), ("answers", ANSWERS), ("owners", OWNER_OF), ("prover_of", PROVER_OF), ("requester_of", REQUESTER_OF), ("part", PART)] {
        let index = if matches!(name, "answers" | "owners") { "seat" } else { "request" };
        db.execute_batch(&format!("DROP TABLE IF EXISTS temp.{name}; CREATE TEMP TABLE {name} AS {sql}; CREATE INDEX temp.{name}_by ON {name}({index});")).map_err(|e| format!("{name}: {e}"))?;
    }
    let summary = rows(db, SUMMARY)?.into_iter().next().unwrap_or_default();
    let mut sections = Vec::new();
    for (name, sql) in [("per_day", PER_DAY), ("outcomes", OUTCOMES), ("requests", REQUEST_LIST), ("seats", SEATS), ("owners", OWNERS), ("seat_days", SEAT_DAYS), ("fees", FEES), ("provers", PROVERS), ("costs", COSTS), ("steps", STEPS)] {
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
    use pqtlsn_explorer_indexer::ledger;
    use pqtlsn_explorer_indexer::db::{add_tx, Ix, Unreleased, TokenChange, Tx};

    const MINT: &str = "mint";

    /// One transaction holding one program instruction with the given named accounts.
    fn tx(db: &mut Connection, n: u32, ok: bool, payer: &str, name: &str, accounts: &[(&str, &str)], tokens: &[(&str, i64)]) {
        let sig = format!("sig{n}");
        let t = Tx { signature: &sig, program: "prog", slot: u64::from(n), block_time: Some(86_400 + i64::from(n)), ok, payer, fee: 5000, compute_units: Some(1000), payer_delta: -5000, log_cut: false, position: None };
        let fields = (name == "CREATE_REQUEST").then(|| json!({ "url": format!("https://example.org/{n}"), "seat_fee": 1 }));
        let ix = Ix { name: name.into(), tag: 0, accounts: accounts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields, units: None };
        let tokens: Vec<TokenChange> = tokens.iter().map(|(a, d)| TokenChange { account: a.to_string(), mint: MINT.into(), decimals: 6, delta: *d }).collect();
        // A settlement whose seat never released carries the program's event.
        let unreleased: Vec<Unreleased> = accounts.iter().any(|(k, _)| *k == "unreleased").then(|| Unreleased { request: ix.accounts["request"].as_str().unwrap().into(), seat: "S".into() }).into_iter().collect();
        add_tx(db, &t, &[ix], &tokens, &unreleased).unwrap();
    }

    type Step<'a> = (&'a str, &'a [(&'a str, &'a str)]);

    /// One transaction at a place in the chain, holding several of the program's instructions.
    fn at(db: &mut Connection, (slot, position): (u64, u64), payer: &str, steps: &[Step], tokens: &[(&str, i64)]) {
        let t = Tx { signature: &format!("at{slot}-{position}"), program: "prog", slot, block_time: Some(86_400), ok: true, payer, fee: 5000, compute_units: Some(900), payer_delta: -5000, log_cut: false, position: Some(position) };
        let ixs: Vec<Ix> = steps.iter().map(|(name, acc)| Ix { name: name.to_string(), tag: 0, accounts: acc.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: None, units: None }).collect();
        let tokens: Vec<TokenChange> = tokens.iter().map(|(a, d)| TokenChange { account: a.to_string(), mint: MINT.into(), decimals: 6, delta: *d }).collect();
        add_tx(db, &t, &ixs, &tokens, &[]).unwrap();
    }

    /// The fees section as (role, amount, settlements).
    fn fees(db: &Connection) -> Vec<(String, i64, i64)> {
        let (_, s) = compute(db).unwrap();
        section(&s, "fees").iter().map(|r| (r["role"].as_str().unwrap().to_string(), r["amount"].as_i64().unwrap(), r["settlements"].as_i64().unwrap())).collect()
    }

    fn section<'a>(s: &'a [(&str, Rows)], name: &str) -> &'a Rows {
        &s.iter().find(|(n, _)| *n == name).unwrap().1
    }

    /// Five requests under one seat: released, not released by the seat (a failed release does not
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
            vec![("request", r), ("escrow", "E"), ("seat", "S"), ("prover_token", "PT"), ("requester_token", "RT"), ("seat_owner_token", "OT"), ("builder_token", "BT"), ("mint", MINT)]
        };
        step(&mut db, true, "x", "SETTLE", &settle("A"), &[("E", -3_000_000), ("PT", 2_000_000), ("OT", 1_000_000)]);
        // B's seat never released: the program logs it.
        let unreleased_b: Vec<_> = settle("B").into_iter().chain([("unreleased", "S")]).collect();
        step(&mut db, true, "x", "SETTLE", &unreleased_b, &[("E", -1_000_000), ("RT", 1_000_000)]);
        step(&mut db, true, "x", "SETTLE", &settle("C"), &[]);
        // E was sealed and never released, but the program did not log the seat: no
        // proof, and not counted against the seat.
        step(&mut db, true, "x", "SETTLE", &settle("E"), &[]);

        let (summary, s) = compute(&db).unwrap();
        assert_eq!(summary["requests"], json!(5));
        assert_eq!(summary["seats"], json!(1));

        let outcome = |o: &str| section(&s, "outcomes").iter().find(|r| r["outcome"] == json!(o)).map(|r| r["requests"].clone());
        assert_eq!(outcome("released: the seat released the key"), Some(json!(1)));
        assert_eq!(outcome("expired: the seat did not release"), Some(json!(1)));
        assert_eq!(outcome("expired without a release"), Some(json!(2)));
        assert_eq!(outcome("not settled yet"), Some(json!(1)));

        let seats = section(&s, "seats");
        assert_eq!(seats.len(), 1);
        assert_eq!((&seats[0]["seat"], &seats[0]["owner"], &seats[0]["sealed"], &seats[0]["released"]), (&json!("S"), &json!("op"), &json!(2), &json!(1)));

        // By day: the seat released A and not B, both settled on the same day.
        let days = section(&s, "seat_days");
        assert_eq!(days.len(), 1);
        assert_eq!((&days[0]["seat"], &days[0]["day"], &days[0]["released"], &days[0]["unreleased"]), (&json!("S"), &json!("1970-01-02"), &json!(1), &json!(1)));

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

    /// Plan step 1.4: a request whose first seat does not release is opened again (upstream's `Reopen`) and
    /// a second seat, with a second prover, answers it. Each seat has its own attempt in its record, and
    /// so has each prover; the request itself was released.
    #[test]
    fn a_reopened_request_gives_each_seat_the_attempt_it_served() {
        let mut db = db::open(":memory:").unwrap();
        // (what, its accounts, who paid, the seat logged)
        let steps: &[(&str, &[(&str, &str)], &str, Option<&str>)] = &[
            ("CREATE_REQUEST", &[("requester", "rq"), ("request", "A")], "rq", None),
            ("COMMIT", &[("submitter", "p1"), ("request", "A"), ("seat", "S1")], "p1", None),
            ("REOPEN", &[("request", "A"), ("prover_token", "PT")], "x", Some("S1")),
            ("COMMIT", &[("submitter", "p2"), ("request", "A"), ("seat", "S2")], "p2", None),
            ("RELEASE", &[("payer", "x"), ("request", "A"), ("seat", "S2")], "x", None),
            ("SETTLE", &[("request", "A"), ("seat", "S2")], "x", None),
            // B: its one attempt ends at Reopen, and nobody tries again. It expires with no seat at
            // fault for the end, and the settlement names a stranger's account as the seat.
            ("CREATE_REQUEST", &[("requester", "rq"), ("request", "B")], "rq", None),
            ("COMMIT", &[("submitter", "p1"), ("request", "B"), ("seat", "S1")], "p1", None),
            ("REOPEN", &[("request", "B"), ("prover_token", "PT")], "x", Some("S1")),
            ("SETTLE", &[("request", "B"), ("seat", "zzz")], "x", None),
        ];
        for (n, (name, acc, payer, unreleased)) in steps.iter().enumerate() {
            let t = Tx { signature: &format!("r{n}"), program: "prog", slot: n as u64, block_time: Some(86_400), ok: true, payer, fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false, position: None };
            let ix = Ix { name: name.to_string(), tag: 0, accounts: acc.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: None, units: None };
            let request = acc.iter().find(|(k, _)| *k == "request").unwrap().1;
            let unreleased: Vec<Unreleased> = unreleased.iter().map(|s| Unreleased { request: request.into(), seat: s.to_string() }).collect();
            add_tx(&mut db, &t, &[ix], &[], &unreleased).unwrap();
        }
        let (_, s) = compute(&db).unwrap();
        let seats: Vec<_> = section(&s, "seats").iter().map(|r| (r["seat"].as_str().unwrap(), r["sealed"].as_i64().unwrap(), r["released"].as_i64().unwrap())).collect();
        assert_eq!(seats, [("S1", 2, 0), ("S2", 1, 1)]);
        let days: Vec<_> = section(&s, "seat_days").iter().map(|r| (r["seat"].as_str().unwrap(), r["released"].as_i64().unwrap(), r["unreleased"].as_i64().unwrap())).collect();
        assert_eq!(days, [("S1", 0, 2), ("S2", 1, 0)]);
        let request = |r: &str| section(&s, "requests").iter().find(|x| x["request"] == json!(r)).map(|x| (x["outcome"].clone(), x["seat"].clone())).unwrap();
        assert_eq!(request("A"), (json!("released: the seat released the key"), json!("S2")));
        assert_eq!(request("B"), (json!("expired without a release"), json!("S1")));
        let provers: Vec<_> = section(&s, "provers").iter().map(|r| (r["prover"].as_str().unwrap(), r["requests"].as_i64().unwrap(), r["released"].as_i64().unwrap(), r["transactions"].as_f64().unwrap())).collect();
        assert_eq!(provers, [("p1", 2, 0, 1.0), ("p2", 1, 1, 1.0)]);
        // Both provers of A count as provers, and the request is counted once for those who paid beside them.
        let cost = |role: &str| section(&s, "costs").iter().find(|r| r["role"] == json!(role)).map(|r| (r["requests"].clone(), r["transactions"].clone())).unwrap();
        assert_eq!(cost("prover"), (json!(2), json!(1.5)));
        assert_eq!(cost("someone else"), (json!(2), json!(2.5)));
    }

    /// Devnet's request `ELdVQyhV…`, each transaction as `getTransaction` gives it (only the uploads are left
    /// out): the first seat did not release, the request was opened again, the second seat answered.
    #[test]
    fn a_real_reopened_request_is_read_as_it_happened() {
        const PROGRAM: &str = "aQTLjz5u3FJMd2y1qZiMadaHktSoXUfqzrMCMX7cQwS";
        let layouts: Value = serde_json::from_str(ledger::LAYOUTS).unwrap();
        let txs: Vec<Value> = serde_json::from_str(include_str!("../../tests/fixtures/reopened.json")).unwrap();
        let mut db = db::open(":memory:").unwrap();
        for (n, tx) in txs.iter().enumerate() {
            let r = ledger::read(tx, PROGRAM, &layouts);
            let t = Tx { signature: &format!("sig{n}"), program: PROGRAM, slot: r.slot, block_time: r.block_time, ok: r.ok, payer: &r.payer, fee: r.fee, compute_units: r.compute_units, payer_delta: r.payer_delta, log_cut: r.log_cut, position: r.position };
            add_tx(&mut db, &t, &r.ixs, &r.tokens, &r.unreleased).unwrap();
        }
        let (_, s) = compute(&db).unwrap();
        let mut seats: Vec<_> = section(&s, "seats").iter().map(|r| (r["seat"].as_str().unwrap(), r["sealed"].clone(), r["released"].clone())).collect();
        seats.sort_by_key(|r| r.0);
        assert_eq!(seats, [("45ZZ5UEYGKhFL3dXVvCVZyUBBGtKzpfnsNwJCiEkgCuR", json!(1), json!(0)), ("4v8NQk8sTnjFBDBncGNHsPL9TaWpNFaXR9e6fRbeZCnY", json!(1), json!(1))]);
        let outcomes: Vec<_> = section(&s, "requests").iter().map(|r| r["outcome"].as_str().unwrap()).collect();
        assert_eq!(outcomes, ["released: the seat released the key"]);
        // What the request offered its seat, and the builders' twentieth on top; its requester proved it, so no prover's fee.
        let fee = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| r["amount"].clone());
        assert_eq!((fee("seat owner"), fee("builder"), fee("prover")), (Some(json!(67_000_000)), Some(json!(3_350_000)), None));
    }

    /// Anyone may settle, beside instructions that log until the node cuts the log: the program's
    /// event is then lost. The seat must not pass for one that was never at fault.
    #[test]
    fn a_settlement_whose_log_was_cut_is_not_called_faultless() {
        let mut db = db::open(":memory:").unwrap();
        for (n, (name, request, log_cut)) in [("CREATE_REQUEST", "A", false), ("COMMIT", "A", false), ("SETTLE", "A", true), ("CREATE_REQUEST", "B", false), ("SETTLE", "B", true), ("CREATE_REQUEST", "C", true)].iter().enumerate() {
            let t = Tx { signature: &format!("c{n}"), program: "prog", slot: n as u64, block_time: Some(86_400), ok: true, payer: "x", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: *log_cut, position: None };
            let ix = Ix { name: name.to_string(), tag: 0, accounts: [("request".to_string(), json!(request)), ("seat".to_string(), json!("S"))].into_iter().collect(), fields: None, units: None };
            add_tx(&mut db, &t, &[ix], &[], &[]).unwrap();
        }
        let (summary, s) = compute(&db).unwrap();
        let outcome = |r: &str| section(&s, "requests").iter().find(|x| x["request"] == json!(r)).unwrap()["outcome"].clone();
        assert_eq!(outcome("A"), json!("expired: reason not known (log cut)"));
        // Nothing was committed for B: no seat could miss a release, whatever the log held.
        assert_eq!(outcome("B"), json!("expired without a release"));
        assert_eq!(summary["cut_logs"], json!(2));
    }

    /// The program takes a WRITE or a CLOSE_BUFFER for any address, so anyone can name a request that never
    /// was: it must not show as an open one.
    #[test]
    fn a_buffer_for_an_address_is_not_a_request() {
        let mut db = db::open(":memory:").unwrap();
        tx(&mut db, 1, true, "rq", "CREATE_REQUEST", &[("request", "A"), ("seat", "S")], &[]);
        tx(&mut db, 2, true, "evil", "WRITE", &[("submitter", "evil"), ("request", "Fake")], &[]);
        tx(&mut db, 3, true, "evil", "CLOSE_BUFFER", &[("submitter", "evil"), ("request", "Fake")], &[]);
        let (summary, s) = compute(&db).unwrap();
        assert_eq!(summary["requests"], json!(1));
        assert_eq!(section(&s, "requests").iter().map(|r| r["request"].clone()).collect::<Vec<_>>(), [json!("A")]);
    }

    /// Plan step 1.5: after `CloseRequest` the same requester may use the same nonce, and so the same address, for
    /// another request. Each is its own: its terms, seat, outcome, transactions, costs and bond.
    #[test]
    fn an_address_used_again_after_its_close_is_another_request() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0;
        let mut step = |db: &mut Connection, ok: bool, payer: &str, name: &str, acc: &[(&str, &str)], tok: &[(&str, i64)]| {
            n += 1;
            let acc: Vec<(&str, &str)> = [("request", "A")].iter().chain(acc).copied().collect();
            tx(db, n, ok, payer, name, &acc, tok);
        };
        let settle = [("escrow", "E"), ("prover_token", "PT"), ("requester_token", "RT"), ("mint", MINT)];
        // The first: released and paid, with no bond. The first upload comes before the creation.
        step(&mut db, true, "rq", "WRITE", &[("buffer", "T")], &[]); // sig1
        step(&mut db, true, "rq", "CREATE_REQUEST", &[("requester", "rq"), ("seat", "S1"), ("template", "T")], &[("E", 20)]);
        step(&mut db, true, "p1", "COMMIT", &[("submitter", "p1"), ("seat", "S1")], &[]);
        step(&mut db, true, "p1", "RELEASE", &[("seat", "S1")], &[]);
        step(&mut db, true, "x", "SETTLE", &settle, &[("E", -20), ("PT", 20)]); // sig5
        // A close that failed ends nothing.
        step(&mut db, false, "x", "CLOSE_REQUEST", &[], &[]);
        step(&mut db, true, "rq", "CLOSE_REQUEST", &[], &[]);
        // The second: another prover, with a bond, and a seat that did not release.
        step(&mut db, true, "rq", "WRITE", &[("buffer", "T")], &[]); // sig8
        step(&mut db, true, "rq", "CREATE_REQUEST", &[("requester", "rq"), ("seat", "S2"), ("template", "T")], &[("E", 20)]);
        step(&mut db, true, "p2", "COMMIT", &[("submitter", "p2"), ("seat", "S2")], &[("E", 4), ("PT", -4)]);
        step(&mut db, true, "x", "SETTLE", &[&settle[..], &[("unreleased", "S")]].concat(), &[("E", -24), ("PT", 4), ("RT", 20)]);
        step(&mut db, true, "rq", "CLOSE_REQUEST", &[], &[]);
        // What names the address after its last close makes no third one.
        step(&mut db, true, "evil", "CLOSE_BUFFER", &[], &[]);

        let (summary, s) = compute(&db).unwrap();
        assert_eq!(summary["requests"], json!(2));
        let list: Vec<_> = section(&s, "requests").iter().map(|r| ["request", "outcome", "seat", "create_signature", "settle_signature", "url"].map(|k| r[k].as_str().unwrap().to_string())).collect();
        assert_eq!(list, [
            ["A", "expired: the seat did not release", "S2", "sig9", "sig11", "https://example.org/9"],
            ["A", "released: the seat released the key", "S1", "sig2", "sig5", "https://example.org/2"],
        ]);
        let provers: Vec<_> = section(&s, "provers").iter().map(|r| (r["prover"].as_str().unwrap(), r["requests"].as_i64().unwrap(), r["released"].as_i64().unwrap())).collect();
        assert_eq!(provers, [("p1", 1, 1), ("p2", 1, 0)]);
        // The requester paid for both: an upload, a creation and a close each.
        let asker = section(&s, "costs").iter().find(|r| r["role"] == json!("requester")).unwrap();
        assert_eq!((&asker["requests"], &asker["transactions"]), (&json!(2), &json!(3.0)));
        let amount = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| r["amount"].clone());
        assert_eq!((amount("prover"), amount("prover's bond, returned")), (Some(json!(20)), Some(json!(4))));
    }

    /// A close and the next creation may share a slot, or a transaction, and the endpoint may give us the close last:
    /// the chain's order decides, not the order of reading.
    #[test]
    fn two_uses_of_an_address_are_told_apart_in_the_chain_s_order() {
        let life = |s: &'static str| -> [Step<'static>; 2] { [("CREATE_REQUEST", if s == "S1" { &[("request", "A"), ("seat", "S1")] } else { &[("request", "A"), ("seat", "S2")] }), ("SETTLE", &[("request", "A")])] };
        let close: Step = ("CLOSE_REQUEST", &[("request", "A")]);
        let seats = |db: &Connection| { let (_, s) = compute(db).unwrap(); section(&s, "requests").iter().map(|r| (r["seat"].as_str().unwrap().to_string(), r["create_signature"].as_str().unwrap().to_string(), r["settle_signature"].as_str().map(String::from))).collect::<Vec<_>>() };
        // Three transactions of one slot, the middle one read last.
        let mut db = db::open(":memory:").unwrap();
        at(&mut db, (5, 1), "x", &life("S1"), &[]);
        at(&mut db, (5, 9), "x", &life("S2")[..1], &[]);
        at(&mut db, (5, 3), "x", &[close], &[]);
        assert_eq!(seats(&db), [("S2".into(), "at5-9".into(), None), ("S1".into(), "at5-1".into(), Some("at5-1".into()))]);
        // The close and the creation in one transaction.
        let mut db = db::open(":memory:").unwrap();
        at(&mut db, (5, 1), "x", &life("S1"), &[]);
        at(&mut db, (6, 0), "x", &[close, life("S2")[0]], &[]);
        assert_eq!(seats(&db), [("S2".into(), "at6-0".into(), None), ("S1".into(), "at5-1".into(), Some("at5-1".into()))]);
    }

    /// The program lets anyone write a buffer that names any address. Only the uploads a request took are its cost,
    /// and a transaction that serves two requests is paid once.
    #[test]
    fn a_request_s_costs_are_its_own_and_counted_once() {
        let costs = |db: &Connection| -> Vec<(String, f64)> {
            let (_, s) = compute(db).unwrap();
            let mut all: Vec<_> = section(&s, "costs").iter().map(|r| (r["role"].as_str().unwrap().to_string(), r["fee_lamports"].as_f64().unwrap() * r["requests"].as_f64().unwrap())).collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all
        };
        let write = |b: &'static str| -> Vec<(&'static str, &'static str)> { vec![("request", "A"), ("buffer", b)] };
        let create: &[(&str, &str)] = &[("request", "A"), ("requester", "rq"), ("template", "T")];
        let mut db = db::open(":memory:").unwrap();
        at(&mut db, (1, 0), "rq", &[("WRITE", &write("T"))], &[]);
        at(&mut db, (2, 0), "rq", &[("CREATE_REQUEST", create)], &[]);
        at(&mut db, (3, 0), "evil", &[("WRITE", &write("E"))], &[]);
        at(&mut db, (4, 0), "pv", &[("WRITE", &write("B"))], &[]);
        at(&mut db, (5, 0), "pv", &[("COMMIT", &[("request", "A"), ("submitter", "pv"), ("buffer", "B")])], &[]);
        at(&mut db, (6, 0), "x", &[("SETTLE", &[("request", "A")])], &[]);
        at(&mut db, (7, 0), "evil", &[("CLOSE_BUFFER", &write("E"))], &[]);
        let before = costs(&db);
        assert_eq!(before, [("prover".into(), 10_000.0), ("requester".into(), 10_000.0), ("someone else".into(), 5_000.0)]);
        // Closed; what is uploaded for a next request is not the old one's cost, and the old cost does not move when it comes.
        at(&mut db, (8, 0), "x", &[("CLOSE_REQUEST", &[("request", "A")])], &[]);
        at(&mut db, (9, 0), "pv", &[("CLOSE_BUFFER", &write("B"))], &[]);
        at(&mut db, (10, 0), "rq", &[("WRITE", &write("T"))], &[]);
        at(&mut db, (10, 1), "evil", &[("WRITE", &write("E"))], &[]);
        assert_eq!(costs(&db), [("prover".into(), 15_000.0), ("requester".into(), 10_000.0), ("someone else".into(), 10_000.0)]);
        at(&mut db, (11, 0), "rq", &[("CREATE_REQUEST", create)], &[]);
        assert_eq!(costs(&db), [("prover".into(), 15_000.0), ("requester".into(), 20_000.0), ("someone else".into(), 10_000.0)]);

        // Created, settled, then closed and created again in one: three transactions, 15,000 lamports.
        let mut db = db::open(":memory:").unwrap();
        let close: Step = ("CLOSE_REQUEST", &[("request", "A")]);
        at(&mut db, (1, 0), "rq", &[("CREATE_REQUEST", create)], &[]);
        at(&mut db, (2, 0), "rq", &[("SETTLE", &[("request", "A")])], &[]);
        at(&mut db, (3, 0), "rq", &[close, ("CREATE_REQUEST", create)], &[]);
        assert_eq!(costs(&db), [("requester".into(), 15_000.0)]);
    }

    /// A transaction that moves an escrow for two reasons does not say which is which: such a settlement is left out of the
    /// fees, rather than its deposit be taken for a bond, or a refund be shown short.
    #[test]
    fn a_settlement_whose_escrow_moved_for_two_reasons_at_once_is_left_out_of_fees() {
        let all: &[(&str, &str)] = &[("request", "A"), ("escrow", "E"), ("prover_token", "PT"), ("requester_token", "RT"), ("seat_owner_token", "OT"), ("builder_token", "BT"), ("mint", MINT)];
        let a: &[(&str, &str)] = &[("request", "A")];
        // Created and committed in one, with no bond: its prover's 10 are a fee.
        let mut db = db::open(":memory:").unwrap();
        at(&mut db, (1, 0), "x", &[("CREATE_REQUEST", a), ("COMMIT", a)], &[("E", 10)]);
        at(&mut db, (2, 0), "x", &[("SETTLE", all)], &[("E", -10), ("PT", 10)]);
        assert_eq!(fees(&db), []);
        // Settled (10 refunded) and created again (4 put down) in one.
        let mut db = db::open(":memory:").unwrap();
        at(&mut db, (1, 0), "x", &[("CREATE_REQUEST", a)], &[("E", 10)]);
        at(&mut db, (2, 0), "x", &[("SETTLE", all), ("CLOSE_REQUEST", a), ("CREATE_REQUEST", a)], &[("E", -6), ("RT", 6)]);
        assert_eq!(fees(&db), []);
        // The second request's own settlement is whole. So is one closed as it is settled.
        at(&mut db, (3, 0), "x", &[("COMMIT", a)], &[]);
        at(&mut db, (4, 0), "x", &[("SETTLE", all), ("CLOSE_REQUEST", a)], &[("E", -4), ("PT", 4)]);
        assert_eq!(fees(&db), [("prover".into(), 4, 1)]);
    }

    /// Nothing was committed: all the escrow pays out is the requester's, though the settlement names its account as
    /// the prover's too, as devnet's do.
    #[test]
    fn an_uncommitted_request_s_refund_is_counted() {
        let mut db = db::open(":memory:").unwrap();
        at(&mut db, (1, 0), "x", &[("CREATE_REQUEST", &[("request", "A")])], &[("E", 10)]);
        at(&mut db, (2, 0), "x", &[("SETTLE", &[("request", "A"), ("escrow", "E"), ("prover_token", "RT"), ("requester_token", "RT"), ("seat_owner_token", "OT"), ("builder_token", "BT"), ("mint", MINT)])], &[("E", -10), ("RT", 10)]);
        assert_eq!(fees(&db), [("requester refund".into(), 10, 1)]);
        // Two settled in one transaction to one account: two settlements.
        let both = [[("request", "B"), ("escrow", "EB"), ("requester_token", "RT"), ("mint", MINT)], [("request", "C"), ("escrow", "EC"), ("requester_token", "RT"), ("mint", MINT)]];
        for (slot, request, escrow) in [(3, "B", "EB"), (4, "C", "EC")] {
            at(&mut db, (slot, 0), "x", &[("CREATE_REQUEST", &[("request", request)])], &[(escrow, 10)]);
        }
        at(&mut db, (5, 0), "x", &[("SETTLE", &both[0]), ("SETTLE", &both[1])], &[("EB", -10), ("EC", -10), ("RT", 20)]);
        assert_eq!(fees(&db), [("requester refund".into(), 30, 3)]);
    }

    /// A step costs what the program's own call used, beside whatever else is in the transaction.
    #[test]
    fn a_step_s_compute_units_are_its_own_call_s() {
        let mut db = db::open(":memory:").unwrap();
        let t = Tx { signature: "s", program: "prog", slot: 1, block_time: None, ok: true, payer: "x", fee: 5000, compute_units: Some(900_000), payer_delta: -5000, log_cut: false, position: None };
        let ix = |name: &str, units| Ix { name: name.into(), tag: 0, accounts: Map::new(), fields: None, units };
        add_tx(&mut db, &t, &[ix("RELEASE", Some(70_000)), ix("OPEN", Some(380_000)), ix("SETTLE", None)], &[], &[]).unwrap();
        let (_, s) = compute(&db).unwrap();
        let steps: Vec<_> = section(&s, "steps").iter().map(|r| (r["step"].as_str().unwrap(), r["compute_units"].as_f64().unwrap())).collect();
        assert_eq!(steps, [("OPEN", 380_000.0), ("RELEASE", 70_000.0)]);
    }

    /// The list shows the newest 200: of those created in one second too, the chain's order decides.
    #[test]
    fn the_newest_requests_are_listed_by_the_chain_s_order() {
        let mut db = db::open(":memory:").unwrap();
        for n in (0..201u64).rev() {
            let name = format!("R{n}");
            at(&mut db, (1, n), "x", &[("CREATE_REQUEST", &[("request", &name)])], &[]);
        }
        let (_, s) = compute(&db).unwrap();
        let list = section(&s, "requests");
        assert_eq!((list.len(), &list[0]["request"], &list[199]["request"]), (200, &json!("R200"), &json!("R1")));
    }

    /// Anyone may settle two requests in one transaction: each prover's own bond is told from its own fee.
    #[test]
    fn settlements_in_one_transaction_keep_their_own_bonds() {
        let mut db = db::open(":memory:").unwrap();
        for (n, r, bond) in [(1, "A", 4), (2, "B", 0)] {
            let (e, p) = (format!("E-{r}"), format!("P-{r}"));
            tx(&mut db, n, true, "rq", "CREATE_REQUEST", &[("request", r)], &[(&e, 20)]);
            tx(&mut db, n + 2, true, "pv", "COMMIT", &[("request", r)], &[(&e, bond), (&p, -bond)]);
        }
        let settle = |r: &str| Ix {
            name: "SETTLE".into(), tag: 12, fields: None, units: None,
            accounts: [("request", r.to_string()), ("escrow", format!("E-{r}")), ("prover_token", format!("P-{r}")), ("mint", MINT.into())].into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect(),
        };
        let moved: Vec<TokenChange> = [("E-A", -24), ("P-A", 24), ("E-B", -20), ("P-B", 20)].iter().map(|(a, d)| TokenChange { account: a.to_string(), mint: MINT.into(), decimals: 6, delta: *d }).collect();
        let t = Tx { signature: "both", program: "prog", slot: 9, block_time: Some(86_400), ok: true, payer: "x", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false, position: None };
        add_tx(&mut db, &t, &[settle("A"), settle("B")], &moved, &[]).unwrap();
        let (_, s) = compute(&db).unwrap();
        let amount = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| r["amount"].clone());
        assert_eq!((amount("prover"), amount("prover's bond, returned")), (Some(json!(40)), Some(json!(4))));
    }

    /// A request whose last seat did not release may be opened again and settled in one transaction: the event
    /// names that seat, but the request ended open, with nothing committed.
    #[test]
    fn a_reopen_and_a_settlement_in_one_transaction_are_told_apart() {
        let mut db = db::open(":memory:").unwrap();
        tx(&mut db, 1, true, "rq", "CREATE_REQUEST", &[("request", "A"), ("seat", "S")], &[]);
        tx(&mut db, 2, true, "pv", "COMMIT", &[("request", "A"), ("seat", "S"), ("submitter", "pv")], &[]);
        let ix = |name: &str| Ix { name: name.into(), tag: 0, fields: None, units: None, accounts: [("request".to_string(), json!("A"))].into_iter().collect() };
        let t = Tx { signature: "end", program: "prog", slot: 3, block_time: Some(86_400), ok: true, payer: "x", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false, position: None };
        add_tx(&mut db, &t, &[ix("REOPEN"), ix("SETTLE")], &[], &[Unreleased { request: "A".into(), seat: "S".into() }]).unwrap();
        let (_, s) = compute(&db).unwrap();
        assert_eq!(section(&s, "requests")[0]["outcome"], json!("expired without a release"));
        assert_eq!((section(&s, "seats")[0]["sealed"].clone(), section(&s, "seats")[0]["released"].clone()), (json!(1), json!(0)));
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
        // S answers A (released) and B (not released); U answers C (released); nobody asks T.
        for (r, seat) in [("A", "S"), ("B", "S"), ("C", "U")] {
            step(&mut db, true, "CREATE_REQUEST", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "COMMIT", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "SEAL", &[("request", r)]);
        }
        step(&mut db, true, "RELEASE", &[("request", "A"), ("seat", "S")]);
        step(&mut db, true, "RELEASE", &[("request", "C"), ("seat", "U")]);
        step(&mut db, true, "SETTLE", &[("request", "A"), ("seat", "S")]);
        step(&mut db, true, "SETTLE", &[("request", "B"), ("seat", "S"), ("unreleased", "S")]);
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

    /// Per prover (the COMMIT's submitter): its requests, the ones it asked itself, how many the seat
    /// released, the prover fee it was offered (not for its own requests), and what it paid in SOL.
    #[test]
    fn provers_count_their_requests_and_what_they_paid() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0u32;
        let mut step = |db: &mut Connection, ok: bool, payer: &str, name: &str, acc: &[(&str, &str)], fields: Option<Value>| {
            n += 1;
            let sig = format!("p{n}");
            let t = Tx { signature: &sig, program: "prog", slot: u64::from(n), block_time: Some(86_400), ok, payer, fee: 5000, compute_units: Some(1000), payer_delta: -7000, log_cut: false, position: None };
            let ix = Ix { name: name.into(), tag: 0, accounts: acc.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields, units: None };
            let tokens = [TokenChange { account: "tok".into(), mint: MINT.into(), decimals: 6, delta: 1 }];
            add_tx(db, &t, &[ix], if name == "SETTLE" { &tokens } else { &[] }, &[]).unwrap();
        };
        let terms = |fee: u64| Some(json!({ "url": "https://example.org/", "prover_fee": fee, "seat_fee": 0 }));
        // pv proves A and B for rq, offered 2 and 3; it also sends a failed SEAL for A.
        // rq2 asks C and proves it itself: offered 9, to itself.
        for (r, asker, fee) in [("A", "rq", 2), ("B", "rq", 3), ("C", "rq2", 9)] {
            step(&mut db, true, asker, "CREATE_REQUEST", &[("requester", asker), ("request", r), ("seat", "S"), ("mint", MINT)], terms(fee));
        }
        for (r, who) in [("A", "pv"), ("B", "pv"), ("C", "rq2")] {
            step(&mut db, true, who, "COMMIT", &[("submitter", who), ("request", r), ("seat", "S")], None);
            step(&mut db, true, who, "SEAL", &[("submitter", who), ("request", r)], None);
        }
        step(&mut db, false, "pv", "SEAL", &[("submitter", "pv"), ("request", "A")], None);
        step(&mut db, true, "x", "RELEASE", &[("request", "A"), ("seat", "S")], None);
        step(&mut db, true, "x", "RELEASE", &[("request", "C"), ("seat", "S")], None);
        // A settlement moves the mint's tokens: where its decimals come from.
        step(&mut db, true, "x", "SETTLE", &[("request", "C"), ("seat", "S")], None);

        let (_, s) = compute(&db).unwrap();
        let provers = section(&s, "provers");
        assert_eq!(provers.len(), 2);
        let pv = provers.iter().find(|r| r["prover"] == json!("pv")).unwrap();
        assert_eq!((&pv["requests"], &pv["self"], &pv["released"], &pv["fee_offered"]), (&json!(2), &json!(0), &json!(1), &json!(5)));
        assert_eq!((&pv["decimals"], &pv["transactions"], &pv["fee_lamports"], &pv["net_lamports"]), (&json!(6), &json!(2.5), &json!(12_500.0), &json!(-17_500.0)));
        let own = provers.iter().find(|r| r["prover"] == json!("rq2")).unwrap();
        assert_eq!((&own["requests"], &own["self"], &own["released"], &own["fee_offered"]), (&json!(1), &json!(1), &json!(1), &json!(0)));
        // rq2 paid for its CreateRequest too: the request's transactions it paid for, as its prover.
        assert_eq!(own["transactions"], json!(3.0));
    }

    /// A token account that fills two roles in one settlement cannot be split, and is left out.
    #[test]
    fn a_token_account_with_two_roles_in_one_settlement_is_left_out_of_fees() {
        let mut db = db::open(":memory:").unwrap();
        tx(&mut db, 1, true, "rq", "CREATE_REQUEST", &[("payer", "rq"), ("request", "A"), ("seat", "S")], &[]);
        tx(&mut db, 2, true, "rq", "COMMIT", &[("submitter", "rq"), ("request", "A"), ("seat", "S")], &[]);
        let acc = [("request", "A"), ("escrow", "E"), ("prover_token", "SAME"), ("requester_token", "SAME"), ("seat_owner_token", "OT"), ("mint", MINT)];
        tx(&mut db, 3, true, "x", "SETTLE", &acc, &[("E", -3), ("SAME", 2), ("OT", 1)]);
        let (_, s) = compute(&db).unwrap();
        let roles: Vec<&Value> = section(&s, "fees").iter().map(|r| &r["role"]).collect();
        assert_eq!(roles, vec![&json!("seat owner")]);
    }

    /// A pool prover under the response check posts a bond with its commitment and gets it back at
    /// settlement: that is not a fee. Reopening an attempt returns the bond alone and the request
    /// waits for another commitment; a faulted prover gets nothing, its bond is the requester's.
    #[test]
    fn a_returned_bond_is_not_counted_as_a_fee() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0;
        let mut step = |db: &mut Connection, name: &str, request: &str, tok: &[(&str, i64)]| {
            n += 1;
            let escrow = format!("E-{request}");
            let acc = [("request", request), ("escrow", &escrow), ("prover_token", "PT"), ("requester_token", "RT"), ("seat_owner_token", "OT"), ("builder_token", "BT"), ("mint", MINT)];
            let tok: Vec<(&str, i64)> = tok.iter().map(|(a, d)| (if *a == "E" { escrow.as_str() } else { *a }, *d)).collect();
            // Only SETTLE names its token accounts; the others are told apart by the request alone.
            tx(db, n, true, "x", name, if name == "SETTLE" { &acc } else { &acc[..1] }, &tok);
        };
        // A: no bond. The whole payment is the fee.
        step(&mut db, "CREATE_REQUEST", "A", &[("RT", -24), ("E", 24)]);
        step(&mut db, "COMMIT", "A", &[]);
        step(&mut db, "SETTLE", "A", &[("E", -24), ("PT", 20), ("OT", 3), ("BT", 1)]);
        // B: committed and reopened (the bond alone comes back), committed again, then served.
        step(&mut db, "CREATE_REQUEST", "B", &[("RT", -24), ("E", 24)]);
        step(&mut db, "COMMIT", "B", &[("PT", -4), ("E", 4)]);
        step(&mut db, "REOPEN", "B", &[("E", -4), ("PT", 4)]);
        step(&mut db, "COMMIT", "B", &[("PT", -4), ("E", 4)]);
        step(&mut db, "SETTLE", "B", &[("E", -28), ("PT", 24), ("OT", 3), ("BT", 1)]);
        // C: faulted. The requester gets its escrow back and the prover's bond.
        step(&mut db, "CREATE_REQUEST", "C", &[("RT", -24), ("E", 24)]);
        step(&mut db, "COMMIT", "C", &[("PT", -4), ("E", 4)]);
        step(&mut db, "SETTLE", "C", &[("E", -28), ("RT", 28)]);

        let (_, s) = compute(&db).unwrap();
        let row = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| (r["amount"].clone(), r["settlements"].clone()));
        assert_eq!(row("prover"), Some((json!(40), json!(2))));
        // B's first bond came back at the Reopen, not at a settlement.
        assert_eq!(row("prover's bond, returned"), Some((json!(4), json!(1))));
        assert_eq!(row("seat owner"), Some((json!(6), json!(2))));
        assert_eq!(row("builder"), Some((json!(2), json!(2))));
        assert_eq!(row("requester refund"), Some((json!(28), json!(1))));
    }

    /// The page must tell "nothing happened" from "we stopped looking": when the chain was last
    /// read, and how many transactions the endpoint has not returned yet.
    #[test]
    fn the_summary_says_when_the_chain_was_read_and_what_is_left() {
        let db = db::open(":memory:").unwrap();
        let (before, _) = compute(&db).unwrap();
        assert_eq!((&before["last_read"], &before["pending"]), (&Value::Null, &json!(0)));
        db::set_last_read(&db, 100).unwrap();
        db::set_last_read(&db, 200).unwrap();
        db::add_pending(&db, "S1").unwrap();
        let (after, _) = compute(&db).unwrap();
        assert_eq!((&after["last_read"], &after["pending"]), (&json!(200), &json!(1)));
    }

    /// Anyone may settle, and the program checks a role's token account only when it pays it: a stranger
    /// can name its own account as the prover's and move tokens into it in the same transaction, its
    /// own worthless mint or the real one. Neither may reach the fees, and no amount may stop the stats.
    #[test]
    fn a_stranger_s_transfers_beside_a_settlement_are_not_fees() {
        let mut db = db::open(":memory:").unwrap();
        tx(&mut db, 1, true, "rq", "CREATE_REQUEST", &[("requester", "rq"), ("request", "A")], &[]);
        for (i, request) in ["B", "C", "D"].iter().enumerate() {
            let t = Tx { signature: &format!("evil{i}"), program: "prog", slot: 10 + i as u64, block_time: Some(86_400), ok: true, payer: "evil", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false, position: None };
            let acc = [("request", *request), ("escrow", "E"), ("prover_token", "EVIL"), ("requester_token", "RT"), ("seat_owner_token", "OT"), ("builder_token", "BT"), ("mint", MINT)];
            let ix = Ix { name: "SETTLE".into(), tag: 12, accounts: acc.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: None, units: None };
            // B and C: the stranger's own mint, as much as fits. D: the real one, from its own pocket,
            // which leaves D out whole: what is whose can no longer be told.
            let (mint, delta) = if *request == "D" { (MINT, 500) } else { ("FAKE", i64::MAX) };
            let change = |account: &str, mint: &str, delta: i64| TokenChange { account: account.into(), mint: mint.into(), decimals: 6, delta };
            let tokens = [change("E", MINT, -7), change("RT", MINT, 7), change("EVIL", mint, delta)];
            add_tx(&mut db, &t, &[ix], &tokens, &[]).unwrap();
        }
        let (_, s) = compute(&db).unwrap();
        let fees = section(&s, "fees");
        assert_eq!(fees.iter().map(|r| (r["role"].as_str().unwrap(), r["mint"].as_str().unwrap(), r["amount"].as_i64().unwrap())).collect::<Vec<_>>(), [("requester refund", MINT, 14)]);
    }

    /// A request's terms are whatever its creator wrote: the largest fees, markup and control
    /// characters in the URL. The stats must still come out, and as valid JSON.
    #[test]
    fn hostile_terms_do_not_stop_the_stats() {
        let mut db = db::open(":memory:").unwrap();
        for i in 0..3u64 {
            let r = format!("R{i}");
            for (j, name) in ["CREATE_REQUEST", "COMMIT"].iter().enumerate() {
                let t = Tx { signature: &format!("h{i}{j}"), program: "prog", slot: i, block_time: None, ok: true, payer: "evil", fee: u32::MAX.into(), compute_units: None, payer_delta: i64::MIN / 4, log_cut: false, position: None };
                let fee = if i == 0 { u64::MAX } else { i64::MAX as u64 };
                let fields = (j == 0).then(|| json!({ "url": "https://x/\0\u{202e}<script>alert(1)</script>\"'&", "prover_fee": fee, "seat_fee": fee }));
                let ix = Ix { name: name.to_string(), tag: 0, accounts: [("request", r.as_str()), ("requester", "rq"), ("submitter", "pv")].iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields, units: None };
                add_tx(&mut db, &t, &[ix], &[], &[]).unwrap();
            }
        }
        let (_, s) = compute(&db).unwrap();
        assert_eq!(section(&s, "requests").len(), 3);
        assert_eq!(section(&s, "provers").len(), 1);
    }
}
