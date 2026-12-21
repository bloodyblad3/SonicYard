fn main() {
    for path in [
        "assets/sonicyard.rc",
        "assets/sonicyard.ico",
        "assets/sonicyard-tray.ico",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }

    embed_resource::compile("assets/sonicyard.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Windows icon resources must compile successfully");
}
