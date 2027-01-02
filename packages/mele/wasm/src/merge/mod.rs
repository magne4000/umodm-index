//! Merges into the Legendary Edition's packages.

pub mod apply;
pub mod binary;
mod bytecode;
pub mod config;
pub mod emails;
pub mod extra;
pub mod global_shaders;
pub mod known;
pub mod m3m;
pub mod object;
pub mod oodle;
pub mod package;
pub mod plots;
pub mod port;
pub mod props;
pub mod script;
mod shaders;
pub mod shared;
pub mod squad;
pub mod tables;
pub mod texts;
pub mod textures;
pub mod transform;
pub mod types;

#[cfg(test)]
mod made_up;
#[cfg(test)]
mod real_texts;
#[cfg(test)]
pub mod tests;
