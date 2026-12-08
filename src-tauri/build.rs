const WINDOWS_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.icns");
    println!("cargo:rerun-if-changed=icons/32x32.png");
    println!("cargo:rerun-if-changed=icons/128x128.png");
    println!("cargo:rerun-if-changed=windows/hooks.nsi");
    println!("cargo:rerun-if-changed=Info.plist");
    println!("cargo:rerun-if-changed=src/engine/macos/native_bridge.h");
    println!("cargo:rerun-if-changed=src/engine/macos/native_bridge.m");
    println!("cargo:rerun-if-changed=src/engine/linux/x11_bridge.h");
    println!("cargo:rerun-if-changed=src/engine/linux/x11_bridge.c");

    #[cfg(target_os = "macos")]
    {
        cc::Build::new()
            .file("src/engine/macos/native_bridge.m")
            .flag("-fobjc-arc")
            .flag("-mmacosx-version-min=12.3")
            .compile("spotink_macos_bridge");

        for fw in [
            "Cocoa",
            "QuartzCore",
            "CoreGraphics",
            "CoreVideo",
            "CoreMedia",
            "ApplicationServices",
            "ScreenCaptureKit",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }

    #[cfg(target_os = "linux")]
    {
        cc::Build::new()
            .file("src/engine/linux/x11_bridge.c")
            .flag("-std=c11")
            .flag("-Wall")
            .compile("spotink_x11_bridge");

        for lib in ["X11", "Xext", "Xrandr", "Xcomposite", "Xi", "Xrender"] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let attrs = if target_os == "windows" {
        let windows_attrs = tauri_build::WindowsAttributes::new().app_manifest(WINDOWS_MANIFEST);
        tauri_build::Attributes::new().windows_attributes(windows_attrs)
    } else {
        tauri_build::Attributes::new()
    };
    tauri_build::try_build(attrs).expect("failed to run tauri-build");
}
