//! What the index says about the program: request volume, how requests ended, how reliable each
//! seat is, the fees settlements paid, and what a request cost each party.
//!
//!   stats [--db FILE] [--archive FILE] [--sentry FILE] [--lockfile FILE] [--json]
//!
//! Reads only the index (`backfill` and `watch` fill it); asks no RPC node. With `--json`, prints
//! the same numbers as one JSON object (what the stats page reads) instead of text. With `--archive`, the
//! index of an earlier deployment, it also lists the seat owners and requesters seen in both. With `--sentry`, the registry
//! sentry's own index, it lists each of the sentry's instructions, with the sol-pqtlsn request it read, and the deployments
//! of `indexer/deployment.json` that have no index. With `--lockfile`, the lockfile attestation's own index, it lists each of
//! its instructions the same way.

use pqtlsn_explorer_indexer::{db, deploy, ledger::{LAYOUTS, LOCKFILE_LAYOUTS, SENTRY_LAYOUTS}, prover_pay, rpc::Res};
use pqtlsn_sol_wire::account::request as rq;
use rusqlite::{params, types::ValueRef, Connection, OpenFlags};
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
-- How it ended, as the program logged it (`pqtlsn/request`): at its conclusion, and again when it settled. The state
-- is the same in both; where a node cut the settlement's log, the conclusion's still tells.
ended AS (
    SELECT request, outcome, reason, state AS end_state, code AS end_code, tx AS end_tx FROM (
        SELECT s.request, s.tx, e.state, e.code, ROW_NUMBER() OVER (PARTITION BY s.request ORDER BY s.n DESC) AS last
        FROM steps s JOIN request_event e ON e.tx = s.tx AND e.pos = s.pos AND e.request = s.address)
    JOIN words USING (state, code) WHERE last = 1
)
SELECT r.*, COALESCE(serving.seat, asked_seat) AS seat, COALESCE(committed, 0) AS committed, reason, end_state, end_code, end_tx,
       CASE WHEN outcome IS NOT NULL THEN outcome
            WHEN NOT settled THEN 'not settled yet'
            -- A node keeps a transaction's log only up to a length, and anyone may settle beside noisy instructions.
            WHEN released THEN 'released: outcome not known (log cut)'
            WHEN committed THEN 'expired: reason not known (log cut)'
            -- No log needed: only a request nothing was committed to can settle so.
            ELSE 'expired: no committed response' END AS outcome
FROM r LEFT JOIN serving USING (request) LEFT JOIN attempt USING (request) LEFT JOIN ended USING (request)
";

/// A state and result code the program logged at a request's end, in upstream's words (its explorer's `stateWords`)
/// cut short, and upstream's name for the reason (`layouts.json`) where the code has one.
fn words(state: u8, code: u32, layouts: &Value) -> (&'static str, Option<String>) {
    let name = |list: &str, code: u32| layouts[list][code.to_string()].as_str().map_or_else(|| format!("code {code}"), String::from);
    match state {
        rq::FULFILLED => ("fulfilled: the server's response answered every query", None),
        rq::UNANSWERED => {
            let why = if code == rq::OVER_LIMIT { "OVER_LIMIT".into() } else { name("extract_errors", code) };
            ("unanswered: the server answered, but not the question asked", Some(why))
        }
        rq::NO_ANSWER => {
            let why = match code {
                rq::INCOMPLETE => "INCOMPLETE".into(),
                0x100..=0x1ff => name("tls_faults", code - 0x100),
                // `ALERT | level << 8 | description`: 2 is a fatal alert, 1 a warning; a level is any byte the server sent.
                0x200..=0x2ff => format!("fatal TLS alert {}", code & 0xff),
                0x300..=0x3ff => format!("TLS alert {}, a warning", code & 0xff),
                _ => format!("code {code}"),
            };
            ("no answer: the records carry fewer whole HTTP responses than it asked for", Some(why))
        }
        rq::FAULTED => ("faulted: the prover committed a response its own check refuses", Some(format!("{}, record {}", name("faulted", code & 0xff), code >> 8))),
        rq::SEALED => ("sealed: only the request's recipient can read the response", None),
        rq::RELEASED => ("released, settled unopened: no outcome was computed", None),
        rq::EXPIRED if code == rq::EXPIRED_UNCOMMITTED => ("expired: no committed response", None),
        rq::EXPIRED if code == rq::EXPIRED_UNRELEASED_BY_SEAT => ("expired: the seat did not release", None),
        rq::EXPIRED if code == rq::EXPIRED_UNRELEASED => ("expired: not released, and the chain cannot tell whose fault", None),
        _ => ("ended in a way this index does not know", Some(format!("state {state}, code {code}"))),
    }
}

const SUMMARY: &str = "
SELECT (SELECT COUNT(*) FROM tx) AS transactions, (SELECT COUNT(*) FROM req) AS requests,
       (SELECT COUNT(*) FROM req WHERE settled) AS settled, (SELECT COUNT(*) FROM req WHERE settled AND released) AS released,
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

const OUTCOMES: &str = "SELECT outcome, COUNT(*) AS requests FROM req GROUP BY 1 ORDER BY 2 DESC, 1";

/// The newest requests, each with what is needed to check it: its terms (where the wire crate
/// decodes them), and the transactions that created and settled it, with the one whose log tells how it ended
/// where that is not the settlement.
const REQUEST_LIST: &str = "
SELECT r.address AS request, r.created, r.outcome, r.reason, r.seat,
       json_extract(r.fields, '$.url') AS url, json_extract(r.fields, '$.mode') AS mode,
       json_extract(r.fields, '$.prover_fee') AS prover_fee, json_extract(r.fields, '$.seat_fee') AS seat_fee,
       (SELECT decimals FROM token_change c WHERE c.mint = r.mint LIMIT 1) AS decimals,
       (SELECT signature FROM tx WHERE id = r.create_tx) AS create_signature,
       (SELECT signature FROM tx WHERE id = r.settle_tx) AS settle_signature,
       (SELECT signature FROM tx WHERE id = r.end_tx AND id IS NOT r.settle_tx) AS end_signature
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
SELECT s.request, t.id, t.payer, 1.0 / COUNT(*) OVER (PARTITION BY t.id) AS share, t.fee, t.compute_units
FROM (SELECT DISTINCT request, tx FROM step WHERE request IN (SELECT request FROM req)) s JOIN tx t ON t.id = s.tx
";

/// The SOL that went into and out of a request's accounts, and whose it was. The program returns an account's SOL to one
/// party whoever closes it: a response buffer's to its prover, a template's, the request's and its escrow's to the key
/// that paid for the creation. Whoever put it there is the key whose balance it left: that party, or the transaction's payer.
/// Closing is the only way out and takes all of it, so each time an account loses SOL one of its lives ends (`life`).
const LOCKED: &str = "
WITH own AS (
    SELECT DISTINCT s.request, s.tx, a.value AS account,
           json_extract(s.accounts, CASE WHEN name IN ('CREATE_REQUEST', 'CLOSE_REQUEST') THEN '$.payer' ELSE '$.submitter' END) AS party
    FROM step s, json_each(s.accounts) a
    WHERE s.ok AND ((name IN ('WRITE', 'COMMIT', 'CLOSE_BUFFER') AND a.key = 'buffer')
                 OR (name = 'CREATE_REQUEST' AND a.key IN ('request', 'escrow', 'results'))
                 -- Its last accounts, a template's and a results', have no names in the wire crate's list.
                 OR (name = 'CLOSE_REQUEST' AND (a.key IN ('request', 'escrow') OR a.key LIKE 'account!_%' ESCAPE '!')))
    UNION
    -- A batch's results account may be funded with its template's upload, before the creation that names it.
    SELECT s.request, w.tx, json_extract(s.accounts, '$.results'), json_extract(s.accounts, '$.payer')
    FROM step s JOIN step w ON w.request = s.request AND w.ok AND w.name = 'WRITE'
    WHERE s.ok AND s.name = 'CREATE_REQUEST' AND json_extract(s.accounts, '$.results') IS NOT NULL)
SELECT own.request, own.account, own.tx, t.slot, t.position, t.block_time, c.delta AS moved,
       COALESCE(SUM(c.delta < 0) OVER (PARTITION BY own.request, own.account ORDER BY t.slot, t.position, t.id
                                       ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0) AS life,
       CASE WHEN c.delta < 0 OR party = t.payer OR EXISTS (SELECT 1 FROM sol_change p WHERE p.tx = own.tx AND p.account = party AND p.delta < 0)
            THEN party ELSE t.payer END AS who
FROM own JOIN sol_change c ON c.tx = own.tx AND c.account = own.account JOIN tx t ON t.id = own.tx
WHERE party IS NOT NULL
";

/// What each party spent on a request: the fees of the transactions it paid for, and what it put into each life of the
/// request's accounts and has not got back. SOL sent to one of them from outside comes back as a gift, not as a saving.
const FLOW: &str = "
SELECT request, payer AS who, share AS txs, fee * share AS fee, -fee * share AS net, compute_units * share AS cu FROM part
UNION ALL
SELECT request, who, 0, 0, -SUM(moved), 0 FROM locked GROUP BY request, who, account, life HAVING SUM(moved) > 0
";

/// Each request a prover answered for someone else: what it was offered and paid, and what that took of it on the chain.
/// `paid` and `bond` are PAY's; an attempt that was opened again, or settled unreleased, is paid nothing. `paid` is NULL until the request settled,
/// and where the node cut the log that says how it ended. `locked` is the most SOL the prover had in its response buffer (one
/// address for a request and a prover), `locked_seconds` how long it had any there, NULL while it still does (`locked_now`) or where a time is missing.
const POOL: &str = "
WITH put AS (SELECT l.*, SUM(moved) OVER (PARTITION BY request, who, life ORDER BY slot, position, tx) AS held,
                    LEAD(block_time) OVER (PARTITION BY request, who, life ORDER BY slot, position, tx) AS next
             FROM locked l WHERE (request, who, account) IN
                 (SELECT request, json_extract(accounts, '$.submitter'), json_extract(accounts, '$.buffer') FROM step WHERE ok AND name = 'COMMIT')),
lives AS (SELECT request, who, MAX(held) AS most, SUM(moved) > 0 AS now, COUNT(*) = COUNT(block_time) AS timed,
                 SUM(CASE WHEN held > 0 THEN next - block_time ELSE 0 END) AS seconds
          FROM put GROUP BY request, who, life HAVING MAX(held) > 0),
rent AS (SELECT request, who, MAX(most) AS locked, MAX(now) AS now, CASE WHEN MIN(timed) AND NOT MAX(now) THEN SUM(seconds) END AS seconds
         FROM lives GROUP BY 1, 2),
spent AS (SELECT request, who, SUM(txs) AS txs, SUM(fee) AS fee FROM flow GROUP BY 1, 2)
SELECT req.request AS id, req.address AS request, req.created, req.create_n, pr.who AS prover, req.settled,
       CASE WHEN pr.last AND req.committed THEN req.outcome ELSE 'opened again: no release came in time' END AS outcome,
       CASE WHEN pr.last AND req.committed THEN req.reason END AS reason,
       json_extract(req.fields, '$.prover_fee') AS offered,
       CASE WHEN NOT (pr.last AND req.committed) THEN 0 WHEN req.settled THEN COALESCE(pay.paid, CASE WHEN NOT req.released THEN 0 END) END AS paid, pay.bond,
       (SELECT decimals FROM token_change c WHERE c.mint = req.mint LIMIT 1) AS decimals,
       COALESCE(spent.txs, 0) AS transactions, COALESCE(spent.fee, 0) AS fee_lamports,
       rent.locked AS locked_lamports, rent.seconds AS locked_seconds, rent.now AS locked_now
FROM prover_of pr JOIN req USING (request) JOIN requester_of rq USING (request) LEFT JOIN pay USING (request)
LEFT JOIN spent USING (request, who) LEFT JOIN rent USING (request, who)
WHERE pr.who <> rq.who
";

const POOL_LIST: &str = "
SELECT request, created, prover, outcome, reason, settled, offered, paid, bond, decimals, transactions, fee_lamports, locked_lamports, locked_seconds, locked_now
FROM pool ORDER BY created IS NULL, created DESC, create_n DESC, prover LIMIT 200
";

/// Of the attempts each seat answered for, how many it released; and, for a seat its owner closed, the slot and
/// transaction of the close (its last successful CloseSeat, with no successful CreateSeat at the address after it).
const SEATS: &str = "
WITH closed AS (
    SELECT seat, slot, signature FROM (
        SELECT i.seat, i.name, t.slot, t.signature, ROW_NUMBER() OVER (PARTITION BY i.seat ORDER BY t.slot DESC, t.position DESC, i.tx DESC, i.pos DESC) AS last
        FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name IN ('CREATE_SEAT', 'CLOSE_SEAT'))
    WHERE last = 1 AND name = 'CLOSE_SEAT'
)
SELECT a.seat AS seat, owners.owner AS owner, COUNT(*) AS sealed, SUM(released) AS released,
       closed.slot AS closed_slot, closed.signature AS closed_signature
FROM answers a LEFT JOIN owners ON owners.seat = a.seat LEFT JOIN closed ON closed.seat = a.seat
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

/// The keys that created seats (their owners) or requests (their requesters) in one deployment, from successful
/// instructions: how many each created, and the transaction of its first, the record on the ledger. The same query reads
/// the index of the program we follow and an archived one.
const MEMBERS: &str = "
SELECT role, who, COUNT(DISTINCT what) AS n, MAX(CASE WHEN first = 1 THEN signature END) AS signature FROM (
    SELECT *, ROW_NUMBER() OVER (PARTITION BY role, who ORDER BY slot, tx, pos) AS first FROM (
        SELECT 'seat owner' AS role, json_extract(i.accounts, '$.owner') AS who, i.seat AS what, t.signature, t.slot, t.id AS tx, i.pos
        FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name = 'CREATE_SEAT'
        UNION ALL
        SELECT 'requester', json_extract(i.accounts, '$.requester'), i.tx || ':' || i.pos, t.signature, t.slot, t.id, i.pos
        FROM ix i JOIN tx t ON t.id = i.tx WHERE t.ok AND i.name = 'CREATE_REQUEST'))
WHERE who IS NOT NULL GROUP BY role, who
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
/// is that bond first, and the rest is its fee. A faulted prover is paid nothing: its bond is the requester's, and is in its refund.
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
                 json_extract(accounts, '$.prover_token') AS account, COALESCE(req.committed, 1) AS committed, COALESCE(req.outcome LIKE 'faulted:%', 0) AS faulted
          FROM step LEFT JOIN req USING (request) WHERE ok AND name = 'SETTLE'),
s AS (SELECT * FROM every WHERE tx NOT IN (
          SELECT e.tx FROM every e JOIN step m ON m.request = e.request AND m.ok AND m.name IN ('COMMIT', 'REOPEN', 'SETTLE')
          WHERE (m.address, m.tx) IN (SELECT address, tx FROM mixed))),
moves AS (SELECT DISTINCT request, tx FROM step WHERE ok AND name IN ('COMMIT', 'REOPEN')),
-- One transaction may settle several requests: each bond goes with its own prover's account.
held AS (SELECT s.tx, s.account, SUM(c.delta) AS bond
         FROM s JOIN moves m ON m.request = s.request
         JOIN token_change c ON c.tx = m.tx AND c.account = s.escrow AND c.mint = s.mint
         WHERE NOT s.faulted GROUP BY s.tx, s.account),
r AS (SELECT tx, mint, role, account, COUNT(*) AS settlements FROM (
          SELECT tx, mint, 'prover' AS role, account FROM s WHERE committed AND NOT faulted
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

/// Per prover: its requests, those it asked itself, how many the seat released; of those others asked, the fee it was
/// offered (CreateRequest's terms) and what it was paid, as far as the ledger tells (`fee_unknown`: the settled requests
/// where it does not); and per request what it spent in SOL (FLOW: fees, failed transactions' too, and its net change with
/// rent). The fee is in the program's one mint (DREGG on devnet, which has no price): the two are not compared.
const PROVERS: &str = "
WITH spent AS (SELECT request, who, SUM(txs) AS txs, SUM(fee) AS fees, SUM(net) AS net, SUM(cu) AS cu FROM flow GROUP BY 1, 2)
SELECT pr.who AS prover, COUNT(*) AS requests, SUM(pr.who IS rq.who) AS self, SUM(req.released AND pr.last) AS released,
       COALESCE(SUM(pool.offered), 0) AS fee_offered, COALESCE(SUM(pool.paid), 0) AS fee_paid,
       SUM(pool.id IS NOT NULL AND pool.settled AND pool.paid IS NULL) AS fee_unknown,
       (SELECT MAX(decimals) FROM token_change c WHERE c.mint = MAX(req.mint)) AS decimals,
       AVG(COALESCE(s.txs, 0)) AS transactions, AVG(COALESCE(s.fees, 0)) AS fee_lamports, AVG(COALESCE(s.net, 0)) AS net_lamports, AVG(COALESCE(s.cu, 0)) AS compute_units
FROM prover_of pr JOIN req USING (request) LEFT JOIN requester_of rq USING (request) LEFT JOIN spent s USING (request, who)
LEFT JOIN pool ON pool.id = pr.request AND pool.prover = pr.who
GROUP BY pr.who ORDER BY 2 DESC, 1
";

/// What a request took, failed transactions too (a failed one still pays its fee), by party (FLOW): the prover
/// (whoever committed the response), the requester (who owns the request, whoever paid for its creation), both (a request
/// proved by its own requester), or someone else (anyone may open, settle or close).
const COSTS: &str = "
WITH named AS (SELECT f.*, pr.who IS NOT NULL AS proved, rq.who AS asker
               FROM flow f LEFT JOIN prover_of pr ON pr.request = f.request AND pr.who = f.who LEFT JOIN requester_of rq ON rq.request = f.request),
per AS (SELECT request,
               CASE WHEN proved AND who = asker THEN 'requester proving itself'
                    WHEN proved THEN 'prover'
                    WHEN who = asker THEN 'requester'
                    ELSE 'someone else' END AS role,
               SUM(txs) AS txs, SUM(fee) AS fees, SUM(net) AS net, SUM(cu) AS cu
        FROM named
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
    let db = db::open(&path)?;
    let older = db::to_reread(&db)?.len();
    if older > 0 {
        return Err(format!("{older} transactions are as an older version of this index kept them: run `backfill` first"));
    }
    let (mut summary, mut sections) = compute(&db)?;
    if let Some(i) = args.iter().position(|a| a == "--archive") {
        let path = args.get(i + 1).ok_or("--archive needs the archived index's path")?;
        let (program, rows) = across(&db, path)?;
        summary.insert("archive".into(), json!(program));
        sections.push(("across", rows));
    }
    if let Some(i) = args.iter().position(|a| a == "--sentry") {
        let path = args.get(i + 1).ok_or("--sentry needs the registry sentry's index")?;
        let all: Map<String, Value> = serde_json::from_str(deploy::DEPLOYMENT).map_err(|e| e.to_string())?;
        let program = all["registry sentry"]["program"].as_str().ok_or("indexer/deployment.json: no registry sentry")?;
        let (about, rows) = sentry(&db, path, program)?;
        summary.insert("sentry".into(), Value::Object(about));
        sections.push(("sentry", rows));
        // Read here from the file only: the workflow checks on the chain that each still has no transaction but its deployment.
        let unindexed = all.iter().filter(|(_, d)| d["index"].is_null()).map(|(name, d)| {
            Map::from_iter([("name".into(), json!(name)), ("program".into(), d["program"].clone()), ("deploy_tx".into(), d["deploy_tx"].clone())])
        });
        sections.push(("unindexed", unindexed.collect()));
    }
    if let Some(i) = args.iter().position(|a| a == "--lockfile") {
        let path = args.get(i + 1).ok_or("--lockfile needs the lockfile attestation's index")?;
        let all: Map<String, Value> = serde_json::from_str(deploy::DEPLOYMENT).map_err(|e| e.to_string())?;
        let program = all["lockfile attestation"]["program"].as_str().ok_or("indexer/deployment.json: no lockfile attestation")?;
        let (about, rows) = lockfile(&db, path, program)?;
        summary.insert("lockfile".into(), Value::Object(about));
        sections.push(("lockfile", rows));
    }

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
            "provers" => println!("Provers (the COMMIT's submitter): requests, asked itself, released, prover fee offered and paid, and per request the SOL it spent"),
            "pool" => println!("Answered for others (newest 200): fee offered and paid, bond, and what it took on the chain"),
            "costs" => println!("What a request cost each party in SOL (average per request the party took part in)"),
            "across" => println!("Seen in the archived deployment {} too: role, created there (first transaction), created here (first transaction)", text(&s("archive"))),
            "sentry" => println!("Registry sentry {}: each instruction, the request it read (how it ended in this index)", text(&s("sentry")["program"])),
            "lockfile" => println!("Lockfile attestation {}: each instruction, the request it read (how it ended in this index)", text(&s("lockfile")["program"])),
            "unindexed" => println!("Deployed, no transaction but the deployment (checked on the chain by the workflow, not here)"),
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
                    let why = g("reason").as_str().map_or_else(String::new, |r| format!(" ({r})"));
                    println!("  {}  {when}  {}{why}  {url}", text(&g("request")), text(&g("outcome")));
                }
                "seats" => {
                    let (sealed, released) = (num(&g("sealed")), num(&g("released")));
                    let owner = g("owner").as_str().unwrap_or("?").to_string();
                    let closed = g("closed_slot").as_i64().map_or_else(String::new, |slot| format!("  closed at slot {slot} ({})", text(&g("closed_signature"))));
                    println!("  {}  owner {owner}  {released}/{sealed} released ({:.0}%){closed}", text(&g("seat")), released * 100.0 / sealed.max(1.0));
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
                    "  {}  {:>3} requests ({} its own), {:>3} released, offered {:.2}, paid {:.2}, per request {:.1} tx, fees {:.6} SOL, net {:+.6} SOL, {:.0} CU",
                    text(&g("prover")),
                    int(&g("requests")),
                    int(&g("self")),
                    int(&g("released")),
                    num(&g("fee_offered")) / 10f64.powf(num(&g("decimals"))),
                    num(&g("fee_paid")) / 10f64.powf(num(&g("decimals"))),
                    num(&g("transactions")),
                    num(&g("fee_lamports")) / 1e9,
                    num(&g("net_lamports")) / 1e9,
                    num(&g("compute_units"))
                ),
                "pool" => {
                    let tokens = |k: &str| g(k).as_f64().map_or_else(|| "not known".into(), |n| format!("{:.2}", n / 10f64.powf(num(&g("decimals")))));
                    println!(
                        "  {}  by {}: offered {}, paid {}, bond {}, {:.1} tx, fees {:.6} SOL, held {:.6} SOL",
                        text(&g("request")),
                        text(&g("prover")),
                        tokens("offered"),
                        tokens("paid"),
                        tokens("bond"),
                        num(&g("transactions")),
                        num(&g("fee_lamports")) / 1e9,
                        num(&g("locked_lamports")) / 1e9
                    );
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
                "sentry" => {
                    let at = g("at_n").as_i64().map_or_else(String::new, |n| format!(" response {} of {n}", int(&g("at_index")) + 1));
                    let request = g("request").as_str().map_or_else(String::new, |r| format!("  request {r} ({})", g("outcome").as_str().unwrap_or("not in this index")));
                    let failed = if int(&g("ok")) == 1 { "" } else { "  (failed)" };
                    println!("  {}  {:<10} by {}  {}{at}{request}{failed}", text(&g("time")), text(&g("action")), text(&g("signer")), text(&g("subject")));
                }
                "lockfile" => {
                    let at = g("at_n").as_i64().map_or_else(String::new, |n| format!(" response {} of {n}", int(&g("at_index")) + 1));
                    let entry = g("entry").as_i64().map_or_else(String::new, |e| format!(" entry {e}"));
                    let request = g("request").as_str().map_or_else(String::new, |r| format!("  request {r} ({})", g("outcome").as_str().unwrap_or("not in this index")));
                    let failed = if int(&g("ok")) == 1 { "" } else { "  (failed)" };
                    println!("  {}  {:<8} by {}  {}{entry}{at}{request}{failed}", text(&g("time")), text(&g("action")), text(&g("signer")), text(&g("attestation")));
                }
                "unindexed" => println!("  {:<30} {}  deployed in {}", text(&g("name")), text(&g("program")), text(&g("deploy_tx"))),
                "across" => println!(
                    "  {:<10}  {}  {} ({})  {} ({})",
                    text(&g("role")),
                    text(&g("who")),
                    int(&g("archived_count")),
                    text(&g("archived_signature")),
                    int(&g("count")),
                    text(&g("signature"))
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
    let layouts: Value = serde_json::from_str(LAYOUTS).map_err(|e| e.to_string())?;
    db.execute_batch("DROP TABLE IF EXISTS temp.words; CREATE TEMP TABLE words (state, code, outcome, reason)").map_err(|e| e.to_string())?;
    let mut q = db.prepare("SELECT DISTINCT state, code FROM request_event").map_err(|e| e.to_string())?;
    for end in q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())? {
        let (state, code) = end.map_err(|e| e.to_string())?;
        let (outcome, reason) = words(state, code, &layouts);
        db.execute("INSERT INTO words VALUES (?1, ?2, ?3, ?4)", params![state, code, outcome, reason]).map_err(|e| e.to_string())?;
    }
    // Tables, not views: each is read many times, and a reading would work it out again. In this order: a later one reads
    // the earlier ones.
    for (name, sql) in [("step", STEP), ("req", REQUESTS), ("answers", ANSWERS), ("owners", OWNER_OF), ("prover_of", PROVER_OF), ("requester_of", REQUESTER_OF), ("part", PART), ("locked", LOCKED), ("flow", FLOW), ("pool", POOL)] {
        let index = match name { "answers" | "owners" => "seat", "pool" => "id", _ => "request" };
        db.execute_batch(&format!("DROP TABLE IF EXISTS temp.{name}; CREATE TEMP TABLE {name} AS {sql}; CREATE INDEX temp.{name}_by ON {name}({index});")).map_err(|e| format!("{name}: {e}"))?;
        if name == "req" {
            pay(db)?;
        }
    }
    let summary = rows(db, SUMMARY)?.into_iter().next().unwrap_or_default();
    let mut sections = Vec::new();
    for (name, sql) in [("per_day", PER_DAY), ("outcomes", OUTCOMES), ("requests", REQUEST_LIST), ("seats", SEATS), ("owners", OWNERS), ("seat_days", SEAT_DAYS), ("fees", FEES), ("provers", PROVERS), ("pool", POOL_LIST), ("costs", COSTS), ("steps", STEPS)] {
        sections.push((name, rows(db, sql)?));
    }
    Ok((summary, sections))
}

/// The seat owners and requesters of an archived deployment's index (`path`, opened read-only) that took the same part in
/// the program `db` follows, each with how many it created and its first record in both; and the archived program's id.
/// The archive is one other program's index of this project's making: anything else is refused, not read in part.
fn across(db: &Connection, path: &str) -> Res<(String, Rows)> {
    let old = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("{path}: {e}"))?;
    let programs = |c: &Connection| -> Res<Vec<String>> {
        let mut q = c.prepare("SELECT DISTINCT program FROM tx").map_err(|e| format!("{path}: {e}"))?;
        let list = q.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<Result<_, _>>().map_err(|e| format!("{path}: {e}"));
        list
    };
    let program = match programs(&old)?.as_slice() {
        [p] if is_key(p, 32) => p.clone(),
        other => return Err(format!("{path}: the archive must hold the transactions of one program, by its key: it holds {} program ids", other.len())),
    };
    if programs(db)?.contains(&program) {
        return Err(format!("{path}: the archive is of {program}, the program read here"));
    }
    db.execute_batch("DROP TABLE IF EXISTS temp.archived; CREATE TEMP TABLE archived (role, who, n, signature)").map_err(|e| e.to_string())?;
    let mut q = old.prepare(MEMBERS).map_err(|e| format!("{path}: {e}"))?;
    let mut r = q.query([]).map_err(|e| format!("{path}: {e}"))?;
    while let Some(row) = r.next().map_err(|e| format!("{path}: {e}"))? {
        let field = |i| -> Res<String> { row.get(i).map_err(|e| format!("{path}: {e}")) };
        let (role, who, n, signature) = (field(0)?, field(1)?, row.get::<_, i64>(2).map_err(|e| e.to_string())?, field(3)?);
        if !is_key(&who, 32) || !is_key(&signature, 64) {
            return Err(format!("{path}: a {role} row that is not a key and a signature"));
        }
        db.execute("INSERT INTO archived VALUES (?1, ?2, ?3, ?4)", params![role, who, n, signature]).map_err(|e| e.to_string())?;
    }
    let rows = rows(db, &format!("
        WITH here AS ({MEMBERS})
        SELECT a.role, a.who, a.n AS archived_count, a.signature AS archived_signature, here.n AS count, here.signature
        FROM archived a JOIN here USING (role, who) ORDER BY a.role = 'requester', a.who"))?;
    Ok((program, rows))
}

/// The index of one program built on sol-pqtlsn (`path`, opened read-only), which must hold the transactions of `program`
/// and nothing else, kept by this version of the index; `what` names the program in a refusal.
fn own_index(path: &str, program: &str, what: &str) -> Res<Connection> {
    let s = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("{path}: {e}"))?;
    let e = |e: rusqlite::Error| format!("{path}: {e}");
    let programs: Vec<String> = s.prepare("SELECT DISTINCT program FROM tx").map_err(e)?.query_map([], |r| r.get(0)).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
    if programs.iter().any(|p| p != program) {
        return Err(format!("{path}: not the index of the {what} {program} alone"));
    }
    if !db::to_reread(&s)?.is_empty() {
        return Err(format!("{path}: kept by an older version of this index: run `backfill` on it first"));
    }
    Ok(s)
}

/// What such an index is: its program, transactions, instructions, when it was last read, what is still to read, and the
/// commit it was decoded with.
fn about_index(s: &Connection, path: &str) -> Res<Map<String, Value>> {
    let about = rows(s, "
        SELECT (SELECT program FROM tx LIMIT 1) AS program, (SELECT COUNT(*) FROM tx) AS transactions, (SELECT COUNT(*) FROM ix) AS instructions,
               (SELECT time FROM last_read) AS last_read, (SELECT COUNT(*) FROM pending) AS pending, (SELECT rev FROM build ORDER BY from_slot DESC LIMIT 1) AS upstream")
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(about.into_iter().next().unwrap_or_default())
}

/// Who signed an instruction `name` of these generated layouts: the first account its list marks as a signer.
fn signer_role<'a>(layouts: &'a Value, name: &str) -> Option<&'a str> {
    layouts["accounts"][name].as_array()?.iter().filter_map(Value::as_str).find(|a| a.split(' ').skip(1).any(|f| f == "s")).and_then(|a| a.split(' ').next())
}

/// Whether `name` is an instruction these generated layouts name, or a tag they do not.
fn named(layouts: &Value, name: &str) -> bool {
    layouts["tags"].get(name).is_some() || name.strip_prefix("tag ").is_some_and(|t| t.parse::<u8>().is_ok())
}

/// The request of the address in column `column` of the temporary row `s` (with its `slot` and `position`): the one created
/// last before the instruction (an instruction never reads one created after it), unless it was closed before the
/// instruction too: then none was alive. A close in the instruction's own transaction comes after it.
fn alive(column: &str) -> String {
    format!("(SELECT r.request FROM req r JOIN tx c ON c.id = r.create_tx WHERE r.address = s.{column}
        AND (c.slot < s.slot OR (c.slot = s.slot AND COALESCE(c.position, 0) <= COALESCE(s.position, 0)))
        AND NOT EXISTS (SELECT 1 FROM ix x JOIN tx k ON k.id = x.tx WHERE k.ok AND x.name = 'CLOSE_REQUEST' AND x.request = r.address
            AND (k.slot > c.slot OR (k.slot = c.slot AND COALESCE(k.position, 0) > COALESCE(c.position, 0)))
            AND (k.slot < s.slot OR (k.slot = s.slot AND COALESCE(k.position, 0) < COALESCE(s.position, 0))))
        ORDER BY c.slot DESC, c.position DESC LIMIT 1)")
}

/// One row per instruction of the registry sentry, oldest first, from its own index (`own_index`), and what that index is
/// (`about_index`). Only what each transaction shows: who signed, the artifact (or the sentry, for its own terms), which
/// response of a request's list a Record or Contradict read, and the request, from its own account list. That request is
/// joined with this index's request of that address alive then (`alive`), for how it ended. Anything in the file that is not
/// a key, a signature or an instruction the generated list names, or its tag, refuses the file whole.
fn sentry(db: &Connection, path: &str, program: &str) -> Res<(Map<String, Value>, Rows)> {
    let s = own_index(path, program, "registry sentry")?;
    let e = |e: rusqlite::Error| format!("{path}: {e}");
    let layouts: Value = serde_json::from_str(SENTRY_LAYOUTS).map_err(|e| e.to_string())?;
    db.execute_batch("DROP TABLE IF EXISTS temp.sentry_ix; CREATE TEMP TABLE sentry_ix (n, signature, slot, position, time, ok, action, signer, subject, request, at_index, at_n, request_b, at_b_index, at_b_n)").map_err(|e| e.to_string())?;
    let mut q = s.prepare("SELECT t.signature, t.slot, t.position, t.block_time, t.ok, i.name, i.accounts, i.fields FROM ix i JOIN tx t ON t.id = i.tx ORDER BY t.slot, t.position, i.tx, i.pos").map_err(e)?;
    let mut r = q.query([]).map_err(e)?;
    let mut n = 0;
    while let Some(row) = r.next().map_err(e)? {
        let (signature, name, accounts, fields): (String, String, String, Option<String>) = (row.get(0).map_err(e)?, row.get(5).map_err(e)?, row.get(6).map_err(e)?, row.get(7).map_err(e)?);
        let accounts: Map<String, Value> = serde_json::from_str(&accounts).map_err(|_| format!("{path}: accounts that are not a list of names"))?;
        if !is_key(&signature, 64) || !named(&layouts, &name) || !accounts.values().all(|a| a.as_str().is_some_and(|a| is_key(a, 32))) {
            return Err(format!("{path}: a row that is not a signature, an instruction of the sentry and its keys"));
        }
        let fields: Value = fields.as_deref().map(serde_json::from_str).transpose().map_err(|_| format!("{path}: fields that are not JSON"))?.unwrap_or(Value::Null);
        let account = |role: &str| accounts.get(role).cloned().unwrap_or(Value::Null);
        let (a, b) = if name == "Contradict" { (&fields["at_a"], &fields["at_b"]) } else { (&fields["at"], &Value::Null) };
        let (request, request_b) = if name == "Contradict" { (account("request_a"), account("request_b")) } else { (account("request"), Value::Null) };
        n += 1;
        db.execute(
            "INSERT INTO sentry_ix VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                n, signature, row.get::<_, i64>(1).map_err(e)?, row.get::<_, Option<i64>>(2).map_err(e)?, row.get::<_, Option<i64>>(3).map_err(e)?, row.get::<_, bool>(4).map_err(e)?, name,
                // The program checks that account signed; a failed transaction proves nothing of the kind.
                if row.get::<_, bool>(4).map_err(e)? { signer_role(&layouts, &name).map(&account).and_then(|v| v.as_str().map(String::from)) } else { None },
                accounts.get("artifact").or_else(|| accounts.get("sentry")).and_then(Value::as_str),
                request.as_str(), a["index"].as_i64(), a["n"].as_i64(), request_b.as_str(), b["index"].as_i64(), b["n"].as_i64()
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    let list = rows(db, &format!("
        WITH linked AS (SELECT s.*, {} AS base, {} AS base_b FROM sentry_ix s)
        SELECT l.time, l.signature, l.ok, l.action, l.signer, l.subject, l.request, l.at_index, l.at_n, r.outcome, r.reason,
               (SELECT signature FROM tx WHERE id = r.create_tx) AS request_created,
               l.request_b, l.at_b_index, l.at_b_n, rb.outcome AS outcome_b
        FROM linked l LEFT JOIN req r ON r.request = l.base LEFT JOIN req rb ON rb.request = l.base_b ORDER BY l.n", alive("request"), alive("request_b")))?;
    Ok((about_index(&s, path)?, list))
}

/// Whether the decoded data of a lockfile instruction holds only what its decoder writes: counts, keys, hashes, an `at`, and
/// crate names and versions as the registry sentry's crate accepts them (anything a sender can write is refused otherwise).
fn lockfile_data_ok(fields: &Value) -> bool {
    let Some(fields) = fields.as_object() else { return fields.is_null() };
    let hash = |v: &Value| v.as_str().is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    fields.iter().all(|(k, v)| match k.as_str() {
        "subject" | "osv_sentry" => v.as_str().is_some_and(|a| is_key(a, 32)),
        "lockfile_sha256" | "checksum" => hash(v),
        "root" | "crate" => v.as_str().is_some_and(|c| pqtlsn_registry_sentry::valid_crate(c.as_bytes())),
        "version" => v.as_str().is_some_and(|c| pqtlsn_registry_sentry::valid_version(c.as_bytes())),
        "at" => v.as_object().is_some_and(|a| a.len() == 2 && a.get("index").is_some_and(Value::is_u64) && a.get("n").is_some_and(Value::is_u64)),
        "items" => v.as_array().is_some_and(|items| items.iter().all(|i| i.is_object() && lockfile_data_ok(i))),
        _ => v.is_u64(),
    })
}

/// One row per instruction of the lockfile attestation, oldest first, from its own index (`own_index`), and what that index
/// is (`about_index`). Only what each transaction shows: who signed, the attestation, the entry an instruction names, which
/// response of a request's list a Fill or a Flag read, a Flag's kind, the entries a Sweep or a Flag covers, the crates a Post
/// listed, the program a Create attests about and its package, and the request read, from the instruction's own account list,
/// joined with this index's request of that address alive then (`alive`), for how it ended. Anything in the file that is not
/// a key, a signature, an instruction the generated list names (or its tag) or data its decoder writes refuses the file whole.
fn lockfile(db: &Connection, path: &str, program: &str) -> Res<(Map<String, Value>, Rows)> {
    let s = own_index(path, program, "lockfile attestation")?;
    let e = |e: rusqlite::Error| format!("{path}: {e}");
    let layouts: Value = serde_json::from_str(LOCKFILE_LAYOUTS).map_err(|e| e.to_string())?;
    db.execute_batch("DROP TABLE IF EXISTS temp.lockfile_ix; CREATE TEMP TABLE lockfile_ix (n, signature, slot, position, time, ok, action, signer, attestation, entry, at_index, at_n, kind, first, count, crates, subject, root, request)").map_err(|e| e.to_string())?;
    let mut q = s.prepare("SELECT t.signature, t.slot, t.position, t.block_time, t.ok, i.name, i.accounts, i.fields FROM ix i JOIN tx t ON t.id = i.tx ORDER BY t.slot, t.position, i.tx, i.pos").map_err(e)?;
    let mut r = q.query([]).map_err(e)?;
    let mut n = 0;
    while let Some(row) = r.next().map_err(e)? {
        let (signature, name, accounts, fields): (String, String, String, Option<String>) = (row.get(0).map_err(e)?, row.get(5).map_err(e)?, row.get(6).map_err(e)?, row.get(7).map_err(e)?);
        let accounts: Map<String, Value> = serde_json::from_str(&accounts).map_err(|_| format!("{path}: accounts that are not a list of names"))?;
        let f: Value = fields.as_deref().map(serde_json::from_str).transpose().map_err(|_| format!("{path}: fields that are not JSON"))?.unwrap_or(Value::Null);
        if !is_key(&signature, 64) || !named(&layouts, &name) || !accounts.values().all(|a| a.as_str().is_some_and(|a| is_key(a, 32))) || !lockfile_data_ok(&f) {
            return Err(format!("{path}: a row that is not a signature, an instruction of the lockfile attestation, its keys and its data"));
        }
        let account = |role: &str| accounts.get(role).and_then(Value::as_str).map(String::from);
        let ok = row.get::<_, bool>(4).map_err(e)?;
        // A Flag's kind by the name the generated layouts give it.
        let kind = f["kind"].as_u64().map(|k| layouts["kinds"][&name][k.to_string()]["name"].as_str().map_or_else(|| format!("kind {k}"), String::from));
        let count = if name == "Create" { f["n_entries"].as_u64() } else { f["n"].as_u64() };
        let crates = f["items"].as_array().map(|items| items.iter().map(|i| format!("{} {}", i["crate"].as_str().unwrap_or(""), i["version"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", "));
        n += 1;
        db.execute(
            "INSERT INTO lockfile_ix VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                n, signature, row.get::<_, i64>(1).map_err(e)?, row.get::<_, Option<i64>>(2).map_err(e)?, row.get::<_, Option<i64>>(3).map_err(e)?, ok, name,
                // The program checks that account signed; a failed transaction proves nothing of the kind.
                if ok { signer_role(&layouts, &name).and_then(account) } else { None },
                account("attestation"), f["index"].as_u64(), f["at"]["index"].as_u64(), f["at"]["n"].as_u64(), kind, f["first"].as_u64(), count, crates,
                f["subject"].as_str(), f["root"].as_str(), account("request")
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    let list = rows(db, &format!("
        WITH linked AS (SELECT s.*, {} AS base FROM lockfile_ix s)
        SELECT l.time, l.signature, l.ok, l.action, l.signer, l.attestation, l.entry, l.at_index, l.at_n, l.kind, l.first, l.count, l.crates,
               l.subject, l.root, l.request, r.outcome, r.reason, (SELECT signature FROM tx WHERE id = r.create_tx) AS request_created
        FROM linked l LEFT JOIN req r ON r.request = l.base ORDER BY l.n", alive("request")))?;
    Ok((about_index(&s, path)?, list))
}

/// Whether `s` is base58 for exactly `bytes` bytes: a key (32) or a transaction's signature (64).
fn is_key(s: &str, bytes: usize) -> bool {
    bs58::decode(s).into_vec().is_ok_and(|v| v.len() == bytes)
}

/// PAY: what each pool request's end pays its prover, and the bond it took, by upstream's own rule (`prover_pay`).
fn pay(db: &Connection) -> Res<()> {
    db.execute_batch("DROP TABLE IF EXISTS temp.pay; CREATE TEMP TABLE pay (request PRIMARY KEY, paid, bond)").map_err(|e| e.to_string())?;
    let mut q = db.prepare("SELECT request, fields, end_state, end_code FROM req WHERE fields IS NOT NULL").map_err(|e| e.to_string())?;
    let ends = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(|e| e.to_string())?;
    for end in ends {
        let (request, fields, state, code): (String, String, Option<u8>, Option<u32>) = end.map_err(|e| e.to_string())?;
        let terms: Value = serde_json::from_str(&fields).map_err(|e| e.to_string())?;
        let Some((paid, bond)) = prover_pay(&terms, state.unwrap_or(rq::OPEN), code.unwrap_or(0)) else { continue };
        let paid = state.is_some().then_some(paid);
        db.execute("INSERT INTO pay VALUES (?1, ?2, ?3)", params![request, paid.map(|n| n as i64), bond as i64]).map_err(|e| e.to_string())?;
    }
    Ok(())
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
    use pqtlsn_explorer_indexer::db::{add_tx, Ix, RequestEvent, SolChange, Unreleased, TokenChange, Tx};

    const MINT: &str = "mint";

    /// What the program logs at the end of a request: for an instruction with `("ends", "<state> <code>")` beside its
    /// accounts, and for a settlement marked `unreleased`.
    fn logs(ixs: &[Ix]) -> Vec<RequestEvent> {
        ixs.iter().enumerate().filter_map(|(pos, ix)| {
            let ends = match ix.accounts.get("ends").and_then(Value::as_str) {
                Some(e) => e,
                None if ix.name == "SETTLE" && ix.accounts.contains_key("unreleased") => "7 2",
                None => return None,
            };
            let (state, code) = ends.split_once(' ').unwrap();
            Some(RequestEvent { pos, settled: ix.name == "SETTLE", state: state.parse().unwrap(), code: code.parse().unwrap(), request: ix.accounts["request"].as_str().unwrap().into(), seat: None, submitter: None, value: vec![] })
        }).collect()
    }

    /// One transaction holding one program instruction with the given named accounts.
    fn tx(db: &mut Connection, n: u32, ok: bool, payer: &str, name: &str, accounts: &[(&str, &str)], tokens: &[(&str, i64)]) {
        let sig = format!("sig{n}");
        let t = Tx { signature: &sig, program: "prog", slot: u64::from(n), block_time: Some(86_400 + i64::from(n)), ok, payer, fee: 5000, compute_units: Some(1000), payer_delta: -5000, log_cut: false, position: None };
        let fields = (name == "CREATE_REQUEST").then(|| json!({ "url": format!("https://example.org/{n}"), "seat_fee": 1 }));
        let ix = Ix { name: name.into(), tag: 0, accounts: accounts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields, units: None };
        let tokens: Vec<TokenChange> = tokens.iter().map(|(a, d)| TokenChange { account: a.to_string(), mint: MINT.into(), decimals: 6, delta: *d }).collect();
        // A settlement whose seat never released carries the program's event.
        let unreleased: Vec<Unreleased> = accounts.iter().any(|(k, _)| *k == "unreleased").then(|| Unreleased { request: ix.accounts["request"].as_str().unwrap().into(), seat: "S".into() }).into_iter().collect();
        let requests = if ok { logs(std::slice::from_ref(&ix)) } else { vec![] };
        add_tx(db, &t, &[ix], &tokens, &[], &unreleased, &requests).unwrap();
    }

    type Step<'a> = (&'a str, &'a [(&'a str, &'a str)]);

    /// One transaction at a place in the chain, holding several of the program's instructions.
    fn at(db: &mut Connection, place: (u64, u64), payer: &str, steps: &[Step], tokens: &[(&str, i64)]) {
        at_with_sol(db, place, payer, steps, tokens, &[]);
    }

    /// The same, with the SOL of the accounts beside its payer's.
    fn at_with_sol(db: &mut Connection, (slot, position): (u64, u64), payer: &str, steps: &[Step], tokens: &[(&str, i64)], sol: &[(&str, i64)]) {
        let t = Tx { signature: &format!("at{slot}-{position}"), program: "prog", slot, block_time: Some(86_400 + slot as i64), ok: true, payer, fee: 5000, compute_units: Some(900), payer_delta: -5000, log_cut: false, position: Some(position) };
        let ixs: Vec<Ix> = steps.iter().map(|(name, acc)| Ix { name: name.to_string(), tag: 0, accounts: acc.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: acc.iter().find(|(k, _)| *k == "check").map(|(_, check)| json!({ "mode": "pool", "prover_fee": 100, "seat_fee": 60, "prover_pay": 0, "check": check.parse::<u8>().unwrap() })), units: None }).collect();
        let sol: Vec<SolChange> = sol.iter().map(|(a, delta)| SolChange { account: a.to_string(), delta: *delta }).collect();
        let tokens: Vec<TokenChange> = tokens.iter().map(|(a, d)| TokenChange { account: a.to_string(), mint: MINT.into(), decimals: 6, delta: *d }).collect();
        add_tx(db, &t, &ixs, &tokens, &sol, &[], &logs(&ixs)).unwrap();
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
    /// count), expired without a commitment, expired with nobody to blame, and still open.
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
        step(&mut db, true, "x", "SETTLE", &[settle("A"), vec![("ends", "4 0")]].concat(), &[("E", -3_000_000), ("PT", 2_000_000), ("OT", 1_000_000)]);
        // B's seat never released: the program logs it.
        let unreleased_b: Vec<_> = settle("B").into_iter().chain([("unreleased", "S")]).collect();
        step(&mut db, true, "x", "SETTLE", &unreleased_b, &[("E", -1_000_000), ("RT", 1_000_000)]);
        step(&mut db, true, "x", "SETTLE", &[settle("C"), vec![("ends", "7 1")]].concat(), &[]);
        // E was committed and never released, but the program did not log the seat (the asymmetric engine: it cannot tell
        // a seat that did not release from a prover whose proof failed): not counted against the seat.
        step(&mut db, true, "x", "SETTLE", &[settle("E"), vec![("ends", "7 6")]].concat(), &[]);

        let (summary, s) = compute(&db).unwrap();
        assert_eq!(summary["requests"], json!(5));
        assert_eq!(summary["seats"], json!(1));

        let outcome = |o: &str| section(&s, "outcomes").iter().find(|r| r["outcome"] == json!(o)).map(|r| r["requests"].clone());
        assert_eq!(outcome("fulfilled: the server's response answered every query"), Some(json!(1)));
        assert_eq!(outcome("expired: the seat did not release"), Some(json!(1)));
        assert_eq!(outcome("expired: no committed response"), Some(json!(1)));
        assert_eq!(outcome("expired: not released, and the chain cannot tell whose fault"), Some(json!(1)));
        assert_eq!((&summary["settled"], &summary["released"]), (&json!(4), &json!(1)));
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
        assert_eq!(a["outcome"], json!("fulfilled: the server's response answered every query"));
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
            ("SETTLE", &[("request", "A"), ("seat", "S2"), ("ends", "4 0")], "x", None),
            // B: its one attempt ends at Reopen, and nobody tries again. It expires with no seat at
            // fault for the end, and the settlement names a stranger's account as the seat.
            ("CREATE_REQUEST", &[("requester", "rq"), ("request", "B")], "rq", None),
            ("COMMIT", &[("submitter", "p1"), ("request", "B"), ("seat", "S1")], "p1", None),
            ("REOPEN", &[("request", "B"), ("prover_token", "PT")], "x", Some("S1")),
            ("SETTLE", &[("request", "B"), ("seat", "zzz"), ("ends", "7 1")], "x", None),
        ];
        for (n, (name, acc, payer, unreleased)) in steps.iter().enumerate() {
            let t = Tx { signature: &format!("r{n}"), program: "prog", slot: n as u64, block_time: Some(86_400), ok: true, payer, fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false, position: None };
            let ix = Ix { name: name.to_string(), tag: 0, accounts: acc.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: None, units: None };
            let request = acc.iter().find(|(k, _)| *k == "request").unwrap().1;
            let unreleased: Vec<Unreleased> = unreleased.iter().map(|s| Unreleased { request: request.into(), seat: s.to_string() }).collect();
            let requests = logs(std::slice::from_ref(&ix));
            add_tx(&mut db, &t, &[ix], &[], &[], &unreleased, &requests).unwrap();
        }
        let (_, s) = compute(&db).unwrap();
        let seats: Vec<_> = section(&s, "seats").iter().map(|r| (r["seat"].as_str().unwrap(), r["sealed"].as_i64().unwrap(), r["released"].as_i64().unwrap())).collect();
        assert_eq!(seats, [("S1", 2, 0), ("S2", 1, 1)]);
        let days: Vec<_> = section(&s, "seat_days").iter().map(|r| (r["seat"].as_str().unwrap(), r["released"].as_i64().unwrap(), r["unreleased"].as_i64().unwrap())).collect();
        assert_eq!(days, [("S1", 0, 2), ("S2", 1, 0)]);
        let request = |r: &str| section(&s, "requests").iter().find(|x| x["request"] == json!(r)).map(|x| (x["outcome"].clone(), x["seat"].clone())).unwrap();
        assert_eq!(request("A"), (json!("fulfilled: the server's response answered every query"), json!("S2")));
        assert_eq!(request("B"), (json!("expired: no committed response"), json!("S1")));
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
            add_tx(&mut db, &t, &r.ixs, &r.tokens, &r.sol, &r.unreleased, &r.requests).unwrap();
        }
        let (_, s) = compute(&db).unwrap();
        let mut seats: Vec<_> = section(&s, "seats").iter().map(|r| (r["seat"].as_str().unwrap(), r["sealed"].clone(), r["released"].clone())).collect();
        seats.sort_by_key(|r| r.0);
        assert_eq!(seats, [("45ZZ5UEYGKhFL3dXVvCVZyUBBGtKzpfnsNwJCiEkgCuR", json!(1), json!(0)), ("4v8NQk8sTnjFBDBncGNHsPL9TaWpNFaXR9e6fRbeZCnY", json!(1), json!(1))]);
        let outcomes: Vec<_> = section(&s, "requests").iter().map(|r| r["outcome"].as_str().unwrap()).collect();
        assert_eq!(outcomes, ["fulfilled: the server's response answered every query"]);
        // Its settlement's log says so, and that transaction has its link already.
        assert_eq!(section(&s, "requests")[0]["end_signature"], Value::Null);
        // What the request offered its seat, and the builders' twentieth on top; its requester proved it, so no prover's fee.
        let fee = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| r["amount"].clone());
        assert_eq!((fee("seat owner"), fee("builder"), fee("prover")), (Some(json!(67_000_000)), Some(json!(3_350_000)), None));
    }

    /// Devnet's pool request `hMaJVDnZ…`, each of its six transactions as `getTransaction` gives it. The requester closed the
    /// prover's buffer: its SOL went back to the prover all the same.
    #[test]
    fn a_real_pool_request_shows_what_its_prover_was_paid_and_spent() {
        const PROGRAM: &str = "aQTLjz5u3FJMd2y1qZiMadaHktSoXUfqzrMCMX7cQwS";
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let txs: Vec<Value> = serde_json::from_str(include_str!("../../tests/fixtures/pool.json")).unwrap();
        let mut db = db::open(":memory:").unwrap();
        for (n, tx) in txs.iter().enumerate() {
            let r = ledger::read(tx, PROGRAM, &layouts);
            let t = Tx { signature: &format!("sig{n}"), program: PROGRAM, slot: r.slot, block_time: r.block_time, ok: r.ok, payer: &r.payer, fee: r.fee, compute_units: r.compute_units, payer_delta: r.payer_delta, log_cut: r.log_cut, position: r.position };
            add_tx(&mut db, &t, &r.ixs, &r.tokens, &r.sol, &r.unreleased, &r.requests).unwrap();
        }
        let (_, s) = compute(&db).unwrap();
        let pool = section(&s, "pool");
        assert_eq!(pool.len(), 1);
        let is = |k: &str, v: Value| assert_eq!(pool[0][k], v, "{k}");
        is("prover", json!("9jCYhUZSQg3PJha4Bh5r9QgfcdNiLquG2s3R5oFuYZcn"));
        is("reason", json!("TargetTypeMismatch"));
        is("offered", json!(92_200_000));
        is("paid", json!(92_200_000));
        // The seat's fee and the builders' twentieth of it.
        is("bond", json!(90_200_000 + 4_510_000));
        is("transactions", json!(3.0));
        is("fee_lamports", json!(15_000.0));
        is("locked_lamports", json!(8_886_325));
        let time = |n: usize| txs[n]["blockTime"].as_i64().unwrap();
        is("locked_seconds", json!(time(5) - time(1)));
        is("locked_now", json!(0));
        // The rule agrees with the settlement: the prover's account gained its fee and its bond.
        assert_eq!(section(&s, "fees").iter().find(|r| r["role"] == json!("prover")).unwrap()["amount"], pool[0]["paid"]);
        // Every account closed, each party is left with the fees it paid.
        let prover = &section(&s, "provers")[0];
        assert_eq!((&prover["fee_paid"], &prover["fee_unknown"], &prover["net_lamports"]), (&json!(92_200_000), &json!(0), &json!(-15_000.0)));
        for c in section(&s, "costs") {
            assert_eq!(c["net_lamports"].as_f64().unwrap(), -c["fee_lamports"].as_f64().unwrap(), "{}", c["role"]);
        }
    }

    /// What answering for others took and paid, in the cases that are easy to get wrong; and nothing a stranger adds counts.
    #[test]
    fn each_prover_has_its_own_attempt_its_pay_and_its_rent() {
        const CHECKED: &str = "1";
        let mut db = db::open(":memory:").unwrap();
        let mut slot = 0;
        // Each step one second after the last, in a transaction of its own, paid by `payer`.
        let mut step = |steps: &[Step], payer: &str, sol: &[(&str, i64)]| {
            slot += 1;
            at_with_sol(&mut db, (slot, 0), payer, steps, &[], sol);
        };
        let acc = |r: &'static str, more: &[(&'static str, &'static str)]| [&[("request", r), ("mint", MINT), ("seat", "S")], more].concat();
        let create = |r, check| acc(r, &[("payer", "rq"), ("requester", "rq"), ("check", check)]);
        let commit = |r, who, buffer| acc(r, &[("submitter", who), ("buffer", buffer)]);
        let close = |r, who, buffer| acc(r, &[("submitter", who), ("buffer", buffer)]);
        let end = |r, ends| acc(r, &[("ends", ends)]);

        // No answer: no fee. The requester closes the buffer, which somebody topped up, and sends the prover SOL beside it.
        step(&[("CREATE_REQUEST", &create("N", CHECKED))], "rq", &[("rq", -5_000)]);
        step(&[("COMMIT", &commit("N", "p1", "n"))], "p1", &[("n", 900), ("p1", -5_900)]);
        step(&[("SETTLE", &end("N", "6 263"))], "x", &[]);
        step(&[("CLOSE_BUFFER", &close("N", "p1", "n"))], "rq", &[("n", -950), ("p1", 1_000_950)]);
        // The first prover's seat did not release; the second answered, and its buffer is still there.
        step(&[("CREATE_REQUEST", &create("T", CHECKED))], "rq", &[]);
        step(&[("COMMIT", &commit("T", "p1", "t1"))], "p1", &[]);
        step(&[("REOPEN", &acc("T", &[])), ("COMMIT", &commit("T", "p2", "t2"))], "p2", &[("t2", 700), ("p2", -5_700)]);
        step(&[("SETTLE", &end("T", "4 0"))], "x", &[]);
        // Two settled in one transaction, to one prover. It closes V's buffer beside work on W: the SOL is V's all the same.
        // It paid for V's creation too: that rent is no response buffer's, and V is not closed yet.
        step(&[("CREATE_REQUEST", &acc("V", &[("payer", "p3"), ("requester", "rq"), ("check", CHECKED)]))], "p3", &[("V", 2_000), ("p3", -7_000)]);
        step(&[("CREATE_REQUEST", &create("W", CHECKED))], "rq", &[]);
        step(&[("COMMIT", &commit("V", "p3", "v"))], "p3", &[("v", 800), ("p3", -5_800)]);
        step(&[("CLOSE_BUFFER", &close("V", "p3", "v")), ("COMMIT", &commit("W", "p3", "w"))], "p3", &[("v", -800), ("p3", -4_200)]);
        step(&[("SETTLE", &end("V", "4 0")), ("SETTLE", &end("W", "8 1"))], "x", &[]);
        // One prover's two attempts, with a pause between its buffers; no check, so no bond; a stranger closes the request.
        step(&[("CREATE_REQUEST", &create("Q", "0"))], "rq", &[("Q", 10), ("rq", -5_010)]);
        step(&[("COMMIT", &commit("Q", "p4", "q"))], "p4", &[("q", 500), ("p4", -5_500)]);
        step(&[("REOPEN", &acc("Q", &[])), ("CLOSE_BUFFER", &close("Q", "p4", "q"))], "x", &[("q", -500), ("p4", 500)]);
        step(&[("COMMIT", &commit("Q", "p4", "q"))], "p4", &[("q", 300), ("p4", -5_300)]);
        step(&[("SETTLE", &end("Q", "5 46"))], "x", &[]);
        step(&[("CLOSE_BUFFER", &close("Q", "p4", "q")), ("CLOSE_REQUEST", &[("request", "Q"), ("closer", "x"), ("payer", "rq")])], "x", &[("q", -300), ("Q", -10), ("p4", 300), ("rq", 10)]);
        // Not settled; somebody else paid for that transaction, and for the buffer. And one its requester answered itself.
        step(&[("CREATE_REQUEST", &create("U", CHECKED))], "rq", &[]);
        step(&[("COMMIT", &commit("U", "p5", "u"))], "sp", &[("u", 400), ("sp", -5_400)]);
        step(&[("CREATE_REQUEST", &create("O", CHECKED))], "rq", &[]);
        step(&[("COMMIT", &commit("O", "rq", "o"))], "rq", &[]);

        // A sponsor's deposit comes back to the prover; what the prover puts into the same address next is its own. The request
        // expires, and the node cut the log of that. Its batch's results account was funded with the template.
        step(&[("WRITE", &[("request", "R"), ("submitter", "rq"), ("buffer", "tpl")])], "rq", &[("tpl", 20), ("res", 30), ("rq", -5_050)]);
        step(&[("CREATE_REQUEST", &[&create("R", CHECKED)[..], &[("template", "tpl"), ("results", "res")]].concat())], "rq", &[("R", 10), ("rq", -5_010)]);
        step(&[("COMMIT", &commit("R", "p6", "r"))], "sp", &[("r", 4_000), ("sp", -9_000)]);
        step(&[("REOPEN", &acc("R", &[])), ("CLOSE_BUFFER", &close("R", "p6", "r"))], "x", &[("r", -4_000), ("p6", 4_000)]);
        step(&[("COMMIT", &commit("R", "p6", "r"))], "p6", &[("r", 2_000), ("p6", -7_000)]);
        step(&[("SETTLE", &acc("R", &[]))], "x", &[]);

        let (_, s) = compute(&db).unwrap();
        let mut pool: Vec<_> = section(&s, "pool").iter().map(|r| (r["request"].as_str().unwrap(), r["prover"].as_str().unwrap(), r["outcome"].as_str().unwrap().split(':').next().unwrap(), r["paid"].clone(), r["bond"].clone(), r["locked_lamports"].clone(), r["locked_seconds"].clone())).collect();
        pool.sort_by_key(|r| (r.0, r.1));
        let none = Value::Null;
        assert_eq!(pool, [
            ("N", "p1", "no answer", json!(0), json!(63), json!(900), json!(2)),
            ("Q", "p4", "unanswered", json!(100), json!(0), json!(500), json!(3)),
            ("R", "p6", "expired", json!(0), json!(63), json!(2_000), none.clone()),
            ("T", "p1", "opened again", json!(0), json!(63), none.clone(), none.clone()),
            ("T", "p2", "fulfilled", json!(100), json!(63), json!(700), none.clone()),
            ("U", "p5", "not settled yet", none.clone(), json!(63), none.clone(), none.clone()),
            ("V", "p3", "fulfilled", json!(100), json!(63), json!(800), json!(1)),
            ("W", "p3", "faulted", json!(0), json!(63), none.clone(), none.clone()),
        ]);
        let prover = |p: &str| section(&s, "provers").iter().find(|r| r["prover"] == json!(p)).map(|r| (r["fee_offered"].as_i64().unwrap(), r["fee_paid"].as_i64().unwrap(), r["transactions"].as_f64().unwrap(), r["net_lamports"].as_f64().unwrap())).unwrap();
        assert_eq!(prover("p1"), (200, 0, 1.0, -5_000.0));
        assert_eq!(prover("p2"), (100, 100, 1.0, -5_700.0));
        assert_eq!(prover("p3"), (200, 100, 1.5, -8_500.0));
        assert_eq!(prover("p4"), (100, 100, 2.0, -10_000.0));
        assert_eq!(prover("p5"), (100, 0, 0.0, 0.0));
        assert_eq!(prover("p6"), (100, 0, 1.0, -7_000.0));
        assert_eq!(prover("rq").0, 0);
        let spent = |request: &str, who: &str| db.query_row("SELECT SUM(net) FROM flow WHERE request = ?1 AND who = ?2", [request, who], |r| r.get::<_, f64>(0)).unwrap();
        // V's and W's shared transaction is split evenly, the buffer closed in it is not.
        assert_eq!([spent("V", "p3"), spent("W", "p3"), spent("Q", "rq"), spent("U", "sp"), spent("R", "rq"), spent("R", "sp")], [-14_500.0, -2_500.0, -5_000.0, -5_400.0, -10_060.0, -9_000.0]);
    }

    /// Anyone may settle, beside instructions that log until the node cuts the log: the settlement's event is then lost.
    /// What the conclusion logged before still counts, and what is not known is said so: a seat must not pass for one that
    /// was never at fault.
    #[test]
    fn a_settlement_whose_log_was_cut_is_not_called_faultless() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0;
        let mut step = |db: &mut Connection, name: &str, request: &str, ends: &str| {
            n += 1;
            // Every settlement's log is cut; so is the creation of C's, which ended no attempt.
            let log_cut = name == "SETTLE" || (name, request) == ("CREATE_REQUEST", "C");
            let t = Tx { signature: &format!("c{n}"), program: "prog", slot: n, block_time: Some(86_400), ok: true, payer: "x", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut, position: None };
            let ix = Ix { name: name.into(), tag: 0, accounts: [("request", request), ("seat", "S"), ("ends", ends)].iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: None, units: None };
            let requests = logs(std::slice::from_ref(&ix));
            add_tx(db, &t, &[ix], &[], &[], &[], &requests).unwrap();
        };
        for (request, steps) in [("A", &["CREATE_REQUEST", "COMMIT", "SETTLE"][..]), ("B", &["CREATE_REQUEST", "SETTLE"]), ("C", &["CREATE_REQUEST"]), ("D", &["CREATE_REQUEST", "COMMIT", "RELEASE", "OPEN", "SETTLE"]), ("E", &["CREATE_REQUEST", "COMMIT", "RELEASE", "SETTLE"])] {
            for name in steps {
                step(&mut db, name, request, if *name == "OPEN" { "5 46" } else { "" });
            }
        }
        let (summary, s) = compute(&db).unwrap();
        let end = |r: &str| section(&s, "requests").iter().find(|x| x["request"] == json!(r)).map(|x| (x["outcome"].as_str().unwrap().to_string(), x["reason"].as_str().map(String::from))).unwrap();
        assert_eq!(end("A"), ("expired: reason not known (log cut)".into(), None));
        // Nothing was committed for B: no seat could miss a release, whatever the log held.
        assert_eq!(end("B"), ("expired: no committed response".into(), None));
        assert_eq!(end("C"), ("not settled yet".into(), None));
        assert_eq!(end("D"), ("unanswered: the server answered, but not the question asked".into(), Some("TargetTypeMismatch".into())));
        // The link goes to the log that tells: D's conclusion, not its settlement.
        let told = |r: &str| section(&s, "requests").iter().find(|x| x["request"] == json!(r)).unwrap()["end_signature"].clone();
        assert_eq!((told("D"), told("E")), (json!("c10"), Value::Null));
        assert_eq!(end("E"), ("released: outcome not known (log cut)".into(), None));
        assert_eq!(summary["cut_logs"], json!(4));
    }

    /// An event belongs to the instruction that logged it: two requests at one address may end in one transaction.
    #[test]
    fn each_request_at_an_address_has_the_outcome_its_own_instruction_logged() {
        let mut db = db::open(":memory:").unwrap();
        let a = |ends: &'static str| -> Vec<(&'static str, &'static str)> { vec![("request", "A"), ("ends", ends)] };
        let one: &[(&str, &str)] = &[("request", "A")];
        at(&mut db, (1, 0), "x", &[("CREATE_REQUEST", one), ("COMMIT", one), ("RELEASE", one), ("OPEN", &a("4 0"))], &[]);
        // Concluded and not settled: its end is known all the same.
        let outcomes = |db: &Connection| -> Vec<String> { let (_, s) = compute(db).unwrap(); section(&s, "requests").iter().map(|r| r["outcome"].as_str().unwrap().split(':').next().unwrap().to_string()).collect() };
        assert_eq!(outcomes(&db), ["fulfilled"]);
        at(&mut db, (2, 0), "x", &[("SETTLE", &a("4 0")), ("CLOSE_REQUEST", one), ("CREATE_REQUEST", one), ("SETTLE", &a("7 1"))], &[]);
        assert_eq!(outcomes(&db), ["expired", "fulfilled"]);
    }

    /// Every end the wire crate knows has words of its own, with upstream's name for the reason; one it does not know
    /// is said to be unknown, with its numbers.
    #[test]
    fn every_end_has_its_words() {
        let layouts: Value = serde_json::from_str(LAYOUTS).unwrap();
        let w = |state, code| { let (o, r) = words(state, code, &layouts); format!("{}{}", o.split([':', ',']).next().unwrap(), r.map_or(String::new(), |r| format!(" ({r})"))) };
        assert_eq!(w(rq::FULFILLED, 0), "fulfilled");
        assert_eq!(w(rq::UNANSWERED, 46), "unanswered (TargetTypeMismatch)");
        assert_eq!(w(rq::UNANSWERED, rq::OVER_LIMIT), "unanswered (OVER_LIMIT)");
        assert_eq!(w(rq::UNANSWERED, 99), "unanswered (code 99)");
        assert_eq!(w(rq::NO_ANSWER, 0x107), "no answer (TRUNCATED)");
        assert_eq!(w(rq::NO_ANSWER, rq::INCOMPLETE), "no answer (INCOMPLETE)");
        assert_eq!(w(rq::NO_ANSWER, 0x200 | 2 << 8 | 40), "no answer (fatal TLS alert 40)");
        assert_eq!(w(rq::NO_ANSWER, 0x200 | 1 << 8 | 40), "no answer (TLS alert 40, a warning)");
        assert_eq!(w(rq::FAULTED, 3 << 8 | 1), "faulted (BAD_TAG, record 3)");
        assert_eq!(w(rq::SEALED, 0), "sealed");
        assert_eq!(w(rq::RELEASED, 0), "released");
        let expired: std::collections::HashSet<_> = [rq::EXPIRED_UNCOMMITTED, rq::EXPIRED_UNRELEASED_BY_SEAT, rq::EXPIRED_UNRELEASED].map(|c| words(rq::EXPIRED, c, &layouts).0).into();
        assert_eq!(expired.len(), 3);
        assert_eq!(w(rq::EXPIRED, 5), "ended in a way this index does not know (state 7, code 5)");
        assert_eq!(w(255, u32::MAX), "ended in a way this index does not know (state 255, code 4294967295)");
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
        step(&mut db, true, "x", "SETTLE", &[&settle[..], &[("ends", "4 0")]].concat(), &[("E", -20), ("PT", 20)]); // sig5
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
            ["A", "fulfilled: the server's response answered every query", "S1", "sig2", "sig5", "https://example.org/2"],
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
        add_tx(&mut db, &t, &[ix("RELEASE", Some(70_000)), ix("OPEN", Some(380_000)), ix("SETTLE", None)], &[], &[], &[], &[]).unwrap();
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
        add_tx(&mut db, &t, &[settle("A"), settle("B")], &moved, &[], &[], &[]).unwrap();
        let (_, s) = compute(&db).unwrap();
        let amount = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| r["amount"].clone());
        assert_eq!((amount("prover"), amount("prover's bond, returned")), (Some(json!(40)), Some(json!(4))));
    }

    /// Two requests settled together to one prover's account, one answered and one faulted: one fee and one bond came back.
    #[test]
    fn a_faulted_bond_is_not_returned_beside_another_s_fee() {
        let mut db = db::open(":memory:").unwrap();
        let acc = |r: &'static str, e: &'static str, more: &[(&'static str, &'static str)]| [&[("request", r), ("escrow", e), ("mint", MINT)], more].concat();
        let pay = [("prover_token", "P"), ("requester_token", "R"), ("seat_owner_token", "O"), ("builder_token", "B")];
        for (n, r, e) in [(1, "A", "E-A"), (3, "B", "E-B")] {
            at_with_sol(&mut db, (n, 0), "rq", &[("CREATE_REQUEST", &acc(r, e, &[("payer", "rq"), ("requester", "rq"), ("check", "1")]))], &[(e, 168), ("R", -168)], &[]);
            at_with_sol(&mut db, (n + 1, 0), "pv", &[("COMMIT", &acc(r, e, &[("submitter", "pv")]))], &[(e, 63), ("P", -63)], &[]);
        }
        let end = |r, e, ends| acc(r, e, &[&pay[..], &[("ends", ends)]].concat());
        at_with_sol(&mut db, (9, 0), "x", &[("SETTLE", &end("A", "E-A", "4 0")), ("SETTLE", &end("B", "E-B", "8 1"))],
            &[("E-A", -231), ("E-B", -231), ("P", 163), ("R", 168), ("O", 120), ("B", 11)], &[]);
        let (_, s) = compute(&db).unwrap();
        let row = |role: &str| section(&s, "fees").iter().find(|r| r["role"] == json!(role)).map(|r| (r["amount"].as_i64().unwrap(), r["settlements"].as_i64().unwrap()));
        assert_eq!((row("prover"), row("prover's bond, returned")), (Some((100, 1)), Some((63, 1))));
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
        add_tx(&mut db, &t, &[ix("REOPEN"), ix("SETTLE")], &[], &[], &[Unreleased { request: "A".into(), seat: "S".into() }], &[]).unwrap();
        let (_, s) = compute(&db).unwrap();
        assert_eq!(section(&s, "requests")[0]["outcome"], json!("expired: no committed response"));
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

    /// A seat its owner closed (a successful CloseSeat) is listed as closed, with the slot and transaction of the close.
    /// A failed CloseSeat, which anyone can send naming any seat, closes nothing; nor does a close followed by a new
    /// CreateSeat at the same address.
    #[test]
    fn a_closed_seat_is_listed_as_closed() {
        let mut db = db::open(":memory:").unwrap();
        let mut n = 0;
        let mut step = |db: &mut Connection, ok: bool, name: &str, acc: &[(&str, &str)]| {
            n += 1;
            tx(db, n, ok, "x", name, acc, &[]);
        };
        for (seat, r) in [("S", "A"), ("U", "B"), ("V", "C")] {
            step(&mut db, true, "CREATE_SEAT", &[("owner", "op"), ("seat", seat)]);
            step(&mut db, true, "CREATE_REQUEST", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "COMMIT", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "RELEASE", &[("request", r), ("seat", seat)]);
            step(&mut db, true, "SETTLE", &[("request", r), ("seat", seat)]);
        }
        step(&mut db, true, "CLOSE_SEAT", &[("owner", "op"), ("seat", "S")]);
        step(&mut db, false, "CLOSE_SEAT", &[("owner", "evil"), ("seat", "U")]);
        step(&mut db, true, "CLOSE_SEAT", &[("owner", "op"), ("seat", "V")]);
        step(&mut db, true, "CREATE_SEAT", &[("owner", "op"), ("seat", "V")]);

        let (_, s) = compute(&db).unwrap();
        let closed = |seat: &str| section(&s, "seats").iter().find(|r| r["seat"] == json!(seat)).map(|r| (r["closed_slot"].clone(), r["closed_signature"].clone())).unwrap();
        assert_eq!(closed("S"), (json!(16), json!("sig16")));
        assert_eq!(closed("U"), (Value::Null, Value::Null));
        assert_eq!(closed("V"), (Value::Null, Value::Null));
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
            add_tx(db, &t, &[ix], if name == "SETTLE" { &tokens } else { &[] }, &[], &[], &[]).unwrap();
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
        // The payer's other 2000 a transaction went to none of the request's accounts: not the request's cost.
        assert_eq!((&pv["decimals"], &pv["transactions"], &pv["fee_lamports"], &pv["net_lamports"]), (&json!(6), &json!(2.5), &json!(12_500.0), &json!(-12_500.0)));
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
            add_tx(&mut db, &t, &[ix], &tokens, &[], &[], &[]).unwrap();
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
                add_tx(&mut db, &t, &[ix], &[], &[], &[], &[]).unwrap();
            }
        }
        let (_, s) = compute(&db).unwrap();
        assert_eq!(section(&s, "requests").len(), 3);
        assert_eq!(section(&s, "provers").len(), 1);
    }

    /// A key or signature as base58: `n` repeated over `bytes` bytes.
    fn key(n: u8, bytes: usize) -> String {
        bs58::encode(vec![n; bytes]).into_string()
    }

    /// One transaction of `program` at `slot`, holding one instruction with the given accounts, under the signature `key(slot, 64)`.
    fn put(db: &mut Connection, program: &str, slot: u8, ok: bool, name: &str, accounts: &[(&str, String)]) {
        let sig = key(slot, 64);
        let t = Tx { signature: &sig, program, slot: slot.into(), block_time: Some(86_400), ok, payer: "payer", fee: 5000, compute_units: None, payer_delta: -5000, log_cut: false, position: Some(0) };
        let ix = Ix { name: name.into(), tag: 0, accounts: accounts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: None, units: None };
        add_tx(db, &t, &[ix], &[], &[], &[], &[]).unwrap();
    }

    /// A file of its own for an archived index, made by `fill` and left out of WAL mode as the published one is.
    fn archive(name: &str, fill: impl FnOnce(&mut Connection)) -> String {
        let path = std::env::temp_dir().join(format!("pqtlsn-explorer-{}-{name}.db", std::process::id()));
        let path = path.to_str().unwrap().to_string();
        let _ = std::fs::remove_file(&path);
        let mut old = db::open(&path).unwrap();
        fill(&mut old);
        old.pragma_update(None, "journal_mode", "DELETE").unwrap();
        path
    }

    /// An owner or requester seen in both deployments gets one row with its first record in each; a key seen in one, a key
    /// that took another part in the other, and a failed creation do not. The archive is read, never written.
    #[test]
    fn keys_seen_in_both_deployments_link_their_first_record_in_each() {
        let (old_program, program) = (key(1, 32), key(2, 32));
        let (o1, o2, o3, r1) = (key(11, 32), key(12, 32), key(13, 32), key(14, 32));
        let path = archive("both", |old| {
            put(old, &old_program, 3, true, "CREATE_SEAT", &[("owner", o1.clone()), ("seat", key(31, 32))]);
            put(old, &old_program, 4, true, "CREATE_SEAT", &[("owner", o1.clone()), ("seat", key(32, 32))]);
            put(old, &old_program, 5, true, "CREATE_SEAT", &[("owner", o2.clone()), ("seat", key(33, 32))]);
            // Anyone can send a creation that fails, naming any key.
            put(old, &old_program, 6, false, "CREATE_SEAT", &[("owner", o3.clone()), ("seat", key(34, 32))]);
            for slot in [7, 8] {
                put(old, &old_program, slot, true, "CREATE_REQUEST", &[("requester", r1.clone()), ("request", key(40 + slot, 32))]);
            }
        });
        let before = std::fs::read(&path).unwrap();
        let mut db = db::open(":memory:").unwrap();
        put(&mut db, &program, 20, true, "CREATE_SEAT", &[("owner", o1.clone()), ("seat", key(35, 32))]);
        put(&mut db, &program, 21, true, "CREATE_SEAT", &[("owner", o3.clone()), ("seat", key(36, 32))]);
        // o2 owned a seat there and asks a request here: another part.
        put(&mut db, &program, 22, true, "CREATE_REQUEST", &[("requester", o2.clone()), ("request", key(50, 32))]);
        put(&mut db, &program, 23, true, "CREATE_REQUEST", &[("requester", r1.clone()), ("request", key(51, 32))]);
        put(&mut db, &program, 24, true, "CREATE_REQUEST", &[("requester", r1.clone()), ("request", key(51, 32))]);

        let (archived, rows) = across(&db, &path).unwrap();
        assert_eq!(archived, old_program);
        let got: Vec<_> = rows.iter().map(|r| (r["role"].clone(), r["who"].clone(), r["archived_count"].clone(), r["archived_signature"].clone(), r["count"].clone(), r["signature"].clone())).collect();
        assert_eq!(got, [
            (json!("seat owner"), json!(o1), json!(2), json!(key(3, 64)), json!(1), json!(key(20, 64))),
            // A request's address used again is a request of its own.
            (json!("requester"), json!(r1), json!(2), json!(key(7, 64)), json!(2), json!(key(23, 64))),
        ]);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }

    /// The archive is one other program's index of ours, or it is refused whole: missing, not a database, not an index, of the
    /// program read here, of two programs, or holding a key that is not one.
    #[test]
    fn an_archive_that_is_not_another_program_s_index_is_refused() {
        let (old_program, program) = (key(1, 32), key(2, 32));
        let mut db = db::open(":memory:").unwrap();
        put(&mut db, &program, 20, true, "CREATE_SEAT", &[("owner", key(11, 32)), ("seat", key(35, 32))]);
        let missing = std::env::temp_dir().join(format!("pqtlsn-explorer-{}-missing.db", std::process::id()));
        assert!(across(&db, missing.to_str().unwrap()).is_err());
        assert!(!missing.exists());

        let garbage = archive("garbage", |_| {});
        std::fs::write(&garbage, b"not a database at all, <script>alert(1)</script>").unwrap();
        let empty = archive("empty", |old| old.execute_batch("DROP TABLE ix; DROP TABLE tx").unwrap());
        let same = archive("same", |old| put(old, &program, 3, true, "CREATE_SEAT", &[("owner", key(11, 32)), ("seat", key(31, 32))]));
        let two = archive("two", |old| {
            put(old, &old_program, 3, true, "CREATE_SEAT", &[("owner", key(11, 32)), ("seat", key(31, 32))]);
            put(old, &key(3, 32), 4, true, "CREATE_SEAT", &[("owner", key(11, 32)), ("seat", key(32, 32))]);
        });
        let not_a_key = archive("not-a-key", |old| put(old, &old_program, 3, true, "CREATE_SEAT", &[("owner", "<img src=x onerror=alert(1)>".into()), ("seat", key(31, 32))]));
        let short_key = archive("short-key", |old| put(old, &old_program, 3, true, "CREATE_SEAT", &[("owner", key(11, 31)), ("seat", key(31, 32))]));
        let program_not_a_key = archive("program", |old| put(old, "javascript:alert(1)", 3, true, "CREATE_SEAT", &[("owner", key(11, 32)), ("seat", key(31, 32))]));
        for path in [garbage, empty, same, two, not_a_key, short_key, program_not_a_key] {
            assert!(across(&db, &path).is_err(), "{path} was read");
            std::fs::remove_file(&path).unwrap();
        }
    }
    /// The sentry's index, at `path`: `rows` of (slot, name, accounts, fields), one transaction of `program` each.
    /// An index of the sentry's instructions, one transaction each at its slot; from slot 250 on, a failed transaction.
    fn sentry_index(name: &str, program: &str, rows: &[(u8, &str, &[(&str, String)], Option<Value>)]) -> String {
        archive(name, |s| {
            for (slot, ix, accounts, fields) in rows {
                let sig = key(*slot, 64);
                let t = Tx { signature: &sig, program, slot: (*slot).into(), block_time: Some(86_400), ok: *slot < 250, payer: "payer", fee: 5000, compute_units: None, payer_delta: -5000, log_cut: false, position: Some(0) };
                let ix = Ix { name: ix.to_string(), tag: 0, accounts: accounts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(), fields: fields.clone(), units: None };
                add_tx(s, &t, &[ix], &[], &[], &[], &[]).unwrap();
            }
        })
    }

    /// A Record names the request it read; an address used again is two requests, and the Record goes with the one alive
    /// when it ran (not one already closed), with how that one ended. A Track or the sentry's own terms read no request; a
    /// request this index does not have is shown without an outcome; who signed is the generated list's signer, and only
    /// where the transaction succeeded.
    #[test]
    fn a_sentry_record_links_the_request_alive_when_it_ran() {
        let (base, sentry_program, address, other) = (key(1, 32), key(2, 32), key(40, 32), key(41, 32));
        let mut db = db::open(":memory:").unwrap();
        put(&mut db, &base, 10, true, "CREATE_REQUEST", &[("request", address.clone())]);
        put(&mut db, &base, 11, true, "CLOSE_REQUEST", &[("request", address.clone())]);
        put(&mut db, &base, 20, true, "CREATE_REQUEST", &[("request", address.clone())]);
        let record = |slot: u8, request: &str| (slot, "Record", vec![("caller", key(7, 32)), ("artifact", key(8, 32)), ("sentry", key(9, 32)), ("request", request.to_string())], Some(json!({ "at": { "index": 2, "n": 12 } })));
        let list = [
            (5, "Init", vec![("creator", key(6, 32)), ("sentry", key(9, 32))], None),
            (6, "Track", vec![("payer", key(7, 32)), ("artifact", key(8, 32)), ("sentry", key(9, 32))], None),
            record(15, &address), record(25, &address), record(26, &other), record(250, &address),
        ];
        let rows: Vec<(u8, &str, &[(&str, String)], Option<Value>)> = list.iter().map(|(s, n, a, f)| (*s, *n, a.as_slice(), f.clone())).collect();
        let path = sentry_index("sentry-link", &sentry_program, &rows);
        let before = std::fs::read(&path).unwrap();
        compute(&db).unwrap();
        let (about, got) = sentry(&db, &path, &sentry_program).unwrap();
        assert_eq!((&about["program"], &about["transactions"], &about["instructions"]), (&json!(sentry_program), &json!(6), &json!(6)));
        let pick = |r: &Map<String, Value>| (r["action"].clone(), r["signer"].clone(), r["subject"].clone(), r["request"].clone(), r["request_created"].clone(), r["outcome"].is_string(), r["at_index"].clone(), r["at_n"].clone());
        assert_eq!(got.iter().map(pick).collect::<Vec<_>>(), [
            (json!("Init"), json!(key(6, 32)), json!(key(9, 32)), Value::Null, Value::Null, false, Value::Null, Value::Null),
            (json!("Track"), json!(key(7, 32)), json!(key(8, 32)), Value::Null, Value::Null, false, Value::Null, Value::Null),
            // Its request was closed at slot 11: none of that address was alive at 15.
            (json!("Record"), json!(key(7, 32)), json!(key(8, 32)), json!(address), Value::Null, false, json!(2), json!(12)),
            (json!("Record"), json!(key(7, 32)), json!(key(8, 32)), json!(address), json!(key(20, 64)), true, json!(2), json!(12)),
            (json!("Record"), json!(key(7, 32)), json!(key(8, 32)), json!(other), Value::Null, false, json!(2), json!(12)),
            // A failed one: its caller account is not shown as having signed.
            (json!("Record"), Value::Null, json!(key(8, 32)), json!(address), json!(key(20, 64)), true, json!(2), json!(12)),
        ]);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }

    /// The sentry's index is the sentry's alone and holds only keys, signatures and instructions its generated list names (or
    /// their tag), or it is refused whole: another program's, markup where a key or a name stands, a short key.
    #[test]
    fn a_sentry_index_that_is_not_the_sentry_s_is_refused() {
        let (program, other) = (key(2, 32), key(3, 32));
        let db = db::open(":memory:").unwrap();
        compute(&db).unwrap();
        let ok = |n: &str, slot: u8| vec![(slot, n.to_string(), vec![("creator", key(6, 32)), ("sentry", key(9, 32))])];
        let make = |name: &str, p: &str, rows: Vec<(u8, String, Vec<(&str, String)>)>| {
            let rows: Vec<(u8, &str, &[(&str, String)], Option<Value>)> = rows.iter().map(|(s, n, a)| (*s, n.as_str(), a.as_slice(), None)).collect();
            sentry_index(name, p, &rows)
        };
        let good = make("sentry-good", &program, [ok("Init", 5), ok("tag 9", 6)].concat());
        assert_eq!(sentry(&db, &good, &program).unwrap().1.len(), 2);
        let bad = [
            make("sentry-other", &other, ok("Init", 5)),
            make("sentry-markup-name", &program, ok("<img src=x onerror=alert(1)>", 5)),
            make("sentry-tag-word", &program, ok("tag nine", 5)),
            make("sentry-markup-key", &program, vec![(5, "Init".into(), vec![("creator", "<script>alert(1)</script>".into())])]),
            make("sentry-short-key", &program, vec![(5, "Init".into(), vec![("creator", key(6, 31))])]),
        ];
        for path in bad.iter().chain([&good]) {
            assert!(path == &good || sentry(&db, path, &program).is_err(), "{path} was read");
            std::fs::remove_file(path).unwrap();
        }
    }

    /// A lockfile attestation's Fill and Flag name the request they read, linked to the one of that address alive when they ran
    /// (not one closed before); a Fill is anyone's and names no signer, a Flag's signer is its payer only where the transaction
    /// succeeded; a Flag's kind is named by the generated layouts, a Post lists its crates, a Create its subject and package.
    #[test]
    fn a_lockfile_instruction_links_the_request_alive_when_it_ran() {
        let (base, program, address, attestation) = (key(1, 32), key(3, 32), key(40, 32), key(8, 32));
        let mut db = db::open(":memory:").unwrap();
        put(&mut db, &base, 10, true, "CREATE_REQUEST", &[("request", address.clone())]);
        put(&mut db, &base, 11, true, "CLOSE_REQUEST", &[("request", address.clone())]);
        put(&mut db, &base, 20, true, "CREATE_REQUEST", &[("request", address.clone())]);
        let fill = |slot: u8| (slot, "Fill", vec![("attestation", attestation.clone()), ("request", address.clone())], Some(json!({ "index": 3, "at": { "index": 2, "n": 12 } })));
        let flag = |slot: u8| (slot, "Flag", vec![("payer", key(7, 32)), ("attestation", attestation.clone()), ("request", address.clone())], Some(json!({ "index": 10, "kind": 2, "first": 0, "n": 12 })));
        let list = [
            (5, "Create", vec![("payer", key(7, 32)), ("attestation", attestation.clone())], Some(json!({ "subject": key(9, 32), "quorum": 1, "n_entries": 12, "root": "pqtlsn-devnet-flagged" }))),
            (6, "Post", vec![("payer", key(7, 32)), ("attestation", attestation.clone())], Some(json!({ "n": 2, "items": [{ "crate": "log", "version": "0.4.10", "checksum": "00".repeat(32) }, { "crate": "time", "version": "0.3.36", "checksum": "11".repeat(32) }] }))),
            fill(15), fill(25), flag(26), flag(250),
        ];
        let rows: Vec<(u8, &str, &[(&str, String)], Option<Value>)> = list.iter().map(|(s, n, a, f)| (*s, *n, a.as_slice(), f.clone())).collect();
        let path = sentry_index("lockfile-link", &program, &rows);
        compute(&db).unwrap();
        let (about, got) = lockfile(&db, &path, &program).unwrap();
        assert_eq!((&about["program"], &about["transactions"], &about["instructions"]), (&json!(program), &json!(6), &json!(6)));
        let pick = |r: &Map<String, Value>| (r["action"].clone(), r["signer"].clone(), r["entry"].clone(), r["kind"].clone(), r["count"].clone(), r["request_created"].clone(), r["outcome"].is_string());
        let (null, created) = (Value::Null, json!(key(20, 64)));
        assert_eq!(got.iter().map(pick).collect::<Vec<_>>(), [
            (json!("Create"), json!(key(7, 32)), null.clone(), null.clone(), json!(12), null.clone(), false),
            (json!("Post"), json!(key(7, 32)), null.clone(), null.clone(), json!(2), null.clone(), false),
            // Its request was closed at slot 11: none of that address was alive at 15. A Fill names no signer.
            (json!("Fill"), null.clone(), json!(3), null.clone(), null.clone(), null.clone(), false),
            (json!("Fill"), null.clone(), json!(3), null.clone(), null.clone(), created.clone(), true),
            (json!("Flag"), json!(key(7, 32)), json!(10), json!("ADVISORY"), json!(12), created.clone(), true),
            // A failed one: its payer is not shown as having signed.
            (json!("Flag"), null.clone(), json!(10), json!("ADVISORY"), json!(12), created, true),
        ]);
        assert_eq!((&got[0]["subject"], &got[0]["root"], &got[1]["crates"]), (&json!(key(9, 32)), &json!("pqtlsn-devnet-flagged"), &json!("log 0.4.10, time 0.3.36")));
        assert!(got.iter().all(|r| r["attestation"] == json!(attestation)));
        assert_eq!((&got[2]["at_index"], &got[2]["at_n"], &got[2]["request"]), (&json!(2), &json!(12), &json!(address)));
        std::fs::remove_file(&path).unwrap();
    }

    /// The lockfile attestation's index is its own alone and holds only keys, signatures, instructions its generated list names
    /// (or their tag) and data its decoder writes, or it is refused whole: another program's, markup in a crate, a version or
    /// a name, a key or a hash where one stands that is not one, a field its decoder never writes.
    #[test]
    fn a_lockfile_index_that_is_not_the_lockfile_s_is_refused() {
        let (program, other) = (key(3, 32), key(2, 32));
        let db = db::open(":memory:").unwrap();
        compute(&db).unwrap();
        let accounts = vec![("payer", key(6, 32)), ("attestation", key(9, 32))];
        let make = |name: &str, p: &str, ix: &str, fields: Option<Value>| sentry_index(name, p, &[(5, ix, accounts.as_slice(), fields)]);
        let item = |krate: &str, version: &str, checksum: &str| Some(json!({ "n": 1, "items": [{ "crate": krate, "version": version, "checksum": checksum }] }));
        let hash = "ab".repeat(32);
        let good = [make("lockfile-good", &program, "Post", item("log", "0.4.10", &hash)), make("lockfile-tag", &program, "tag 9", None), make("lockfile-undecoded", &program, "Fill", Some(json!({})))];
        for path in &good {
            assert_eq!(lockfile(&db, path, &program).unwrap().1.len(), 1, "{path}");
        }
        let bad = [
            make("lockfile-other", &other, "Post", item("log", "0.4.10", &hash)),
            make("lockfile-markup-crate", &program, "Post", item("<img src=x onerror=alert(1)>", "0.4.10", &hash)),
            make("lockfile-markup-version", &program, "Post", item("log", "<script>alert(1)</script>", &hash)),
            make("lockfile-short-hash", &program, "Post", item("log", "0.4.10", "ab")),
            make("lockfile-markup-root", &program, "Create", Some(json!({ "subject": key(9, 32), "root": "<b>x</b>" }))),
            make("lockfile-markup-subject", &program, "Create", Some(json!({ "subject": "<b>x</b>" }))),
            make("lockfile-odd-field", &program, "Fill", Some(json!({ "index": 1, "note": "<b>x</b>" }))),
            make("lockfile-odd-at", &program, "Fill", Some(json!({ "index": 1, "at": { "index": 0, "n": 1, "x": "<b>" } }))),
            make("lockfile-sentry-name", &program, "Record", None),
            make("lockfile-markup-name", &program, "<img src=x onerror=alert(1)>", None),
        ];
        for path in &bad {
            assert!(lockfile(&db, path, &program).is_err(), "{path} was read");
        }
        for path in good.iter().chain(&bad) {
            std::fs::remove_file(path).unwrap();
        }
    }
}
