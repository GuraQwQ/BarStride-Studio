use std::{env, fs, path::Path};

fn main() {
    let catalog = "assets/instruments/factory_sfz.inc";
    println!("cargo::rerun-if-changed={catalog}");
    let rows = fs::read_to_string(catalog).expect("读取内置音色入口");
    let mut profiles = String::from(
        "const fn factory_sfz(builtin: BuiltinInstrument) -> Option<&'static str> { match builtin {\n",
    );
    for row in rows.lines() {
        let mut fields = row
            .strip_prefix("BARSTRIDE_SFZ(")
            .and_then(|row| row.strip_suffix(')'))
            .expect("内置音色入口格式错误")
            .split(", ");
        let _ = fields.next();
        let builtin = fields.next().expect("内置音色缺少 ID");
        let file = fields.next().expect("内置音色缺少文件名");
        profiles.push_str(&format!("BuiltinInstrument::{builtin} => Some({file}),\n"));
    }
    profiles.push_str("_ => None,\n}}\n");
    let out = env::var_os("OUT_DIR").expect("缺少 Rust 构建产物目录");
    fs::write(Path::new(&out).join("factory_sfz.rs"), profiles).expect("写入内置音色入口");

    let source = Path::new("src/studio/verify.rs");
    println!("cargo::rerun-if-env-changed=BARSTRIDE_CORE_ONLY");
    let local = env::var_os("BARSTRIDE_CORE_ONLY").is_none() && source.is_file();
    let watched = if local {
        source
    } else {
        Path::new("src/studio")
    };
    println!("cargo::rerun-if-changed={}", watched.display());
    println!("cargo::rustc-check-cfg=cfg(barstride_local_verify)");
    if local {
        println!("cargo::rustc-cfg=barstride_local_verify");
    }
}
