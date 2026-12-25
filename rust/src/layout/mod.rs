//! Módulo de layout: modelo, validador y carga/guardado de perfiles.

pub mod loader;
pub mod model;
pub mod schema;

#[cfg(test)]
mod tests_schema;

#[cfg(test)]
mod tests_loader;

#[cfg(test)]
mod tests_vitals;
