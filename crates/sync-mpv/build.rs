//! Compiles the user interface in `ui/`.

use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR"),
    );
    let material = manifest.join("material-1.1.0").join("material.slint");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("material".to_owned())
        .with_library_paths(HashMap::from([("material".to_owned(), material)]));
    slint_build::compile_with_config("ui/main.slint", config)
        .expect("the user interface must compile");
}
