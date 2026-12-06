//! Version probing shared by settings and preset documents.

/// Reads `schema_version` from a JSON document without requiring the full
/// schema to match. This lets the store distinguish "newer than us" from
/// "malformed" before attempting a typed deserialization.
pub(crate) fn probe_schema_version(bytes: &[u8]) -> Result<u32, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|err| format!("invalid JSON: {err}"))?;
    let raw = value
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "missing or non-integer schema_version".to_string())?;
    if raw > u64::from(u32::MAX) {
        return Err("schema_version is out of range".into());
    }
    Ok(raw as u32)
}
