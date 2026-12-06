//! Sizes. The JSON of a plan and of `doctor` holds bytes; the checks and the text use MiB or GiB.

/// Bytes in a KiB.
pub const KIB: u64 = 1 << 10;
/// Bytes in a MiB.
pub const MIB: u64 = 1 << 20;
/// Bytes in a GiB.
pub const GIB: u64 = 1 << 30;

/// `mib` MiB in bytes.
#[must_use]
pub const fn from_mib(mib: u64) -> u64 {
    mib * MIB
}

/// `gib` GiB in bytes.
#[must_use]
pub const fn from_gib(gib: u64) -> u64 {
    gib * GIB
}

/// `bytes` in whole GiB, rounded down.
#[must_use]
pub const fn to_gib(bytes: u64) -> u64 {
    bytes / GIB
}

/// `bytes` in tenths of a GiB, rounded down.
#[must_use]
pub const fn tenths_gib(bytes: u64) -> u64 {
    to_gib(bytes) * 10 + bytes % GIB * 10 / GIB
}

/// `bytes` in whole MiB, rounded down.
#[must_use]
pub const fn to_mib(bytes: u64) -> u64 {
    bytes / MIB
}

/// Serializes a time kept in microseconds as milliseconds, a number with a fraction when the
/// microseconds are not a whole millisecond.
///
/// # Errors
///
/// When the serializer fails.
#[expect(
    clippy::cast_precision_loss,
    reason = "a round trip is far below 2^53 microseconds"
)]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "`serialize_with` passes the field by reference"
)]
pub fn serialize_us_as_ms<S: serde::Serializer>(
    us: &u64,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_f64(*us as f64 / 1000.0)
}
