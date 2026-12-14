# Rebuilding pqtlsn v0.1.0's Linux binaries (2026-12-13 and 2026-12-14)

The seat we run uses upstream's release binaries, so we checked them first: built again from the tagged source by
upstream's own recipe, on a machine of ours, and compared with the release's `SHA256SUMS`. All four Linux binaries
came out byte for byte the same.

**What.** emberian/pqtlsn v0.1.0 (commit `3700ee392cf2f88a325d2320a6a8edbb40b43270`), the two programs the release
ships for Linux, `pqtlsn` (the notary CLI) and `pqtlsn-sol` (the Solana client and seat), each for
`x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. The macOS and Windows binaries were not rebuilt (the
release marks them not exact: their SDK and linker are the CI runner's).

**How.** Upstream's `release/build.sh TARGET OUTDIR`, unchanged, from a fresh checkout of the tag. It pins the toolchain
and pulls in what makes the bytes depend only on the source and the pinned tools: one codegen unit, fat LTO, stripped symbols, every build
path remapped, one fixed source path, `SOURCE_DATE_EPOCH` set to the commit's time (1797135640), static musl linked by
zig for both architectures. Tools: Rust `nightly-2026-06-21` (rustc 1.98.0-nightly 8b6558a02, cargo a595d0da2), zig
0.16.0 (its official tarball, matching the SHA-256 `release.yml` pins), cargo-zigbuild 0.24.1 (the version `release.yml`
pins). One x86_64 Linux machine (WSL 2) built both architectures, as the release workflow does.

| Binary | Bytes | SHA-256, ours and the release's |
|---|---|---|
| `pqtlsn-x86_64-unknown-linux-musl` | 55,345,896 | `0f4631f5b8b711b67be2e89173563530daf5e442a1490b67803ba1a2147fa3d9` |
| `pqtlsn-sol-x86_64-unknown-linux-musl` | 61,173,896 | `dd76950a16598b7b7adf290ea8f26eebf2ba39dd8192df720fa931def01b3275` |
| `pqtlsn-aarch64-unknown-linux-musl` | 53,251,528 | `cfd095a755949bf9ba816b03d438916380cd00e8e8e60237b59a9ab4debacf88` |
| `pqtlsn-sol-aarch64-unknown-linux-musl` | 57,871,896 | `3f625ef825844973a8c2b9f805b7d097b6fb5e065de381b404cefe185e7619ec` |

The release's `SHA256SUMS` was read from the GitHub release of v0.1.0 (both days the same file).

**x86_64 (2026-12-14), without network.** First, with network: `rustup toolchain install nightly-2026-06-21 --profile
minimal --target x86_64-unknown-linux-musl` and `cargo fetch --locked` for both workspaces (the root and `sol/`). Then
the build in a user and network namespace whose only interface was loopback, with a cleared environment:

```sh
nice -n 19 env -i HOME="$HOME" LANG=C.UTF-8 PATH="<zig>:<cargo-zigbuild>:$HOME/.cargo/bin:/usr/bin:/bin" \
  CARGO_BUILD_JOBS=8 SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)" \
  unshare -rn release/build.sh x86_64-unknown-linux-musl out
```

An empty target directory, so all 366 crates were compiled: 160 s. NASM was not needed: in aws-lc-sys 0.47.0 only the
Windows source lists hold NASM files; the Linux x86_64 ones are `.S` files that zig's C compiler assembles.

**aarch64 (2026-12-13), with network.** The same recipe, `release/build.sh aarch64-unknown-linux-musl out`, from a
checkout of the tag: 2 min 47 s. That run was not cut off from the network: rustup fetched the target's standard library
while it ran. The binaries we run on the seat are the release's, checked against both its `SHA256SUMS` and this build.

**Limits.**
- One machine, one build per target, on one day each. Not rebuilt on another distribution, on an aarch64 host, or by
  someone else.
- The sources came from the network before the x86_64 build (crates.io through `Cargo.lock`, the toolchain through
  rustup, zig from its site): the build itself ran without network, the fetching did not. Their integrity rests on
  `Cargo.lock`'s checksums, rustup's and zig's published hashes.
- Same bytes says the release binaries are what this source and these pinned tools produce; it says nothing about the
  source or the tools themselves.
- The macOS and Windows binaries were not checked, nor the release's build attestations (GitHub's provenance).
- Our build logs are kept, not published: the recipe and pins above are meant to let anyone repeat the check.
