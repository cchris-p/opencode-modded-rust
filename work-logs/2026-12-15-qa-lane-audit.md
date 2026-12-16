# QA-lane audit — 2026-12-15

Triage of the `qa` lane. At audit start the lane held 105 cards; `BUG-111` merged into `qa` during the session, so the audited set is **106** cards.

## Result

| Bucket | Count | Meaning |
|---|---:|---|
| Done-ready | 18 | Recorded QA/verification met Done When; promoted `qa` -> `done` now |
| Owner/live QA pending | 28 | Merged/shipped; owner, visual, or live/subjective check remains (90-day backstop where recorded) |
| Agent QA pending | 57 | Merged; deterministic/harness/agent-run verification or QA report remains; no known product work |
| Needs work | 2 | Failed QA or open defect |
| Hold | 1 | Explicit owner instruction to keep in `qa` |
| **Total** | **106** | |

Post-audit `qa` count: **88** (106 - 18 promoted).

## 1. Done-ready — promoted to `done` (18)

| Card | File | Audit finding / remaining gate |
|---|---|---|
| `BUG-031` | `boards/done/dialog-input-cursor-and-export-option-keys.md` | Acceptance criteria + cursor/word/export tests pass; PR #83 merged. |
| `BUG-041` | `boards/done/ensure-timeline-lists-every-user-prompt.md` | Tests + live PTY TUI timeline check recorded; PR #92 merged. |
| `BUG-048` | `boards/done/bash-permission-arity-panics-on-short-command-nodes.md` | Panic reproduced before fix, 16/16 permission tests after clamp; PR #120 merged. |
| `BUG-063` | `boards/done/deepseek-novita-native-tool-call-leak-resurfaced-on-stale-build.md` | Synced-build replay PASS (6/6 tool executions, no leak); flush fix + stale-build guard; all remaining items done. |
| `BUG-072` | `boards/done/BUG-072-settings-escape-does-not-go-back.md` | Owner follow-up confirms Esc leaves Settings; return-target defect split to BUG-085 (fixed); PR #182. |
| `BUG-102` | `boards/done/BUG-102-orphaned-plugin-host-subprocesses.md` | All Done When met Linux (v0.1.18 deployed QA) + macOS; PR #265. |
| `BUG-111` | `boards/done/BUG-111-child-task-permission-asks-auto-approve.md` | PR #276 merged; child permission QA checks PASS; 5 server tests + 325 TUI tests pass. |
| `FEAT-040` | `boards/done/question-runtime-event-and-lifecycle-parity.md` | Acceptance criteria checked; question runtime/lifecycle tests (11) pass; committed to development. |
| `FEAT-043` | `boards/done/question-permission-integration-parity.md` | Acceptance criteria checked; permission/agentic tool-availability tests pass; committed to development. |
| `FEAT-044` | `boards/done/question-parity-verification-fixtures.md` | Acceptance criteria checked; question fixtures consolidated and passing; committed to development. |
| `FEAT-067` | `boards/done/Add Novita AI to provider settings and auth surfaces.md` | Live QA PASS on provider surfaces (2026-10-08); merged / shipped since v0.1.0. |
| `FUTURE-PROOFING-002` | `boards/done/Define stable-core and volatile-policy boundaries.md` | All acceptance criteria mapped to architecture tests; verification pass. |
| `INFRA-012` | `boards/done/INFRA-012-automatic-fleet-deploy-on-main-release.md` | First automatic cron release-to-deploy observed on v0.1.14; active machines verified. |
| `INFRA-015` | `boards/done/INFRA-015-release-deployment-invariant.md` | Invariant/runbook reviewed against shipped automation; all twelve rules map to enforcement. |
| `INFRA-019` | `boards/done/INFRA-019-skip-native-test-linking.md` | Acceptance criteria verified: skip-native test builds link cached prebuilt; no-cache warning fallback; 580100f. |
| `LSP-002` | `boards/done/Add a capability-negotiated LSP semantic-fact interface.md` | QA verification complete: 17/17 LSP tests + real rust-analyzer smoke; PR #150 merged. |
| `QA-002` | `boards/done/deepseek-stream-loop-fixture-harness.md` | Offline fixture harness; all acceptance criteria checked; provider/session tests pass; PR #135 merged. |
| `QA-003` | `boards/done/QA-003-ort-self-qa-suite.md` | Suite shipped v0.1.7; `scripts/qa/ort-qa.sh all` PASS on deployed binary. |

## 2. Owner / live QA pending (28)

| Card | File | Audit finding / remaining gate |
|---|---|---|
| `BUG-057` | `boards/qa/interrupt-does-not-stop-deepseek-thinking.md` | Shipped v0.1.9; live post-interrupt append check pending; 90-day backstop 2027-03-06. |
| `BUG-070` | `boards/qa/BUG-070-fenced-code-selection-copies-frame-chrome.md` | PR #188 merged; owner real-TUI copy QA pending. |
| `BUG-075` | `boards/qa/BUG-075-session-timeout-vanilla-parity.md` | Shipped v0.1.4; live post-merge QA not recorded; 90-day backstop 2027-02-11. |
| `BUG-076` | `boards/qa/Context-overflow 400 is not recognized, so the session never compacts and wedges permanently.md` | Stale card note: 4d81540 is on development/v0.1.6; owner QA/decision + optional live compaction proof remain. |
| `BUG-078` | `boards/qa/BUG-078-queued-prompt-renders-above-thinking-block.md` | Merged/shipped v0.1.6; owner visual queued-below-thinking check pending. |
| `BUG-079` | `boards/qa/BUG-079-queued-message-marker-orphaned.md` | Shipped v0.1.9; live queue/steer QA pending; 90-day backstop 2027-03-06. |
| `BUG-080` | `boards/qa/BUG-080-queued-message-orange-strip-grey-background.md` | Merged direct; visual queued-strip/footer QA pending. |
| `BUG-081` | `boards/qa/BUG-081-opencode-go-missing-provider-surfaces-and-stale-model-pin.md` | Shipped v0.1.7; default verified on machine; next release/owner check remains. |
| `BUG-088` | `boards/qa/BUG-088-manual-compact-does-not-compact.md` | Shipped v0.1.9; live /compact QA pending; 90-day backstop 2027-03-06. |
| `BUG-089` | `boards/qa/BUG-089-ctrl-c-clears-prompt-when-nothing-selected.md` | PR #234 merged; manual Ctrl+C selection QA pending. |
| `BUG-097` | `boards/qa/BUG-097-selection-edge-auto-scroll-and-copy-parity.md` | Shipped v0.1.15; manual mouse-drag QA on lapis pending. |
| `BUG-099` | `boards/qa/BUG-099-continue-session-does-not-preserve-model.md` | Shipped v0.1.16; owner QA/playtest pending. |
| `BUG-103` | `boards/qa/BUG-103-unbounded-session-memory-host-oom.md` | Shipped v0.1.18; interactive TUI breach/resume-hint gate on mb1 pending; 90-day backstop 2027-03-12. |
| `BUG-105` | `boards/qa/BUG-105-concealed-code-blocks-in-thinking-are-not-expandable.md` | PR #270 merged (not yet in a tag); manual TUI expand/collapse QA pending. |
| `FEAT-078` | `boards/qa/opencode-go-deepseek-provider-default.md` | Shipped v0.1.7; owner post-merge QA pending. |
| `FEAT-083` | `boards/qa/FEAT-083-queued-prompt-acknowledgement-indicator.md` | Merged; owner visual queued acknowledgement check pending. |
| `FEAT-084` | `boards/qa/FEAT-084-scroll-chat-to-bottom-command.md` | Merged; owner `/bottom` visual check pending. |
| `FEAT-087` | `boards/qa/FEAT-087-prefer-switch-session-in-command-menu.md` | Shipped v0.1.9; live slash-menu ordering QA pending; 90-day backstop 2027-03-06. |
| `FEAT-089` | `boards/qa/hide-thinking-by-default.md` | Agent QA report recorded and all checks pass; card explicitly awaits owner confirmation. |
| `FEAT-090` | `boards/qa/Add two-level memory pressure warnings and a graceful server-crash resume prompt.md` | PR #236 merged/shipped; owner QA of memory banners + server-loss resume pending. |
| `FEAT-091` | `boards/qa/Show the active session id in the prompt footer instead of the token readout.md` | PR #236 merged/shipped; owner QA of footer session-id + header tok/s pending. |
| `FEAT-093` | `boards/qa/Cycle model variants with ctrl+k and show the active mode in the prompt box.md` | Effort-parity fix PR #250 shipped v0.1.15; owner QA on released build pending. |
| `GATE-002` | `boards/qa/gate-question-tool-full-parity.md` | Maintainer local TUI smoke pending (single/custom/reject + FEAT-039 QA); CLI-009 deferred hold. |
| `INFRA-017` | `boards/qa/INFRA-017-release-survives-macos-runner-outages.md` | v0.1.14 publish survived macOS cancel via fallback; automatic retry path still unexercised (needs failed release or retire). |
| `REFACTOR-002` | `boards/qa/remove-deepseek-anthropic-transport.md` | Shipped v0.1.15; owner QA on merged build pending. |
| `REFACTOR-003` | `boards/qa/Unify Alt option word skipping across all text input fields.md` | Merged 371c4bd (not yet in a tag); owner manual TUI Alt-word QA pending. |
| `RESEARCH-008` | `boards/qa/evaluate-deepseek-harness-integration-into-ort.md` | Research deliverable merged; human/owner QA confirmation still required. |
| `TUI-001` | `boards/qa/Match vanilla context percentage and token counters in the TUI.md` | PR #208 merged/shipped v0.1.6; real-session context % QA pending. |

## 3. Agent QA pending (57)

| Card | File | Audit finding / remaining gate |
|---|---|---|
| `BUG-016` | `boards/qa/plan-mode-session-stalls-after-tool-calls-without-results.md` | PR #44 merged; live plan-mode repro/observation pending. |
| `BUG-022` | `boards/qa/thinking-toggle-shows-line-count-not-content.md` | Verification pass; interactive click/display QA pending. |
| `BUG-023` | `boards/qa/root-cause-plan-mode-tool-call-stall.md` | PR #55 merged; live plan-mode transcript check pending. |
| `BUG-030` | `boards/qa/down-at-newest-history-entry-clears-prompt-input.md` | PR #69 merged; QA report pending. |
| `BUG-033` | `boards/qa/empty-first-prompt-failure-leaves-exportable-new-session.md` | PR #77 merged; QA report pending. |
| `BUG-053` | `boards/qa/assistant-mode-label-falls-back-to-default.md` | PR #193 merged; footer-label QA pending. |
| `BUG-056` | `boards/qa/session-continues-when-question-presented.md` | Runtime suspend checks pass; live subagent-question check + regression test pending. |
| `BUG-058` | `boards/qa/cannot-change-question-answers-after-submitting.md` | PR #210 merged; live edit-answer check pending. |
| `BUG-064` | `boards/qa/interrupted-session-keeps-running-after-user-stops-it.md` | Fix merged; live bash interrupt/no-mutation QA pending. |
| `BUG-065` | `boards/qa/fallback-prompt-drives-toolless-answers-and-fabrication.md` | Fix merged; live replay that loads skill and calls tools pending. |
| `BUG-071` | `boards/qa/BUG-071-max-steps-silent-session-stop.md` | PR #181 merged; QA report / visible step-budget stop check pending. |
| `BUG-074` | `boards/qa/truncated-native-tool-call-block-drops-file-write.md` | PR #209 merged; live truncated-block check pending. |
| `BUG-083` | `boards/qa/BUG-083-session-local-tool-calls-abort-and-webfetch-hangs.md` | PR #226 merged; live hook-bound check on wedged session pending. |
| `BUG-086` | `boards/qa/BUG-086-auto-title-never-retries-after-first-failure.md` | PR #226 merged; live title-retry check pending. |
| `BUG-090` | `boards/done/BUG-090-slow-startup-ollama-probe-blocks-prompt.md` | PR #261 merged; QA handoff pending. |
| `BUG-091` | `boards/qa/BUG-091-silent-truncated-provider-stream.md` | PR #240 merged; QA gate (visible truncated stream) pending; shipped v0.1.12 per tags. |
| `BUG-100` | `boards/qa/BUG-100-streaming-proxy-error-drops-upstream-body.md` | Merged; OAuth-path QA pending; duplicate BUG-101 already done. |
| `BUG-110` | `boards/qa/BUG-110-concurrent-servers-hit-sqlite-busy-snapshot-on-session-sync.md` | Fix on development; sustained two-server SQLITE_BUSY sync gate pending. |
| `CLI-010` | `boards/qa/cli-subagent-surface-parity.md` | PR #101 merged as documented partial; QA report pending. |
| `CLI-011` | `boards/qa/watchdog-compatible-local-web-server-launch-contract.md` | PR #134 merged; local launch/readiness/stop verification not recorded. |
| `CLI-012` | `boards/qa/add-cli-task-file-attachments.md` | PR #141 merged; post-merge verification pending. |
| `CLI-017` | `boards/qa/add-version-flag-to-ort-and-omr.md` | PR #195 merged; QA report recording pending (tests + smoke recorded on branch). |
| `DECISION-002` | `boards/qa/Inventory and baseline harness decision points.md` | Inventory landed; QA gate confirm code locations resolve / no invented class pending. |
| `FEAT-007` | `boards/qa/add-advanced-coding-session-polling.md` | Docs-only contract PR #87 merged; QA report pending. |
| `FEAT-015` | `boards/qa/Preserve manually selected model and provider across sessions.md` | PR #86 merged; post-merge QA report pending. |
| `FEAT-026` | `boards/qa/add-cross-session-transcript-inspection.md` | Agent surface PR #93 merged awaiting QA; cross-workspace override deferred to FEAT-062 (hold). |
| `FEAT-037` | `boards/qa/gate-prompt-history-to-cursor-boundaries.md` | PR #95 merged; live TUI acceptance pending. |
| `FEAT-038` | `boards/qa/question-schema-and-tool-contract-parity.md` | PR #65 merged; QA report pending; parent GATE-002 open. |
| `FEAT-039` | `boards/qa/session-scoped-question-api-parity.md` | PR #67 merged; post-merge QA pending (parent GATE-002). |
| `FEAT-045` | `boards/qa/subagent-child-session-persistence-parity.md` | PR #91 merged; restart/resume smoke pending. |
| `FEAT-047` | `boards/qa/tui-subagent-navigation-parity.md` | PR #97 merged; manual side-by-side navigation check pending. |
| `FEAT-048` | `boards/qa/background-subagents-parity.md` | PR #99 merged; post-merge background smoke pending. |
| `FEAT-049` | `boards/qa/agent-role-and-mention-parity.md` | PR #98 merged; post-merge `@explore`/`@general` smoke pending. |
| `FEAT-051` | `boards/qa/subagent-parity-verification-fixtures.md` | PR #100 merged; QA report pending. |
| `FEAT-052` | `boards/qa/default-home-tips-to-hidden.md` | PR #75 merged; post-merge QA pending. |
| `FEAT-053` | `boards/qa/make-display-toggle-defaults-configurable.md` | PR #103 merged; QA report pending. |
| `FEAT-055` | `boards/qa/tool-and-script-display-improvements.md` | PR #103 merged; QA report pending. |
| `FEAT-056` | `boards/qa/bash-command-terminal-display-with-wrap.md` | PR #103 merged; QA report pending. |
| `FEAT-074` | `boards/qa/auto-hide-prompt-input-after-send.md` | PR #177 merged; interactive QA report pending. |
| `FEAT-085` | `boards/qa/question-answer-summary-box-with-expand-all.md` | PR #214 merged; live TUI summary/expand QA pending. |
| `FUTURE-PROOFING-015` | `boards/qa/Replace hardcoded Qwen-only ScopeMux activation with capability-profile policy.md` | Capability profile implemented; native scopemux QA + listed follow-ups pending. |
| `GATE-003` | `boards/qa/gate-plan-mode-and-plan-file-parity.md` | PR #109 merged; QA report pending. |
| `INFRA-001` | `boards/qa/dev-build-cache-and-disk-hygiene.md` | PR #102 merged; QA report pending. |
| `INFRA-002` | `boards/qa/automate-scopemux-core-fetch-and-pin-bumps.md` | PRs #122/#123 merged; QA report pending. |
| `INFRA-004` | `boards/qa/reduce-disk-footprint-and-align-setup-paths.md` | PR #137 merged; QA report pending. |
| `INFRA-009` | `boards/qa/INFRA-009-required-ci-test-suite.md` | CI shipped; failure-injection checks + macOS advisory tracking pending. |
| `INFRA-010` | `boards/qa/INFRA-010-protect-main-and-release-gate.md` | Ruleset active; live direct-push rejection/admin verification pending. |
| `INFRA-013` | `boards/qa/INFRA-013-stable-ort-release-channel.md` | Implemented in standards; stable-channel dry-run + rolling-tag stability evidence not recorded (stable dry-run no-op vs preview update observed 2026-12-15). |
| `INFRA-014` | `boards/qa/INFRA-014-post-deploy-fleet-verification-rollback.md` | Fleet verification recorded through v0.1.14; rollback failure simulation pending. |
| `LSP-001` | `boards/qa/Standardize LSP runtime wiring and configuration.md` | PR #149 merged; manual /lsp TUI checks pending (slow-server gate closed by LSP-002). |
| `REFACTOR-001` | `boards/qa/add-session-workspace-boundary-coverage-before-refactor.md` | PR #43 merged; post-merge QA pending. |
| `SKILLS-005` | `boards/qa/compare-skill-referencing-and-reinjection-parity.md` | PR #88 merged; QA report pending. |
| `START-031` | `boards/qa/refresh-model-catalog-automatically.md` | PR #112 merged; QA report pending. |
| `START-036` | `boards/qa/image-attachments-dropped-in-prompt-loop.md` | Shipped v0.1.7; card still records pending QA on development; vision end-to-end verified. |
| `TUI-002` | `boards/qa/Show a paste summary with line count in the prompt.md` | PR #211 merged; post-merge QA pending (branch agent QA passed). |
| `TUI-003` | `boards/qa/Style @file references in the prompt input.md` | PR #211 merged; post-merge QA pending. |
| `TUI-004` | `boards/qa/TUI-004-attachment-and-mention-autocomplete-parity.md` | PR #255 merged/shipped v0.1.15; post-merge visual smoke pending. |

## 4. Needs work / failed QA (2)

| Card | File | Audit finding / remaining gate |
|---|---|---|
| `BUG-044` | `boards/qa/session-continuation-resumes-from-stale-prompt-not-latest-tool-call.md` | Self-QA NOT PASSED; blocked by BUG-043/047 persistence; needs re-QA or retire as superseded. |
| `BUG-087` | `boards/qa/Stream incremental output deltas for token-rate rendering parity with vanilla.md` | Open defect: owner QA says streaming still chunky; 90-day auto-close suspended; token-rate cadence work needed. |

## 5. Hold — explicit owner instruction (1)

| Card | File | Audit finding / remaining gate |
|---|---|---|
| `BUG-059` | `boards/qa/pasted-text-not-bounded-in-prompt-input.md` | QA report PASS but user explicitly instructed keep in qa (not promoted). |

## Notable findings / follow-ups

- **BUG-102** and **BUG-103** (H-029): BUG-102 promoted done with full Linux (v0.1.18 deployed) + macOS evidence. **BUG-103** remains genuinely pending its interactive TUI bound-breach/resume-hint gate on mb1; shipped v0.1.18, 90-day backstop **2027-03-12**.
- **BUG-111** merged during the audit. Its integrated child-permission QA checks passed, so it was promoted directly from the freshly merged `qa` card.
- **BUG-076** carries a stale note ("working tree, not committed"), while `4d81540` is already on `development` and shipped in `v0.1.6`; it still needs owner QA/decision on the built change.
- **BUG-059** is QA-complete (QA report PASS) but was explicitly instructed to remain in `qa`; it must not be auto-promoted.
- **BUG-087** has an open owner-reported defect ("still chunky") inside the 90-day window; its 2027-03-06 auto-close does not apply until the token-rate cadence follow-up is addressed.
- **BUG-044** last QA result is NOT PASSED and is stale (blocked by BUG-043/047 persistence); re-QA or retire as superseded.
- **BUG-016** and **BUG-023** overlap heavily (symptom vs root-cause/export honesty) and both still await a live plan-mode reproduction; consider consolidating.
- **BUG-056**'s runtime suspend checks pass; only the live subagent-question aggregation check and "no second provider step" regression test remain. BUG-111 added integrated child-permission coverage; a child-question check would close this.
- **INFRA-013** is deterministically checkable now: stable `ort-install --dry-run` is a no-op at the installed stable revision while preview reports an available rolling update; record the tag-resolution evidence on the card to close.
- **INFRA-014** fleet verification is recorded through v0.1.14; only the failed-install rollback simulation remains.
- **INFRA-017**'s retry path has still never fired on a real failed release; v0.1.14 survived via the self-hosted macOS fallback and the already-published guard skipped retry. Either exercise retry once or retire it now that the fallback covers the outage.
- Many legacy cards are merged and shipped (v0.1.0+, 90-day window ends 2027-02-06 at the earliest) but lack any recorded post-merge QA report. They remain in the Agent-QA bucket and can be closed by a harness/manual verification pass, not by age yet.
