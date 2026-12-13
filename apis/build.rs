//! The upstream commit, from the one place that pins it.
fn main() {
    let manifest = std::fs::read_to_string("Cargo.toml").expect("the manifest");
    let rev = manifest.split("rev = \"").nth(1).and_then(|r| r.split('"').next()).expect("a pinned commit");
    println!("cargo:rustc-env=PQTLSN_REV={rev}");
    println!("cargo:rerun-if-changed=Cargo.toml");
}
