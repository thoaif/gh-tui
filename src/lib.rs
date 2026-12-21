//! Pull request review management for one GitHub repository.
//!
//! The modules keep three kinds of content apart: [`model`] is what GitHub says, read by
//! [`github`]; [`rules`] is what this program works out from it; and [`records`] is what
//! a person or an agent found by reading. [`cache`] keeps what [`github`] read last, for
//! the next start. [`plugins`] runs the programs that add keys and marks. [`nvim`] embeds
//! Neovim and keeps the screen it draws. [`ui`] is the only module that draws.

pub mod cache;
pub mod computed;
pub mod config;
pub(crate) mod diff;
pub mod fields;
pub mod filter;
pub mod github;
pub mod model;
pub mod nvim;
pub mod plugins;
pub mod records;
pub mod rules;
pub mod stored;
pub mod suggest;
pub mod todo;
pub mod ui;
pub mod units;
pub mod views;
pub mod worker;
