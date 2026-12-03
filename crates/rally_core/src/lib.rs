//! Cozy Rally core: headless simulation (physics, track generation, race rules, AI,
//! network protocol). No rendering or platform dependencies.
pub mod ai;
pub mod biome;
pub mod conditions;
pub mod corridor;
pub mod campaign;
pub mod championship;
pub mod coast;
pub mod circuits;
pub mod campaign_run;
pub mod ghost;
pub mod input;
pub mod layout;
pub mod noise;
pub mod pacenotes;
pub mod race;
pub mod racing_line;
pub mod rng;
pub mod special;
pub mod surface;
pub mod surfacemap;
pub mod terrain;
pub mod track;
pub mod vehicle;
pub mod weather;
pub mod world;

pub use glam;
