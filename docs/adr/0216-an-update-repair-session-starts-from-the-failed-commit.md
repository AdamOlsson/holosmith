# An update repair session starts from the failed commit

When an update fails or rolls back, the operator needs a session that can diagnose and fix the failed commit from the
same machine. This ADR extends ADR-0212 with `POST /api/update/repair` and the **Update repair session**: a normal
session in the fixed `holosmith` project, started at the report's commit, carrying a snapshot of the update report and
log in its agent directory. No prompt route or terminal bytes are added; the Update sheet opens the session and types
the repair message into its terminal.

## D1 — The route, body, key and answer

`POST /api/update/repair` is a mutating route, so the same Origin, Host, JSON Content-Type, `X-Holosmith-Client` and
owner guards as every other mutating route apply (ADR-0010). Its request body must be exactly the empty JSON object
`{}`: invalid JSON, a non-object, any field, or a body over axum's limit is `422 bad_body` with the repair route's own
sentence. It requires one `Idempotency-Key` header with the same rules and error codes as `POST /api/sessions`
(`missing_idempotency_key`, `bad_idempotency_key`).

On success it answers `202` with `Location: /api/sessions/{id}` and the same `CreatedSession` body as a create (the
flattened session row plus `events`). The row is fixed except for its id, client key and timestamp: project `holosmith`,
model `deepseek-v4.1-flash`, thinking `high`, network off. A retry whose key already names a row answers that row and
writes, snapshots and provisions nothing, even if the report, project or drain state has changed since the first
request; the key's lookup — upfront and, on a refusal path, under the slot lock — runs before every refusal.

## D2 — Report status, project and commit checks

The decisions run in this order after the key's lookup: the machine's drain (`503 draining`), disk floor (`507
disk_floor`) and model-provider refusal (the fixed model is bare, so it resolves without a key); the current report's
status; the fixed project; and the report's commit.

The current report is read through `Update::report()`, so a stale `running` report whose updater container is gone is
downgraded to `failed` in memory and accepted, exactly as `GET /api/update` reports it. Only status `failed` or
`rolled_back` is accepted; `idle` (including an absent or corrupt report), `running` and `succeeded` are refused with
`409 update_not_failed` and a sentence carrying the status.

The fixed project is `<projects_root>/holosmith`. If that path does not exist the route answers `409 project_missing`
naming the project and path; if it exists it goes through the same project refusals as a create (`422 git_not_directory`,
`submodules_present`, `worktree_config_enabled`, `unusable_image`, `project_file`). A refusal writes no row and does not
evict an idle session.

When the report carries a commit, the controller checks that `<projects_root>/holosmith` has that commit object. The
value is validated as a full 40- or 64-character hexadecimal commit before it can become a git argument; anything else
is `409 unknown_commit`, and a valid-shaped commit that `git rev-parse --verify --quiet <commit>^{commit}` cannot peel
to a commit is the same refusal naming the commit and repository path. No fetch runs. The commit becomes the new
session's `base_commit`; when the report has no commit, `base_commit` is `None` and the worktree step's HEAD fallback
applies.

## D3 — Evidence snapshot and the reserved id

Before the row is inserted, the controller reserves a session id (`SessionRepository::next_id`, which
repeats generation until the id is absent from `sessions`, under the route's database lock) and writes
the evidence to `<data_root>/sessions/<id>/pi-home/update/`: `report.json` is the validated, downgraded
report serialised as the compact JSON `GET /api/update` carries, and `update.log` is the **full** source
log, not the bounded tail `GET /api/update/log` returns. A missing source log becomes an empty file,
matching the log route; any other read or write failure is `500 internal`. The snapshot runs on a blocking
task (`tokio::task::spawn_blocking`), and a join failure is the same `500 internal`. The evidence lives
under the session's agent directory, so no `<data_root>/update` mount is added to the session container.

The row is inserted with `create_with_id` only after the snapshot succeeds. On a snapshot failure, a lost key
race, a cap refusal or any later insert failure the route removes only its prepared evidence
(`<data_root>/sessions/<id>/pi-home/update`) and the parent directories that removing it left empty, best
effort: no row exists without evidence, and no evidence directory is left for a row that was not written. A
row for that id keeps its evidence and the rest of the session tree is never removed by this cleanup; a
readback failure after the insert therefore leaves the row and its evidence in place. The snapshot and the
check happen before the cap eviction, so a refusal never evicts an idle session.

## D4 — The create flow is shared, not copied

Repair reuses the create's lookup, machine-refusal order, project refusal, cap and eviction loop, project backup,
provisioner spawn and row insertion (`http::sessions`' shared spec and slot path). `POST /api/sessions` keeps its own
body and validation and answers identically. The upfront existing-key lookup is what makes a retry answer the existing
row before any of the repair's refusals are computed. A precondition refusal is not answered directly: it is staged
through the shared slot path with the refusal and no prepared id, so the path's lock-scoped key lookup runs before the
refusal and a concurrent same-key create that inserted after the upfront lookup still wins; a staged refusal
snapshots nothing, evicts nothing and inserts nothing. The same lock-scoped lookup handles a concurrent duplicate key
on the success path, where the losing request removes only its prepared evidence.

## D5 — No new prompt route, and the known provisioning limitation

The repair session's opening message is the frontend's: the controller adds no prompt route and no terminal bytes.
The Update sheet opens the returned session's terminal and types the Update repair message naming the commit, status,
message and evidence paths.

A failed update's commit may itself be what broke the project's recipe or checkout (for example a malformed
`holosmith.toml` or `docker/Dockerfile` in that commit). In that case the repair session's provisioning can fail while
building the project image before the agent starts; the session row records that failure and the evidence snapshot is
still present, but the repair flow does not bypass the project recipe. An operator fixes the recipe or checks out a
working commit and starts repair again; this limitation is accepted rather than special-cased.

The gate's `tests/update_api.rs` covers the manifest, guards, body and key rules, report statuses including the stale
`running` downgrade, project presence and refusals, the commit checks, full-log and report evidence, evidence-failure
cleanup, retry identity, drain/disk/cap/eviction and the absence of a prompt route.
