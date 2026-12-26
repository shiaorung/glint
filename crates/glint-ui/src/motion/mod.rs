//! Motion primitives: closed-form springs, eased tweens, the glint
//! pass and the scheduler. Every value is a function of a timestamp, so motion is
//! identical at any refresh rate and exact under the fake clock.

pub mod changes;
pub mod glint;
pub mod presence;
pub mod scheduler;
pub mod spring;
pub mod tween;

pub use changes::Changes;
pub use glint::{Glint, GlintKind, GlintSample};
pub use presence::{Level, Way};
pub use scheduler::{Frame, Scheduler};
pub use spring::{Rest, Spring};
pub use tween::{Tween, bell};
