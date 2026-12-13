//! What this computer offers local models.

/// Memory of the largest graphics card in bytes, from the driver's entries in the registry.
#[cfg(windows)]
pub fn graphics_memory() -> Option<u64> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_QWORD, RegGetValueW};

    const ADAPTERS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let size = |index: u32| {
        let (key, name) = (wide(&format!(r"{ADAPTERS}\{index:04}")), wide("HardwareInformation.qwMemorySize"));
        let (mut value, mut len) = (0u64, size_of::<u64>() as u32);
        // SAFETY: both names end in zero, and the output is a u64 of the stated length.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_QWORD,
                std::ptr::null_mut(),
                (&raw mut value).cast(),
                &mut len,
            )
        };
        (status == 0 && value > 0).then_some(value)
    };
    (0..16).filter_map(size).max()
}

/// All of this computer's main memory in bytes.
#[cfg(windows)]
pub fn main_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the structure is plain numbers, and Windows wants its size filled in.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: the pointer is valid for the call.
    (unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0).then_some(status.ullTotalPhys)
}

#[cfg(not(windows))]
pub fn main_memory() -> Option<u64> {
    None
}

#[cfg(not(windows))]
pub fn graphics_memory() -> Option<u64> {
    None
}
