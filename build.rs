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
    // OUT_DIR is <profile dir>/build/<package>/[<hash>/]out; the executable sits in <profile dir>.
    let executable_directory = output
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == "build"))
        .and_then(|build| build.parent())
        .expect("unexpected Cargo output directory");
    let assets = PathBuf::from("vendor/windivert");

    println!("cargo:rerun-if-changed={}", assets.display());
    for (source, destination) in WINDIVERT_FILES {
        let source = assets.join(source);
        let destination = executable_directory.join(destination);
        if let Ok(source_bytes) = fs::read(&source) {
            if fs::read(&destination)
                .is_ok_and(|destination_bytes| destination_bytes == source_bytes)
            {
                continue;
            }
        }
        fs::copy(&source, &destination).unwrap_or_else(|error| {
            panic!(
                "could not copy {} beside the executable (close AppWatch before rebuilding if the file is in use): {error}",
                source.display()
            )
        });
    }
}
