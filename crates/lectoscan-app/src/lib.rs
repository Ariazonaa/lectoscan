//! What the Lectoscan app does, without any window: settings, scanner connection, scanning,
//! page handling and saving PDFs. The Tauri app only calls into this crate.

pub mod after_save;
pub mod backup;
pub mod core;
pub mod diag;
pub mod extract;
pub mod feeder;
pub mod files;
pub mod glass;
pub mod history;
pub mod hotkey;
pub mod i18n;
pub mod launch_agent;
pub mod legacy;
pub mod messages;
pub mod outbox;
pub mod panel;
pub mod paperless;
pub mod pdf_text;
pub mod profiles;
pub mod push;
pub mod raw_scans;
pub mod rescue;
pub mod scanner_folders;
pub mod scansnap_home;
pub mod scansnap_profiles;
pub mod secrets;
pub mod settings;
pub mod split;
pub mod text_models;
pub mod update_backup;
pub use lectoscan_sane as sane;
pub use lectoscan_usb::link as usb;
pub mod s3;
pub mod webdav;
