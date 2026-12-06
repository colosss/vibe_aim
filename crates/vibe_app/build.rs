fn main() {
    println!("cargo:rerun-if-changed=vibe_app.rc");
    println!("cargo:rerun-if-changed=../../assets/vibe-aim.ico");
    embed_resource::compile_for("vibe_app.rc", ["vibe_app"], embed_resource::NONE)
        .manifest_required()
        .expect("could not embed the Vibe Aim icon");
}
