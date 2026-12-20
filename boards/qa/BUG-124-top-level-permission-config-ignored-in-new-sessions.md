---
id: "BUG-124"
title: "Top-level permission config is ignored by new ORT sessions"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-19"
updated: "2026-12-20"
---

# Top-level permission config is ignored by new ORT sessions

## Intake

- Source: owner report in session `ses_5f454a51d04247c1810ae62e9ba86f91`
  (`/home/matrillo/apps/watchdog-dev`).
- Severity: P2 — permission grants written to `opencode.json` do not take
  effect in new sessions, so the operator is re-prompted for the same external
  paths/`opencode.json` access; “allow once” still works as a workaround.
- Product: `opencode-modded-rust` (ORT).

## Reproduction

1. Put a top-level permission grant in a workspace `opencode.json`, for example:

   ```json
   {
     "permission": {
       "external_directory": {
         "/home/matrillo/*": "allow"
       }
     }
   }
   ```

2. Start a fresh ORT session in that workspace and inspect the resolved build
   agent:

   ```bash
   opencode-modded-rust debug agent build
   ```

   The permission list contains only built-in defaults (`*: allow`,
   `external_directory: ask`, etc.); it contains none of the configured
   `external_directory` allow rules.

3. Trigger an external access the config says is allowed (for example a bash
   command that enters `/home/matrillo/repos/software-analysis`, which is
   covered by `/home/matrillo/*`).

   Observed on 2026-12-19 00:42 in live session
   `ses_6bb5034b2d244be997f079064673ad82` (directory
   `/home/matrillo/apps/watchdog-dev`): the tool call waited ~55 seconds for an
   external-directory permission prompt even though that workspace's
   `opencode.json` already had `"/home/matrillo/*": "allow"`. Clicking
   **Permanently allow** then added the more specific
   `"/home/matrillo/repos/*": "allow"` entry, which a new session will also
   ignore.

4. Repeat in another new session: the same configured allow is still not
   applied.

## Impact

- Every new ORT session loses durable `permission` grants from global and
  workspace `opencode.json`, including grants written by the TUI's own
  **Permanently allow** action.
- The operator is repeatedly asked for permission to access external paths and
  external `opencode.json` config files, which appears as “every new session
  asks for permission to view `opencode.json`”.
- Configured `deny`/`allow` rules in top-level `permission` are silent no-ops
  for built-in agents, contradicting config expectations and the documented
  permanent-allow feature.

## Evidence

- Root cause: `crates/opencode-agent/src/agent.rs:521` `AgentRegistry::apply_config`
  applies only `config.mode` and `config.agent`; it never merges top-level
  `config.permission`. `permission_rules_from_config` is called only from
  `apply_agent_config` (`agent.rs:621-629`), so top-level permissions are
  dropped.
- Verified on installed ORT v0.1.22 with `opencode-modded-rust debug agent build`
  in `/home/matrillo/apps/watchdog-dev`: the output contains only the built-in
  default rules, not the `external_directory` allow entries present in both
  `~/.config/opencode/opencode.json` and `./opencode.json`.
- Live session evidence above shows the configured `/home/matrillo/*` allow did
  not suppress the `external_directory` prompt, and the permanent reply wrote
  another entry to project `opencode.json` that new sessions also ignore.
- Note: reading the workspace's own `opencode.json` uses default `read: allow`
  and does not prompt; the prompt is the external-directory check (or a config
  `external_directory` request) whose configured allow is being ignored.

## Required change

- Merge top-level `config.permission` (including legacy converted `tools`
  rules) into every built-in agent's permission ruleset.
- Preserve precedence: built-in/agent defaults, then top-level config rules,
  then per-agent `agent.<name>.permission` overrides; workspace config still
  overrides global config via the loader's merge order.
- Keep ask/deny/allow behavior deterministic and retain the existing
  `external_directory` normalization.

## Acceptance

- `opencode-modded-rust debug agent build` reflects top-level `permission`
  allow/deny rules from global and workspace config.
- A workspace `opencode.json` `permission.external_directory` allow suppresses
  the prompt in a new session, including grants created by **Permanently
  allow**, with no prompt on repeat accesses.
- Configured top-level deny rules are enforced for built-in agents.
- Per-agent config overrides top-level config, and workspace config overrides
  global config, with tests covering each layer.
- Unit tests in `opencode-agent`/`opencode-config` cover top-level permission
  application and precedence; live QA confirms a fresh ORT session no longer
  re-prompts for the configured path.

## Related

- `START-026` — deterministic permission allow/deny config (normalization).
- `FEAT-027` — permanent-allow permission option writing project config.
- `fix-permanent-allow-config-write-failures` — permanent-allow write reliability.
- `BUG-081` — prior config-precedence bug (model pin; mentions preserving
  sibling `permission.external_directory` grants).

## Fix — 2026-12-19

- Commit `147bc05` merged (direct to `development`) top-level `config.permission`
  and legacy top-level `tools` into every agent ruleset in
  `AgentRegistry::apply_config`, including custom agents created from config.
- Precedence: built-in/agent defaults -> top-level config rules -> per-agent
  `agent.<name>.permission` / `agent.<name>.tools` overrides. Workspace config
  still overrides global config via the loader's `Config::merge`.
- Added unit tests in `crates/opencode-agent/src/agent.rs` for top-level
  application to every agent, per-agent override, custom-agent inheritance,
  legacy top-level `tools` conversion, and workspace-over-global precedence.
- Verification:
  - `cargo test -p opencode-agent --lib`: 28 passed.
  - `cargo test -p opencode-config --lib`: 78 passed.
  - `cargo test -p opencode-permission --lib`: 16 passed.
  - `cargo fmt --all -- --check`: clean.
  - Built `target/debug/opencode-modded-rust` from this fix and ran
    `debug agent build` in a temp workspace whose `opencode.json` granted
    `external_directory: {"/home/matrillo/repos/software-analysis/*": "allow"}`
    and denied `bash: {"git push*": "deny"}`; both rules appeared in the
    resolved build agent permission list.

## Disposition

In QA — fix landed directly on `development` at `147bc05`; keep in `qa` for
fresh-session live QA confirming configured external-directory grants no longer
re-prompt. Renumbered from `BUG-121` to `BUG-124` on 2026-12-19 after a duplicate
ID collision; the fix commit predates the renumber.

## QA — 2026-12-20

- Built `target/debug/opencode-modded-rust` from `development` (includes
  `147bc05`).
- Added integrated regression check
  `scripts/qa/ort-qa-permission-config.sh`, registered in `scripts/qa/ort-qa.sh`
  as `permission-config workspace|global|deny` and documented in
  `docs/qa-self-qa.md`. It drives the server HTTP path against the mock
  `permission_call` scenario (`read /etc/hostname`) on an isolated HOME/DB.
- Evidence on the development binary:
  - `scripts/qa/ort-qa.sh permission-config workspace` -> PASS: fresh session
    honored workspace `opencode.json` `external_directory: {"/etc/*": "allow"}`
    with no pending permission ask and reached the follow-up model step.
  - `scripts/qa/ort-qa.sh permission-config global` -> PASS: global config
    grant honored in a fresh session with no ask.
  - `scripts/qa/ort-qa.sh permission-config deny` -> PASS: deny rule applied
    with no ask and the tool result reports denial.
  - `cargo test -p opencode-agent --lib` -> 28 passed (including the five new
    top-level permission tests).
  - `scripts/qa/ort-qa.sh permission-pause` -> PASS (existing ask/park
    behavior preserved).
  - `debug agent build` in a temp workspace showed the configured
    `external_directory` allow and `bash` `git push*` deny; in this repo
    (tracked `opencode.jsonc` plus `opencode.json` overlay) the overlay's
    permission grants resolve into the build agent ruleset.
- Negative control on deployed `v0.1.23` (`main` at `204c3ff`, which predates
  `147bc05`): `permission-config workspace` -> FAIL with a pending permission
  ask, and `debug agent build` shows only built-in default rules.
- Release status: the fix exists only on `development`; `main`/`v0.1.23` does
  not include `147bc05`. The next release must carry the fix and be verified on
  the fleet.

## QA Closeout — 2026-12-20

- Disposition: remains in `qa` by owner direction. Code fix is on
  `development` (`147bc05`) and live QA passes on the development binary; the
  card stays in `qa` until release/fleet deployment is complete.
- Closeout: QA check, docs, and evidence delivered in PR #303
  (`bug/BUG-124-permission-config-qa`) merged into `development`; branch
  cleanup handled by the merge closeout.
- Remaining non-code gate: release to `main` and fleet deploy
  (`v0.1.23` predates the fix).

## Release and fleet deploy — 2026-12-20

- Release PR #304 (`development -> main`) merged at `efa5855`; immutable
  `v0.1.24` published at
  https://github.com/cchris-p/opencode-modded-rust/releases/tag/v0.1.24
  (manifest commit `efa5855`, version `0.1.24`, 14 assets,
  `scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`,
  `queries_key=73aa2ff86776cc85`).
- Release workflow run `50591384333`: Linux build, macOS build, and publish
  succeeded.
- Fleet deploy via `standards-deploy-ort-poll` on `matrillobase1`: state is now
  `v0.1.24 efa5855b8172bbe1efe19da8922cdf693387c06c`; report
  `standards-deploy-ort-20261220T064007Z.tsv` shows `jasper`, `webapps`,
  `matrillobase1`, `matrillosub1`, and `j8rsxy` verified at `efa5855`
  (previous `204c3ff`).
- Inactive machines skipped: `webappssub1`/`webappssub2` (disabled),
  `moldavite` (pending). Active but unreachable and skipped as before:
  `matrillosub2`, `xp-farmer`, `panda-express`.
- Card remains in `qa` by owner direction.
