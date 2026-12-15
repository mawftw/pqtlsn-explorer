# What eight devnet requests cost in fees, through one seat of ours (2026-12-14)

A measurement for the item `docs/BUILDING.md` upstream lists as missing: "a measured picture of what a prover spends
per request against what it is offered". It covers the prover's side and the seat's, in SOL, for those eight requests. Every fee and
every amount below is a transaction on devnet, linked; the times and memory are from the client's and the seat's own
output, which the chain does not hold.

**Set-up.** sol-pqtlsn's devnet program [`FHrPFENU…`](https://explorer.solana.com/address/FHrPFENUxLeYf6a1DSuqmaQ5p3LVcfb4seokk3JHYXXb?cluster=devnet),
upstream release v0.1.0 (commit `3700ee39`), its `aarch64-unknown-linux-musl` binaries (byte for byte our own build).
The seat, [`CXcsHmKy…`](https://explorer.solana.com/address/CXcsHmKy51q5UvSQw15ZUBxx3zeSYFNE5ofMHLwrLSiw?cluster=devnet), ran on a 4 GB ARM VPS (2 cores); the prover, our own
([`La1jQrAU…`](https://explorer.solana.com/address/La1jQrAUs8NcrtXZ25tRy6Zc1tFTL7o8Nvx6tHJsxdi?cluster=devnet)), on a second 4 GB ARM VPS, reaching the seat over the Internet. Each request was a
self request (`pqtlsn-sol ask --seat seat1 --seat-fee 0`), the prover its own requester; the seat's fee floors were 0
and it served this one prover key only. One request at a time, 00:16 to 00:33 UTC.

## Per request

| Request (server, value) | Answer | Session | Seat peak RSS | Prover's fees | Seat's fee | Locked, then returned at close |
|---|---|---|---|---|---|---|
| [`7DcMUv38…`](https://explorer.solana.com/address/7DcMUv38DAs3pA7X4HXBwrsb5mdAccRaK16WdRBnNLE4?cluster=devnet) Frankfurter `/rates/USD` | 1.082 | 28.7 s | 782 MiB | [5,000](https://explorer.solana.com/tx/hd7CvNp2Gx3xVZVr5vfLfb2At1P88b21tvjAn2N663CUiNZ6kUpd7Zud6N6Xhs8w8FbpafXm1SCAiQohEYhXe9v?cluster=devnet) + [5,000](https://explorer.solana.com/tx/4m6RTgZyNXZfKk92WMoPXtYooRLJVTnx7ds8hWtsBggbXpgh2NLZmXQbiGgMur9ZymnqBwtNY2gaArVGQC9gpYxs?cluster=devnet) + [5,000](https://explorer.solana.com/tx/3HAei6NNMqXiyVP7va1NNbW8aABbuUy1Hquwu7PTfP1fY5d4pSMo7KbA3myLL3djTcSwGo9gypuw9BNQDhDj2yyk?cluster=devnet) | [6,990](https://explorer.solana.com/tx/33HihVjrhnA8YReCw2LTS1Lp8kb41EiMKWgKuz4e7Kns6hc4mq6cvH8USDYRvfKTvuxHe8CgTjevkfxJSPH3fBaS?cluster=devnet) | 15,656,000 ([15,656,000 returned](https://explorer.solana.com/tx/3HAei6NNMqXiyVP7va1NNbW8aABbuUy1Hquwu7PTfP1fY5d4pSMo7KbA3myLL3djTcSwGo9gypuw9BNQDhDj2yyk?cluster=devnet)) |
| [`F4bPHq1Z…`](https://explorer.solana.com/address/F4bPHq1ZMtkGZiF7J29CHgzHF8Dvx1gQWG744vVCewLs?cluster=devnet) npm `react/latest` `/version` | 19.3.1 | 38.4 s | 759 MiB | [5,000](https://explorer.solana.com/tx/2yumxi27W7WSF1fTu3zaribH3wN1MNrL9o2p9sUADnQgWU2XsLGPxuG4pET6qbajdQ3ncaDM15jGVFs4DmYZhg55?cluster=devnet) + [5,000](https://explorer.solana.com/tx/3FQjH7rhbf9UdUMX2oPe8pL1a1G1Tr5sGYk92qF36qX2G21MHiRHGyasuvVkvZpKns6greSwvn2GDt2GxvyogY9j?cluster=devnet) + [5,000](https://explorer.solana.com/tx/RjRBpActqxYqTQgpvmxeup4ANEWew8ZxYETtt5yHD3cXTzVwvfTfm15tXerVgN2pYeuCQyz8VDKeJEBstAna4re?cluster=devnet) + [5,000](https://explorer.solana.com/tx/4JSTw3EwB2SsKjCmULJeFWwgN6aH2pQmMnitrE19tsyFkFF4r4wEnFx3VjVmiBQgUZEXTqmCAXcDENq6GM2NMQw1?cluster=devnet) | [9,579](https://explorer.solana.com/tx/4Fd1wABF84b7tKD4G1R2LJs9d7YjQb99wY9RqssnBHAAsZNmz4oPzRFQkSrZ8xSndAjSJvRdxt4mXSKAmpvCGbBG?cluster=devnet) | 20,888,400 ([20,888,400 returned](https://explorer.solana.com/tx/4JSTw3EwB2SsKjCmULJeFWwgN6aH2pQmMnitrE19tsyFkFF4r4wEnFx3VjVmiBQgUZEXTqmCAXcDENq6GM2NMQw1?cluster=devnet)) |
| [`EjxY9XTm…`](https://explorer.solana.com/address/EjxY9XTmxhATzNW7WaUgwW3NV9EAQkhUWeZ7DBYCXzH5?cluster=devnet) OSV `RUSTSEC-2021-0003` `/published` | 2021-01-08T12:00:00Z | 30.0 s | 793 MiB | [5,000](https://explorer.solana.com/tx/3F6mZnRrzmoM1aARHByB79MLdnzzAL3CHccF21iBKSeLbJ6QzqANkdMDgDHnZQmzcFNX81QtYf7wygR4HAyFLkNX?cluster=devnet) + [5,000](https://explorer.solana.com/tx/5qJajMV4odfZ1mxogKwKTsSPuDA2g3EbuCJkrqNyBMX3jrrWGF7fsVGqVQKaXpHKFyvMhULxYULuRXrNVMYDiN7x?cluster=devnet) + [5,000](https://explorer.solana.com/tx/m1YKBjJz1Udr11iQCo7u4CVtbpiUjeQsGuioL8H6MZHqEz3QBpPFxKa3mTk5ZK9oynzb26AgkiY2xutH28cVHjE?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2XvZAp7esUSJJzxKcRsDVA2YuM3vFormvNK5jquveU1waipLR6tGviVgQkvMt7s9WthyAN7Qk9PyjWWGGp6m4nvY?cluster=devnet) | [7,325](https://explorer.solana.com/tx/5RaXNoWkcp7LVEsih6TYCVQqEVB66yqR3JhUJDnzq4TpNTykFekLfUjUefnPY2Bvw8d6PCxAdEp5A3CRW6etPNaK?cluster=devnet) | 18,380,350 ([18,380,350 returned](https://explorer.solana.com/tx/2XvZAp7esUSJJzxKcRsDVA2YuM3vFormvNK5jquveU1waipLR6tGviVgQkvMt7s9WthyAN7Qk9PyjWWGGp6m4nvY?cluster=devnet)) |
| [`CcAvv2mJ…`](https://explorer.solana.com/address/CcAvv2mJaE3Ex7wBnVoZSigCaMwJmFusStmYqVLVBZ54?cluster=devnet) Frankfurter, `--check tags` | 1.082 | 34.4 s | 902 MiB | [5,000](https://explorer.solana.com/tx/3Jp6xCovuzZs9kmJdxJY8xgSy5fTFp9A42tPV8xodQERUKhGbSudQYNJFDw8fH7scN8DxNzbjUDdzYnF6Rkdi7vY?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2byY3EvRwb6cnXxsGzndXGtE1Uyy2wjMH5xYjsTiwANdNAGcCNpyBjHRXaPL3rd5BHcESjfVbCy2sYTNFJNcabVn?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2niR7QRueMB9tbE2WVmPetU2f11a8dQWabraPfZ7AAjM8d52AQXzKm6fTo5XKdVqgqPFhVmCg7UxUs9ajmuXggYG?cluster=devnet) | [7,258](https://explorer.solana.com/tx/dNMVVUjYTj7aNwZjy8J1JEeC1u2dwA7K8KWwTDR1iWbxCRVcAe1PVQmHFBV3wzBRuMDL6TAvQSmHbKUJdeha9Gx?cluster=devnet) | 15,679,175 ([15,679,175 returned](https://explorer.solana.com/tx/2niR7QRueMB9tbE2WVmPetU2f11a8dQWabraPfZ7AAjM8d52AQXzKm6fTo5XKdVqgqPFhVmCg7UxUs9ajmuXggYG?cluster=devnet)) |
| [`2gejw6tB…`](https://explorer.solana.com/address/2gejw6tBSy8xdQekw8QGdrt68FVZyShXcZGRZmQmaWmD?cluster=devnet) Frankfurter | 1.082 | 18.2 s | 831 MiB | [5,000](https://explorer.solana.com/tx/2Sm9mpVAy2anpAPf46s5DndZUW3u3Uh68xffr2LRGYCBi3mFcRrcyBsi8e8e7QYHmzqR71KazYCoU97uvJr2a92Q?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2TKD1YVQ7B41MkTiuxEa9vUsndUZnZtmvgf5EJD7N3M6vJodPzFzEa9i1F7d9jGpQen8JscjsefffyTyxmatKvVW?cluster=devnet) + [5,000](https://explorer.solana.com/tx/39BqkUXcHk6GSgwpsTunXf1Jd29vf7urTX1wFScQR4HY41yNgiQgKf8SeBv1qdosrtpcCZd53EkWhj5rAN3jq432?cluster=devnet) | [7,002](https://explorer.solana.com/tx/3GNUs14jqimYtHS76ZBNjmcxGMVeCvFtmBQrHvJXKrpx2fMfSRu5GBF8Ufc5B5JjNXX8ygfocKq55PRCitSaqhP4?cluster=devnet) | 15,689,475 ([15,689,475 returned](https://explorer.solana.com/tx/39BqkUXcHk6GSgwpsTunXf1Jd29vf7urTX1wFScQR4HY41yNgiQgKf8SeBv1qdosrtpcCZd53EkWhj5rAN3jq432?cluster=devnet)) |
| [`B5ASamrJ…`](https://explorer.solana.com/address/B5ASamrJeDiB1MN8qLpAfS6ygXfRzVeMjAcieju7WrDX?cluster=devnet) npm, again | 19.3.1 | 28.8 s | 776 MiB | [5,000](https://explorer.solana.com/tx/2uXhQNTreXtvmPBzueruSzx5nFTH96CbviN3G9QGakUGbM6fQ8SeHZXvaibJ3QGsQyjysh5q4skT1BSuTZHSeJZD?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2us3uXSxS6ewpsY952WMV9ykgDD9Vw4rxvRAQmZVSs7km7QhP5SjUPGi8KPriQ2RFbAkdK5BkrEPQqbiRCaQw4iN?cluster=devnet) + [5,000](https://explorer.solana.com/tx/3wKUpf3t2EkdqrEqSeFf7KUXSRKQaShPVUCJZhzbS9gQXzru1XdyFBqBnnpngr1wyPXQExSEqHL5NU1exWdjaFTe?cluster=devnet) + [5,000](https://explorer.solana.com/tx/4uPwdpdTicfDqpfVedRy97hbkDj8MEi9e4NBX95JfV9gUNHamLTrJNZ2H2KzNhB9R8beVKoVe9sYNjV2ur2WWM14?cluster=devnet) | [9,579](https://explorer.solana.com/tx/3QDx8zpNBRZo5uaDgroRGo1sBEfu7H5rJBE9s5D9rh97SK5sSLDkvJnHanagffFjVh3Jmg9SJxRQxYUWcAX5CRKN?cluster=devnet) | 20,888,400 ([20,888,400 returned](https://explorer.solana.com/tx/4uPwdpdTicfDqpfVedRy97hbkDj8MEi9e4NBX95JfV9gUNHamLTrJNZ2H2KzNhB9R8beVKoVe9sYNjV2ur2WWM14?cluster=devnet)) |
| [`DzwGVGgw…`](https://explorer.solana.com/address/DzwGVGgwR8FDhgPLm42LwrqUSjCGLDFvbyKsLwj8piTR?cluster=devnet) OSV, again | 2021-01-08T12:00:00Z | 29.2 s | 779 MiB | [5,000](https://explorer.solana.com/tx/QmrEXSG4zMZvdXtXhcSAwWbzy8ToyKBoBGW2kV7AAXzvJvnADgSXXQSNyswtD2gtT6xrqGosVTKUT7xD4uqa4dB?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2cABxom3WNgYBU9BUfDBHe6edsuq2x1c3DHa74CM5jyd5Ffz2VJyFc58kHjiTuEypjU3y6r8Sa78VK8TQo69xtf7?cluster=devnet) + [5,000](https://explorer.solana.com/tx/4hTDeLp7DbLMW8TEfkoX85JFnwahLaUp4DuWtmwqn1mYLVEL2gZrhp2xaHfqUtvaKywdhznzScA7PdoYTTer8QcG?cluster=devnet) + [5,000](https://explorer.solana.com/tx/4kScgcAEx5KcbaBbbGDAJNoP5zPWiGff3wWL6YmidRWP6BLxD5xSgQkgva6h53nXLhsoa4wPr2mY4gz5Uwix51Ff?cluster=devnet) | [7,328](https://explorer.solana.com/tx/3BJMaBPqCosRuymeNQzAtnnjGfaXWzZfiS71C1VG5uwen4NFssdx46dXWQikEPzFRChn48nuEdZQRAWKsJqTMH8w?cluster=devnet) | 18,382,925 ([18,382,925 returned](https://explorer.solana.com/tx/4kScgcAEx5KcbaBbbGDAJNoP5zPWiGff3wWL6YmidRWP6BLxD5xSgQkgva6h53nXLhsoa4wPr2mY4gz5Uwix51Ff?cluster=devnet)) |
| [`5zAfvVq9…`](https://explorer.solana.com/address/5zAfvVq9jtpVGYBtqJFD2BF3tPX6rUUSqKkq5cQcBttS?cluster=devnet) Frankfurter, again | 1.082 | 17.9 s | 831 MiB | [5,000](https://explorer.solana.com/tx/2FmFkCVSR5MH4GR7tahSPxNmn4xqc1cytSBYaGP8qky4eScAAEdqroNs2ToSFJimMW24nyPXz3QwsPLvuqrJyc2?cluster=devnet) + [5,000](https://explorer.solana.com/tx/2WZHSjjF8wqEn8duzrxbUWrjCyjMCbsd3djPmkPzH7MescJqcbGR18eNKVsgpGgwznh1Q1R2AtNfG5kpe3obpqvE?cluster=devnet) + [5,000](https://explorer.solana.com/tx/63ntsc8JL7NgRArY4vataSX8J3tyrQ9fwSbA5d7CHevXb7mJUdZmVxDY2Zni5Gk1jpD1igzQL3ToQefS5NHspfm4?cluster=devnet) | [6,993](https://explorer.solana.com/tx/476ZUkFdrSHoEmuUPhAXqSsjTtvzGa9MKdYeRjo7uuyumCCyYR6UBKM6UTNARxz47hBGUVNQ5J1ij1w3fYnvz2yP?cluster=devnet) | 15,663,725 ([15,663,725 returned](https://explorer.solana.com/tx/63ntsc8JL7NgRArY4vataSX8J3tyrQ9fwSbA5d7CHevXb7mJUdZmVxDY2Zni5Gk1jpD1igzQL3ToQefS5NHspfm4?cluster=devnet)) |

**In all:** the prover paid 140,000 lamports in fees, the seat 62,054: **202,054 lamports (0.000202 SOL)**
for eight answers, 25,257 lamports an answer on average. No DREGG moved: every fee was 0. These are the transaction
fees only: not the servers, their bandwidth, or the rent locked in the seat's own account, which outlives the requests.

## What each transaction is

- **The prover's, 5,000 lamports each** (the base fee for one signature; no priority fee):
  - `CreateRequest`, about 15,600 compute units. It locks 8,322,400 lamports in the request account and 754,475 in the
    request's escrow (the Token-2022 account `["escrow", request]` in `docs/LAYOUTS.md`, `InitializeAccount3` in the same
    transaction): 9,076,875 lamports in all, the same for every request here.
  - The commit, 70,315 to 72,194 units. It locks the response buffer's rent: 6.58 to 6.61 million lamports for
    Frankfurter. The npm and OSV responses, larger, took one more transaction first (about 1,360 units) that opened a
    buffer of 9.30 to 11.81 million lamports; their commit then moved no lamports. So those requests cost the prover
    20,000 lamports, not 15,000.
  - `Open`+`Settle`+`Close` (or `Settle`+`Close` when the seat had opened it), 11,726 to 26,502 units. It returns every
    lamport locked above, to the lamport (the table's "returned"; the prover's balance rose by that less this
    transaction's own 5,000).
- **The seat's one, 6,990 to 9,579 lamports**: its `release+open`, 179,991 to 415,323 compute units. Its fee is the
  5,000 base plus a priority fee of 10,000 micro-lamports for each compute unit it asked for (its compute-budget
  instructions; the limit about 10% above what it then used), rounded up: 1,990 to 2,328 for Frankfurter and OSV,
  4,579 for npm. All eight fees match that to the lamport.

Each request held 9,076,875 lamports from its creation to its close, 19 to 53 seconds (block times), and the response
buffer's 6.6 to 11.8 million more from its upload to the close, 2 to 22 seconds: 15.7 to 20.9 million (0.016 to 0.021
SOL) at its peak. The 53 s one is the request a prover key the seat does not list tried first (the client's log), before
ours answered it.

## Time and memory

- Session (the client's `session_s`: the time of its `notarize` call, from opening the session with the seat to a
  verified receipt; `sol/client/src/answer.rs`): 17.9 to 38.4 s. From the seat's log: its own phases, waiting
  included, took about 15 s plain (preprocessing 11.0 s, 47.2 MB each way) and 21 s under the check (preprocessing
  15.8 s); posting its `release+open` took 0.8 to 11.2 s.
- The seat booked 1,053 to 1,054 MiB a plain session and 1,377 MiB a checked one; its resident memory peaked at 759 to
  902 MiB a session (sampled each second), and fell back to 52 to 92 MiB between sessions. The whole server never
  used more than 1,214 of its 3,805 MiB.
- The prover's peak resident memory was measured once, on the first request: 847 MB (`/usr/bin/time -v`).

## Limits

- Eight requests on one day, one at a time: no concurrency, no load, and too few to give a spread you can rely on.
- One seat and one prover, both ours. Self requests only: what a pool prover spends (it pays no `CreateRequest`, uploads
  and commits for someone else) and what it is offered are not measured. Fees were 0, so "against what it is offered"
  is 0 here; the SOL side is what this note adds.
- The seat's fee follows the compute units it asks for at a fixed price set by its client; the network's load did not
  change it here. Another build or setting may.
- Devnet, not mainnet: the program, its accounts and their rent are devnet's.
- The client's session times and the memory figures are our own measurements; only the transactions are on chain.
