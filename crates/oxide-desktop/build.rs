//! Gives the Windows program its icon and version details.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../../assets/oxide.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    winresource::WindowsResource::new()
        .set_icon("../../assets/oxide.ico")
        .set("ProductName", "Oxide")
        .set("FileDescription", "Oxide")
        .set("OriginalFilename", "oxide.exe")
        .set("LegalCopyright", "OXIDE Contributors, MIT licence")
        .compile()
}
