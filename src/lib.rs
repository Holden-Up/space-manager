//! Space Manager: scan a drive, sort what's there by how safe it is to remove,
//! and free space only through uninstallers or the Recycle Bin.

pub mod format;
pub mod actions;
pub mod apps;
pub mod classify;
pub mod cli;
pub mod env;
pub mod safety;
pub mod scan;
pub mod ui;
pub mod model;
pub mod paths;
