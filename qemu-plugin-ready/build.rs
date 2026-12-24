use std::env;

fn main() {
    // QEMU plugin API symbols are provided by the QEMU executable that loads the plugin
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => println!("cargo::rustc-link-arg-cdylib=-Wl,-undefined,dynamic_lookup"),
        Ok("windows") => panic!("unsupported target OS"),
        _ => println!("cargo::rustc-link-arg-cdylib=-Wl,-z,undefs"),
    }
}
