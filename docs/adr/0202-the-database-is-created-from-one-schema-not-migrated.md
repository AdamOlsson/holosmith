# The database is created from one schema, not migrated

No existing installation needs to be preserved, so the migration framework, numbered migration files, old-schema snapshot
tests and automatic database upgrades are removed with the deploy machinery. Keeping migration mechanism for databases
that no longer exist would preserve the compatibility surface the change is deleting.

## Decisions

- One embedded `schema.sql` defines the current database tables only; tables belonging to removed hub or multi-machine
  features are absent because the single machine no longer has them.
- A schema-version constant remains and is reported with the binary's version and startup banner. Opening an empty or
  missing database creates the current schema and records that version. Opening a database whose recorded version does
  not match refuses with a sentence naming the data path and saying this build does not migrate old databases; the
  operator deletes and recreates the data directory.
- The application never automatically deletes a mismatched database. A future schema change edits the single schema and
  bumps the version; automatic migrations are not part of this build.

## Consequences

The migration runner, migration tests, `docs/schema/previous.sql`, and `schema_previous.rs` are deleted. Existing
databases are not upgraded, and a fresh database is required whenever the schema changes.
