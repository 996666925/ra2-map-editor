fn main() {
    println!("cargo::rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // wgpu's WGL backend imports opengl32 even when another backend is used.
        // Resolve these imports on first use instead of loading OpenGL before main.
        // Keep WGL available without changing runtime backend selection.
        println!("cargo::rustc-link-arg-bin=ra2-map-editor=/DELAYLOAD:opengl32.dll");
        println!("cargo::rustc-link-arg-bin=ra2-map-editor=delayimp.lib");
    }
}
