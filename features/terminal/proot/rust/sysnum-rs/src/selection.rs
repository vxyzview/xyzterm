
// Which table an ABI names, per architecture: the SYSNUMS_ABI1/ABI2/ABI3 of
// arch.h, whose HOST architecture decides (a 32-bit tracee of a 64-bit host
// runs the host's proot).

/// The `ABI_DEFAULT` table (`SYSNUMS_ABI1`).
pub fn default_abi() -> &'static [(u16, u16)] {
    #[cfg(target_arch = "x86_64")]
    {
        &SYSNUMS_X86_64
    }
    #[cfg(target_arch = "x86")]
    {
        &SYSNUMS_I386
    }
    #[cfg(target_arch = "aarch64")]
    {
        &SYSNUMS_ARM64
    }
    #[cfg(target_arch = "arm")]
    {
        &SYSNUMS_ARM
    }
    #[cfg(target_arch = "sh")]
    {
        &SYSNUMS_SH4
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "sh"
    )))]
    {
        // proot has no sysnum tables for other architectures.
        &[]
    }
}

/// The `ABI_2` table (`SYSNUMS_ABI2`).
pub fn abi2() -> &'static [(u16, u16)] {
    #[cfg(target_arch = "x86_64")]
    {
        &SYSNUMS_I386
    }
    #[cfg(target_arch = "aarch64")]
    {
        &SYSNUMS_ARM
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        // No SYSNUMS_ABI2: get_sysnums() would assert.
        &[]
    }
}
