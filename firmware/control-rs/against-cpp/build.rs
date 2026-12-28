fn main() {
    let cpp = "../../brain/src";
    println!("cargo::rerun-if-changed=src/shim.cpp");
    println!("cargo::rerun-if-changed={cpp}");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .opt_level(2)
        .include(cpp)
        .file("src/shim.cpp")
        // No fused multiply-add: Rust never adds it by itself.
        .flag("-ffp-contract=off")
        .compile("shim");
}
