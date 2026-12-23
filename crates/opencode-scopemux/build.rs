//! Build script for the native `scopemux-core` FFI provider.
//!
//! When the `native` feature is enabled this configures and builds the
//! `scopemux-core` C library (`parser_core`) and links it, along with the
//! vendored Tree-sitter static libraries, into the crate.
//!
//! The source tree is taken from `SCOPEMUX_CORE_DIR`, falling back to
//! `third_party/scopemux-core` in this repository. Use
//! `scripts/fetch-scopemux-core.sh` to populate that directory at the pinned
//! revision.
//!
//! Without the `native` feature this script does nothing, so default builds
//! never require CMake or a C toolchain.

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SCOPEMUX_CORE_DIR");
    println!("cargo:rerun-if-env-changed=SCOPEMUX_SKIP_NATIVE_BUILD");
    println!("cargo:rerun-if-env-changed=SCOPEMUX_PREBUILT_DIR");
    println!("cargo:rerun-if-env-changed=SCOPEMUX_PREBUILT_ROOT");

    // SCOPE-008: embed the pinned core revision as the provider version label.
    if let Some(rev) = pinned_rev_short() {
        println!("cargo:rustc-env=SCOPEMUX_PINNED_REV={rev}");
    }

    if env::var_os("CARGO_FEATURE_NATIVE").is_none() {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    // Dev aid: compile the Rust FFI surface without building the C library.
    // `cargo check` does not link, so a query stub is enough there. `cargo test`
    // does link, so prefer an already-cached prebuilt bundle when one exists and
    // only fall back to the stub (with an actionable warning) when it does not.
    // This is `INFRA-019`: the old stub-only path linked with no `libparser_core`
    // and produced hundreds of opaque `project_context_*` linker errors.
    if env::var_os("SCOPEMUX_SKIP_NATIVE_BUILD").is_some() {
        if let Some(prebuilt) = cached_prebuilt_bundle() {
            println!(
                "cargo:warning=SCOPEMUX_SKIP_NATIVE_BUILD set; linking cached prebuilt bundle {}",
                prebuilt.display()
            );
            embed_queries(&prebuilt.join("queries"), &out_dir);
            link_prebuilt(&prebuilt);
            return;
        }
        println!(
            "cargo:warning=SCOPEMUX_SKIP_NATIVE_BUILD set with no cached prebuilt bundle; \
             writing the query stub (fine for `cargo check`, but `cargo test` will fail to link)"
        );
        println!(
            "cargo:warning=Run scripts/ensure-native-artifacts.sh and set \
             SCOPEMUX_PREBUILT_DIR to the printed bundle, then retry the linking command."
        );
        write_queries_stub(&out_dir);
        return;
    }

    // INFRA-006: prefer a prebuilt native bundle when one is provided and no
    // explicit source checkout was requested. This links the published artifacts
    // directly and needs neither CMake nor a C/Python toolchain nor the
    // scopemux-core Tree-sitter/pybind11 submodules. The download/ensure path is
    // `scripts/ensure-native-artifacts.sh` (wired into `ort-build`); build.rs
    // only consumes the resolved `SCOPEMUX_PREBUILT_DIR`.
    println!("cargo:rerun-if-env-changed=SCOPEMUX_PREBUILT_DIR");
    println!("cargo:rerun-if-env-changed=SCOPEMUX_PREBUILT_ROOT");
    if env::var_os("SCOPEMUX_CORE_DIR").is_none() {
        if let Some(prebuilt) = cached_prebuilt_bundle() {
            embed_queries(&prebuilt.join("queries"), &out_dir);
            link_prebuilt(&prebuilt);
            return;
        }
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crate is nested under the workspace root")
        .to_path_buf();

    let source_dir = env::var("SCOPEMUX_CORE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| workspace_root.join("third_party/scopemux-core"));

    if !source_dir.join("CMakeLists.txt").is_file() {
        panic!(
            "scopemux-core sources not found at {}.\n\
             Set SCOPEMUX_CORE_DIR or run scripts/fetch-scopemux-core.sh.",
            source_dir.display()
        );
    }

    // The C build compiles the Tree-sitter grammars and pybind11 from submodules
    // of scopemux-core. A checkout that is missing them makes CMake fail later
    // with an opaque "No download info given ... is not an existing non-empty
    // directory" error. Repair the submodules here, before CMake, so any build
    // invocation (ort-build, cargo, CI) self-heals instead of failing.
    ensure_submodules(&source_dir);

    println!("cargo:rerun-if-changed={}", source_dir.display());

    // Scope the CMake build tree to the resolved source path. The same OUT_DIR is
    // reused when SCOPEMUX_CORE_DIR changes (for example switching between a local
    // checkout and third_party/scopemux-core), and reusing a CMake cache generated
    // for a different source directory fails configuration.
    let source_tag = {
        let mut hasher = DefaultHasher::new();
        source_dir.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    };
    let build_dir = out_dir.join(format!("scopemux-core-build-{source_tag}"));

    // scopemux-core is developed and CI-tested with GCC, where implicit
    // function declarations and some pointer-type mismatches are warnings.
    // AppleClang treats them as errors, so relax just those diagnostics for the
    // native C build.
    let relaxed_c_flags = "-Wno-implicit-function-declaration \
         -Wno-incompatible-function-pointer-types \
         -Wno-incompatible-pointer-types \
         -Wno-int-conversion";

    // scopemux-core's CMake requires Python 3.10 or 3.11 (its range is
    // `3.10...<3.12`). The interpreter on PATH is often newer (a pyenv 3.12
    // virtualenv, a distro 3.12+ default), which CMake rejects and then
    // replaces with a system Python that lacks the development package. Resolve
    // a compatible interpreter here and pass it explicitly so the native build
    // does not depend on PATH ordering or pyenv state.
    let python_interpreter = resolve_python_interpreter();

    let mut configure = Command::new("cmake");
    configure
        .arg("-S")
        .arg(&source_dir)
        .arg("-B")
        .arg(&build_dir)
        .arg("-DSCOPEMUX_BUILD_TESTS=OFF")
        .arg("-DCMAKE_BUILD_TYPE=Release")
        .arg(format!("-DCMAKE_C_FLAGS={relaxed_c_flags}"));
    if let Some(python) = &python_interpreter {
        configure.arg(format!("-DPython_EXECUTABLE={}", python.display()));
    }

    let configure = configure
        .status()
        .expect("failed to run cmake (is it installed?)");
    assert!(
        configure.success(),
        "scopemux-core CMake configuration failed.\n\
         Common causes: missing Tree-sitter/pybind11 submodules (run \
         scripts/fetch-scopemux-core.sh) or a Python without 3.10/3.11 \
         development headers (set SCOPEMUX_PYTHON to a compatible interpreter)."
    );

    let build = Command::new("cmake")
        .arg("--build")
        .arg(&build_dir)
        .arg("--target")
        .arg("parser_core")
        .status()
        .expect("failed to run cmake --build");
    assert!(build.success(), "scopemux-core parser_core build failed");

    // INFRA-008: scopemux-core resolves Tree-sitter query files from
    // SCMU_QUERIES_DIR at runtime. Embed the query set in the binary instead of
    // baking an absolute build/cache path so a published or copied binary is
    // portable; `lib.rs` materializes the embedded files to a cache directory.
    embed_queries(&source_dir.join("queries"), &out_dir);

    // Static libraries live in the build tree and the Tree-sitter library dir.
    println!(
        "cargo:rustc-link-search=native={}",
        build_dir.join("core").display()
    );
    println!(
        "cargo:rustc-link-search=native={}",
        build_dir.join("tree-sitter-libs").display()
    );

    // The tree-sitter C runtime is intentionally not linked here. The product
    // already depends on the `tree-sitter` crate (via `opencode-tool`), and
    // linking scopemux-core's separate copy produces duplicate `ts_*` symbols
    // (a hard link error with GNU ld/rust-lld). The crate's runtime fulfils
    // parser_core and the grammar archives; the `native` feature depends on it
    // for standalone builds. Only the grammar archives and parser_core are
    // linked from the scopemux-core build tree.
    println!("cargo:rustc-link-lib=static=parser_core");
    for lib in GRAMMAR_LIBS {
        println!("cargo:rustc-link-lib=static={lib}");
    }

    link_system_libs();
}

/// Static Tree-sitter grammar archives linked from a scopemux-core build,
/// whether it was compiled from source or consumed as a prebuilt bundle.
const GRAMMAR_LIBS: &[&str] = &[
    "tree-sitter-c",
    "tree-sitter-cpp",
    "tree-sitter-python",
    "tree-sitter-javascript",
    "tree-sitter-typescript",
    "tree-sitter-rust",
];

/// A bundle is complete when it has `lib/libparser_core.a` and a `queries/`
/// directory, which is what [`link_prebuilt`] and [`embed_queries`] require.
fn is_complete_bundle(dir: &Path) -> bool {
    dir.join("lib").join("libparser_core.a").is_file() && dir.join("queries").is_dir()
}

/// Resolve a prebuilt native bundle from an explicit `SCOPEMUX_PREBUILT_DIR`.
///
/// Returns `None` unless the path looks like a complete bundle, so a stray or
/// partial directory falls back to the next resolution step instead of failing
/// the link.
fn prebuilt_bundle() -> Option<PathBuf> {
    let dir = PathBuf::from(env::var_os("SCOPEMUX_PREBUILT_DIR")?);
    is_complete_bundle(&dir).then_some(dir)
}

/// Resolve a prebuilt bundle from `SCOPEMUX_PREBUILT_DIR`, else from the
/// `scripts/ensure-native-artifacts.sh` cache for the pinned revision.
///
/// The cache path is `<root>/<os>-<arch>-<pin12>`, matching
/// `scripts/ensure-native-artifacts.sh`. `SCOPEMUX_PREBUILT_ROOT` overrides the
/// default `~/.cache/opencode-modded-rust/native` root. This lets the documented
/// `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test` command link when the pinned bundle
/// is already cached, instead of failing with `project_context_*` link errors
/// (`INFRA-019`).
fn cached_prebuilt_bundle() -> Option<PathBuf> {
    if let Some(explicit) = prebuilt_bundle() {
        return Some(explicit);
    }
    let root = env::var_os("SCOPEMUX_PREBUILT_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".cache/opencode-modded-rust/native"))
        })?;
    let dir = root.join(format!(
        "{}-{}-{}",
        target_os_tag()?,
        target_arch_tag()?,
        pinned_rev_short()?
    ));
    is_complete_bundle(&dir).then_some(dir)
}

/// Target OS tag used by `ensure-native-artifacts.sh` (`linux`/`macos`).
fn target_os_tag() -> Option<&'static str> {
    match env::var("CARGO_CFG_TARGET_OS").ok()?.as_str() {
        "linux" => Some("linux"),
        "macos" => Some("macos"),
        _ => None,
    }
}

/// Target arch tag used by `ensure-native-artifacts.sh` (`x86_64`/`aarch64`).
fn target_arch_tag() -> Option<&'static str> {
    match env::var("CARGO_CFG_TARGET_ARCH").ok()?.as_str() {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    }
}

/// First 12 hex chars of the pinned scopemux-core revision.
///
/// Read from `scripts/fetch-scopemux-core.sh` so the build script and the ensure
/// script agree on the cache key without a second source of truth.
fn pinned_rev_short() -> Option<String> {
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from)?;
    let workspace_root = manifest_dir.parent()?.parent()?;
    let script = workspace_root.join("scripts/fetch-scopemux-core.sh");
    let contents = std::fs::read_to_string(script).ok()?;
    for line in contents.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("PINNED_REV=\"") {
            let rev = rest.split('"').next()?;
            return Some(rev.chars().take(12).collect());
        }
    }
    None
}

/// Stage the query set into `OUT_DIR` and generate a module that embeds it in
/// the binary. The generated module is `include!`-d from `lib.rs`, which writes
/// the files to a runtime cache directory because `scopemux-core` reads queries
/// from disk. Bakes only a content key, never an absolute build path.
fn embed_queries(queries_src: &Path, out_dir: &Path) {
    println!("cargo:rerun-if-changed={}", queries_src.display());
    assert!(
        queries_src.is_dir(),
        "scopemux-core queries not found at {}",
        queries_src.display()
    );

    let queries_dst = out_dir.join("queries");
    let _ = std::fs::remove_dir_all(&queries_dst);
    copy_dir(queries_src, &queries_dst).expect("failed to copy scopemux-core queries");

    let mut files = Vec::new();
    collect_query_files(&queries_dst, &queries_dst, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        !files.is_empty(),
        "scopemux-core query set at {} is empty",
        queries_src.display()
    );

    let mut hasher = DefaultHasher::new();
    let mut module = String::from(
        "// Generated by build.rs: embeds the scopemux-core Tree-sitter query set.\n\
         pub static QUERIES: &[(&str, &[u8])] = &[\n",
    );
    for (rel, path) in &files {
        hasher.write(rel.as_bytes());
        hasher.write(&std::fs::read(path).expect("failed to read a scopemux-core query file"));
        module.push_str(&format!(
            "    ({rel:?}, include_bytes!(\"queries/{rel}\")),\n"
        ));
    }
    module.push_str("];\n");

    std::fs::write(out_dir.join("scopemux_queries.rs"), module)
        .expect("failed to write the embedded query module");
    println!(
        "cargo:rustc-env=SCOPEMUX_QUERIES_KEY={:016x}",
        hasher.finish()
    );
}

/// Generate an empty query module for `SCOPEMUX_SKIP_NATIVE_BUILD` checks. The
/// runtime treats an empty set as unavailable; this path exists only so
/// `cargo check --features native` compiles without building the C core.
fn write_queries_stub(out_dir: &Path) {
    std::fs::write(
        out_dir.join("scopemux_queries.rs"),
        "// Generated by build.rs: SCOPEMUX_SKIP_NATIVE_BUILD, no embedded queries.\n\
         pub static QUERIES: &[(&str, &[u8])] = &[];\n",
    )
    .expect("failed to write the stub query module");
    println!("cargo:rustc-env=SCOPEMUX_QUERIES_KEY=unavailable");
}

/// Recursively collect `(relative/posix/path, absolute path)` query files.
fn collect_query_files(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_query_files(root, &path, files);
        } else if file_type.is_file() {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let relative = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.push((relative, path));
        }
    }
}

/// Link a prebuilt native bundle. Reproduces the source build's link inputs
/// without configuring CMake or touching submodules. Queries are embedded by
/// [`embed_queries`] before this runs.
fn link_prebuilt(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    println!(
        "cargo:rustc-link-search=native={}",
        dir.join("lib").display()
    );

    println!("cargo:rustc-link-lib=static=parser_core");
    for lib in GRAMMAR_LIBS {
        println!("cargo:rustc-link-lib=static={lib}");
    }

    // INFRA-008: queries are embedded by `embed_queries`, not referenced from
    // this absolute bundle path, so the resulting binary stays portable.

    link_system_libs();
}

/// System libraries the C core depends on (shared by source and prebuilt builds).
fn link_system_libs() {
    if cfg!(target_os = "linux") {
        println!("cargo:rustc-link-lib=dylib=dl");
        println!("cargo:rustc-link-lib=dylib=m");
    }
    if cfg!(target_os = "macos") {
        println!("cargo:rustc-link-lib=dylib=c++");
    }
}

/// Submodule paths of `scopemux-core` the native C build compiles from source.
/// CMake's `ExternalProject_Add` points at `vendor/tree-sitter` (and the grammar
/// archives) directly, so an empty checkout fails configuration with
/// "No download info given ... is not an existing non-empty directory".
const REQUIRED_SUBMODULES: &[&str] = &[
    "vendor/tree-sitter",
    "vendor/tree-sitter-c",
    "vendor/tree-sitter-cpp",
    "vendor/tree-sitter-python",
    "vendor/tree-sitter-javascript",
    "vendor/tree-sitter-typescript",
    "vendor/tree-sitter-rust",
    "vendor/pybind11",
];

/// Ensure every [`REQUIRED_SUBMODULES`] entry under `source_dir` is checked out.
/// When any is missing or uninitialized and `source_dir` is a git checkout,
/// initialize the submodules in place; otherwise fail with an actionable error
/// instead of a cryptic CMake message.
fn ensure_submodules(source_dir: &Path) {
    let missing = || -> Vec<&'static str> {
        REQUIRED_SUBMODULES
            .iter()
            .copied()
            .filter(|rel| submodule_needs_init(source_dir, rel))
            .collect()
    };

    let initially_missing = missing();
    if initially_missing.is_empty() {
        return;
    }

    if source_dir.join(".git").exists() {
        // Limit to the submodules the C build needs: the test-case submodules are
        // private and are not required here (SCOPEMUX_BUILD_TESTS=OFF), so
        // initializing only the public ones keeps this working on machines that
        // have no GitHub credentials for the private repos.
        let mut update = Command::new("git");
        update.arg("-C").arg(source_dir).args([
            "submodule",
            "update",
            "--init",
            "--recursive",
            "--",
        ]);
        for rel in REQUIRED_SUBMODULES {
            update.arg(rel);
        }
        let status = update.status();
        if matches!(status, Ok(status) if status.success()) {
            let still_missing = missing();
            if still_missing.is_empty() {
                println!(
                    "cargo:warning=initialized missing scopemux-core submodules: {}",
                    initially_missing.join(", ")
                );
                return;
            }
            panic!(
                "scopemux-core submodules are still missing or uninitialized after \
                 `git submodule update --init --recursive`: {}.\n\
                 Run scripts/fetch-scopemux-core.sh to provision them.",
                still_missing.join(", ")
            );
        }
    }

    panic!(
        "scopemux-core is missing required submodule sources: {}.\n\
         The C build compiles these Tree-sitter grammars (and pybind11) from source.\n\
         Run scripts/fetch-scopemux-core.sh, or set SCOPEMUX_CORE_DIR to a fully \
         checked-out scopemux-core.",
        initially_missing.join(", ")
    );
}

/// Whether `path` is an existing, non-empty directory.
fn dir_is_nonempty(path: &Path) -> bool {
    std::fs::read_dir(path)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}

/// Whether the required submodule at `rel` is absent, empty, or uninitialized.
///
/// A merely existing directory is not enough: a failed or partial clone can
/// leave an empty directory or a bare `.git` gitlink with no sources, which
/// passes a plain "is it non-empty" test but leaves CMake unable to configure.
/// When `source_dir` is a git checkout, ask git for the real submodule state.
fn submodule_needs_init(source_dir: &Path, rel: &str) -> bool {
    if !dir_is_nonempty(&source_dir.join(rel)) {
        return true;
    }
    matches!(
        submodule_state(source_dir, rel),
        Some(SubmoduleState::Uninitialized | SubmoduleState::Conflict)
    )
}

#[derive(Clone, Copy)]
enum SubmoduleState {
    /// Checked out at the commit recorded by the superproject.
    Initialized,
    /// Checked out at a different commit.
    Modified,
    /// Registered but not checked out (empty directory or bare gitlink).
    Uninitialized,
    /// Merge conflict inside the submodule.
    Conflict,
}

/// Parse `git submodule status -- <rel>` into a [`SubmoduleState`].
///
/// Returns `None` when `source_dir` is not a git checkout, git is unavailable,
/// or `rel` is not a registered submodule, so callers fall back to the plain
/// directory check.
fn submodule_state(source_dir: &Path, rel: &str) -> Option<SubmoduleState> {
    if !source_dir.join(".git").exists() {
        return None;
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(source_dir)
        .args(["submodule", "status", "--"])
        .arg(rel)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    match stdout.lines().next()?.chars().next()? {
        ' ' => Some(SubmoduleState::Initialized),
        '+' => Some(SubmoduleState::Modified),
        '-' => Some(SubmoduleState::Uninitialized),
        'U' => Some(SubmoduleState::Conflict),
        _ => None,
    }
}

/// Python program that exits 0 only when the interpreter it runs under is in
/// scopemux-core's supported range and has the development files CMake needs.
const PYTHON_PROBE: &str = r#"
import glob, os, sys, sysconfig

if not ((3, 10) <= sys.version_info[:2] < (3, 12)):
    raise SystemExit(1)
include = sysconfig.get_path("include")
if not include or not os.path.exists(os.path.join(include, "Python.h")):
    raise SystemExit(1)
libdir = sysconfig.get_config_var("LIBDIR")
if libdir and not glob.glob(os.path.join(libdir, "libpython*")):
    raise SystemExit(1)
"#;

/// Resolve a Python interpreter acceptable to scopemux-core's CMake.
///
/// `SCOPEMUX_PYTHON` wins when set. Otherwise this checks versioned binaries
/// first, then `python3`, then pyenv version directories (which carry dev
/// headers but are not always reachable as a bare `python3.11` on PATH).
fn resolve_python_interpreter() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Some(explicit) = env::var_os("SCOPEMUX_PYTHON") {
        candidates.push(PathBuf::from(explicit));
    }
    for name in ["python3.11", "python3.10", "python3"] {
        candidates.push(PathBuf::from(name));
    }

    let pyenv_root = env::var_os("PYENV_ROOT")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".pyenv")));
    if let Some(root) = pyenv_root {
        if let Ok(entries) = std::fs::read_dir(root.join("versions")) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|dir| {
                    let name = dir.file_name().unwrap_or_default().to_string_lossy();
                    name.starts_with("3.11.") || name.starts_with("3.10.")
                })
                .collect();
            versions.sort();
            for dir in versions {
                candidates.push(dir.join("bin").join("python3"));
            }
        }
    }

    candidates
        .into_iter()
        .find(|candidate| python_is_usable(candidate))
}

/// Whether `python` satisfies [`PYTHON_PROBE`].
fn python_is_usable(python: &Path) -> bool {
    Command::new(python)
        .arg("-c")
        .arg(PYTHON_PROBE)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Recursively copy a directory tree, creating `dst` as needed.
fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
