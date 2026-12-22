fn main() {
    slint_build::compile("ui/launcher.slint").expect("Slint build failed");

    println!("cargo::rerun-if-changed=ui/elements/Logo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let result = winresource::WindowsResource::new()
            .set_icon("ui/elements/Logo.ico")
            .compile();
        if let Err(error) = result {
            println!("cargo::warning=The app icon was not added: {error}");
        }
    }
}
