#![allow(dead_code)]
#[path="kernel/src/geometry.rs"] mod geometry;
mod display {
    pub use crate::geometry::{Point, Rect, Size};
    mod theme { include!("kernel/src/display/theme.rs"); }
    pub use theme::Color;
    mod framebuffer { include!("kernel/src/display/framebuffer.rs"); }
}
