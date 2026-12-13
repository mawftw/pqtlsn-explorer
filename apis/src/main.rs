//! Which public web APIs work with pqtlsn. For each API of `apis.json`, upstream's `pqtlsn` probes the server (nine short
//! connections, one for each post-quantum group and cipher suite, each asking for `GET /`) and notarizes one request for the
//! API's address, with the notary in the same process as the prover; this program verifies the receipt and reads the response
//! as sol-pqtlsn would: its limits, its extractor, the value the question names.
//!
//!     pqtlsn-explorer-apis measure <pqtlsn binary> > run.json
//!     pqtlsn-explorer-apis history <published apis.json | none> <run.json | none> > apis.json
//!
//! What a server answers is hostile input. Every step has a time limit, a receipt a size limit, and nothing a server wrote
//! is in the results: only numbers and words of ours, which `history` checks again before anything is published. Measuring
//! runs on GitHub Actions only, so that a measurement says nothing about where its maintainer is.

mod history;

use history::*;
use pqtlsn_mpc::receipt::Receipt;
use pqtlsn_sol_extract::{Extractor, Query, Seg, TYPE_BOOL, TYPE_NUMBER, TYPE_STRING};
use pqtlsn_sol_wire::account::request as rq;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const APIS: &str = include_str!("../apis.json");
/// A probe is nine short connections, a notarization one; a server that has not finished by then counts as not answering.
const PROBE_LIMIT: Duration = Duration::from_secs(60);
const NOTARIZE_LIMIT: Duration = Duration::from_secs(90);
/// The largest receipt read: the chain takes a response of 66,580 bytes, and a receipt is little more than the session's records.
const RECEIPT_LIMIT: u64 = 4 << 20;
/// Between two servers.
const PAUSE: Duration = Duration::from_secs(2);

/// What upstream calls the groups and the suites the program can read, and its names for them on the command line.
const GROUPS: [(&str, &str); 3] = [(GROUP_NAMES[0], "pure"), (GROUP_NAMES[1], "hybrid"), (GROUP_NAMES[2], "mlkem768")];
const SUITES: [(&str, &str); 2] = [(SUITE_NAMES[0], "chacha20"), (SUITE_NAMES[1], "aes128")];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let read = |p: &str| (p != "none").then(|| read_bounded(p).unwrap_or_else(|| fail("a file that cannot be read, or too large")));
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["measure", pqtlsn] => {
            if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
                fail("measurements are made on GitHub Actions only");
            }
            println!("{}", measure_all(pqtlsn));
        }
        ["history", published, run] => match history(read(published).as_deref(), read(run).as_deref(), now()) {
            Ok(h) => println!("{h}"),
            Err(e) => fail(&e),
        },
        _ => fail("usage: pqtlsn-explorer-apis measure <pqtlsn> | history <published apis.json | none> <run.json | none>"),
    }
}

/// A file of at most `MAX_BYTES`.
fn read_bounded(p: &str) -> Option<String> {
    use std::io::Read;
    let mut s = String::new();
    std::fs::File::open(p).ok()?.take(MAX_BYTES + 1).read_to_string(&mut s).ok()?;
    (s.len() as u64 <= MAX_BYTES).then_some(s)
}

fn fail(e: &str) -> ! {
    eprintln!("{e}");
    std::process::exit(2);
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn measure_all(pqtlsn: &str) -> Value {
    let started = now();
    let apis: Vec<Value> = serde_json::from_str(APIS).expect("apis.json is tested");
    let mut rows = Vec::new();
    for api in &apis {
        let mut row = measure(pqtlsn, api);
        for k in ["name", "topic", "url", "pointer", "type", "content_type", "terms"] {
            if !api[k].is_null() {
                row[k] = api[k].clone();
            }
        }
        eprintln!("{}", row);
        rows.push(row);
        std::thread::sleep(PAUSE);
    }
    json!({ "where": WHERE, "upstream": env!("PQTLSN_REV"), "started": started, "apis": rows })
}

fn measure(pqtlsn: &str, api: &Value) -> Value {
    let url = api["url"].as_str().unwrap_or_default();
    let at = now();
    let probed = run(Command::new(pqtlsn).args(["--json", "probe", host(url)]), PROBE_LIMIT);
    let found = match &probed {
        Ok((out, _)) => handshakes(out),
        Err(Failed::Late) => return json!({ "at": at, "result": PROBE_LATE }),
        Err(Failed::Ended) => return json!({ "at": at, "result": PROBE_FAILED }),
    };
    let groups: Vec<&str> = GROUPS.iter().map(|g| g.0).filter(|g| found.iter().any(|f| f.0 == *g)).collect();
    let mut row = json!({ "at": at, "groups": groups });
    // The order upstream's command line client prefers.
    let pick = GROUPS.iter().flat_map(|g| SUITES.iter().map(move |s| (g, s))).find(|(g, s)| found.contains(&(g.0, s.0)));
    let Some((group, suite)) = pick else {
        // A probe completes when its handshake and its `GET /` both do: a server that offers no post-quantum group, or did not
        // answer, or refused the front page, completes none.
        row["result"] = if groups.is_empty() { NO_PROBE } else { NO_SUITE }.into();
        return row;
    };
    (row["group"], row["suite"]) = (group.0.into(), suite.0.into());

    let receipt = std::env::temp_dir().join("receipt.pqtlsn");
    std::fs::remove_file(&receipt).ok();
    let done = run(Command::new(pqtlsn).args(["notarize", url, "--disclose", "--group", group.1, "--suite", suite.1, "-o"]).arg(&receipt), NOTARIZE_LIMIT);
    let Ok((_, took)) = done else {
        row["result"] = match done {
            Err(Failed::Late) => NOTARIZE_LATE,
            _ => NOTARIZE_FAILED,
        }
        .into();
        return row;
    };
    row["seconds"] = ((took.as_secs_f64() * 10.0).round() / 10.0).into();
    let Ok(size) = std::fs::metadata(&receipt).map(|m| m.len()) else {
        row["result"] = NOTARIZE_FAILED.into();
        return row;
    };
    if size > RECEIPT_LIMIT {
        row["result"] = TOO_LARGE.into();
        return row;
    }
    let read = std::fs::read(&receipt).map_err(|e| e.to_string()).and_then(|b| read_receipt(&b, host(url)));
    let (response, lens) = match read {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{:?}", short(&e));
            row["result"] = NOT_VERIFIED.into();
            return row;
        }
    };
    row["verified"] = true.into();
    for (k, v) in judge(&response, &lens, &question(api).expect("apis.json is tested")) {
        row[k] = v;
    }
    row
}

enum Failed {
    Late,
    Ended,
}

/// A command's standard output and how long it took. Its time is limited, it sees none of our environment, and what it
/// writes on standard error goes to the log quoted: a server's words must not read as instructions to the runner.
fn run(c: &mut Command, limit: Duration) -> Result<(Vec<u8>, Duration), Failed> {
    let dir = std::env::temp_dir();
    let (out, err) = (dir.join("out"), dir.join("err"));
    let file = |p: &std::path::Path| std::fs::File::create(p).map(Stdio::from).expect("the temporary directory is writable");
    let start = Instant::now();
    let mut child = c.env_clear().stdin(Stdio::null()).stdout(file(&out)).stderr(file(&err)).spawn().expect("the pqtlsn binary runs");
    let status = loop {
        match child.try_wait().expect("a child can be waited for") {
            Some(s) => break Some(s),
            None if start.elapsed() > limit => {
                child.kill().ok();
                child.wait().ok();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let took = start.elapsed();
    match status {
        // Upstream's JSON for a probe is a few kilobytes: more is not one.
        Some(s) if s.success() => std::fs::metadata(&out).ok().filter(|m| m.len() <= 1 << 20).and_then(|_| std::fs::read(&out).ok()).map(|o| (o, took)).ok_or(Failed::Ended),
        s => {
            eprintln!("{:?}", short(&String::from_utf8_lossy(&tail(&err))));
            Err(if s.is_none() { Failed::Late } else { Failed::Ended })
        }
    }
}

/// The last 4 KiB of a file, read without reading the rest.
fn tail(p: &std::path::Path) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut b = Vec::new();
    if let Ok(mut f) = std::fs::File::open(p) {
        f.seek(SeekFrom::End(-4096)).or_else(|_| f.seek(SeekFrom::Start(0))).ok();
        f.take(4096).read_to_end(&mut b).ok();
    }
    b
}

/// The end of a message, where the reason is.
fn short(s: &str) -> String {
    let skip = s.chars().count().saturating_sub(400);
    s.chars().skip(skip).collect()
}

/// The groups and suites a probe completed, as our own names for them.
fn handshakes(probe: &[u8]) -> Vec<(&'static str, &'static str)> {
    let v: Value = serde_json::from_slice(probe).unwrap_or_default();
    let rows = v["probes"].as_array().cloned().unwrap_or_default();
    let known = |list: &[&'static str], v: &Value| list.iter().find(|n| v == **n).copied();
    rows.iter()
        .filter(|r| r["supported"] == true)
        .filter_map(|r| {
            let suites = [SUITES[0].0, SUITES[1].0, "TLS_AES_256_GCM_SHA384"];
            Some((known(&GROUPS.map(|g| g.0), &r["group"])?, known(&suites, &r["cipher_suite"])?))
        })
        .collect()
}

/// The response of a receipt that verifies, its server's certificate too, and its records' lengths.
fn read_receipt(bytes: &[u8], host: &str) -> Result<(Vec<u8>, Vec<usize>), String> {
    let receipt = Receipt::from_bytes(bytes).map_err(|e| e.to_string())?;
    let v = receipt.verify().map_err(|e| e.to_string())?;
    receipt.verify_chain(&pqtlsn_tls::webpki::Roots::Mozilla, pqtlsn_tls::webpki::P256CaPolicy::ChromeSunset2027).map_err(|e| e.to_string())?;
    if v.statement.server_name != host {
        return Err("another server's".into());
    }
    Ok((v.response_plaintext.ok_or("no response in it")?, receipt.response_records.iter().map(Vec::len).collect()))
}

/// What sol-pqtlsn would make of a response: its status, its size against the largest limits a request can declare, and
/// whether the extractor finds the value.
fn judge(response: &[u8], lens: &[usize], question: &Query) -> Vec<(&'static str, Value)> {
    let status = status(response);
    // The chain takes a stream that crosses the limit at its last record (`Over::Crossed`), and none with records after that.
    let fits = pqtlsn_wire::records::over_limit(lens.iter().copied(), rq::LARGEST_RECORDS.into(), rq::MAX_BUFFER) != pqtlsn_wire::records::Over::Past;
    let mut x = Extractor::init(question).expect("apis.json is tested");
    let value = x.feed(question, response).and_then(|()| x.finish(question)).map(|_| ());
    let result = match (status, fits, value) {
        (None, ..) => NOT_HTTP.to_string(),
        (Some(s), ..) if s != 200 => format!("{ANSWERED}{s}"),
        (_, false, _) => TOO_LARGE.into(),
        // The extractor's own name for it: one of a fixed list.
        (_, _, Err(e)) => format!("{REFUSED}{e:?}"),
        (_, _, Ok(())) => WORKS.into(),
    };
    let mut out = vec![("bytes", lens.iter().sum::<usize>().into()), ("records", lens.len().into()), ("result", result.into())];
    out.extend(status.map(|s| ("status", s.into())));
    out
}

/// The final status, after any interim ones (RFC 9110 section 15.2).
fn status(mut response: &[u8]) -> Option<u16> {
    loop {
        let s = std::str::from_utf8(response.strip_prefix(b"HTTP/1.1 ")?.get(..3)?).ok()?;
        let s: u16 = s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok())?.filter(|s| (100..600).contains(s))?;
        if !pqtlsn_sol_extract::interim(s) {
            return Some(s);
        }
        let end = response.windows(4).position(|w| w == b"\r\n\r\n")?;
        response = &response[end + 4..];
    }
}

/// An API's question as the program takes it, as upstream's client writes it: a pointer's number selects an element, and the
/// server must date its answer.
fn question(api: &Value) -> Option<Query> {
    let keys: Vec<String> = api["pointer"].as_str()?.strip_prefix('/')?.split('/').map(|p| p.replace("~1", "/").replace("~0", "~")).collect();
    let path: Vec<Seg> = keys.iter().map(|k| k.parse().map_or(Seg::Key(k.as_bytes()), Seg::Index)).collect();
    let ty = match api["type"].as_str()? {
        "number" => TYPE_NUMBER,
        "string" => TYPE_STRING,
        "bool" => TYPE_BOOL,
        _ => return None,
    };
    let media = api["content_type"].as_str().unwrap_or("application/json");
    Query::json(media.as_bytes(), &path, ty, rq::MAX_BUFFER, true).ok()
}

fn host(url: &str) -> &str {
    url.strip_prefix("https://").and_then(|u| u.split('/').next()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apis() -> Vec<Value> {
        serde_json::from_str(APIS).unwrap()
    }

    /// Adding an API is one line of `apis.json`: this says whether the line is right.
    #[test]
    fn every_api_asks_a_question_the_program_takes_of_a_server_of_its_own() {
        let apis = apis();
        let mut hosts: Vec<&str> = apis.iter().map(|a| host(a["url"].as_str().unwrap())).collect();
        for a in &apis {
            let url = a["url"].as_str().unwrap();
            assert!(url.len() <= rq::MAX_URL && url.bytes().all(|b| b.is_ascii_graphic()), "{url}");
            assert!(host(url).contains('.') && host(url).bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b)), "{url}");
            assert!(question(a).is_some(), "{url}");
            assert!(a["name"].is_string() && a["topic"].is_string() && a["terms"].as_str().is_some_and(|t| t.starts_with("https://")), "{url}");
            assert!(a.as_object().unwrap().keys().all(|k| ["name", "topic", "url", "pointer", "type", "content_type", "terms"].contains(&k.as_str())), "{url}");
            for word in ["key=", "token=", "apikey", "@"] {
                assert!(!url.contains(word), "{url}");
            }
        }
        hosts.sort_unstable();
        hosts.dedup();
        assert_eq!(hosts.len(), apis.len(), "one request to a server in a run");
    }

    fn answer(head: &str, body: &str) -> Vec<u8> {
        format!("HTTP/1.1 {head}\r\nDate: Sun, 13 Dec 2026 02:00:00 GMT\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn result(response: &[u8], lens: &[usize]) -> String {
        let q = question(&json!({ "pointer": "/data/0/price", "type": "number" })).unwrap();
        judge(response, lens, &q).into_iter().find(|(k, _)| *k == "result").unwrap().1.as_str().unwrap().to_string()
    }

    #[test]
    fn an_answer_works_only_if_the_program_would_read_the_value() {
        let good = answer("200 OK", r#"{"data":[{"price":1.5}]}"#);
        assert_eq!(result(&good, &[300]), "works");
        let interim = [b"HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\n".as_slice(), &good].concat();
        assert_eq!(result(&interim, &[300]), "works");
        assert_eq!(result(&answer("401 Unauthorized", r#"{"data":[{"price":1.5}]}"#), &[300]), "the server answered 401");
        // The chain takes a stream that crosses its limit at the last record, and none with a record after that one.
        assert_eq!(result(&good, &[rq::MAX_BUFFER as usize + 1]), "works");
        assert_eq!(result(&good, &[rq::MAX_BUFFER as usize + 1, 10]), "the answer is larger than the program takes");
        assert_eq!(result(&good, &[10; rq::LARGEST_RECORDS as usize + 1]), "works");
        assert_eq!(result(&good, &[10; rq::LARGEST_RECORDS as usize + 2]), "the answer is larger than the program takes");
        assert_eq!(result(b"HTTP/1.0 200 OK\r\n\r\n", &[300]), "the answer is not HTTP/1.1");
        assert_eq!(result(&answer("200 OK", r#"{"data":[{"price":"1.5"}]}"#), &[300]), "the extractor refuses the answer: TargetTypeMismatch");
        assert!(result(&good[..good.len() - 3], &[300]).starts_with("the extractor refuses the answer: "));
    }

    /// A server that writes whatever it likes puts no word of its own in the results.
    #[test]
    fn nothing_a_server_wrote_is_in_the_results() {
        let long = "::error::<script>".repeat(5000);
        for r in [
            answer(&format!("200 {long}"), &long),
            answer("200 OK", &format!(r#"{{"data":[{{"price":"{long}"}}]}}"#)),
            long.clone().into_bytes(),
            b"HTTP/1.1 2x0 OK\r\n\r\n".to_vec(),
            b"HTTP/1.1 100".to_vec(),
            b"HTTP/1.1 +99 OK\r\n\r\n".to_vec(),
            vec![0xff; 100_000],
            Vec::new(),
        ] {
            let q = question(&json!({ "pointer": "/data/0/price", "type": "number" })).unwrap();
            let said = format!("{:?}", judge(&r, &[r.len()], &q));
            assert!(!said.contains("script") && !said.contains("::") && said.len() < 400, "{said}");
            assert!(!said.contains("works"));
        }
        assert!(read_receipt(long.as_bytes(), "x").is_err());
        assert!(handshakes(long.as_bytes()).is_empty());
        let odd = json!({ "host": "x", "probes": [{ "group": "<script>", "cipher_suite": "TLS_AES_128_GCM_SHA256", "supported": true }, { "group": "MLKEM768", "cipher_suite": "TLS_AES_128_GCM_SHA256", "supported": true, "status_line": "::error::" }, { "group": "MLKEM1024", "cipher_suite": "TLS_AES_128_GCM_SHA256", "supported": false }] });
        assert_eq!(handshakes(odd.to_string().as_bytes()), [("MLKEM768", "TLS_AES_128_GCM_SHA256")]);
    }

    /// Every row the measurement can write passes the check that comes before publishing: whatever a server answers.
    #[test]
    fn every_row_the_measurement_writes_can_be_published() {
        let base = || json!({ "at": 1797128830, "name": "A", "topic": "b", "url": "https://a.example/x", "pointer": "/data/0/price", "type": "number", "terms": "https://a.example/t" });
        for result in [PROBE_LATE, PROBE_FAILED, NO_PROBE, NO_SUITE, NOTARIZE_LATE, NOTARIZE_FAILED, TOO_LARGE, NOT_VERIFIED] {
            let mut r = base();
            r["result"] = result.into();
            assert!(check_row(&r, now()).is_ok(), "{result}");
        }
        let long = "x".repeat(70_000);
        let q = question(&json!({ "pointer": "/data/0/price", "type": "number" })).unwrap();
        for response in [
            answer("200 OK", r#"{"data":[{"price":1.5}]}"#),
            b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec(),
            b"HTTP/1.1 042 Odd\r\n\r\n".to_vec(),
            b"HTTP/1.1 999 Odd\r\n\r\n".to_vec(),
            b"HTTP/1.1 600 Odd\r\n\r\n".to_vec(),
            answer("503 Down", ""),
            answer("200 OK", &long),
            Vec::new(),
        ] {
            for lens in [vec![300], vec![rq::MAX_BUFFER as usize + 1, 10]] {
                let mut r = base();
                for (k, v) in judge(&response, &lens, &q) {
                    r[k] = v;
                }
                (r["verified"], r["seconds"], r["group"], r["suite"]) = (true.into(), 4.5.into(), GROUP_NAMES[1].into(), SUITE_NAMES[0].into());
                assert!(check_row(&r, now()).is_ok(), "{r}");
            }
        }
    }

    #[test]
    fn a_command_that_does_not_end_is_stopped() {
        let start = Instant::now();
        assert!(matches!(run(Command::new("/bin/sleep").arg("30"), Duration::from_millis(200)), Err(Failed::Late)));
        assert!(start.elapsed() < Duration::from_secs(5));
        std::env::set_var("SECRET_OF_OURS", "1");
        assert!(run(&mut Command::new("/usr/bin/env"), Duration::from_secs(5)).is_ok_and(|(out, _)| out.is_empty()));
    }
}
