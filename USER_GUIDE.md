# USER GUIDE - opencode-modded-rust

This guide is for day-to-day users. It covers startup, common commands, configuration, and troubleshooting.  
The product is named `opencode-modded-rust`. The CLI command is `opencode-modded-rust`.

**Use this project's binary.** If you have another OpenCode (e.g. npm/global) on your PATH, the shell may run that instead. From the **opencode-modded-rust repo root** use one of:

- **`./target/debug/opencode-modded-rust`** — after `cargo build -p opencode-cli`
- **`cargo run -p opencode-cli --`** — always uses this repo's version

Example: `./target/debug/opencode-modded-rust tui` or `cargo run -p opencode-cli -- tui`.  
In the commands below, `opencode-modded-rust` means this local binary (run from repo root).

## 1. Quick start

From the opencode-modded-rust repo root:

```bash
cargo run -p opencode-cli -- --help
```

Start TUI by default:

```bash
cargo run -p opencode-cli --
```

Same as:

```bash
cargo run -p opencode-cli -- tui
```

Single non-interactive run:

```bash
cargo run -p opencode-cli -- run "Summarise the current risks in this repo"
```

Start HTTP server:

```bash
cargo run -p opencode-cli -- serve --port 3000 --hostname 127.0.0.1
```

## 2. Common commands

Run these from the **opencode-modded-rust repo root**; use `./target/debug/opencode-modded-rust` or `cargo run -p opencode-cli --`.

### 2.1 Session management

```bash
./target/debug/opencode-modded-rust session list
./target/debug/opencode-modded-rust session list --format json
./target/debug/opencode-modded-rust session show <SESSION_ID>
./target/debug/opencode-modded-rust session delete <SESSION_ID>
```

### 2.2 Models and config

```bash
./target/debug/opencode-modded-rust models
./target/debug/opencode-modded-rust models --refresh --verbose
./target/debug/opencode-modded-rust config
```

### 2.3 Auth management

```bash
./target/debug/opencode-modded-rust auth list
./target/debug/opencode-modded-rust auth login --help
./target/debug/opencode-modded-rust auth logout --help
```

Note: For `auth login` / `auth logout` options, use the `--help` output.

### 2.4 MCP management

```bash
./target/debug/opencode-modded-rust mcp list
./target/debug/opencode-modded-rust mcp connect <NAME>
./target/debug/opencode-modded-rust mcp disconnect <NAME>
./target/debug/opencode-modded-rust mcp add --help
./target/debug/opencode-modded-rust mcp auth --help
```

If the local server is not at the default address:

```bash
./target/debug/opencode-modded-rust mcp --server http://127.0.0.1:3000 list
```

### 2.5 Debug commands

```bash
./target/debug/opencode-modded-rust debug paths
./target/debug/opencode-modded-rust debug config
./target/debug/opencode-modded-rust debug skill
./target/debug/opencode-modded-rust debug agent
```

## 3. TUI and Run common options

Show full options:

```bash
./target/debug/opencode-modded-rust tui --help
./target/debug/opencode-modded-rust run --help
```

Frequently used (both TUI and run):

- `-m, --model <MODEL>` – Set model
- `-c, --continue` – Continue the most recently exited session (running sessions are skipped)
- `-s, --session <SESSION>` – Continue specific session
- `--fork` – Fork session
- `--agent <AGENT>` – Set agent (default: `build`)
- `--port <PORT>` / `--hostname <HOSTNAME>` – Server address

Additional common options for `run`:

- `--format default|json`
- `-f, --file <FILE>`
- `--thinking`

## 4. Config file locations

The program merges config from multiple locations by priority (searching upward):

- `opencode.jsonc`
- `opencode.json`
- `.opencode/opencode.jsonc`
- `.opencode/opencode.json`

Global config default:

- `~/.config/opencode/opencode.jsonc` (or `.json`)

Recommendation: Start with a minimal project-level config, then add provider/mcp/agent/lsp as needed.

## 4.1 Authoritative provider setup path

For V1, `Settings > Provider` in the TUI is the authoritative setup flow for provider selection, model selection, auth visibility, and Ollama host visibility.

- Use `/settings` or `/provider` to open it.
- `opencode-go` (the fleet/product default) is listed alongside the other V1 providers; it authenticates from the stored OpenCode Go connection, and `OPENCODE_API_KEY` is its environment credential.
- Use `Enter` to save the highlighted provider/model selection back to config.
- A project `opencode.json{,c}` `model` outranks the product default. Leave `model` unset unless the workspace intentionally selects a different provider; a stale pin keeps sessions off `opencode-go/iceman-contributor-free`.
- When Ollama is highlighted, press `u` to edit the host from the same screen.
- Environment variables and direct config edits still work, but the screen will label them as overrides when they are winning.

See `docs/provider-setup.md` for the repo-local provider setup policy.

## 5. Using Claude (Anthropic) and testing a coding session

Claude is supported via the **anthropic** provider. You can run interactive coding in the TUI or a one-off task with `run`.

### 5.1 Set your API key

**Option A – Environment variable (easiest):**

```bash
export ANTHROPIC_API_KEY="sk-ant-your-key-here"
```

Get a key at [Anthropic Console](https://console.anthropic.com/).

**Option B – Config file:**

Create or edit `opencode.jsonc` in your project (or `~/.config/opencode/opencode.jsonc`):

```jsonc
{
  "model": "anthropic/claude-sonnet-4-20250514",
  "provider": {
    "anthropic": {
      "api_key": "sk-ant-your-key-here"
    }
  }
}
```

Do not commit real API keys; use env vars or a local config that’s in `.gitignore`.

### 5.2 Check that the provider is available

```bash
./target/debug/opencode-modded-rust auth list
./target/debug/opencode-modded-rust models --refresh
```

You should see `anthropic` and Claude models in the list.

### 5.3 Run a coding session

**Interactive TUI (recommended for coding):**

```bash
./target/debug/opencode-modded-rust tui -m anthropic/claude-sonnet-4-20250514
```

Or with default model from config:

```bash
./target/debug/opencode-modded-rust tui
```

In the TUI you can type prompts, use slash commands, and let the agent edit files and run tools.

**Single task (no TUI):**

```bash
./target/debug/opencode-modded-rust run "Add a unit test for the login function in src/auth.rs"
```

With a specific model:

```bash
./target/debug/opencode-modded-rust run -m anthropic/claude-sonnet-4-20250514 "Review this repo for security issues"
```

### 5.4 Useful model IDs (Anthropic)

- `anthropic/claude-sonnet-4-20250514` – Claude Sonnet 4
- `anthropic/claude-3-5-sonnet-20241022` – Claude 3.5 Sonnet
- `anthropic/claude-3-opus-20240229` – Claude 3 Opus

Use `./target/debug/opencode-modded-rust models` to see the full list for your setup.

## 6. Recommended workflows

### 6.1 Local interactive use

1. `cargo run -p opencode-cli --` or `./target/debug/opencode-modded-rust tui`
2. Run tasks in the TUI
3. Use `./target/debug/opencode-modded-rust session list/show` to review history

### 6.2 Scripts or integration

1. `./target/debug/opencode-modded-rust serve --port 3000`
2. Use `./target/debug/opencode-modded-rust run ... --format json` or the server API for integration
3. Use `./target/debug/opencode-modded-rust stats` to track token/cost

## 7. Troubleshooting

### 7.1 Port in use

- Use another port: `./target/debug/opencode-modded-rust serve --port 3001`

### 7.2 Model not available

1. `./target/debug/opencode-modded-rust auth list`
2. `./target/debug/opencode-modded-rust models --refresh`
3. `./target/debug/opencode-modded-rust config` to check that provider config is applied

### 7.3 Config issues

1. `./target/debug/opencode-modded-rust debug paths` – see config search paths
2. `./target/debug/opencode-modded-rust debug config` – see final merged config

### 7.4 MCP connection problems

1. `./target/debug/opencode-modded-rust mcp list`
2. `./target/debug/opencode-modded-rust mcp debug <NAME>`
3. `./target/debug/opencode-modded-rust mcp connect <NAME>`

## 8. Documentation index

- Project overview: `README.md`
- Docs index: `docs/README.md`
- CLI: `docs/opencode-cli.md`
- TUI: `docs/opencode-tui.md`
- Config: `docs/opencode-config.md`
