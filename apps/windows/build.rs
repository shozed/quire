//! Puts the icon and the version into the program, for File Explorer and the taskbar.

fn main() {
    println!("cargo:rerun-if-changed=assets/quire.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        let mut resources = winresource::WindowsResource::new();
        resources.set_icon("assets/quire.ico");
        resources.set("ProductName", "Quire");
        resources.set("FileDescription", "Quire");
        if let Err(error) = resources.compile() {
            println!("cargo:warning=the program has no icon: {error}");
        }
    }
}
