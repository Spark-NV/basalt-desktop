use std::{env, fs, path::Path};

fn main() {
    bundle();
    icons();
    keyboard();
    codebench();
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=app.rc");
        println!("cargo:rerun-if-changed=assets/app-icon/icon.ico");
        embed_resource::compile_for("app.rc", ["basalt-desktop"], embed_resource::NONE)
            .manifest_required()
            .expect("Could not embed the Windows application icon");
    }
}

/// Links the static keyboard libraries from scripts/xkb-static.sh in place of libxkbcommon and libxkbcommon-x11, which
/// the xkbcommon crate names as shared libraries. GNU ld reads a library file that is not ELF as a linker script, so a
/// `lib<name>.so` script in a search folder ahead of the system ones pulls in the archives instead.
fn keyboard() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "linux" {
        return;
    }
    println!("cargo:rerun-if-env-changed=BASALT_XKB_STATIC");
    let Some(dir) = env::var_os("BASALT_XKB_STATIC") else {
        return;
    };
    let archive = |name: &str| {
        let path = Path::new(&dir).join(name);
        assert!(path.is_file(), "BASALT_XKB_STATIC has no {name}; build it with scripts/xkb-static.sh");
        println!("cargo:rerun-if-changed={}", path.display());
        format!("{:?}", path.canonicalize().unwrap())
    };
    let (xkbcommon, xcb_xkb) = (archive("libxkbcommon.a"), archive("libxcb-xkb.a"));
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("xkb");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("libxkbcommon.so"), format!("INPUT({xkbcommon})\n")).unwrap();
    fs::write(out.join("libxkbcommon-x11.so"), format!("INPUT({xkbcommon} {xcb_xkb} -lxcb)\n")).unwrap();
    println!("cargo:rustc-link-search=native={}", out.display());
}

fn icons() {
    let dir = Path::new("assets/icons");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect::<Vec<_>>();
    files.sort();
    let mut icons = String::from("match path {\n");
    for file in files.iter().filter(|file| file.extension().is_some_and(|ext| ext == "svg")) {
        let name = file.file_stem().unwrap().to_str().unwrap();
        let svg = fs::read_to_string(file).unwrap();
        icons.push_str(&format!("{name:?} => Some({svg:?}),\n"));
    }
    icons.push_str("_ => None}");
    fs::write(Path::new(&env::var_os("OUT_DIR").unwrap()).join("icons.rs"), icons).unwrap();
}

/// The files of the Code Bench tool, as (name, bytes), and a name for this version of them.
fn codebench() {
    use sha2::{Digest, Sha256};
    let root = Path::new("../codebench/codebench").canonicalize().unwrap();
    println!("cargo:rerun-if-changed={}", root.display());
    let (mut folders, mut files) = (vec![root.clone()], Vec::new());
    while let Some(folder) = folders.pop() {
        for path in fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            if !path.is_dir() {
                files.push(path);
            } else if path.file_name().unwrap() != "__pycache__" {
                folders.push(path);
            }
        }
    }
    files.sort();
    let (mut list, mut sum) = (String::from("&["), Sha256::new());
    for file in files {
        let name = file.strip_prefix(&root).unwrap().to_str().unwrap().replace('\\', "/");
        sum.update(&name);
        sum.update(fs::read(&file).unwrap());
        list.push_str(&format!("({name:?}, include_bytes!({file:?}).as_slice()),"));
    }
    list.push(']');
    fs::write(Path::new(&env::var_os("OUT_DIR").unwrap()).join("codebench.rs"), list).unwrap();
    println!("cargo:rustc-env=BASALT_CODEBENCH={}", &hex::encode(sum.finalize())[..12]);
}

fn bundle() {
    use sha2::{Digest, Sha256};
    let root = Path::new("bundle");
    println!("cargo:rerun-if-changed={}", root.display());
    let sums: serde_json::Value = serde_json::from_slice(
        &fs::read(root.join("manifest.json"))
            .expect("Stage the Manager builds and run cargo xtask manifest from the repo root"),
    )
    .expect("Invalid binary manifest");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => panic!("Unsupported processor"),
    };
    println!("cargo:rerun-if-env-changed=BASALT_BUNDLE_LOCAL_ONLY");
    let local = format!("{os}-{arch}");
    let local_only = env::var("BASALT_BUNDLE_LOCAL_ONLY").is_ok_and(|value| value == "1");
    let targets = if local_only {
        vec![local.as_str()]
    } else {
        let mut targets = vec!["linux-x64", "macos-arm64", "macos-x64"];
        for t in ["windows-x64", "linux-arm64"] {
            if t == local || root.join(t).exists() {
                targets.push(t);
            }
        }
        targets
    };
    let mut entries = String::from("&[");
    for (target, kind) in targets.into_iter().map(|t| (t, "manager")).chain([(local.as_str(), "agent")]) {
        let suffix = if target.starts_with("windows") { ".exe" } else { "" };
        let key = format!("{target}/basalt-{kind}{suffix}");
        let path = root.join(&key).canonicalize().unwrap_or_else(|_| panic!("Missing bundled {key}"));
        let bytes = fs::read(&path).unwrap();
        let digest = hex::encode(Sha256::digest(&bytes));
        assert_eq!(sums[&key], digest, "Checksum mismatch for {key}");
        let valid = match target {
            "macos-arm64" => bytes.starts_with(&[207, 250, 237, 254, 12, 0, 0, 1]),
            "macos-x64" => bytes.starts_with(&[207, 250, 237, 254, 7, 0, 0, 1]),
            "linux-x64" | "linux-arm64" => {
                bytes.starts_with(b"\x7fELF\x02\x01")
                    && bytes.get(18..20) == Some(&[if target == "linux-x64" { 62 } else { 183 }, 0])
            }
            "windows-x64" => {
                bytes.starts_with(b"MZ")
                    && bytes
                        .get(60..64)
                        .map(|offset| u32::from_le_bytes(offset.try_into().unwrap()) as usize)
                        .and_then(|pos| bytes.get(pos..pos + 6))
                        == Some(b"PE\0\0\x64\x86")
            }
            _ => false,
        };
        assert!(valid, "Wrong target format for {key}");
        entries.push_str(&format!(
            "Asset{{target:{target:?},kind:{kind:?},sha:{digest:?},bytes:include_bytes!({path:?})}},"
        ));
    }
    entries.push(']');
    fs::write(Path::new(&env::var_os("OUT_DIR").unwrap()).join("bundle.rs"), entries).unwrap();
    println!("cargo:rustc-env=BASALT_TARGET={local}");
}
