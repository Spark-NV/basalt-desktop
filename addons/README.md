# Add-ons

Skills for the models of Basalt Desktop. The engine is this crate; the Agent offers it to a model
(`agent/src/addons.rs`), and the app shows it on the Add-ons page (`desktop/src/addons.rs`,
`desktop/src/ui/addons_view.rs`).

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

The state is `addons.json` in the Agent's data folder.
