//! Add-ons for the models: skills, the servers of the Model Context Protocol, the plugins of opencode, and web pages.
//! Everything here knows files, processes and the network, and nothing of chats: the Agent (agent/src/addons.rs) offers it
//! to a model and runs what it calls.
//!
//! opencode (https://github.com/anomalyco/opencode) is the reference for what is found, offered and answered. The parts
//! that follow its source name the file they follow. Its license is in LICENSE-opencode.
pub mod mcp;
pub mod plugins;
pub mod skills;
pub mod store;
pub mod web;
