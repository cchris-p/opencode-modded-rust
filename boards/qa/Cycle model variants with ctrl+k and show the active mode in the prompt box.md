---
id: "FEAT-093"
title: "Cycle model variants with ctrl+k and show the active mode in the prompt box"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "invariants/providers.md"
status: "qa"
created: "2026-12-11"
---

# Cycle model variants with ctrl+k and show the active mode in the prompt box

## Summary

Give ORT one-to-one parity with vanilla OpenCode model-variant ("mode")
swapping for any model that advertises variants, then bind it to `ctrl+k` and
surface the active variant next to the `build`/`plan` agent label in the prompt
box.

Vanilla binds `variant.cycle` to `ctrl+t`. ORT already uses `ctrl+t` for
`prompt_toggle` (hide the prompt box, FEAT-064), so the owner directed `ctrl+k`
for this product.

## Why this exists

- Vanilla OpenCode cycles reasoning-effort or thinking-level variants of the
  current model without changing the model. Variants are provider-shaped:
  DeepSeek direct advertises `low`/`high`/`max`; the `models.dev`-backed catalog
  plus the server's `synthetic_variant_names` fallback provide names for
  reasoning models.
- ORT already carries the plumbing (`model_variants`, `current_variant`,
  `selected_model_for_prompt` appending `/<variant>` to the model reference),
  but the registered `variant_cycle` bind is `ctrl+v`, which collides with
  `input_paste` (also `ctrl+v`). The paste handler is checked first, so
  `variant_cycle` is unreachable today.
- The prompt box only shows the agent label (`build`/`plan`); the active variant
  is not visible there, so the mode is undiscoverable even once it can be
  cycled.

## Scope

- Rebind `variant_cycle` to `ctrl+k` and keep `input_paste` on `ctrl+v`.
  `ctrl+k` is free (the old subagent `ctrl+k` binding was removed).
- Sync the current model's available variants into `AppContext` so the prompt
  component can render the mode without reaching into `App` state.
- In the prompt info row (the line that shows the bold `build`/`plan` selector),
  append the active variant when one is selected (e.g. `build · high`), muted.
- Show the `ctrl+k variants` hint in the prompt status/hint line whenever the
  current model has variants (not only after one is selected), matching vanilla's
  mini-footer precedent.
- Update the command-palette `Cycle model variant` entry's displayed keybind.
- Cover the bind and the indicator with tests.

## Non-goals

- Changing which variants a provider/model advertises, or the variant payload
  transform (`opencode-provider/src/transform.rs`).
- Changing `prompt_toggle` (`ctrl+t`) or paste behavior.
- Adding a variant picker dialog (vanilla's `variant.list`); this card is the
  cycle path only.

## Acceptance

- [ ] `ctrl+k` cycles the active model's variants: none → first → … → none.
- [ ] `ctrl+v` still pastes; it no longer collides with variant cycling.
- [ ] Cycling works for any model whose provider listing returns variants
      (DeepSeek reasoning models included); it is inert for models with none.
- [ ] When a variant is active, the prompt info row shows it next to the
      `build`/`plan` label.
- [ ] The `ctrl+k variants` hint appears whenever the current model has variants.
- [ ] The selected variant still round-trips into the prompt (`model/<variant>`).
- [ ] Unit tests cover the keybind, the variant sync, and the indicator.

## Verification

- `cargo fmt --all --check` — clean.
- `cargo check -p opencode-tui` — clean.
- `cargo test -p opencode-tui` — 290 passed, 0 failed.
- New tests: `context::keybind::tests::variant_cycle_defaults_to_ctrl_k_and_leaves_paste_on_ctrl_v`
  and `components::prompt::tests::prompt_info_row_shows_active_variant_and_cycle_hint`.
- Manual: on `opencode-go/deepseek-v4.1-flash`, press `ctrl+k` and confirm the
  prompt shows `build · low` → `build · medium` → `build · high` → `build`, and
  the request uses the suffixed model.

## Implementation

- `crates/opencode-tui/src/context/keybind.rs` — `variant_cycle` rebinds from
  `ctrl+v` (dead: collided with `input_paste`) to `ctrl+k`; test added.
- `crates/opencode-tui/src/context/app_context.rs` — new `current_variants`
  state plus `set_model_variants`/`current_model_variants`, so the prompt can
  tell whether the current model supports modes.
- `crates/opencode-tui/src/app/app.rs` — `sync_current_model_variant` and
  `set_active_model_selection` publish the selected model's variants into the
  context; cycling itself is unchanged (none → first → … → none, appended as
  `model/<variant>` in the prompt).
- `crates/opencode-tui/src/components/prompt.rs` — the prompt info row renders
  `build · <variant>` when a mode is active; the idle hint shows
  `ctrl+k variants` whenever the current model has variants.
- `crates/opencode-tui/src/components/dialogs/command_palette.rs` and
  `.../dialogs/help.rs` — displayed shortcut updated to `ctrl+k`.

## Notes

- Owner request 2026-12-11: "perfect parity" with vanilla variant swapping,
  indicator next to the build/plan mode selector, hotkey `ctrl+k`.
- Vanilla reference: `variant.cycle` default `ctrl+t`
  (https://opencode.ai/docs/cli/keybinds/); "show the shortcut next to prompt
  metadata" is vanilla issue #46265.
- Relevant code: `crates/opencode-tui/src/context/keybind.rs`,
  `crates/opencode-tui/src/app/app.rs` (`cycle_model_variant`,
  `sync_current_model_variant`), `crates/opencode-tui/src/components/prompt.rs`
  (`render` info row, `hint_line`),
  `crates/opencode-tui/src/components/dialogs/command_palette.rs`.
## Merge

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/248
- Merged into `development` as `da72bdd` (2026-12-11); CI `fmt`, `check`,
  `clippy`, `test`, and `native` all passed.
- Remaining gate: owner QA on the merged `development` build (`ctrl+k` cycles
  `opencode-go/deepseek-v4.1-flash` variants and the prompt shows
  `build · <variant>`).

## QA Steps — v0.1.14 (2026-12-11)

Run on the released build (`opencode --version` -> `0.1.14`), default model
`opencode-go/deepseek-v4.1-flash`:

1. Focus the prompt; confirm the status/hint line shows `ctrl+k variants`.
2. Press `ctrl+k` repeatedly and watch the prompt info row cycle through the model's variants and
   back to none. Note the offered set: for `opencode-go/deepseek-v4.1-flash` ORT currently shows
   `low/medium/high`, while vanilla shows `low/high/max` (see the QA finding below). Capture a
   screenshot of a non-default variant label.
3. Send a prompt while a variant is active; confirm the request carries the suffixed model
   (`<model>/<variant>`), then cycle back to no variant.
4. Press `ctrl+v` with clipboard text: paste still works (variant cycling no longer collides).
5. Switch to a model with no variants; confirm `ctrl+k` is inert and the hint is absent.
6. Open the command palette and help; confirm the `Cycle model variant` shortcut shows `ctrl+k`.

Mark the card `done` once all pass, with the variant screenshot/label evidence attached.

## QA finding — 2026-12-11 (v0.1.14)

Owner QA: the indicator/cycling UX is right, but the effort set and delivery are **not yet parity**
for the default `opencode-go/deepseek-v4.1-flash`:

- **Wrong set:** the server's `synthetic_variant_names` (`routes.rs`) returns DeepSeek's
  `low/high/max` only when the provider id is `deepseek`; provider `opencode-go` falls through to
  `low/medium/high`. Vanilla offers `low/high/max` (matching the DeepSeek endpoint).
- **Effort not sent on this route:** `opencode-go` resolves to the OpenAI-compatible provider, whose
  `openai_reasoning_effort` only emits `reasoning_effort` for `o1/o3/o4/gpt-5/codex` ids, so a
  `deepseek*` model gets no effort param. Only the `max_tokens` budget changes
  (`max_tokens_for_variant`). The effort selection is therefore cosmetic on this model; DeepSeek
  direct does send/validate it.
- **Fix direction:** derive variants from the model/provider policy (opencode-go + deepseek ->
  `low/high/max`; prefer the runtime model's variants) and emit `reasoning_effort` for DeepSeek on
  the OpenAI-compatible path, with tests. Follow-up fix + release (e.g. `v0.1.15`).

### Fix landed — 2026-12-11 (PR #250, `5f41b63`)

- `synthetic_variant_names` now applies DeepSeek `low/high/max` to the OpenCode gateways
  (`opencode`, `opencode-go`); other providers keep their own policy.
- `openai_reasoning_effort` passes DeepSeek efforts through (`low`/`high`/`max`; `medium` dropped) on
  the OpenAI-compatible path, so the selection actually reaches the provider.
- `from_models_dev_model` falls back to the provider npm for DeepSeek models so runtime variants
  agree with the server list (`transform::variants`).
- Tests added for all three. Held on `development` for the next release (owner is queuing more
  fixes). Re-run the QA steps above on the next released build (e.g. `v0.1.15`) and close when green.