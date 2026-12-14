fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("CompanyName", "TunnelWarden contributors")
            .set("ProductName", "TunnelWarden")
            .set("FileDescription", "TunnelWarden")
            .compile()
            .expect("failed to embed TunnelWarden icon and version");
    }
}
