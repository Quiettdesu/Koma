//! En Windows, le pone a `koma.exe` su icono, nombre y versión.

fn main() {
    println!("cargo:rerun-if-changed=assets/koma.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/koma.ico")
            .set("ProductName", "Koma")
            .set("FileDescription", "Koma")
            .compile()
            .expect("no se pudo poner el icono en koma.exe");
    }
}
