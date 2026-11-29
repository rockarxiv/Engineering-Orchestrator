//! The Rust port of `apps/desktop/src/main/attachments/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `noDirectoryProblem` (`apps/desktop/src/main/attachments/pathUploads.ts:54`).
pub fn no_directory_problem(lead: Option<String>) -> Result<String, String> {
    let _ = &lead;
    unimplemented!(
        "port `noDirectoryProblem` from apps/desktop/src/main/attachments/pathUploads.ts"
    )
}
