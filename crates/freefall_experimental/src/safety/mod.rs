//! Предохранительный шлюз (safety gate) и kill switch.

pub mod gate;
pub mod acting;
pub mod killswitch;

pub use gate::{SafetyGate, Verdict};
pub use killswitch::KillSwitch;