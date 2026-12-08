# The container this session runs in

<!-- Written to <pi-home>/AGENTS.md on every start by crates/holosmith/src/backend/docker.rs; a session reads that copy, not this file. -->

You are in a Holosmith session's own container. `HS_SESSION_ID` names the session, and everything this session owns is
named from it: `/work` is this session's own git worktree, checked out on branch `agent/<id>`, and it is the tree you
edit. There is **no Docker daemon** here and no `ssh`, so nothing in this container can start a container or reach
another machine, and what you can run is what the image installed when it was built. The writable paths are `/work`,
`/tmp` and the agent directory `PI_CODING_AGENT_DIR` names; everything else belongs to the image.
