use std::{env, path::PathBuf, process::Command};

fn main() {
    // When it was built, as the C++ firmware says it.
    let date = Command::new("date").arg("+%b %e %Y %H:%M:%S").output().map(|o| o.stdout).unwrap_or_default();
    println!("cargo::rustc-env=BUILT={}", String::from_utf8_lossy(&date).trim());
    println!("cargo::rerun-if-env-changed=WAYZN_VERSION");
    println!("cargo::rerun-if-changed=src");
    page();
}

/// The setup page's encryption, for browsers.
fn page() {
    let to = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("page");
    let mut cargo = Command::new(env::var_os("CARGO").unwrap());
    cargo.args(["build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "--target-dir"]).arg(&to);
    // What is set for the chip isn't for browsers.
    for name in
        ["CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS", "CARGO_BUILD_TARGET", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"]
    {
        cargo.env_remove(name);
    }
    let done = cargo.current_dir("../setup-page").status().is_ok_and(|s| s.success());
    assert!(done, "the setup page's module: `rustup target add wasm32-unknown-unknown`?");
    let module = std::fs::read(to.join("wasm32-unknown-unknown/release/setup_page.wasm")).unwrap();
    let text = to.join("module.txt");
    std::fs::write(&text, base64(&module)).unwrap();
    println!("cargo::rustc-env=PAGE_MODULE={}", text.display());
    println!("cargo::rerun-if-changed=../setup-page/src");
    println!("cargo::rerun-if-changed=../setup-page/Cargo.toml");
    println!("cargo::rerun-if-changed=../noise");
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut to = String::new();
    for part in bytes.chunks(3) {
        let n = part.iter().fold(0, |n, b| n << 8 | *b as usize) << (8 * (3 - part.len()));
        for i in 0..4 {
            to.push(if i <= part.len() { LETTERS[n >> (18 - 6 * i) & 63] as char } else { '=' });
        }
    }
    to
}
