//! Everything that talks to the operating system lives below this module.
//! `unsafe` is confined to `platform` (and the ETW/NVML collectors built on it).
pub mod windows;
