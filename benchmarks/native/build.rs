use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const GRAPTORQ_MODULE: &str = "github.com/mstephenholl/graptor-q";
const XSSNICK_MODULE: &str = "github.com/xssnick/raptorq";
const GO_ARCHIVE: &str = "raptorq_go_competitors";

fn run(command: &mut Command, description: &str, missing: &str) -> Output {
    let output = command.output().unwrap_or_else(|error| {
        if error.kind() == ErrorKind::NotFound {
            panic!("{description}: {missing}");
        }
        panic!("failed to run {description}: {error}")
    });
    if !output.status.success() {
        panic!(
            "{description} failed with {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    output
}

fn module_version(module_dir: &Path, module_path: &str) -> String {
    let manifest = fs::read_to_string(module_dir.join("go.mod")).expect("read go/go.mod");
    manifest
        .lines()
        .map(str::trim)
        .map(|line| line.strip_prefix("require").map_or(line, str::trim))
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.next() == Some(module_path))
                .then(|| fields.next())
                .flatten()
        })
        .unwrap_or_else(|| panic!("go/go.mod does not require {module_path}"))
        .to_owned()
}

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest directory"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("build output directory"));
    let module = manifest.join("go");

    println!("cargo:rerun-if-changed=build.rs");
    for file in ["go.mod", "go.sum", "main.go"] {
        println!("cargo:rerun-if-changed=go/{file}");
    }
    println!("cargo:rerun-if-env-changed=GO");

    let go = env::var_os("GO").unwrap_or_else(|| "go".into());
    let archive = out_dir.join(format!("lib{GO_ARCHIVE}.a"));
    run(
        Command::new(&go)
            .current_dir(&module)
            .env("CGO_ENABLED", "1")
            .args([
                "build",
                "-buildmode=c-archive",
                "-mod=readonly",
                "-trimpath",
                "-o",
            ])
            .arg(&archive)
            .arg("."),
        "go build -buildmode=c-archive (Go RFC 6330 competitor adapters)",
        "the Go toolchain was not found on PATH (or in $GO); install Go >= 1.26",
    );

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static={GO_ARCHIVE}");
    println!("cargo:rustc-link-lib=dylib=pthread");
    println!(
        "cargo:rustc-env=RQ_BENCH_GRAPTORQ_VERSION={}",
        module_version(&module, GRAPTORQ_MODULE)
    );
    println!(
        "cargo:rustc-env=RQ_BENCH_XSSNICK_VERSION={}",
        module_version(&module, XSSNICK_MODULE)
    );
}
