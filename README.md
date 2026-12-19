# Sparca

**S**elf-hosted **P**latform for **A**synchronously **R**unning **C**loud **A**gents

Run coding agents on your own Linux machines. Start a task in your browser, follow the work from another device, and review the diff before the agent pushes a branch.

![Sparca in light and dark modes: a bookmark search task beside the proposed code changes and push approval](assets/sparca.png)

## What you can do

- **Work on several tasks at once.** Give each session its own workspace and branches. Follow subtasks in the sidebar and open any agent’s conversation.
- **Set up a project once.** Let Pi configure and test an environment for one or more repositories, then reuse it locally or on a remote machine over SSH.
- **Review changes in context.** Inspect diffs and commit history alongside the conversation. Choose which actions need approval per repository, then approve, request revisions, or reject a proposed push or pull request.
- **Choose your tools.** Switch models, connect MCP servers, and add skills. Use **Insights** to compare token usage and costs across providers.

## Get started

On Linux, install stable Rust, Node.js 22.19 or later, and rootless Podman. Each machine running agents needs writable Btrfs storage for the workspace cache. Use a Btrfs-backed Podman volume store or select a Btrfs directory in **Settings → Devices**.

From the repository root, sign in to OpenAI and start the server:

```sh
npm ci
npx pi auth login openai
npm run build
cargo run --release
```

In a second terminal, run `cargo run --release -- pair` from the same directory. Open [localhost:3030](http://127.0.0.1:3030), name your browser, and enter the single-use code within five minutes.

Choose **New session → Set up with Pi**, name the environment, and add your repositories. Ask Pi to install dependencies and run the project’s tests. Review and save the environment, then select it in a new session and describe your first task.

Each instance is for one owner. Every paired browser has full workspace access. Manage access in **Settings → Clients**.

<details>
<summary>Remote access and SSH devices</summary>

Keep `SPARCA_HOME` (default `.sparca`) private and outside `frontend/dist`. For remote browser access, use a TLS reverse proxy that preserves `Host` and supports WebSockets to `SPARCA_BIND` (default `127.0.0.1:3030`).

To run agents on another machine, run `systemctl --user enable --now podman.socket` there. In **Settings → Devices**, enter the socket path, the verified host public key, and a dedicated unencrypted SSH identity.

</details>

## Development

- **Run:** `cargo run`, `cargo run -- pair`, `npm run dev`
- **Test:** `cargo test`, `cargo test environment_trial -- --ignored` (Podman on Btrfs)
- **Build:** `npm run build`
- **Format:** `cargo fmt`, `npm run format`
