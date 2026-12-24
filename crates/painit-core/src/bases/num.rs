//! Guarded numeric conversions shared by the Bases port.
//!
//! JavaScript numbers are doubles, while Rust indexes with `usize`. The
//! original code used `as` in both directions. These helpers keep the same
//! saturating/truncating JavaScript-like semantics in one audited place so the
//! rest of the module carries no unchecked lossy casts.

/// Converts a JavaScript number to a `usize`, treating NaN and negatives as
/// zero and clamping above `usize::MAX`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "The value is range-checked and clamped before the cast; Bases mirrors JavaScript's ToInteger."
)]
pub(crate) fn to_usize(n: f64) -> usize {
    if n.is_nan() || n <= 0.0 {
        0
    } else if n >= usize::MAX as f64 {
        usize::MAX
    } else {
        n.trunc() as usize
    }
}

/// Converts a JavaScript number to an `i64`, truncating toward zero and
/// clamping out-of-range values.
#[allow(
    clippy::cast_possible_truncation,
    reason = "The value is range-checked and clamped before the cast; Bases mirrors JavaScript's ToInteger."
)]
pub(crate) fn to_i64(n: f64) -> i64 {
    if n.is_nan() {
        0
    } else if n >= i64::MAX as f64 {
        i64::MAX
    } else if n <= i64::MIN as f64 {
        i64::MIN
    } else {
        n.trunc() as i64
    }
}

/// Converts a JavaScript number to an `i32`, truncating toward zero and
/// clamping out-of-range values.
#[allow(
    clippy::cast_possible_truncation,
    reason = "The value is range-checked and clamped before the cast; Bases mirrors JavaScript's ToInteger."
)]
pub(crate) fn to_i32(n: f64) -> i32 {
    if n.is_nan() {
        0
    } else if n >= f64::from(i32::MAX) {
        i32::MAX
    } else if n <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        n.trunc() as i32
    }
}

/// `usize` to `i64` without wrapping on 64-bit targets.
pub(crate) fn i64_from_usize(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `i64` to `usize`, saturating a negative value to zero.
pub(crate) fn usize_from_i64(n: i64) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// `u64` to `usize`, saturating on 32-bit targets.
pub(crate) fn usize_from_u64(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// `i64` to `u32`, saturating an out-of-range value.
pub(crate) fn u32_from_i64(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The middle of the numbers, or the mean of the two middle ones. Any NaN
/// makes it NaN, as it does the sum and the mean. `nums` must not be empty.
pub(crate) fn median(nums: &mut [f64]) -> f64 {
    if nums.iter().any(|n| n.is_nan()) {
        return f64::NAN;
    }
    nums.sort_by(f64::total_cmp);
    let n = nums.len();
    if n.is_multiple_of(2) {
        (nums[n / 2 - 1] + nums[n / 2]) / 2.0
    } else {
        nums[n / 2]
    }
}
