# opencode-storage

`opencode-storage` provides SQLite persistence: database setup and repository access.

## Responsibilities

- Database connection and migrations
- Session, message, and todo repository implementations
- Unified storage error model

## Module structure

- `database.rs` – DB init, connection management
- `schema.rs` – Table definitions and migrations
- `repository.rs` – Session/Message/Todo repositories

## Key exports

- `Database`
- `DatabaseError`
- `canonical_ort_data_dir`
- `SessionRepository`
- `MessageRepository`
- `TodoRepository`

## Canonical database path

There is exactly one canonical ORT session database per platform, hardcoded
from the home directory. `OPENCODE_DATA_DIR` is **not** an override and is
ignored; direct runs and `ort` share the same store.

- macOS: `~/Library/Application Support/opencode-ort/opencode.db`
- Linux: `~/.local/share/opencode-ort/opencode.db`

`Database::open` fails loudly when the canonical file is missing instead of
creating a store or falling back to another path. An existing but malformed
store is quarantined aside to a timestamped `opencode.db.corrupt-*` file and
replaced with a fresh migrated store (`BUG-130`). The canonical data directory
also holds `auth.json` (`BUG-131`).

## Development notes

- Schema changes must remain compatible across migrations
- Keep transaction boundaries clear in repository APIs
- Consider indexes and query cost for hot read/write paths

## Validation

```bash
cargo check -p opencode-storage
```
