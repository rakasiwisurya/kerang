//! `include_dir!` bakes `ui/` into the binary at compile time and does not
//! track every file itself — tell cargo to rebuild when the UI changes.

fn main() {
    println!("cargo:rerun-if-changed=../../ui");
    println!("cargo:rerun-if-changed=../../ui/app.js");
    println!("cargo:rerun-if-changed=../../ui/app.css");
    println!("cargo:rerun-if-changed=../../ui/index.html");
}
