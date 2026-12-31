//! Add-ons for the models: skills, and the servers of the Model Context Protocol. Everything here knows files, processes
//! and the network, and nothing of chats: the Agent (agent/src/addons.rs) offers it to a model and runs what it calls.
//!
//! opencode (https://github.com/anomalyco/opencode) is the reference for what is found, offered and answered. The parts
//! that follow its source name the file they follow. Its license is in LICENSE-opencode.
pub mod mcp;
pub mod skills;
pub mod store;
