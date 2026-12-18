//! The `ferry` command line and the headless daemon that serves it.
//! The daemon is the same `Manager` + `ferry-ipc` server the desktop app will host.
pub mod daemon;
pub mod format;
