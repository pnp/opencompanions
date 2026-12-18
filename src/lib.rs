#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "ask")]
pub mod ask;
pub mod auth;
pub mod availability;
pub mod cache;
pub mod calendar;
pub mod calendar_categories;
pub mod calendar_grid;
mod calendar_links;
pub mod codec;
pub mod files;
#[cfg(feature = "workiq")]
pub mod files_smart;
pub mod geometry;
pub mod graph;
pub mod graph_headers;
pub mod json;
pub mod list;
pub mod motion;
pub mod organization;
pub mod people;
pub mod persona;
pub mod photo_keys;
pub mod photos;
pub mod platform;
pub mod presence;
pub mod share;
pub mod status;
pub mod sync;
pub mod text;
pub mod token;
pub mod url;
#[cfg(feature = "workiq")]
pub mod workiq;
