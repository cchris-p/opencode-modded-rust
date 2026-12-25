---
id: "RESEARCH-012"
title: "Research feasibility - ORT web search"
priority: "P2"
type: "research"
area: "RESEARCH"
spec: ""
status: "todo"
created: "2026-12-23"
updated: "2026-12-23"
---

# Research feasibility - ORT web search

## Summary

Research feasibility for **web search in ORT** across provider-hosted, external
MCP/API, and self-hosted paths (including local-model routes). The deliverable is
an evidence-backed feasibility memo with a recommended architecture, gaps,
risks, and follow-up implementation cards. This card also captures the source
video, its comments, and the on-screen screenshot text requested on intake.

## Source video

- URL: https://www.tiktok.com/@ashenbot/video/7715252436402769183
- Short link: https://www.tiktok.com/t/ZPFxRCShq/
- Author: Ashen (@ashenbot)
- Posted: 2026-12-03 20:20 EST (createTime `1796347205`)
- Duration: 50 s
- Stats (2026-12-23): 3,096 plays, 199 likes, 45 saves, 17 shares; page commentCount 19
- Caption: `yea bro i need 4 more #ai #tech #llm #claude #techtok`
- Captions: TikTok `eng-US` auto-captions (VTT) were available and used below.

### Video summary (captions)

A short deadpan/comedic local-LLM clip over a static "POV" text screenshot. The
narration moves through: buyers taking M5 Ultra/Max Studios for ~$23,000 and
still running local models; "Inkling Mini 2" being runnable on ~10 GB RAM with a
custom solution; and "Amazon Air Go" needing ~1,000 GB RAM (~$50,000 / two Mac
Studios), so it is "just not feasible for most people." Key caption lines:

- "People are already getting their M5 Ultra ... and they have paid $23,000 for the device. And they're still running these obliterated local models."
- "Inkling Mini 2 came out and you're able to run this on like 10 gigabytes of RAM if you use their custom solution."
- "now that Amazon Air Go dropped, people are saying that the Americans are back in the race ... to run air go, you need at least 1,000 gigabytes of RAM. That's $50,000. That's two Mac Studios."

Relevance to ORT web search: it is a local-model/MCP agent stack example (local
Qwen + Hermes agent + local wiki + MCP tools) and frames the feasibility
context for making web search work on local-model routes without depending only
on a hosted provider's own web search tool.

### On-screen text (OCR of the screenshot shown in the video)

```text
pov: the guy who's running
qwen 3.8 27b 80gb ram
obliterated heretic uncensored
abliterated-v3 gguf fully local
on his m3 ultra 256gb mac
studio with all 80 gpu cores
pinned, kv cache in q4, 1m
context, speculative decoding
on, managed by a hermes
agent that has 14 subagents
and a local wiki, powered by
opus 5.5 high via the devon ai
api which is also calling the
local qwen to check the opus,
at 400 tokens per second with
a context fill time of 4.8
seconds, currently decompiling
modern warfare 2 campaign +
multiplayer + every dlc through
reverse engineer anything +
ghidra mcp + binary ninja mcp
while his app is at $40/MRR
approaches you at the park
```

Notes: OCR rendered "every dlc" as "every dic" in some frames and the API name
as "devon ai"; spelling above is the cleaned read of the clearest frames.

### Comments (13 captured: 10 top-level + 3 replies)

TikTok page reported 19 comments; the authenticated comment capture retrieved
10 top-level + 3 replies (API reported total 13, `has_more=0`,
`missing_replies=0`). Themes: skepticism/troll-video jokes, RAM/quantization
pushback, model-version news, and prompt/meme jokes.

- **Vitali** (@linux.user01, 1 like): "E"
  - reply **Ashen** (@ashenbot): "😭"
- **Ty** (@tysn.dev, 2 likes): (image/empty text)
- **mkr** (@mkr, 2 likes): "Bro i swear these videos are troll videos 😭"
- **Zeke's Stuff** (@zekestiktokstuff): "Qwen3.8:27b q4_k_m q8 kv cache 131k context window, 7900xtx 24GB VRAM 😏 I'd love a spark or pro6000 but too expensive"
- **KinkCharles** (@kinkcharles): "Qwen 4 is released"
- **At club** (@finishunaslaundry, 2 likes): "There levels to this"
- **Hunterxmala** (@hunterxmala): "🤣🤣🤣 bro is unfazed and dedicated the mouse came to listen to"
- **Jax** (@jax08218, 1 like): "Qwen, summarize this caption for me and triage my TikTok inbox"
- **Vitali** (@linux.user01): "Me"
- **Ramedul** (@r4medul, 1 like): "WTF q4 kv cache with all of that will give you a memory of a 5yrsold"
  - reply **Ty** (@tysn.dev, 2 likes): "Bf16 only"
  - reply **Ashen** (@ashenbot): "😂😭"

## Current ORT implementation evidence (checked 2026-12-23)

- Rust `websearch` tool is registered in `crates/opencode-tool/src/registry.rs`
  and implemented in `crates/opencode-tool/src/websearch.rs`:
  - Hard-coded Exa MCP endpoint (`https://mcp.exa.ai/mcp`), JSON-RPC
    `tools/call` for `web_search_exa`, SSE response parsing.
  - Inputs: `query`, `numResults` (default 8), `livecrawl`
    (`fallback`/`preferred`), `type` (`auto`/`fast`/`deep`), and
    `contextMaxCharacters`.
  - 30 s client timeout / 25 s request timeout; permission request `websearch`
    with the query as pattern; no API key, provider switch, fallback provider,
    or configurable base URL.
  - Empty/unparseable SSE yields "No search results found. Please try a different query."
- Provider-hosted tools are separate: `openai.web_search` and
  `openai.web_search_preview` in `crates/opencode-provider/src/tools.rs`
  (execute at the model provider).
- `webfetch` exists in `crates/opencode-tool/src/webfetch.rs`; TUI permission
  types and server routes already expose `websearch`/`webfetch` names.
- The legacy TS reference (`~/apps/opencode-modded/packages/core/src/tool/websearch.ts`)
  had a configurable Exa/Parallel local provider (`OPENCODE_WEBSEARCH_PROVIDER`,
  `OPENCODE_ENABLE_EXA`, `OPENCODE_ENABLE_PARALLEL`, API key settings); the
  Rust path currently only retains the hard-coded Exa MCP call.
- Fleet convention: the centralized tailnet-only **silver-research** service on
  `webapps` (`SearXNG` JSON search + stdlib `/read` extraction, SSRF-guarded) is
  the supported web research path (`standards/docs/web-research.md`,
  `AGENTS-005`). A local-model-compatible ORT search route could reuse it.

## Research questions / feasibility scope

- **Provider strategy:** Exa MCP (keyless default) vs Parallel vs
  provider-hosted `web_search` vs self-hosted silver-research/SearXNG vs
  multi-provider dispatch with fallback.
- **Configuration/auth:** where do provider choice, base URL, and API keys live
  (shared env/OpenBao, project config, defaults)? What is the no-key/offline
  behavior and error surface?
- **Model/route parity:** does web search work for local/Ollama models and
  non-OpenAI providers? Compare provider-hosted tools (route-owned) with ORT's
  local tool execution and MCP tool surface.
- **Safety/privacy:** permission gate, SSRF protection on read/fetch,
  logging/transcript retention, what query/result data leaves the machine.
- **Reliability/cost:** timeouts, retries, rate limits, quota/cost per search,
  result size/truncation, source citations, observability.
- **Evaluation:** fixed query set covering current info, docs, news, and
  multi-source research; measure quality, latency, cost, and failure modes.

## Acceptance Criteria

- [ ] Document current ORT behavior, config surfaces, and gaps with file-level evidence.
- [ ] Evaluate Exa MCP, Parallel, provider-hosted web search, and silver-research/SearXNG options (including a local-model route).
- [ ] Run a bounded comparison on a fixed query set (quality, latency, cost, failures).
- [ ] Review safety: permissions, SSRF/read guard, secret handling, data egress.
- [ ] Write feasibility memo with a recommendation and phased implementation follow-ups.
- [ ] Confirm whether provider-hosted `openai.web_search` parity is in scope or separate.

## Deliverable

Feasibility memo (likely `docs/research/RESEARCH-012-ort-web-search-feasibility.md`)
plus a recommended decision and any follow-up implementation/research cards.
A null/negative result for any option is valid.

## Related Items

- `opencode-modded-rust` websearch/webfetch code and `BUG-083`
  (session-local tool calls abort and webfetch hangs).
- `standards` `AGENTS-005` Centralized web-research service and OpenCode skill;
  `standards/docs/web-research.md`.
- Other ORT RESEARCH cards (`RESEARCH-008` DeepSeek Harness evaluation,
  `RESEARCH-011` LangChain raven-1 trajectory evaluation).

## Next Agent Instructions

**Current state:** Card intake is complete with video summary, comments, OCR'd
screenshot text, and current ORT web search implementation evidence. Research
has not started; the card is in `todo`.
**Start here:** Read this card, then
`crates/opencode-tool/src/websearch.rs`,
`crates/opencode-provider/src/tools.rs` (web_search sections),
`crates/opencode-tool/src/webfetch.rs`, and
`~/standards/docs/web-research.md`.
**Verify:** Confirm current behavior with the source files and, for any
recommendation, a bounded query-set comparison (quality, latency, cost,
failures) including a local-model route.
**Known issues:** Rust `websearch` is hard-coded to Exa MCP with no key,
provider switch, or fallback; provider-hosted `openai.web_search` is separate;
source repo working tree has unrelated dirty board files - do not stage them.
**Gates:** Owner review of feasibility memo and any follow-up implementation
cards.
**Do not:** Push to `main`; stage unrelated board changes; scrape search
engines ad hoc instead of using silver-research.
**References:** This card; `standards/docs/web-research.md`; `AGENTS-005`.
