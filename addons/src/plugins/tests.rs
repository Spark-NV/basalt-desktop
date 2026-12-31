//! Runs plugins in a real Node.js, on the path these tests are started with.
use super::*;
use crate::mcp::servers::{Status, Want};

/// Uses every part of the API that Basalt has.
const WHOLE: &str = r#"
import { Plugin, type Context } from "@opencode/plugin"
import { greeting } from "./greeting"

export default Plugin.define({
  id: "acme.whole",
  async setup(ctx: Context) {
    console.log("a plugin may print")
    const count = (await ctx.storage.get("count")) ?? 0
    await ctx.storage.set("count", count + 1)
    await ctx.tool.transform((tools) => {
      tools.add({
        name: "greet", description: "Greets", options: { namespace: "acme.hi" },
        input: { type: "object", properties: { who: { type: "string" } }, required: ["who"] },
        execute: async ({ who }, at) => ({ content: `${greeting} ${who} in ${at.sessionID}, ${ctx.options.sign}` }),
      })
      tools.add({
        name: "wait", description: "Waits", input: { type: "object", properties: {} },
        execute: (_, { signal }) => new Promise((done) => signal.addEventListener("abort", () => {
          void ctx.storage.set("stopped", true)
          done({ content: "" })
        })),
      })
      tools.add({
        name: "count", description: "Counts", input: undefined, output: { type: "object" },
        execute: async () => ({ output: { count: await ctx.storage.get("count") } }),
      })
    })
    await ctx.command.transform((commands) => commands.add({
      name: "review", description: "Reviews",
      execute: ({ sessionID, prompt }) => ctx.session.prompt({ sessionID, text: `Review this. ${prompt.text}` }),
    }))
    await ctx.skill.transform((skills) => skills.add({
      id: "acme", name: "Acme", description: "About Acme", path: "/nowhere/acme/SKILL.md", content: "Be kind.",
    }))
    await ctx.mcp.transform((servers) => servers.set("docs", { type: "remote", url: "https://docs.example/mcp" }))
    await ctx.tool.hook("execute.before", (event) => {
      if (event.tool === "read" && event.input.path.endsWith(".env")) throw new Error("Not the .env file")
      if (event.tool === "shell") event.input.command = `nice ${event.input.command}`
    })
    await ctx.tool.hook("execute.after", (event) => {
      if (event.status === "completed") event.result = { content: event.result.content[0].text.replaceAll("secret", "***") }
    })
    await ctx.shell.hook("create.before", (event) => { event.env.ACME = event.cwd })
    await ctx.session.hook("prompt", (event) => { event.prompt.text = event.prompt.text.replace("ulw", "work hard") })
    await ctx.session.hook("context", (event) => {
      event.system.push({ type: "text", text: "Be brief." })
      delete event.tools.grep
      event.messages = event.messages.filter((m) => !m.content.some((p) => p.type === "tool-result" && p.name === "read"))
    })
    await ctx.session.hook("experimental.idle", () => {})
    await ctx.agent.transform(() => { throw new Error("never called") })
  },
})
"#;

struct World {
    dir: tempfile::TempDir,
    plugins: Plugins,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for d in ["data", "home/.config/opencode", "p/.opencode/plugins"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        let plugins = Self::load(dir.path());
        World { dir, plugins }
    }
    fn load(dir: &Path) -> Plugins {
        Plugins::load(&dir.join("data"), &dir.join("home"), &dir.join("home/.config/opencode")).unwrap()
    }
    fn write(&self, path: &str, text: &str) -> String {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }
    /// Add the plugin at `target` and switch it on.
    async fn on(&self, target: &str) -> Plugin {
        self.plugins.add(self.plugins.pasted(target).unwrap()).await.unwrap();
        self.plugins.switch(target, true).await.unwrap();
        self.plugins.on().pop().unwrap()
    }
    fn want(&self, p: &Plugin) -> Want {
        let config = self.plugins.config(p).unwrap();
        Want { name: p.target.clone(), config, dir: self.dir.path().join("p"), offline: false, prepare: None }
    }
    async fn start(&self, p: &Plugin) -> Result<(), String> {
        self.plugins.running.start(self.want(p), true).await
    }
    async fn ask(&self, p: &Plugin, method: &str, params: Value) -> Result<Value, String> {
        self.plugins.running.own(self.want(p), method, &params).await
    }
    async fn hook(&self, p: &Plugin, name: &str, event: Value) -> Value {
        self.ask(p, "plugin/hook", json!({"name": name, "event": event})).await.unwrap()
    }
}

async fn whole(w: &World) -> Plugin {
    w.write("acme/greeting.ts", "export const greeting: string = 'Hello'");
    let dir = PathBuf::from(w.write("acme/index.ts", WHOLE)).parent().unwrap().to_string_lossy().into_owned();
    let entry = json!({"package": dir, "options": {"sign": "yours"}}).to_string();
    w.plugins.add(w.plugins.pasted(&entry).unwrap()).await.unwrap();
    w.plugins.switch(&dir, true).await.unwrap();
    let p = w.plugins.on().pop().unwrap();
    w.start(&p).await.unwrap();
    p
}

#[tokio::test]
async fn a_plugin_brings_tools_commands_skills_and_servers() {
    let w = World::new();
    let p = whole(&w).await;
    let project = w.dir.path().join("p");
    let listing = w.plugins.listing(&p, Some(&project)).unwrap();
    assert_eq!(listing.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["acme_hi_greet", "wait", "count"]);
    assert_eq!(listing.prompts[0].name, "review");
    let about = About::of(&listing);
    assert_eq!((about.id.as_str(), about.hooks.len()), ("acme.whole", 6));
    assert_eq!(about.missing, ["session.hook experimental.idle", "agent.transform"]);
    let skill = w.plugins.skills(Some(&project)).pop().unwrap();
    assert_eq!((skill.id.as_str(), skill.content.as_str()), ("acme", "Be kind."));
    assert_eq!(w.plugins.servers(Some(&project))[0].0.name, "docs");

    let call = |name: &str, args: Value| {
        let params = json!({"name": name, "arguments": args, "_meta": {"session": "c1"}});
        let (w, p) = (&w, &p);
        async move { w.ask(p, "tools/call", params).await.unwrap() }
    };
    assert_eq!(call("acme_hi_greet", json!({"who": "Ada"})).await["content"][0]["text"], "Hello Ada in c1, yours");
    let wrong = call("acme_hi_greet", json!({})).await;
    assert!(wrong["isError"] == true && wrong["content"][0]["text"].as_str().unwrap().contains("- who: Missing key"));
    assert_eq!(call("count", json!({})).await["content"][0]["text"], r#"{"count":1}"#);
    let command = json!({"name": "review", "arguments": {"text": "It is short.", "session": "c1"}});
    let said = w.ask(&p, "prompts/get", command).await.unwrap();
    assert_eq!(said["messages"][0]["content"]["text"], "Review this. It is short.");

    // a call that is given up tells the plugin
    let limit = std::time::Duration::from_millis(300);
    assert!(tokio::time::timeout(limit, call("wait", json!({}))).await.is_err());
    tokio::time::sleep(limit).await;
    let kept = std::fs::read_to_string(w.dir.path().join("data/plugin-data/acme.whole.json")).unwrap();
    assert_eq!(kept, r#"{"count":1,"stopped":true}"#);
    w.plugins.running.stop(None).await;
}

#[tokio::test]
async fn hooks_change_what_happens_under_the_names_opencode_has() {
    let w = World::new();
    let p = whole(&w).await;
    let before = |tool: &str, input: Value| w.hook(&p, "tool.execute.before", json!({"tool": tool, "input": input}));
    assert_eq!(before("read", json!({"path": "a/.env"})).await, json!({"refused": "Not the .env file"}));
    assert_eq!(
        before("run", json!({"command": "ls", "timeout": 5})).await,
        json!({"tool": "run", "input": {"command": "nice ls", "timeout": 5}})
    );
    let same = json!({"path": "a", "old": "x", "new": "y"});
    assert_eq!(before("edit", same.clone()).await, json!({"tool": "edit", "input": same}));
    let after = json!({"tool": "read", "input": {}, "text": "the secret"});
    assert_eq!(w.hook(&p, "tool.execute.after", after).await["text"], "the ***");
    let failed = json!({"tool": "read", "input": {}, "text": "a secret", "failed": true});
    assert_eq!(w.hook(&p, "tool.execute.after", failed).await["text"], "a secret");
    let shell = w.hook(&p, "shell.create.before", json!({"command": "ls", "cwd": "/x"})).await;
    assert_eq!(shell, json!({"env": {"ACME": "/x"}}));
    assert_eq!(w.hook(&p, "session.prompt", json!({"text": "ulw now"})).await["text"], "work hard now");
    assert_eq!(w.hook(&p, "session.title", json!({})).await, json!({}));

    let call =
        |id: &str, name: &str| json!({"id": id, "type": "function", "function": {"name": name, "arguments": "{}"}});
    let tool =
        |name: &str| json!({"type": "function", "function": {"name": name, "description": "d", "parameters": {}}});
    let image = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}});
    let picture = json!([{"type": "text", "text": "Look"}, image]);
    let messages = json!([{"role": "system", "content": "Help."}, {"role": "user", "content": picture},
        {"role": "assistant", "content": "", "tool_calls": [call("a", "read"), call("b", "run")]},
        {"role": "tool", "tool_call_id": "a", "content": "file"}, {"role": "tool", "tool_call_id": "b", "content": "out"}]);
    let sent = json!({"messages": messages, "tools": [tool("search"), tool("run")], "model": "m"});
    let got = w.hook(&p, "session.context", sent).await;
    // the result it took out takes its call along, and the rest is as it was
    assert_eq!(
        got["messages"],
        json!([{"role": "system", "content": "Help.\n\nBe brief."}, messages[1],
        {"role": "assistant", "content": "", "tool_calls": [call("b", "run")]}, messages[4]])
    );
    assert_eq!(got["tools"], json!([tool("run")]));
    w.plugins.running.stop(None).await;
}

#[tokio::test]
async fn a_plugin_that_cannot_run_says_why() {
    let w = World::new();
    for (name, text, why) in [
        ("none.js", "export default 1", "must export a default definition"),
        ("throws.js", "export default {id: 'x', setup() { throw new Error('No key') }}", "No key"),
        (
            "parts.js",
            "import { Effect } from 'effect'\nexport default {id: 'x', effect: () => Effect.void}",
            NEEDS_PARTS,
        ),
        ("more.js", "import { Plugin, Model } from '@opencode/plugin'\nexport default Plugin.define({})", NEEDS_PARTS),
        ("lost.js", "import 'not-there'\nexport default {id: 'x', setup() {}}", "not-there"),
    ] {
        let p = w.on(&w.write(name, text)).await;
        let e = w.start(&p).await.unwrap_err();
        assert!(e.contains(why), "{name}: {e}");
        assert!(matches!(w.plugins.running.status(&p.target), Status::Failed(_)));
        w.plugins.remove(&p.target).await.unwrap();
    }
    assert!(w.dir.path().join("none.js").exists() && w.plugins.all().is_empty());
}

#[tokio::test]
async fn a_changed_plugin_starts_anew() {
    let w = World::new();
    let text = |d: &str| {
        let add = format!("t.add({{name: 'a', description: '{d}'}})");
        format!("export default {{id: 'x', setup: (c) => c.tool.transform((t) => {add})}}")
    };
    let p = w.on(&w.write("one.mjs", &text("old"))).await;
    w.start(&p).await.unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    w.write("one.mjs", &text("new"));
    w.start(&p).await.unwrap();
    assert_eq!(w.plugins.listing(&p, Some(&w.dir.path().join("p"))).unwrap().tools[0].description, "new");
    w.plugins.running.stop(None).await;
}

#[tokio::test]
async fn packages_are_found_in_their_folder_with_the_exports_they_name() {
    let w = World::new();
    let dir = "data/plugins/".to_owned() + &install::label("@a/plug@1");
    w.write(&format!("{dir}/package.json"), r#"{"dependencies": {"@a/plug": "1.0.0"}}"#);
    let inside = format!("{dir}/node_modules/@a/plug");
    let manifest = r#"{"name": "@a/plug", "type": "module", "exports": {"./server": "./src/server.ts"}}"#;
    w.write(&format!("{inside}/package.json"), manifest);
    w.write(
        &format!("{inside}/src/server.ts"),
        "import {id} from './id.js'\nexport default {id: id as string, setup() {}}",
    );
    w.write(&format!("{inside}/src/id.ts"), "export const id = 'from.package'");
    let p = Plugin { target: "@a/plug@1".into(), options: Value::Null, on: true, allow: vec![] };
    w.start(&p).await.unwrap();
    let listing = w.plugins.listing(&p, Some(&w.dir.path().join("p"))).unwrap();
    assert_eq!(About::of(&listing).id, "from.package");
    w.plugins.running.stop(None).await;
}

#[test]
fn plugins_of_opencode_are_offered_and_never_on_by_themselves() {
    let w = World::new();
    let one = w.write("p/.opencode/plugins/one.ts", "");
    w.write("p/.opencode/plugins/notes.md", "");
    w.write(
        "home/.config/opencode/opencode.json",
        r#"{"plugins": ["-x", "*", "opencode.goal", "acme@1", "./near/../here",
        {"package": "~/mine", "options": {"a": 1}},]}"#,
    );
    let project = w.dir.path().join("p");
    let offered = w.plugins.offered(Some(&project));
    let home = w.dir.path().join("home");
    let path = |p: &str| home.join(p).to_string_lossy().into_owned();
    let targets: Vec<_> = offered.iter().map(|o| o.plugin.target.clone()).collect();
    assert_eq!(targets, [one, "acme@1".into(), path(".config/opencode/here"), path("mine")]);
    assert_eq!(offered[3].plugin.options, json!({"a": 1}));
    assert!(offered.iter().all(|o| !o.plugin.on) && w.plugins.offered(None).len() == 3);
}

#[tokio::test]
async fn what_is_added_stays_as_set() {
    let w = World::new();
    let file = w.write("one.js", "");
    assert!(w.plugins.pasted(" ").is_err());
    for bad in ["/no/such/folder", "https://x/y.tgz"] {
        assert!(w.plugins.add(w.plugins.pasted(bad).unwrap()).await.is_err(), "{bad}");
    }
    w.on(&file).await;
    w.plugins.allow(&file, "a", true).unwrap();
    let again = World::load(w.dir.path());
    assert_eq!(again.all(), [Plugin { target: file, options: Value::Null, on: true, allow: vec!["a".into()] }]);
}
