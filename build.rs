fn main() {
    println!("cargo:rerun-if-changed=assets/pianox.ico");
    if cfg!(target_os = "windows") && std::path::Path::new("assets/pianox.ico").exists() {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/pianox.ico");
        let _ = res.compile();
    }
}
