# A failed build's class reaches the session row

`images::unanswered_fetch` answered which pinned download a failed image build could not reach, and
`imagebuild::ensure` put it on the error it returned. **Exactly one caller read it**: `holosmith image build` turned it
into exit 4, and `scripts/verify.sh`'s `run_build` and `scripts/deploy.sh`'s image phase forwarded the code
(ADR-0111, ADR-0167).

A **session create** takes the same build and threw the class away. The container step flattened the error into one
string for the row's `status_reason`, and the request had already been answered `202`, so there was no status to read
either. The sentence named the host — that is `images::failure` — so an operator could read it and nothing could act
on it: the app draws prose, a gate case would have had to match English, and neither could tell *a host that was away*
from *a tree nobody passed*.

ADR-0167 D3 named this as the one arm it did not convert, and said it was a product decision that change would not
make. This is that decision, and it took four shapes.

## D1 — The class is the row's, written with the reason and cleared with it

`sessions.status_fetch` is a nullable `TEXT` column holding `images::Fetch`'s own word — `pi` for the base recipe's npm
install, `cross_toolchain` for the musl fetch — and `NULL` for every failure the classification does not name. It is
written by the **same statement** as `status` and `status_reason` (`sessions/repository.rs`'s `UPDATE_STATUS`), which is
the point: a row whose reason and class could land apart would read as a broken image while the build that failed was a
host that was away, and the next state change is what takes the class away — a resume clears the reason, and a class
left behind would describe a build nobody is looking at.

The word is the download's and not its host's: `Fetch::host` and `Fetch::serves` are what the sentence names, so a
column holding `registry.npmjs.org` would make one spelling of a host into two. `Fetch` gains `as_str` and `parse` for
the column and a `Serialize` that writes the same word (the `Step` and `Status` precedent: a derive with `rename_all`
would be a second place the words live), so the column, the API's key and the app's value cannot drift.

**A word this release does not know is `None`, not an error.** A row a newer release wrote is still read here — the
migration rule is additive so a rollback is safe (ADR-0009) — and a class this build cannot name is a sentence it cannot
draw, not a row it may refuse. The failure itself is `status_reason`'s and survives either way.

The migration is `0010_status_fetch.sql`, one `ALTER TABLE … ADD COLUMN`, and `docs/schema/previous.sql` is untouched:
`tests/schema_previous.rs` is the subset test, and nothing the previous release reads changed.

## D2 — The class rides `BackendError`, on the variant the row is written from

`BackendError::Failed` gains `fetch: Option<images::Fetch>`. `BackendError::failed` keeps its one-argument shape — a
caller with nothing to classify should not spell `None` at thirty sites — and `failed_by_fetch` is the constructor a
failed build uses; `BackendError::fetch()` is the reader, `None` for the two variants that are not failures.

The one line the ticket was about is now a function of its own, `backend::docker`'s `build_failure`: it keeps the
sentence the row's reason carries and the class beside it, and a unit test measures both mappings with no daemon — a
build that named `Fetch::Pi` and one that named nothing. The provisioner passes `error.fetch()` into
`Transitioner::apply_failed`, which is the one entry point that can carry a class because `ProvisioningFailed` is the
one trigger whose failure can be classified. Every other move passes `None` and therefore clears the column.

`holosmith image build` is unchanged: `commands/image.rs` still reads `BuildError::fetch` and still answers 4, and the
row's class changes no verb's code.

## D3 — The app draws it, and the event payload does not grow

The session object gains one key, `status_fetch`, **declared beside `status_reason` and not in the table's order**: the
migration appends a column, so the row's field order — and with it the wire's — is the order a reader of a failure wants
(the sentence and the code for it together) rather than the table's own. The app is the reader that has to act on it:
`copy.ts`'s `paneText` takes the class and a failed session whose class is set draws `FETCH_UNANSWERED_NOTICE` instead of
`ERROR_NOTICE` — "a download its recipe pins did not answer, so this is the machine's network rather than the image" —
with the machine's own sentence, which names the host and what it serves, as the box's detail under it. A row that does
not carry the key **at all** is "no class" and not a class: `status_fetch` is this release's, a hub forwards a peer's
rows byte for byte, so a peer on the previous release reads `undefined`, and the rule asks `== null` rather than `null`.

**The `session.status` payload does not carry it, and the screen fills that gap from the row.** A frame is a state change
and the class belongs to one failure, so the payload grows nothing. Instead a frame that lands in `error` makes the
screen read the row **once** (`GET /api/sessions/{id}`) and draw that row's state, reason and class together; a read that
does not answer falls back to the frame, and a row that has left `error` paints nothing (the transition that moved it has
been shown already). The read is what makes a **replay** and a live failure one answer: entering a screen on a session
that is still `error` replays the whole log, and among those frames is the transition that failed it — painting that
frame as it came would draw the unclassified sentence over the classified one the row was just read in, which is the
defect this decision exists to remove. It costs one request for each `error` frame and none on any other frame, which is
what keeps it from being a poll of a machine that is already talking to the screen.

## D4 — One rule for a create's failed build, and the gate's marker

A create's build has no exit status, so the gate gets the class from the row. `create_failed_ending` is the one rule:
a row carrying a class is a **host fact** and ends the run 4 through `unreachable` — the marker and the code
`run_build` already prints for a verb's build — and a row carrying none is the tree's and fails the case. A row that
says neither lost the failure, which is a defect of its own.

`case_base_image_lazy` now has three arms that read it:

- **the real lazy arm**, which is the one ADR-0167 D3 left: a create whose base build could not reach a host ends
  `UNREACHABLE` with the row's sentence instead of `expected '0', got '1'`. A genuinely broken recipe still fails the
  case, because its row carries no class;
- **`ETARGET`**, a pin the registry does not have: the same create with the stand-in's build, the row carries no class,
  and the ending is 1 — the case stays red about a broken recipe, which is the arm that keeps the other honest;
- **`EAI_AGAIN`**, a registry that is away: the row carries `pi`, the create ends `UNREACHABLE` and 4, and the case
  reads that status and the marker line rather than becoming it.

The last two are a subshell's status, which is `case_base_image_fetch`'s own shape for the verb's pair: the ending is
the fact being measured, and nothing about the tree was judged by a synthetic outage. `fake_pinned_package_fetch` gains
`HS_PASSTHROUGH`, the machine's own `docker`, because a create is not one `docker build`: its worktree, its network
and the undo of a failed step are real calls, and a stand-in that refused them would fail the create at its network
step — before the build the case is about. `image inspect` stays refused, which is what makes the create build the base
at all.

## D5 — What this does not change

The verb's exit codes, the `session.status` payload, `docs/schema/previous.sql`, and the gate's phases: the two new
arms are cases and a helper, and no case was added. A daemonless machine still measures `case_base_image_fetch`'s pair
for the verb, and the arms here need the machine the case already requires.
