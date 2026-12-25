//! Предохранительный шлюз (safety gate) и kill switch.

pub mod acting;
pub mod gate;
pub mod killswitch;

pub use gate::{SafetyGate, Verdict};
pub use killswitch::KillSwitch;
