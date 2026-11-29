//! The Rust port of `packages/core/src/ipc.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `ipcRequestBytes` (`packages/core/src/ipc.ts:508`).
pub fn ipc_request_bytes(payload: serde_json::Value) -> Result<f64, String> {
    let _ = &payload;
    unimplemented!("port `ipcRequestBytes` from packages/core/src/ipc.ts")
}

/// Port of `isMachineChannel` (`packages/core/src/ipc.ts:8091`).
pub fn is_machine_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isMachineChannel` from packages/core/src/ipc.ts")
}

/// Port of `machineOnlyRefusal` (`packages/core/src/ipc.ts:8108`).
pub fn machine_only_refusal(channel: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &channel;
    unimplemented!("port `machineOnlyRefusal` from packages/core/src/ipc.ts")
}

/// Port of `sectionLockedRefusal` (`packages/core/src/ipc.ts:8127`).
pub fn section_locked_refusal(lock: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &lock;
    unimplemented!("port `sectionLockedRefusal` from packages/core/src/ipc.ts")
}

/// Port of `isDesktopOnlyChannel` (`packages/core/src/ipc.ts:8200`).
pub fn is_desktop_only_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isDesktopOnlyChannel` from packages/core/src/ipc.ts")
}

/// Port of `notADesktopRefusal` (`packages/core/src/ipc.ts:8205`).
pub fn not_a_desktop_refusal(channel: String) -> Result<serde_json::Value, String> {
    let _ = &channel;
    unimplemented!("port `notADesktopRefusal` from packages/core/src/ipc.ts")
}

/// Port of `isDeviceScopedChannel` (`packages/core/src/ipc.ts:8217`).
pub fn is_device_scoped_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isDeviceScopedChannel` from packages/core/src/ipc.ts")
}

/// Port of `withDeviceIdentity` (`packages/core/src/ipc.ts:8238`).
pub fn with_device_identity(
    channel: String,
    payload: serde_json::Value,
    device_id: String,
) -> Result<serde_json::Value, String> {
    let _ = (&channel, &payload, &device_id);
    unimplemented!("port `withDeviceIdentity` from packages/core/src/ipc.ts")
}

/// Port of `isActorScopedChannel` (`packages/core/src/ipc.ts:8339`).
pub fn is_actor_scoped_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isActorScopedChannel` from packages/core/src/ipc.ts")
}

/// Port of `withActingDevice` (`packages/core/src/ipc.ts:8360`).
pub fn with_acting_device(
    channel: String,
    payload: serde_json::Value,
    device_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let _ = (&channel, &payload, &device_id);
    unimplemented!("port `withActingDevice` from packages/core/src/ipc.ts")
}

/// Port of `withMcpClient` (`packages/core/src/ipc.ts:8408`).
pub fn with_mcp_client(
    channel: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&channel, &payload);
    unimplemented!("port `withMcpClient` from packages/core/src/ipc.ts")
}

/// Port of `isAgentActedChannel` (`packages/core/src/ipc.ts:8414`).
pub fn is_agent_acted_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isAgentActedChannel` from packages/core/src/ipc.ts")
}

/// Port of `withActingAgent` (`packages/core/src/ipc.ts:8428`).
pub fn with_acting_agent(
    channel: String,
    payload: serde_json::Value,
    agent_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let _ = (&channel, &payload, &agent_id);
    unimplemented!("port `withActingAgent` from packages/core/src/ipc.ts")
}

/// Port of `withPathsFrom` (`packages/core/src/ipc.ts:8449`).
pub fn with_paths_from(
    channel: String,
    payload: serde_json::Value,
    from: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&channel, &payload, &from);
    unimplemented!("port `withPathsFrom` from packages/core/src/ipc.ts")
}

/// Port of `withoutWorkClaim` (`packages/core/src/ipc.ts:8480`).
pub fn without_work_claim(
    channel: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&channel, &payload);
    unimplemented!("port `withoutWorkClaim` from packages/core/src/ipc.ts")
}

/// Port of `notADeviceRefusal` (`packages/core/src/ipc.ts:8495`).
pub fn not_a_device_refusal(channel: String) -> Result<serde_json::Value, String> {
    let _ = &channel;
    unimplemented!("port `notADeviceRefusal` from packages/core/src/ipc.ts")
}

/// Port of `isUnauthenticatedChannel` (`packages/core/src/ipc.ts:8529`).
pub fn is_unauthenticated_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isUnauthenticatedChannel` from packages/core/src/ipc.ts")
}

/// Port of `isAdminOnlyChannel` (`packages/core/src/ipc.ts:8594`).
pub fn is_admin_only_channel(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `isAdminOnlyChannel` from packages/core/src/ipc.ts")
}

/// Port of `notAnAdminRefusal` (`packages/core/src/ipc.ts:8605`).
pub fn not_an_admin_refusal(channel: String) -> Result<serde_json::Value, String> {
    let _ = &channel;
    unimplemented!("port `notAnAdminRefusal` from packages/core/src/ipc.ts")
}

/// Port of `pushWireChannel` (`packages/core/src/ipc.ts:8843`).
pub fn push_wire_channel(push_channel: serde_json::Value) -> Result<String, String> {
    let _ = &push_channel;
    unimplemented!("port `pushWireChannel` from packages/core/src/ipc.ts")
}
