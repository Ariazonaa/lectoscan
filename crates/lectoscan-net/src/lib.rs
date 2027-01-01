//! Network side of Lectoscan: control and scan channels, identity, and a fake scanner for tests.

mod error;
#[cfg(feature = "fake")]
pub mod fake;
mod find;
pub mod host;
mod identity;
pub mod ix1300;
pub mod ix2500;
pub mod ix500;
pub mod lan;
mod pair;
mod session;
mod stop;
mod transport;
mod watch;

pub use error::{Error, Step};
pub use find::{Found, MAX_REPLIES, discover, find_scanners, merge};
pub use identity::{HOST_PORT, Identity};
pub use ix2500::{Known, Paired, Trust};
pub use lectoscan_proto::network_folder::{NetworkFolder, parse_address};
pub use lectoscan_proto::scsi::{Counters, Inquiry};
pub use lectoscan_proto::users::{PanelProfile, SelectedProfile, panel_prof_id};
pub use lectoscan_proto::{Model, ScanMode, ScanSettings};
pub use pair::{
    PairReport, pair, pair_with_profiles, read_users, rename_user, selected_profile, write_profiles,
};
pub use session::{MAX_PAGE_BYTES, MAX_SHEETS, Page, Session, Trigger, model_at};
pub use stop::Stop;
pub use transport::{Endpoint, ScanChannel, control, reachable};
pub use watch::{DEFAULT_POLL, wait_for_button};
