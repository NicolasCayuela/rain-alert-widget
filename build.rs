fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    winresource::WindowsResource::new()
        .set_manifest_file("app.manifest")
        .set_icon("app.ico")
        .set("ProductName", "Rain alert")
        .set("FileDescription", "Rain alert")
        .compile()
        .unwrap();
}
