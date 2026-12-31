# Consult

Asks models outside this computer about bugs, features and plans. The local model reads the project, picks what is sent,
checks every answer in the code and does the work. This crate holds what does not depend on a chat; the Agent runs a
consultation in one (`agent/src/consult`), and the app has the button, the popup, the cards and the part of the Add-ons
page (`desktop/src/consult.rs`, and `consult_popup.rs` and `consult_view.rs` in `ui`).

The workflows and roles are written after those of [PAL](https://github.com/BeehiveInnovations/pal-mcp-server), which is
under the Apache License 2.0, kept in `LICENSE-pal`.

- `workflows.rs`: what one can consult about, as data: what the models are told, their usual roles, what is sent, and
  what the local model does with the answers
- `roles.rs` and `roles/`: who a model is asked to be
- `store.rs`: the key, the sign-in, the picked models, the limits, own roles and groups, and what was spent, in a file that only the
  user can read
- `catalog.rs` and `budget.rs`: prices, and how long each answer may be so that a consultation stays below its limit
- `pack.rs`: the files as they are sent; files that git ignores or that look like secrets stay out
- `connect.rs`: the requests to OpenRouter
- `providers.rs`: who runs a model of OpenRouter, and which of them the user wants
- `chatgpt.rs`: signing in with ChatGPT and asking models on the user's plan

## Connections

- OpenRouter: a key, paid by use. For each model the user leaves the provider to OpenRouter, asks for the cheapest or
  the fastest, or picks one, which is then the only one asked. "Private providers only" sends
  `data_collection: deny` with every request.
- ChatGPT: OpenAI's [Sign in with ChatGPT](https://developers.openai.com/siwc/token-sharing-open-source) for open source
  apps. The browser comes back to a port of 127.0.0.1, so it has to run on the computer of the Agent. What is asked
  counts on the user's plan and costs no dollars; nothing is stored at OpenAI by the request (`store: false`).
  How hard each model thinks can be chosen among the levels that the account's list names for it.

## One consultation

1. The app sends a message with an order: the workflow, who is asked in which role, and the files if the user chose them.
2. Without files, a subagent of the local model looks at the project and names them.
3. A card shows who is asked, every file, the words and the cost. Nothing leaves before the user presses Send.
4. The models answer at the same time, or one after another with the answers before their own. One that fails is shown,
   and the others go on.
5. The local model gets the answers as the result of a `consult` tool call and goes on. It can ask again with that tool,
   and another card shows.

"Go on from what they were asked before" sends each model its earlier questions and answers in this chat again.

## Handing a job over

The local model asks the user until the job is clear and writes a brief: the goal, checks that show it is done, and what
it leaves alone. After one approval it asks the models without a card, edits files, runs the checks and reports. It stops
at the spending limit, when a check fails for the third time, and for anything outside the brief. Commands follow the
rules of the project. A reply that ends while checks are open is sent on.

## What always holds

- No key, no consultation. A key is never shown again, and never sent anywhere but to its provider.
- "Block internet" stops everything here.
- A key in the question keeps it from being sent.
- One limit holds for each consultation and one for each month. The cost shown afterwards is what the provider charged.
