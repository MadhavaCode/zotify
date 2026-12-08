//! The login form's server prefill comes from DesktopNative/local.properties (`zotify.server=…`,
//! never committed), as BuildConfig.DEFAULT_SERVER_URL did in the Kotlin app.

use std::fs;
use std::path::Path;

fn main() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local.properties");
    println!("cargo:rerun-if-changed={}", file.display());
    let server = fs::read_to_string(&file)
        .ok()
        .and_then(|text| {
            text.lines()
                .filter_map(|line| line.trim().strip_prefix("zotify.server"))
                .filter_map(|rest| rest.trim_start().strip_prefix('='))
                .map(|v| v.trim().to_string())
                .next()
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=ZOTIFY_DEFAULT_SERVER={server}");
}
