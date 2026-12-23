/// Gives the Windows executable its icon.
fn main() {
    println!("cargo:rerun-if-changed=../../packaging/rsrdp-client.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../packaging/rsrdp-client.ico")
        .compile()
        .expect("the executable icon compiles");
}
