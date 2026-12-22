//! `include_dir!` bakes `ui/` into the binary at compile time and does not
//! track every file itself — tell cargo to rebuild when the UI changes.

fn main() {
    // Embed the app icon into kerang.exe (Explorer, taskbar, window).
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../installer/kerang.ico");
        winresource::WindowsResource::new()
            .set_icon("../../installer/kerang.ico")
            .compile()
            .expect("embed icon");
    }

    println!("cargo:rerun-if-changed=../../ui");
    println!("cargo:rerun-if-changed=../../ui/app.js");
    println!("cargo:rerun-if-changed=../../ui/app.css");
    println!("cargo:rerun-if-changed=../../ui/index.html");
}
