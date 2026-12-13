//! Gives the program its icon and version in Windows.

fn main() {
    println!("cargo:rerun-if-changed=llmdesk.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("llmdesk.ico")
        .set("ProductName", "LLMDesk")
        .set("FileDescription", "LLMDesk")
        .set("LegalCopyright", "The LLMDesk contributors. MIT or Apache-2.0")
        .compile()
        .expect("the Windows resources can be built");
}
