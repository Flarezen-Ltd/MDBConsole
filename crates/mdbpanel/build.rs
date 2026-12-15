// Ensure the embedded frontend folder exists so `rust-embed` compiles
// even before the Next.js app has been built.
fn main() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/out");
    if !out.exists() {
        std::fs::create_dir_all(&out).expect("create web/out");
        std::fs::write(
            out.join("index.html"),
            "<!doctype html><title>MDBConsole</title><p>Frontend not built. Run <code>pnpm build</code> in <code>web/</code>.</p>",
        )
        .ok();
    }
    println!("cargo:rerun-if-changed=../../web/out");
    println!("cargo:rerun-if-changed=migrations");
}
