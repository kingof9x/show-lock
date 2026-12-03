// Windows: the Show Lock icon, put into the exe (Explorer, the taskbar, the title bar).
// The Microsoft linker takes the compiled resource file (packaging/windows/show-lock.res)
// as it is, so no resource compiler is needed to build. (The same way as Dustworks.)
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/show-lock.res");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        let res = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("packaging")
            .join("windows")
            .join("show-lock.res");
        if res.exists() {
            println!("cargo:rustc-link-arg-bin=show-lock={}", res.display());
        }
    }
}
