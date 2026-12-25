//! UniFFI's own command line, at the version the libraries are built with. Give it absolute paths.

fn main() {
    // UniFFI finds each crate's uniffi.toml by asking cargo about the workspace of the current folder, and ignores the
    // file without a word when that is the root workspace, where `m0cargo` runs.
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR")).expect("the folder this was built from");
    uniffi::uniffi_bindgen_main();
}
