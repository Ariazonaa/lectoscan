//! Lectoscan without a window, for a Raspberry Pi, a NAS or a container: the scanner's Scan button
//! scans with the profile chosen on its panel, and each scan is saved right away into the
//! profile's folder or sent to Paperless-ngx, with the same core as the desktop app
//! ([`lectoscan_app::core::Core`]).

pub mod after;
pub mod client;
pub mod config;
pub mod service;
pub mod web;
