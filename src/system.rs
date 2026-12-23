#[cfg(windows)]
include!("platform/windows/system.rs");

#[cfg(not(windows))]
include!("platform/linux/system.rs");
