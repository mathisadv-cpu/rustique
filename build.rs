fn main() {
    println!("cargo:rerun-if-changed=assets/rustique.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/rustique.ico")
        .set("ProductName", "Rustique")
        .set("FileDescription", "Rustique")
        .compile()
        .expect("ressources Windows");
}
