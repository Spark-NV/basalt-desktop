//! Consult: models outside this computer give their view, and the local model works with it. This crate knows the
//! connections, the prices, the roles, the workflows and which files may be sent. It knows nothing of chats: the Agent
//! (agent/src/consult.rs) runs a consultation in one.
//!
//! The roles follow the system prompts of PAL MCP (https://github.com/BeehiveInnovations/pal-mcp-server), shortened and
//! changed for Basalt. Its license is in LICENSE-pal.
pub mod budget;
pub mod catalog;
pub mod chatgpt;
pub mod connect;
pub mod pack;
pub mod providers;
pub mod roles;
pub mod store;
pub mod workflows;
