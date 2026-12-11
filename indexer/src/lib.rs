//! Decoding sol-pqtlsn accounts into plain structs. Every offset and magic comes from
//! `pqtlsn_sol_wire`; nothing here copies a layout by hand.

use pqtlsn_sol_wire::account::{self, request as rq, seat as st};

#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "rpc")]
pub mod db;
#[cfg(feature = "rpc")]
pub mod ledger;
#[cfg(feature = "rpc")]
pub mod rpc;

/// A request account (`PQSLREQ*`), decoded.
#[derive(Debug, Clone)]
pub struct Request {
    /// The layout's magic: the current one, or a retired one this build still reads.
    pub layout: String,
    pub state: u8,
    pub mode: u8,
    pub settled: bool,
    pub nonce: u64,
    pub requester: [u8; 32],
    pub seat: [u8; 32],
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

/// A seat account (`PQSLSEA*`), decoded. A retired seat (made before the link key was stored) is
/// read but takes no new requests; a closed seat keeps only its owner.
#[derive(Debug, Clone)]
pub enum Seat {
    Open { owner: [u8; 32], epoch: u32, expiry: u64, retired: bool },
    Closed { owner: [u8; 32] },
}

/// `None` unless all 8 magic bytes match a request layout the wire crate reads (current or
/// retired), and the account is long enough for it. The fields read here sit at the same offsets
/// in every one of them.
pub fn decode_request(data: &[u8]) -> Option<Request> {
    let layout = rq::layout(data)?;
    let url_len = usize::from(u16_at(data, rq::URL_LEN)?).min(rq::MAX_URL);
    Some(Request {
        layout: String::from_utf8_lossy(&layout.magic).into_owned(),
        state: data[rq::STATE],
        mode: data[rq::MODE],
        settled: data[rq::SETTLED] != 0,
        nonce: u64_at(data, rq::NONCE)?,
        requester: key_at(data, rq::REQUESTER)?,
        seat: key_at(data, rq::SEAT)?,
        prover: key_at(data, rq::PROVER)?,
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

/// `None` unless all 8 magic bytes match a current, retired or closed seat of its length.
pub fn decode_seat(data: &[u8]) -> Option<Seat> {
    let magic = data.get(..8)?;
    if magic == st::CLOSED_MAGIC && data.len() == st::CLOSED_LEN {
        return Some(Seat::Closed { owner: key_at(data, st::CLOSED_OWNER)? });
    }
    let retired = if magic == st::MAGIC && data.len() >= st::LEN {
        false
    } else if magic == st::RETIRED_MAGIC && data.len() >= st::RETIRED_LEN {
        true
    } else {
        return None;
    };
    Some(Seat::Open {
        owner: key_at(data, st::OWNER)?,
        epoch: u32_at(data, st::EPOCH)?,
        expiry: u64_at(data, st::EXPIRY)?,
        retired,
    })
}

pub fn state_name(state: u8) -> &'static str {
    match state {
        rq::OPEN => "OPEN",
        rq::CLAIMED => "CLAIMED",
        rq::COMMITTED => "COMMITTED",
        rq::RELEASED => "RELEASED",
        rq::FULFILLED => "FULFILLED",
        rq::UNANSWERED => "UNANSWERED",
        rq::NO_ANSWER => "NO_ANSWER",
        rq::EXPIRED => "EXPIRED",
        rq::FAULTED => "FAULTED",
        _ => "UNKNOWN",
    }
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
        // Not `^= 1`: that turns C into B, a retired layout the wire crate still reads.
        d[7] = b'Z';
        assert!(decode_request(&d).is_none());
    }

    #[test]
    fn a_short_request_is_refused() {
        let mut d = vec![0u8; rq::HEAD_LEN - 1];
        d[..8].copy_from_slice(&rq::MAGIC);
        assert!(decode_request(&d).is_none());
    }

    #[test]
    fn a_request_of_every_layout_the_wire_crate_reads_is_decoded_and_says_which() {
        for l in core::iter::once(rq::CURRENT).chain(rq::RETIRED) {
            let mut d = vec![0u8; l.head_len];
            d[..8].copy_from_slice(&l.magic);
            assert_eq!(decode_request(&d).map(|r| r.layout.into_bytes()), Some(l.magic.to_vec()));
            d.pop();
            assert!(decode_request(&d).is_none(), "shorter than its head");
        }
    }

    #[test]
    fn a_closed_seat_keeps_its_owner_and_a_retired_seat_is_marked() {
        let mut c = vec![0u8; st::CLOSED_LEN];
        c[..8].copy_from_slice(&st::CLOSED_MAGIC);
        c[st::CLOSED_OWNER] = 7;
        assert!(matches!(decode_seat(&c), Some(Seat::Closed { owner }) if owner[0] == 7));

        let mut d = vec![0u8; st::LEN];
        d[..8].copy_from_slice(&st::MAGIC);
        d[st::EPOCH..st::EPOCH + 4].copy_from_slice(&3u32.to_le_bytes());
        assert!(matches!(decode_seat(&d), Some(Seat::Open { epoch: 3, retired: false, .. })));

        let mut r = vec![0u8; st::RETIRED_LEN];
        r[..8].copy_from_slice(&st::RETIRED_MAGIC);
        assert!(matches!(decode_seat(&r), Some(Seat::Open { retired: true, .. })));
        r[7] ^= 1;
        assert!(decode_seat(&r).is_none());
    }
}
