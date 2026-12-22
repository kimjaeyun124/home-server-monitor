fn main() {
    println!("cargo:rerun-if-changed=keychain/client.m");
    cc::Build::new()
        .file("keychain/client.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("hsm_keychain_client");
    println!("cargo:rustc-link-lib=framework=Foundation");
}
