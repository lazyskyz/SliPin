//! 构建脚本：把图标、应用清单与版本号嵌入 exe。
//! embed-resource 会在 gnu 工具链下调用 windres，在 msvc 下调用 rc.exe。
//! 版本号以 Cargo.toml 的 version 为唯一真源，生成 Windows VERSIONINFO 资源，
//! 使「属性 → 详细信息」与「关于 SliPin」窗口始终一致。
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-changed=resources/app.manifest");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    // gnu 工具链下调用 windres 把 ico + manifest 编进 exe；失败即中止构建，
    // 避免产出一个没有图标 / 没有 DPI 声明的程序。
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("windres 编译 app.rc 失败");

    // 从 CARGO_PKG_VERSION 生成 VERSIONINFO（SemVer 三段 → 四段，末位构建号固定 0）。
    let ver = env!("CARGO_PKG_VERSION");
    let mut parts: Vec<&str> = ver.split('.').collect();
    while parts.len() < 3 {
        parts.push("0");
    }
    let numeric = format!("{},{},{},0", parts[0], parts[1], parts[2]);
    let rc = format!(
        "1 VERSIONINFO\n\
         FILEVERSION {numeric}\n\
         PRODUCTVERSION {numeric}\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         {{\n\
           BLOCK \"StringFileInfo\"\n\
           {{\n\
             BLOCK \"040904B0\"\n\
             {{\n\
               VALUE \"CompanyName\", \"lazyskyz\"\n\
               VALUE \"FileDescription\", \"SliPin - Portable desktop sticky notes\"\n\
               VALUE \"FileVersion\", \"{ver}\"\n\
               VALUE \"InternalName\", \"SliPin\"\n\
               VALUE \"LegalCopyright\", \"Copyright (c) 2026 lazyskyz\"\n\
               VALUE \"OriginalFilename\", \"SliPin.exe\"\n\
               VALUE \"ProductName\", \"SliPin\"\n\
               VALUE \"ProductVersion\", \"{ver}\"\n\
             }}\n\
           }}\n\
           BLOCK \"VarFileInfo\"\n\
           {{\n\
             VALUE \"Translation\", 0x409, 1200\n\
           }}\n\
         }}\n",
        numeric = numeric,
        ver = ver,
    );
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR 未设置"))
        .join("app_version.rc");
    fs::write(&out, rc).expect("写入 app_version.rc 失败");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_required()
        .expect("windres 编译版本资源失败");
}
