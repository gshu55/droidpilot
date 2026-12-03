fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=droidpilot.ico");
        let version = env!("CARGO_PKG_VERSION");
        let resource_version = [
            format!("APP_VERSION={version}"),
            format!("APP_VERSION_TUPLE={},0", version.replace('.', ",")),
        ];
        embed_resource::compile("windows.rc", resource_version)
            .manifest_required()
            .expect("无法嵌入 DroidPilot 图标");
    }
}
