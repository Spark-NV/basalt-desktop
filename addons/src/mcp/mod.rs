//! MCP servers: programs that offer a model tools. How they are set up (`config`), started (`stdio`), spoken to
//! (`client`) and kept (`servers`), and what of them a model gets (`tools`).
pub mod client;
pub mod config;
pub mod oauth;
pub mod prompts;
pub mod servers;
pub mod stdio;
pub mod tools;
pub mod web;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod oauth_tests;
#[cfg(test)]
mod web_tests;
