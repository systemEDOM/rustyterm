//! Embeds `branding/favicon.ico` (16/32/48/256 px multi-size) as the Windows PE icon
//! resource so Explorer, shortcuts and the binary itself show the RustyTerm icon.
//! Rune's `set_app_icon` only covers the live window, not the executable's resources.
//!
//! std-only: copies the icon into `OUT_DIR`, writes a one-line `rustyterm.rc`
//! (`1 ICON "rustyterm.ico"`), compiles it with the target's resource compiler
//! (GNU `windres` for `*-pc-windows-gnu`, MSVC `rc.exe` for `*-pc-windows-msvc`) and
//! forwards the resulting `.o`/`.res` to the binary link via `cargo:rustc-link-arg-bins`.
//! Non-Windows targets skip cleanly; Windows builds fail loudly when no resource
//! compiler can be found or compilation fails.

#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FAVICON_REL: &str = "../../branding/favicon.ico";
const ICON_FILE: &str = "rustyterm.ico";
const RC_FILE: &str = "rustyterm.rc";
const OBJ_FILE: &str = "rustyterm_icon.o";
const RES_FILE: &str = "rustyterm_icon.res";
const VCVARS_SCRIPT: &str = "rustyterm_rc.cmd";

fn main() {
    // This build script only runs on Windows targets; the two rerun triggers also keep
    // non-Windows builds honest about when the script would need to re-run.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={FAVICON_REL}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    if let Err(error) = embed_windows_icon() {
        panic!("failed to embed the RustyTerm Windows icon resource: {error}");
    }
}

fn embed_windows_icon() -> Result<(), String> {
    let out_dir = PathBuf::from(required_env("OUT_DIR")?);
    let manifest_dir = PathBuf::from(required_env("CARGO_MANIFEST_DIR")?);
    let target_env = required_env("CARGO_CFG_TARGET_ENV")?;

    // Copy the icon next to the generated .rc so `1 ICON "rustyterm.ico"` resolves the
    // same way regardless of the resource compiler or where cargo invoked us from.
    let favicon = manifest_dir.join(FAVICON_REL);
    let icon_path = out_dir.join(ICON_FILE);
    fs::copy(&favicon, &icon_path).map_err(|err| {
        format!(
            "cannot copy {} to {}: {err}",
            favicon.display(),
            icon_path.display()
        )
    })?;

    let rc_path = out_dir.join(RC_FILE);
    let rc_source = format!("1 ICON \"{ICON_FILE}\"\r\n");
    fs::write(&rc_path, rc_source)
        .map_err(|err| format!("cannot write {}: {err}", rc_path.display()))?;

    let artifact = match target_env.as_str() {
        "gnu" => {
            let windres = find_windres()?;
            compile_windres(&windres, &out_dir)?;
            out_dir.join(OBJ_FILE)
        }
        "msvc" => {
            match find_msvc_rc()? {
                MsvcRc::Direct(rc) => compile_msvc_rc(&rc, &out_dir)?,
                MsvcRc::ViaVcvars(vcvars) => compile_msvc_rc_via_vcvars(&vcvars, &out_dir)?,
            }
            out_dir.join(RES_FILE)
        }
        other => {
            return Err(format!(
                "unsupported Windows target environment {other:?} (expected \"gnu\" or \"msvc\")"
            ));
        }
    };

    let metadata = fs::metadata(&artifact).map_err(|err| {
        format!(
            "resource compiler did not produce {}: {err}",
            artifact.display()
        )
    })?;
    if metadata.len() == 0 {
        return Err(format!(
            "resource compiler produced an empty {}",
            artifact.display()
        ));
    }

    // `bin` targets only: the desktop package has a single binary (rustyterm).
    println!("cargo:rustc-link-arg-bins={}", artifact.display());
    Ok(())
}

fn required_env(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("environment variable {name} is not set"))
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().trim_matches('"').trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Resolves an executable reference (absolute/relative path or bare name on `PATH`).
fn resolve_tool(name: &str) -> Option<PathBuf> {
    let name = name.trim().trim_matches('"');
    if name.is_empty() {
        return None;
    }
    if name.contains('/') || name.contains('\\') {
        return existing_executable(Path::new(name));
    }
    find_on_path(name)
}

fn existing_executable(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    if path.extension().is_none() {
        let with_exe = format!("{}.exe", path.display());
        let with_exe = PathBuf::from(with_exe);
        if with_exe.is_file() {
            return Some(with_exe);
        }
    }
    None
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if let Some(found) = existing_executable(&dir.join(name)) {
            return Some(found);
        }
    }
    None
}

// --- GNU toolchain (`*-pc-windows-gnu`) ----------------------------------------------------

fn mingw_prefix(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("x86_64-w64-mingw32"),
        "x86" | "i686" => Some("i686-w64-mingw32"),
        "aarch64" => Some("aarch64-w64-mingw32"),
        _ => None,
    }
}

fn find_windres() -> Result<PathBuf, String> {
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    let mut candidates: Vec<(&str, String)> = Vec::new();
    if let Some(value) = non_empty_env("WINDRES") {
        candidates.push(("WINDRES", value));
    }
    if let Some(prefix) = mingw_prefix(&arch) {
        candidates.push(("arch-prefixed windres", format!("{prefix}-windres")));
    }
    candidates.push(("windres on PATH", "windres".to_owned()));

    let mut tried = Vec::new();
    for (label, name) in candidates {
        if let Some(path) = resolve_tool(&name) {
            return Ok(path);
        }
        tried.push(format!("{label} (`{name}`)"));
    }

    Err(format!(
        "no GNU resource compiler found for Windows target (tried {}). \
         Install MinGW binutils or set WINDRES to windres.exe.",
        tried.join(", ")
    ))
}

fn compile_windres(windres: &Path, out_dir: &Path) -> Result<(), String> {
    let output = Command::new(windres)
        .current_dir(out_dir)
        .args(["-i", RC_FILE, "-O", "coff", "-o", OBJ_FILE])
        .output()
        .map_err(|err| format!("failed to run {}: {err}", windres.display()))?;
    check_status(&windres.display().to_string(), &output)
}

// --- MSVC toolchain (`*-pc-windows-msvc`) --------------------------------------------------

enum MsvcRc {
    /// `rc.exe` found directly (env `RC`, `PATH` or a Windows SDK directory).
    Direct(PathBuf),
    /// Fallback: load the MSVC environment with `vcvars64.bat`, then run `rc.exe`.
    ViaVcvars(PathBuf),
}

fn sdk_arch(arch: &str) -> &'static str {
    match arch {
        "x86" | "i686" => "x86",
        "aarch64" => "arm64",
        // Release packaging targets x86_64; default to the x64 SDK tools.
        _ => "x64",
    }
}

fn find_msvc_rc() -> Result<MsvcRc, String> {
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let arch_dir = sdk_arch(&arch);
    let mut tried = Vec::new();

    // 1. Explicit override.
    if let Some(value) = non_empty_env("RC") {
        if let Some(path) = resolve_tool(&value) {
            return Ok(MsvcRc::Direct(path));
        }
        tried.push(format!("RC=`{value}` (not found)"));
    }

    // 2. rc.exe already on PATH.
    if let Some(path) = resolve_tool("rc") {
        return Ok(MsvcRc::Direct(path));
    }
    tried.push("rc.exe on PATH".to_owned());

    // 3. Windows SDK directories (env hints first, then the default Kits install roots).
    for var in ["WindowsSdkVerBinPath", "WindowsSdkBinPath", "WindowsSdkDir"] {
        let Some(root) = non_empty_env(var) else {
            continue;
        };
        let root = PathBuf::from(root);
        let bin_dir = if var == "WindowsSdkDir" {
            root.join("bin")
        } else {
            root
        };
        if let Some(path) = find_rc_in_sdk_bin(&bin_dir, arch_dir) {
            return Ok(MsvcRc::Direct(path));
        }
        tried.push(format!("%{var}% (`{}`)", bin_dir.display()));
    }

    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(root) = non_empty_env(var) else {
            continue;
        };
        let bin_dir = PathBuf::from(root)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        if let Some(path) = find_rc_in_sdk_bin(&bin_dir, arch_dir) {
            return Ok(MsvcRc::Direct(path));
        }
        tried.push(format!(
            "%{var}%\\Windows Kits\\10\\bin\\<latest>\\{arch_dir}\\rc.exe"
        ));
    }

    // 4. Fallback: ask vswhere for the latest Visual Studio/Build Tools install and
    //    source its vcvars64.bat (which puts the SDK's rc.exe on PATH).
    if let Some(vswhere) = find_vswhere() {
        match query_vs_installation(&vswhere) {
            Ok(Some(install)) => {
                let vcvars = install
                    .join("VC")
                    .join("Auxiliary")
                    .join("Build")
                    .join("vcvars64.bat");
                if vcvars.is_file() {
                    return Ok(MsvcRc::ViaVcvars(vcvars));
                }
                tried.push(format!(
                    "vswhere install `{}` (missing VC\\Auxiliary\\Build\\vcvars64.bat)",
                    install.display()
                ));
            }
            Ok(None) => tried.push("vswhere (no Visual Studio installation found)".to_owned()),
            Err(err) => tried.push(format!("vswhere ({err})")),
        }
    } else {
        tried.push("vswhere.exe (not found)".to_owned());
    }

    Err(format!(
        "no MSVC resource compiler (rc.exe) found for Windows target (tried {}). \
         Install the Windows SDK (or Visual Studio C++ build tools) or set RC to rc.exe.",
        tried.join(", ")
    ))
}

fn find_rc_in_sdk_bin(bin_dir: &Path, arch_dir: &str) -> Option<PathBuf> {
    // `WindowsSdkVerBinPath` normally points at `...\bin\<version>\`, but accept a path
    // that already points at the architecture directory too.
    for candidate in [
        bin_dir.join(arch_dir).join("rc.exe"),
        bin_dir.join("rc.exe"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    // Otherwise enumerate `...\bin\<version>\<arch>\rc.exe` and pick the newest version.
    let entries = fs::read_dir(bin_dir).ok()?;
    let mut versions: Vec<(Vec<u64>, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let candidate = entry.path().join(arch_dir).join("rc.exe");
        if candidate.is_file() {
            versions.push((version_key(&entry.file_name()), candidate));
        }
    }
    versions.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    versions.into_iter().next().map(|(_, path)| path)
}

fn version_key(name: &OsStr) -> Vec<u64> {
    let Some(text) = name.to_str() else {
        return Vec::new();
    };
    text.split('.')
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

fn find_vswhere() -> Option<PathBuf> {
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(root) = non_empty_env(var) {
            let candidate = PathBuf::from(root)
                .join("Microsoft Visual Studio")
                .join("Installer")
                .join("vswhere.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    find_on_path("vswhere")
}

fn query_vs_installation(vswhere: &Path) -> Result<Option<PathBuf>, String> {
    for requires in [
        Some("Microsoft.VisualStudio.Component.VC.Tools.x86.x64"),
        None,
    ] {
        let mut command = Command::new(vswhere);
        command.args(["-latest", "-products", "*", "-property", "installationPath"]);
        if let Some(component) = requires {
            command.args(["-requires", component]);
        }
        let output = command
            .output()
            .map_err(|err| format!("failed to run {}: {err}", vswhere.display()))?;
        if !output.status.success() {
            return Err(format!(
                "{} exited with {}: {}",
                vswhere.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = stdout.lines().map(str::trim).find(|line| !line.is_empty()) {
            return Ok(Some(PathBuf::from(line)));
        }
    }
    Ok(None)
}

fn compile_msvc_rc(rc: &Path, out_dir: &Path) -> Result<(), String> {
    let output = Command::new(rc)
        .current_dir(out_dir)
        .args(["/nologo", "/fo", RES_FILE, RC_FILE])
        .output()
        .map_err(|err| format!("failed to run {}: {err}", rc.display()))?;
    check_status(&rc.display().to_string(), &output)
}

fn compile_msvc_rc_via_vcvars(vcvars: &Path, out_dir: &Path) -> Result<(), String> {
    // `rc.exe` lives in the Windows SDK, which vcvars64.bat puts on PATH. The wrapper
    // script also selects OUT_DIR as the working directory so the relative icon name in
    // `rustyterm.rc` resolves to the copy next to it.
    let script_path = out_dir.join(VCVARS_SCRIPT);
    let script = format!(
        "@echo off\r\n\
         call \"{}\"\r\n\
         if errorlevel 1 exit /b 1\r\n\
         cd /d \"{}\"\r\n\
         rc.exe /nologo /fo \"{}\" \"{}\"\r\n",
        vcvars.display(),
        out_dir.display(),
        RES_FILE,
        RC_FILE,
    );
    fs::write(&script_path, script)
        .map_err(|err| format!("cannot write {}: {err}", script_path.display()))?;

    let output = Command::new("cmd")
        .current_dir(out_dir)
        .args(["/D", "/C", VCVARS_SCRIPT])
        .output()
        .map_err(|err| format!("failed to run cmd.exe for {}: {err}", script_path.display()))?;
    check_status("rc.exe (via vcvars64.bat)", &output)
}

fn check_status(tool: &str, output: &Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{tool} failed ({})\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}
