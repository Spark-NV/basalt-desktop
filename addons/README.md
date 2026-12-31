# Add-ons

Skills, MCP servers and web pages for the models of Basalt Desktop. The engine is this crate; the Agent offers it to a
model (`agent/src/addons.rs`, `commands.rs`, `mcp.rs`, `served.rs`, `webpage.rs`), and the app shows it on the
Add-ons page (`desktop/src/addons.rs`, `mcp.rs`, `ui/addons_view.rs`, `ui/mcp_view.rs`).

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

A server is a program that speaks MCP over its standard input and output, or it is on the web and speaks Streamable
HTTP. The client is in `src/mcp`:

- `config.rs` reads what is pasted: a web address, a command, opencode's `mcp`, or the `mcpServers` other apps use
- `stdio.rs` starts the program and ends it with everything it started
- `web.rs` sends the messages to a server on the web: sessions, streams, and headers for marked arguments
- `oauth.rs` signs in to one: it finds where, registers Basalt, waits for the browser, and renews the token
- `client.rs` speaks the protocol: revision 2026-07-28, and with older servers 2025-11-25 back to 2024-10-07
- `servers.rs` keeps the servers running, starts one again when it ended, and remembers its tools in `mcp-tools.json`
- `tools.rs` is what a model gets: names, descriptions, instructions, and the text of an answer
- `prompts.rs` is what the user starts as `/server:prompt`, with the words after it as the arguments in their order
- `../skills/served.rs` is the skills of a server, called `server:skill`

The skills of a server come with it when it is on. A model is told of them like of any other, and reads their files at
`skill://server:skill/file`. A file counts only when its size and digest are those the server listed. A skill that does
not list its files is left out.

What Basalt does its own way:

- A server is off until the user switches it on, after the page showed the command it runs. Servers of opencode,
  Claude Code and projects are offered on the page and copied when they are added, so a project cannot change one.
- A tool asks before it runs, unless it is always allowed or the chat is in Auto. In Plan only a tool that is always
  allowed and says it changes nothing runs by itself.
- With the internet blocked a program runs without a network, and of the servers on the web only one on this computer is
  used.
- Basalt never opens the browser by itself: a server that wants a sign-in shows it on the page.
- A server that sends a tool call back for a sign-in, or answers it with an error, is not called a second time.
- A question of a server shows as cards, one for each field.
- One picture of an answer goes to the model; the others are saved as files.

opencode's Code Mode, and servers that only speak the old HTTP with SSE are left out.

## Web pages

`src/web` reads one page for a model and makes Markdown of it, without menus and scripts. It is off until the user
switches it on, asks before it reads a new site, and is gone while the internet is blocked. A site cannot lead it into
the user's own network. It does not search the web.

## What is kept

The state is `addons.json` in the Agent's data folder. It holds the settings of servers, which may be keys, and only
the user can read it. The sign-ins are in `mcp-logins.json`, which only the user can read either.
