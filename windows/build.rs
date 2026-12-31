fn main() {
    println!("cargo:rerun-if-changed=Assets/AppIcon.ico");
    println!("cargo:rerun-if-changed=Assets/TrayIcon.ico");

    // Only invoke the Windows resource compiler when building on a Windows host.
    if cfg!(target_os = "windows")
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("Assets/AppIcon.ico");
        res.append_rc_content("2 ICON \"Assets/TrayIcon.ico\"\n");
        res.set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*" />
    </dependentAssembly>
  </dependency>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>"#,
        );
        if let Err(err) = res.compile() {
            panic!("failed to compile Windows resources: {err}");
        }
    }
}
