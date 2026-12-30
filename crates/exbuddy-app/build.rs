//! 在 Windows 上将 `assets/exbuddy.ico` 编入可执行文件资源（图标 ID = 1）。

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../../assets/exbuddy.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("嵌入 exbuddy.ico 失败");
    }
}
