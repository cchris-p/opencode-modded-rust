# BUG-118 evidence: Anthropic session wedges on empty assistant turn

> Formerly `BUG-067`; renumbered `BUG-118` 2026-12-16.

> **Disposition (2026-12-04):** Not pursued. Caused by incorrect model selection — the
> session ran on `anthropic` / `claude-fable-5`, which is not a provider the owner uses
> and is not the intended default (`opencode-go/deepseek-v4.1-flash`). Retained as
> background only. Card held, not fixed.

Source: local ORT database `~/Library/Application Support/opencode-ort/opencode.db`
(old schema: `messages` / `parts` tables), session
`ses_5568af9df70b4316bd0bf98a8e87c5d8`, title
"# Analyzing the TikTok Profile: @staticbetweenstations".

Provider: `anthropic`, model: `claude-fable-5`.

## Message sequence

The `parts` array is stored inside each message's `data` JSON in this schema. The
first assistant turn is persisted with **zero parts** even though the provider
reported a non-zero completion.

1. `msg_548ee24d-9414-46d3-b502-de8519e4f03d` — user (2026-12-03T23:40:43Z)
   - text: `staticbetweenstations\n\ndocument tiktok profile ` (non-empty)
   - `prompt_tokens`: 19743

2. `msg_dc1b7d6a2ffeChMLuKHUISONmH` — assistant (2026-12-03T23:40:46Z)
   - `model_id`: `claude-fable-5`, `model_provider`: `anthropic`
   - usage: `{ "completion_tokens": 2, "prompt_tokens": 19743, "cache_read_tokens": 0, "cache_miss_tokens": 19743 }`
   - **`parts`: `[]`** (empty) — the assistant turn produced no stored content

3. `msg_29c5cbbb-579c-4182-a360-802506bd6579` — user (2026-12-04T07:25:51Z)
   - text: `continue`

4. `msg_5f5e9ae0-eaf5-428c-a1e0-aeb007c12e13` — assistant (2026-12-04T07:25:51Z)
   - `finish_reason`: `error`
   - error:
     `API error: 400 Bad Request: {"type":"error","error":{"type":"invalid_request_error","message":"messages: text content blocks must be non-empty"},"request_id":"req_011ChgHein5C8v7oZECaxTjo"}`

5. `msg_783e38d1-256f-4822-ac75-fc4f7781e224` — user (2026-12-04T07:26:03Z)
   - text: `continue`

6. `msg_37ce9dd5-bf72-43e5-a1d9-dcf59ec1113e` — assistant (2026-12-04T07:26:03Z)
   - `finish_reason`: `error`
   - error:
     `API error: 400 Bad Request: {"type":"error","error":{"type":"invalid_request_error","message":"messages: text content blocks must be non-empty"},"request_id":"req_011ChgHfbNMRBbw5vhhsAfLN"}`

## Server log correlation

From `~/Library/Application Support/opencode/traces/server.log`, two identical
provider failures for the same session (timestamps UTC):

```
2026-12-04T07:25:51.878134Z ERROR opencode_session::prompt: Provider error for session ses_5568af9df70b4316bd0bf98a8e87c5d8: API error: 400 Bad Request: {..."message":"messages: text content blocks must be non-empty"...}
2026-12-04T07:25:51.878778Z ERROR opencode_server::routes: session prompt failed session_id=ses_5568af9df70b4316bd0bf98a8e87c5d8 provider_id=anthropic model_id=claude-fable-5
2026-12-04T07:26:03.663931Z ERROR opencode_session::prompt: Provider error for session ses_5568af9df70b4316bd0bf98a8e87c5d8: API error: 400 Bad Request: {..."message":"messages: text content blocks must be non-empty"...}
2026-12-04T07:26:03.664130Z ERROR opencode_server::routes: session prompt failed session_id=ses_5568af9df70b4316bd0bf98a8e87c5d8 provider_id=anthropic model_id=claude-fable-5
```

The failure repeats identically on every follow-up prompt: the empty assistant
turn at step 2 stays in history and is re-sent with each request, so the session
is wedged until abandoned.

## Reproduction query

```
DB="$HOME/Library/Application Support/opencode-ort/opencode.db"
sqlite3 "$DB" "SELECT id, role, substr(data,1,400) FROM messages \
  WHERE session_id='ses_5568af9df70b4316bd0bf98a8e87c5d8' ORDER BY created_at;"
```
