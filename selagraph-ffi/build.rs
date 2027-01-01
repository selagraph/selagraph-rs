//! Build script of `selagraph-ffi`: read the C ABI major from the header so
//! the compiled crate and `include/selagraph.h` cannot drift apart.
//!
//! The header is the contract C consumers compile against; the library's
//! `selagraph_abi_version()` reports the value the crate was compiled with.
//! This script turns the `SELAGRAPH_ABI_VERSION` macro into the compile-time
//! constant `HEADER_ABI_VERSION`, which the crate's tests compare with
//! `selagraph::ABI_VERSION` (the value `selagraph_abi_version()` returns). A
//! header that does not declare the macro fails the build.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=include/selagraph.h");
    let header = fs::read_to_string("include/selagraph.h")
        .expect("selagraph-ffi/include/selagraph.h is readable");
    let value = header
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#define SELAGRAPH_ABI_VERSION"))
        .map(str::trim)
        .find(|rest| !rest.is_empty() && rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or_else(|| {
            panic!("include/selagraph.h must declare `#define SELAGRAPH_ABI_VERSION <n>`")
        });
    let version: u32 = value.parse().unwrap_or_else(|_| {
        panic!("SELAGRAPH_ABI_VERSION must be an integer constant, got `{value}`")
    });
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    fs::write(out.join("abi_version.rs"), format!("{version}\n"))
        .expect("the ABI version constant writes");
}
