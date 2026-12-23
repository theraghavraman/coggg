//! Windows only: the program's icon, its version details (Explorer shows
//! them) and a main-thread stack as large as on the other systems.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon/cognet.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon/cognet.ico")
            .set("ProductName", "Cognet")
            .set("FileDescription", "Cognet")
            .set("CompanyName", "The Cognet authors")
            .set("LegalCopyright", "MIT OR Apache-2.0");
        res.compile().expect("embedding the icon and version");
    }
}
