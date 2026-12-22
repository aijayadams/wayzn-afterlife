use std::process::Command;

fn main() {
    // When it was built, as the C++ firmware says it.
    let date = Command::new("date").arg("+%b %e %Y %H:%M:%S").output().map(|o| o.stdout).unwrap_or_default();
    println!("cargo::rustc-env=BUILT={}", String::from_utf8_lossy(&date).trim());
    println!("cargo::rerun-if-env-changed=WAYZN_VERSION");
    println!("cargo::rerun-if-changed=src");
}
