// Embeds the app icon and version info into the Windows .exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "Port Check")
            .set("FileDescription", "Port Check - GPU display output tester");
        if let Err(e) = res.compile() {
            // Don't fail the build on machines without the Windows SDK resource compiler.
            println!("cargo:warning=could not embed icon: {e}");
        }
    }
}
