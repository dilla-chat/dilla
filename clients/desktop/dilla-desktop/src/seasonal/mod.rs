//! The seasonal calendar, shared by seasonal sounds and seasonal effects (seasonal sounds spec S6, S15): which holiday a
//! local date falls in, the one-holiday switch rule and whether a holiday's toast is due. Every module here is pure: no
//! clock, no I/O, no gpui. The date seam (S13) joins them later.

pub mod announce;
pub mod calendar;
pub mod switch;
