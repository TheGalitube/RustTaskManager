//! RustTaskManager: a native Windows task manager.
#![allow(non_upper_case_globals)] // Win32 constants in patterns
pub mod app;
pub mod bench;
pub mod collectors;
pub mod config;
pub mod core;
pub mod history;
pub mod integration;
pub mod platform;
pub mod services;
pub mod ui;
pub mod utils;
