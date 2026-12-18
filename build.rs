//! Bettet das App-Icon in die Windows-Programmdatei ein.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon/staged.rc");
    println!("cargo:rerun-if-changed=assets/icon/staged.ico");
    // Das Client-Secret der GitHub-Anmeldung wird beim Bauen eingebettet (ADR 0002).
    println!("cargo:rerun-if-env-changed=STAGED_GITHUB_CLIENT_SECRET");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let _ = embed_resource::compile("assets/icon/staged.rc", embed_resource::NONE)
            .manifest_optional();
    }
}
