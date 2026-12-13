//! Decoding sol-pqtlsn accounts into plain structs. Every offset and magic comes from
//! `pqtlsn_sol_wire`; nothing here copies a layout by hand.

use pqtlsn_sol_wire::{account::{self, request as rq, seat as st}, attest as at};

pub mod json;
pub mod db;
pub mod deploy;
pub mod ledger;
pub mod rpc;

/// A request account (`PQSLREQ*`), decoded.
#[derive(Debug, Clone)]
pub struct Request {
    /// The layout's magic.
    pub layout: String,
    pub state: u8,
    pub mode: u8,
    pub settled: bool,
    pub nonce: u64,
    pub requester: [u8; 32],
    pub seat: [u8; 32],
    /// The submitter of the commitment it holds; zero while it is open.
    pub prover: [u8; 32],
    pub prover_fee: u64,
    pub seat_fee: u64,
    pub created_slot: u64,
    pub deadline_slot: u64,
    pub settle_slot: u64,
    pub result_code: u32,
    pub url: String,
    /// Query 0's value, when the request is FULFILLED.
    pub value: Option<String>,
}

/// A seat account (`PQSLSEA*`), decoded. A closed seat's account is gone.
#[derive(Debug, Clone)]
pub struct Seat {
    pub owner: [u8; 32],
    pub epoch: u32,
    pub expiry: u64,
}

/// `None` unless all 8 magic bytes match the request layout and the account is long enough for it.
pub fn decode_request(data: &[u8]) -> Option<Request> {
    if !rq::is_request(data) {
        return None;
    }
    let url_len = usize::from(u16_at(data, rq::URL_LEN)?).min(rq::MAX_URL);
    Some(Request {
        layout: String::from_utf8_lossy(&rq::MAGIC).into_owned(),
        state: data[rq::STATE],
        mode: data[rq::MODE],
        settled: data[rq::SETTLED] != 0,
        nonce: u64_at(data, rq::NONCE)?,
        requester: key_at(data, rq::REQUESTER)?,
        seat: key_at(data, rq::SEAT)?,
        prover: key_at(data, rq::SUBMITTER)?,
        prover_fee: u64_at(data, rq::PROVER_FEE)?,
        seat_fee: u64_at(data, rq::SEAT_FEE)?,
        created_slot: u64_at(data, rq::CREATED_SLOT)?,
        deadline_slot: u64_at(data, rq::DEADLINE_SLOT)?,
        settle_slot: u64_at(data, rq::SETTLE_SLOT)?,
        result_code: u32_at(data, rq::RESULT_CODE)?,
        url: String::from_utf8_lossy(data.get(rq::URL..rq::URL + url_len)?).into_owned(),
        value: account::answer(data).map(|a| String::from_utf8_lossy(a.value).into_owned()),
    })
}

/// What a request with a CreateRequest's `terms` (`ledger.rs`) pays the prover that committed it when it ends in `state`
/// with `code`, and the bond that prover put up: upstream's own rule, `account::payout`, asked about an account that holds
/// those terms. `None` where the terms were not decoded.
pub fn prover_pay(terms: &serde_json::Value, state: u8, code: u32) -> Option<(u64, u64)> {
    let n = |k: &str| terms[k].as_u64();
    let mut r = [0u8; rq::HEAD_LEN];
    let mut put = |at: usize, bytes: &[u8]| r[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &rq::MAGIC);
    put(rq::MODE, &[if terms["mode"] == crate::mode_name(rq::MODE_POOL) { rq::MODE_POOL } else { rq::MODE_SELF }]);
    put(rq::SUBMITTER, &[1; 32]);
    put(rq::RESULT_CODE, &code.to_le_bytes());
    for (at, share, fee) in [(rq::PROVER_FEE, rq::BUILDER_ON_PROVER, n("prover_fee")?), (rq::SEAT_FEE, rq::BUILDER_ON_SEAT, n("seat_fee")?)] {
        put(at, &fee.to_le_bytes());
        put(share, &rq::builder_share(fee).to_le_bytes());
    }
    put(rq::PROVER_PAY, &[n("prover_pay")?.try_into().ok()?]);
    put(rq::CHECK, &[n("check")?.try_into().ok()?]);
    let bond = rq::bond(&r)?;
    Some((account::payout(&r, state)?.prover.saturating_sub(bond), bond))
}

/// `None` unless all 8 magic bytes match and the length is the one its key's height gives.
pub fn decode_seat(data: &[u8]) -> Option<Seat> {
    st::height_of(data)?;
    Some(Seat {
        owner: key_at(data, st::OWNER)?,
        epoch: u32_at(data, st::EPOCH)?,
        expiry: u64_at(data, st::EXPIRY)?,
    })
}

pub fn state_name(state: u8) -> &'static str {
    match state {
        rq::OPEN => "OPEN",
        rq::COMMITTED => "COMMITTED",
        rq::RELEASED => "RELEASED",
        rq::FULFILLED => "FULFILLED",
        rq::UNANSWERED => "UNANSWERED",
        rq::NO_ANSWER => "NO_ANSWER",
        rq::EXPIRED => "EXPIRED",
        rq::FAULTED => "FAULTED",
        rq::SEALED => "SEALED",
        _ => "UNKNOWN",
    }
}

/// An attested seat's instructions (one that runs in a machine whose state Intel's hardware attests to). The wire crate
/// names them in `attest`, apart from the tags its generator prints (`layouts.json`).
pub fn attest_name(tag: u8) -> Option<&'static str> {
    Some(match tag {
        at::POST_TDX_CA => "POST_TDX_CA",
        at::POST_TDX_CRL => "POST_TDX_CRL",
        at::POST_TDX_TCB_INFO => "POST_TDX_TCB_INFO",
        at::POST_TDX_QE_IDENTITY => "POST_TDX_QE_IDENTITY",
        at::REGISTER_ATTESTED_SEAT => "REGISTER_ATTESTED_SEAT",
        at::CLOSE_ATTESTATION => "CLOSE_ATTESTATION",
        at::TDX_BUFFER_WRITE => "TDX_BUFFER_WRITE",
        at::TDX_BUFFER_POST => "TDX_BUFFER_POST",
        at::TDX_BUFFER_CLOSE => "TDX_BUFFER_CLOSE",
        _ => return None,
    })
}

pub fn mode_name(mode: u8) -> &'static str {
    match mode {
        rq::MODE_SELF => "self",
        rq::MODE_POOL => "pool",
        _ => "unknown",
    }
}

fn key_at(d: &[u8], at: usize) -> Option<[u8; 32]> {
    d.get(at..at + 32)?.try_into().ok()
}
fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_with_a_wrong_last_magic_byte_is_refused() {
        let mut d = vec![0u8; rq::HEAD_LEN];
        d[..8].copy_from_slice(&rq::MAGIC);
        assert!(decode_request(&d).is_some());
        d[7] ^= 1;
        assert!(decode_request(&d).is_none());
    }

    /// The fee and bond of every way a pool request can end, as upstream's table says (`docs/DESIGN.md`, "Fees").
    #[test]
    fn a_prover_s_pay_is_upstream_s_rule() {
        let terms = |pay: u8, check: u8| serde_json::json!({ "mode": "pool", "prover_fee": 1000, "seat_fee": 600, "prover_pay": pay, "check": check });
        let (answer, matched) = (terms(rq::PAY_ON_ANSWER, rq::CHECK_TAGS), terms(rq::PAY_ON_MATCH, rq::CHECK_TAGS));
        for state in [rq::FULFILLED, rq::UNANSWERED, rq::NO_ANSWER, rq::FAULTED, rq::EXPIRED, rq::RELEASED] {
            assert_eq!(prover_pay(&answer, state, 0), Some((if matches!(state, rq::FULFILLED | rq::UNANSWERED) { 1000 } else { 0 }, 630)), "{state}");
            assert_eq!(prover_pay(&matched, state, 0), Some((if state == rq::FULFILLED { 1000 } else { 0 }, 630)), "{state}");
        }
        assert_eq!(prover_pay(&terms(rq::PAY_ON_ANSWER, 0), rq::FULFILLED, 0), Some((1000, 0)));
        assert_eq!(prover_pay(&serde_json::json!({}), rq::FULFILLED, 0), None);
    }

    /// A tag has one name: the generator's tags and the attested seats' do not overlap, so neither hides the other.
    #[test]
    fn an_attested_seat_s_instructions_are_named_and_hide_no_other() {
        let layouts: serde_json::Value = serde_json::from_str(ledger::LAYOUTS).unwrap();
        let listed: Vec<u64> = layouts["tags"].as_object().unwrap().values().filter_map(|v| v.as_u64()).collect();
        let named: Vec<u8> = (0..=255).filter(|t| attest_name(*t).is_some()).collect();
        assert_eq!(named, [37, 38, 39, 40, 41, 42, 44, 45, 46]);
        assert!(named.iter().all(|t| !listed.contains(&u64::from(*t))));
    }

    #[test]
    fn a_short_request_is_refused() {
        let mut d = vec![0u8; rq::HEAD_LEN - 1];
        d[..8].copy_from_slice(&rq::MAGIC);
        assert!(decode_request(&d).is_none());
    }

    #[test]
    fn a_seat_of_the_wrong_length_or_magic_is_refused() {
        let mut d = vec![0u8; st::len(10)];
        d[..8].copy_from_slice(&st::MAGIC);
        d[st::HEIGHT] = 10;
        d[st::EPOCH..st::EPOCH + 4].copy_from_slice(&3u32.to_le_bytes());
        assert!(matches!(decode_seat(&d), Some(Seat { epoch: 3, .. })));
        assert!(decode_seat(&d[..d.len() - 1]).is_none());
        assert!(decode_seat(&d[..8]).is_none());
        d[7] ^= 1;
        assert!(decode_seat(&d).is_none());
    }
}
