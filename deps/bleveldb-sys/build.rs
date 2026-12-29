use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    let base = Path::new("leveldb");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let skip_env = if os == "windows" {
        "env_posix.cc"
    } else {
        "env_windows.cc"
    };

    // Include paths for LevelDB headers
    let mut build = cc::Build::new();

    build
        .cpp(true)
        .flag_if_supported("-std=c++17")
        .warnings(false)
        .include(base.join("include"))
        .include(base.join("port"))
        .include(base.to_path_buf());

    // Compile LevelDB source files
    for dir in ["db", "table", "util", "port"] {
        let pattern = base.join(dir).join("*.cc");
        for entry in glob::glob(pattern.to_str().unwrap()).unwrap() {
            let path = entry.unwrap();
            let file_name = path.file_name().unwrap().to_string_lossy();

            if file_name == skip_env || file_name.contains("test") || file_name.contains("bench") {
                continue;
            }
            build.file(&path);
        }
    }

    // This crate invokes cc directly, not CMake: no generated port_config.h
    // enables the linked codecs for us. Without these flags valid BDS SSTs
    // reach the codec's compiled-out branch and are reported as corrupt.
    build
        .define("HAVE_ZLIB", Some("1"))
        .define("HAVE_SNAPPY", Some("1"))
        .define("LEVELDB_SUPPORT_LEGACY_ZLIB_ENUM", Some("1"));
    let windows_library = if os == "windows" {
        build.define("LEVELDB_PLATFORM_WINDOWS", None);
        build.define("NOMINMAX", None);
        println!("cargo:rerun-if-env-changed=VCPKG_ROOT");
        println!("cargo:rerun-if-env-changed=VCPKG_INSTALLATION_ROOT");
        let root = find_vcpkg_root().expect("Failed to find vcpkg installation.");
        let triplet = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
            "x86_64" => "x64-windows-static-md",
            "aarch64" => "arm64-windows-static-md",
            arch => panic!("Unsupported Windows architecture: {arch}"),
        };
        let installed = Path::new(&root).join("installed").join(triplet);
        build.include(installed.join("include"));
        Some(installed.join("lib"))
    } else {
        build.define("LEVELDB_PLATFORM_POSIX", None);
        if os == "macos" {
            build.define("HAVE_FULLFSYNC", "1");
            build.flag_if_supported("-stdlib=libc++");
            macos_codecs(&mut build);
        } else {
            build.include("/usr/include");
        }
        None
    };

    // Build as a static library
    build.compile("leveldb");
    println!("cargo:rerun-if-changed=leveldb/");

    // Link libraries needed by LevelDB
    if let Some(library) = windows_library {
        println!("cargo:rustc-link-search=native={}", library.display());

        println!("cargo:rustc-link-lib=static={}", vcpkg_zlib(&library));
        println!("cargo:rustc-link-lib=static=snappy");
    } else if os == "linux" {
        // Add multiarch lib path (e.g. /usr/lib/x86_64-linux-gnu) where
        // static libs actually live on modern Debian/Ubuntu.
        if let Ok(output) = std::process::Command::new("dpkg-architecture")
            .arg("-qDEB_HOST_MULTIARCH")
            .output()
        {
            if let Ok(arch) = String::from_utf8(output.stdout) {
                let arch = arch.trim();
                if !arch.is_empty() {
                    println!("cargo:rustc-link-search=native=/usr/lib/{arch}");
                }
            }
        }
        println!("cargo:rustc-link-search=native=/usr/lib");
        println!("cargo:rustc-link-lib=static=z");
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=rt");
        println!("cargo:rustc-link-lib=static=snappy");
    } else if os == "macos" {
        println!("cargo:rustc-link-lib=static=z");
        println!("cargo:rustc-link-lib=static=snappy");
    }
}

/// Expose only static archives in cc's output directory. Apple ld prefers a sibling dylib for -l.
fn macos_codecs(build: &mut cc::Build) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for (key, formula, archive) in [
        ("SNAPPY_ROOT", "snappy", "libsnappy.a"),
        ("ZLIB_ROOT", "zlib", "libz.a"),
    ] {
        let prefix = macos_prefix(key, formula);
        build.include(prefix.join("include"));
        let library = prefix.join("lib").join(archive);
        println!("cargo:rerun-if-changed={}", library.display());
        // fs::copy would preserve Homebrew's read-only mode across rebuilds.
        let bytes = std::fs::read(&library)
            .unwrap_or_else(|error| panic!("{}: {error}", library.display()));
        std::fs::write(out.join(archive), bytes).unwrap();
    }
}

/// Homebrew keeps keg-only libraries like zlib outside its shared prefix.
fn macos_prefix(key: &str, formula: &str) -> PathBuf {
    println!("cargo:rerun-if-env-changed={key}");
    if let Some(root) = env::var_os(key).filter(|v| !v.to_string_lossy().trim().is_empty()) {
        return PathBuf::from(root);
    }
    let output = Command::new("brew")
        .args(["--prefix", formula])
        .output()
        .expect("Install snappy and zlib with Homebrew or set SNAPPY_ROOT and ZLIB_ROOT");
    assert!(output.status.success(), "brew --prefix {formula} failed");
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
}

/// The library name vcpkg's zlib gives itself. It changes between versions
/// (`zlib`, `zs`, `libzs`), and its pkg-config file always has the right one.
fn vcpkg_zlib(library: &Path) -> String {
    let file = library.join("pkgconfig").join("zlib.pc");
    println!("cargo:rerun-if-changed={}", file.display());
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("{}: {error}: is zlib installed?", file.display()));
    text.lines()
        .find_map(|line| line.strip_prefix("Libs:"))
        .and_then(|libs| {
            libs.split_whitespace()
                .find_map(|word| word.strip_prefix("-l"))
        })
        .unwrap_or_else(|| panic!("{} names no library", file.display()))
        .to_owned()
}

fn find_vcpkg_root() -> Option<String> {
    for key in ["VCPKG_ROOT", "VCPKG_INSTALLATION_ROOT"] {
        if let Ok(value) = std::env::var(key)
            && !value.trim().is_empty()
        {
            return Some(value);
        }
    }

    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", "(Get-Command vcpkg).Source"])
        .output()
        .ok()?;

    let vcpkg_path = String::from_utf8(output.stdout).ok()?;
    let vcpkg_root = Path::new(&vcpkg_path)
        .parent()
        .expect("Failed to determine vcpkg root directory")
        .as_os_str()
        .to_string_lossy();

    Some(vcpkg_root.to_string())
}
