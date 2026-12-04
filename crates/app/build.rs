fn main() {
    println!("cargo:rerun-if-changed=assets/fm-studio.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resources();
    }
}

#[cfg(windows)]
fn embed_resources() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon_with_id("assets/fm-studio.ico", "1")
        .set("ProductName", "FM Studio")
        .set("FileDescription", "FM Studio");
    res.compile().expect("embedding the Windows resources");
}
