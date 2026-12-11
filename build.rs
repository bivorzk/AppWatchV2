use std::{env, fs, path::PathBuf};

/// WinDivert needs its DLL and driver beside the executable at runtime.
const WINDIVERT_FILES: [(&str, &str); 3] = [
    ("WinDivert.dll", "WinDivert.dll"),
    ("WinDivert64.sys", "WinDivert64.sys"),
    ("LICENSE.txt", "WinDivert-LICENSE.txt"),
];

fn main() {
    assert_eq!(
        env::var("CARGO_CFG_TARGET_ARCH").as_deref(),
        Ok("x86_64"),
        "the bundled WinDivert driver supports only x86_64 Windows"
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo did not provide OUT_DIR"));
    let executable_directory = output.ancestors().nth(3).expect("unexpected Cargo output directory");
    let assets = PathBuf::from("vendor/windivert");

    println!("cargo:rerun-if-changed={}", assets.display());
    for (source, destination) in WINDIVERT_FILES {
        fs::copy(assets.join(source), executable_directory.join(destination))
            .unwrap_or_else(|error| panic!("could not copy {source} beside the executable: {error}"));
    }
}
