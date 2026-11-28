// Ships the knob firmware inside the plugin when it has been built
// (firmware/build/hearth-knob-merged.bin, from tools/knob/build.sh): the backend can then offer
// it as an update. Without a build the plugin works the same, only without the update.
use std::path::Path;

fn main() {
    let image = Path::new("firmware/build/hearth-knob-merged.bin");
    println!("cargo:rerun-if-changed={}", image.display());
    println!("cargo:rerun-if-changed=firmware/CMakeLists.txt");
    println!("cargo::rustc-check-cfg=cfg(knob_firmware)");
    let version = std::fs::read_to_string("firmware/CMakeLists.txt")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("set(PROJECT_VER \"").and_then(|r| r.strip_suffix("\")")).map(str::to_string)))
        .unwrap_or_default();
    println!("cargo:rustc-env=KNOB_FW_VERSION={version}");
    if image.is_file() {
        println!("cargo:rustc-cfg=knob_firmware");
        println!("cargo:rustc-env=KNOB_FW_IMAGE={}", std::fs::canonicalize(image).unwrap().display());
    }
}
