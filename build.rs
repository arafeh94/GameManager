fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/app.ico").set("FileDescription", "Game Manager").set("ProductName", "Game Manager");
    r.compile().expect("app icon");
}
