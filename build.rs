//! Embeds a Windows version resource in the programs: product name, version and
//! copyright, shown in the exe's Properties > Details. Code signing (SignPath) checks
//! these fields, so they must be present and consistent.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    // FileVersion and ProductVersion come from Cargo.toml's version automatically.
    res.set("ProductName", "diskscan");
    res.set("FileDescription", "diskscan: read-only disk usage explorer");
    res.set("CompanyName", "diskscan contributors");
    res.set("LegalCopyright", "MIT License, diskscan contributors");
    if let Err(err) = res.compile() {
        panic!("could not embed the version resource (is the Windows SDK's rc.exe installed?): {err}");
    }
}
