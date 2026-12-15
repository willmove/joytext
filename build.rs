fn main() {
    let resource = "packaging/windows/joytext.rc";
    println!("cargo:rerun-if-changed={resource}");
    println!("cargo:rerun-if-changed=packaging/windows/joytext.ico");

    embed_resource::compile_for(resource, ["joytext"], embed_resource::NONE)
        .manifest_required()
        .expect("could not embed the JoyText executable icon");
}
