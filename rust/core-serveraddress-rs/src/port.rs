//! The Rust port of `packages/core/src/serverAddress.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `addressHost` (`packages/core/src/serverAddress.ts:47`).
pub fn address_host(url: String) -> Result<String, String> {
    let _ = &url;
    unimplemented!("port `addressHost` from packages/core/src/serverAddress.ts")
}

/// Port of `isLoopbackHost` (`packages/core/src/serverAddress.ts:72`).
pub fn is_loopback_host(host: String) -> Result<bool, String> {
    let _ = &host;
    unimplemented!("port `isLoopbackHost` from packages/core/src/serverAddress.ts")
}

/// Port of `serverAddressFault` (`packages/core/src/serverAddress.ts:79`).
pub fn server_address_fault(address: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &address;
    unimplemented!("port `serverAddressFault` from packages/core/src/serverAddress.ts")
}

/// Port of `serverAddressProblem` (`packages/core/src/serverAddress.ts:99`).
pub fn server_address_problem(fault: serde_json::Value) -> Result<String, String> {
    let _ = &fault;
    unimplemented!("port `serverAddressProblem` from packages/core/src/serverAddress.ts")
}

/// Port of `serverAddressRefusal` (`packages/core/src/serverAddress.ts:119`).
pub fn server_address_refusal(address: String) -> Result<Option<String>, String> {
    let _ = &address;
    unimplemented!("port `serverAddressRefusal` from packages/core/src/serverAddress.ts")
}

/// Port of `normalizeServerAddress` (`packages/core/src/serverAddress.ts:128`).
pub fn normalize_server_address(address: String) -> Result<String, String> {
    let _ = &address;
    unimplemented!("port `normalizeServerAddress` from packages/core/src/serverAddress.ts")
}
