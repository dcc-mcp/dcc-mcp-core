//! DCC-specific extensions and boundary checks for the RMCP transport.

mod param_headers;
pub(crate) mod tasks;

pub use param_headers::parameter_header_error;

#[cfg(test)]
mod providers_tests;
#[cfg(test)]
mod service;
#[cfg(test)]
mod skills_tests;
