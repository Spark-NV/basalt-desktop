# Add-ons

Skills and MCP servers for the models of Basalt Desktop. The engine is this crate; the Agent offers it to a model
(`agent/src/addons.rs`, `agent/src/mcp.rs`), and the app shows it on the Add-ons page (`desktop/src/addons.rs`,
`desktop/src/mcp.rs`, `desktop/src/ui/addons_view.rs`, `desktop/src/ui/mcp_view.rs`).

[opencode](https://github.com/anomalyco/opencode) is the reference: what is found, how it is offered to the model and
what a call answers follow its source, written here in Rust. Each file names the part it follows, and its tests carry
opencode's cases. opencode is under the MIT license, kept in `LICENSE-opencode`.

## Skills

A skill is a folder with a `SKILL.md`: a YAML header with `name` and `description`, then the instructions. Basalt looks
in these places, and of two skills with one name the later place wins:

1. `~/.claude/skills`, then `.claude/skills` of the project and the folders above it
2. `~/.agents/skills`, then `.agents/skills` likewise
3. `~/.config/opencode/skill` and `skills`, then `.opencode/skill` and `skills` likewise
4. `skills` in the Agent's data folder
5. the folders and web addresses added on the page

A web address serves an `index.json`: `{"skills": [{"name", "version", "files": [...]}]}`.

What Basalt does its own way:

- A skill is off until the user switches it on. The switch belongs to the file, so a project cannot replace a skill that
  is on with one of the same name.
- Skills from the web are fetched when they are added and with "Check for updates", never by themselves.
- A message that starts with `/name` takes that skill along.
- A model reads the files of the skills that are on, and no others outside its folder.

## MCP servers

A local server is a program that speaks MCP over its standard input and output. The client is in `src/mcp`:

- `config.rs` reads what is pasted: a command, opencode's `mcp`, or the `mcpServers` other apps use
- `stdio.rs` starts the program and ends it with everything it started
- `client.rs` speaks the protocol: revision 2026-07-28, and with older servers 2025-11-25 back to 2024-10-07
- `servers.rs` keeps the servers running, starts one again when it ended, and remembers its tools in `mcp-tools.json`
- `tools.rs` is what a model gets: names, descriptions, instructions, and the text of an answer

What Basalt does its own way:

- A server is off until the user switches it on, after the page showed the command it runs. Servers of opencode,
  Claude Code and projects are offered on the page and copied when they are added, so a project cannot change one.
- A tool asks before it runs, unless it is always allowed or the chat is in Auto. In Plan only a tool that is always
  allowed and says it changes nothing runs by itself.
- With the internet blocked a server runs without a network.
- A question of a server shows as cards, one for each field.
- One picture of an answer goes to the model; the others are saved as files.

Prompts of servers and opencode's Code Mode are left out.

The state is `addons.json` in the Agent's data folder. It holds the settings of servers, which may be keys, and only
the user can read it.
