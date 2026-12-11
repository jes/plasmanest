pub mod cam;
pub mod geometry;
pub mod import;
pub mod model;
pub mod nesting;
pub mod presets;
pub mod settings;

pub const BUILD_INFO: &str = concat!(
    env!("PLASMANEST_GIT_REVISION"),
    " built ",
    env!("PLASMANEST_BUILD_TIME")
);
