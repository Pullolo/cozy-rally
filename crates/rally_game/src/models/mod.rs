//! Procedural low-poly models (cars, wheels, props). Everything is built from code.
mod car;
pub mod dressing;
pub mod hull;
pub mod parts;
mod props;

#[allow(unused_imports)]
pub use car::{car_model, wheel_mesh, CarModel};
#[allow(unused_imports)]
pub use props::{add_prop, catalogue_kinds, christmas_lights, christmas_star, far_palm, PAROL_STAR};

/// Car paint palette (players can pick)
pub const PAINTS: [[f32; 3]; 9] = [
    [0.95, 0.45, 0.40],
    [0.35, 0.62, 0.95],
    [0.98, 0.80, 0.30],
    [0.45, 0.75, 0.48],
    [0.75, 0.52, 0.90],
    [0.98, 0.62, 0.30],
    [0.95, 0.95, 0.92],
    [0.30, 0.78, 0.80],
    [0.98, 0.50, 0.70],
];

/// Index of the pink paint in [`PAINTS`] (Blossom's signature colour)
#[allow(dead_code)]
pub const PAINT_PINK: usize = 8;

