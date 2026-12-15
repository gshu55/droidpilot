use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

fn main() {
    // Embed the same paths used by the web UI as static SVGs, without parsing on each frame.
    let source = "../src/assets/action-icons.json";
    println!("cargo:rerun-if-changed={source}");
    let paths: BTreeMap<String, String> =
        serde_json::from_slice(&fs::read(source).expect("read action icons"))
            .expect("parse icon paths");
    let mut code = String::from("fn icon_data(kind: Icon) -> &'static [u8] { match kind {\n");
    for (name, path) in paths {
        writeln!(code, r##"Icon::{name} => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="black" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#,"##).unwrap();
    }
    code.push_str("} }\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("action_icons.rs"),
        code,
    )
    .unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
        println!("cargo:rerun-if-changed=../updates.json");
        let settings: serde_json::Value =
            serde_json::from_str(include_str!("../updates.json")).unwrap();
        let build = settings["build"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .expect("invalid Windows build");
        let version = env!("CARGO_PKG_VERSION");
        let resource_version = [
            format!("APP_VERSION={version}"),
            format!("APP_VERSION_TUPLE={},{build}", version.replace('.', ",")),
        ];
        embed_resource::compile("windows.rc", resource_version)
            .manifest_required()
            .expect("无法嵌入 DroidPilot 图标");
    }
}
