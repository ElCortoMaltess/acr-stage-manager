//! Compiles and links the Windows multi-resolution `.ico` and VERSIONINFO resource into `rsm-manager.exe`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_windows_rc() -> Option<PathBuf> {
    if let Ok(rc) = env::var("RC") {
        let p = PathBuf::from(rc);
        if p.exists() {
            return Some(p);
        }
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(rd) = fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for ver in versions.into_iter().rev() {
            let cand = ver.join("x64").join("rc.exe");
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("assets")
        .join("rsm_manager.ico");
    println!("cargo:rerun-if-changed={}", ico_path.display());
    println!("cargo:rerun-if-changed=build.rs");

    if !ico_path.exists() {
        println!(
            "cargo:warning=rsm_manager.ico not found at {}; skipping Windows icon embed",
            ico_path.display()
        );
        return;
    }

    let Some(rc_exe) = find_windows_rc() else {
        println!("cargo:warning=Windows SDK rc.exe not found; skipping Windows icon embed");
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_file = out_dir.join("rsm_manager.manifest");
    let rc_file = out_dir.join("rsm_manager.rc");
    let res_file = out_dir.join("rsm_manager.res");
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let manifest_escaped = manifest_file.to_string_lossy().replace('\\', "\\\\");

    let manifest_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
    type="win32"
    name="RallyStudioMaker.RSMStageManager"
    version="0.1.1.0"
    processorArchitecture="amd64"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;
    fs::write(&manifest_file, manifest_xml).expect("write rsm_manager.manifest");

    let rc_content = format!(
        r#"1 ICON "{ico_escaped}"
1 24 "{manifest_escaped}"
1 VERSIONINFO
FILEVERSION 0,1,1,0
PRODUCTVERSION 0,1,1,0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Rally Studio Maker"
            VALUE "FileDescription", "RSM Stage Manager"
            VALUE "FileVersion", "0.1.1"
            VALUE "InternalName", "rsm-manager"
            VALUE "LegalCopyright", "MIT License - Rally Studio Maker"
            VALUE "OriginalFilename", "rsm-manager.exe"
            VALUE "ProductName", "RSM Stage Manager"
            VALUE "ProductVersion", "0.1.1"
            VALUE "Comments", "Portable mod manager for Assetto Corsa Rally (.rsmstage)"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    fs::write(&rc_file, rc_content).expect("write rsm_manager.rc");

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .expect("run Windows SDK rc.exe");
    assert!(status.success(), "rc.exe failed compiling rsm_manager.rc");

    // Link icon resource into the rsm-manager binary
    println!("cargo:rustc-link-arg-bin=rsm-manager={}", res_file.display());
}
