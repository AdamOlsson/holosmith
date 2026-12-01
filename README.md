# Holosmith

Holosmith runs coding agents in isolated Docker containers on a machine you own, and you drive them from a browser —
the same page on a laptop and on a phone. Each agent gets its own git worktree, its own network and its own
transcript; you review the diff and land it. Provider keys never enter a container.

Requirements: Linux with systemd (240 or newer for a promotion's job), Docker, git 2.38 or newer, and a provider key —
[what each one is for](docs/requirements.md).

## Quick start

```bash
git clone https://github.com/AdamOlsson/holosmith && cd holosmith
scripts/deploy.sh                # the tree, the two images, the unit; waits for /api/health
holosmith key set opencode-go    # paste the key, then Enter
holosmith project add https://github.com/you/project
```

The deploy is a **script in this repository**, not a verb of the binary (ADR-0134): a machine with a checkout is the
machine that deploys, and a machine without one upgrades by carrying four files to it —
[troubleshooting](docs/troubleshooting.md) says which.

The last command clones the repository into the projects root and prints the name the new-session form takes
(`project`). Open <http://localhost:8080>, type that name in **New session**, press **Start session**.

If Docker says permission denied, your account is not in the `docker` group. Run this, log back in, and repeat the
deploy:

```bash
sudo usermod -aG docker $USER
```

No `sudo` is needed for the deploy itself: it belongs to your own account, and everything lives in
`~/.local/share/holosmith`. Re-running it is safe — a second run of the same tree repairs, and changes nothing.

## Next steps

- [The agent cannot reach the Internet](docs/egress.md) — off by default, and that is not a gap: **a session has no
  network, so what it needs is installed and cached when its image is built**, not while the agent runs — a toolchain
  above all, since a session builds with what its image holds. The narrower question, which hosts a session given
  Internet access may reach, is that page's subject.
- [Use it from your phone](docs/remote-access.md) — the LAN, the tailnet, and where TLS comes from.
- [Drive several machines from one page](docs/hub.md) — a hub and its host registry.
- [Rotate a tool key](docs/keys.md) — store a new one and prove the host accepts it.
- [Something broke](docs/troubleshooting.md) — start with `holosmith doctor`.
- [Configuration](docs/config.md), [architecture](docs/architecture.md), [glossary](GLOSSARY.md),
  [decisions](docs/adr/).

## Everyday commands

```bash
scripts/deploy.sh                    # install, repair, upgrade, roll back; re-running is safe
holosmith status                     # role, version, uptime, sessions, proxies
holosmith logs -f                    # journalctl --user -u holosmith.service
holosmith doctor --full              # every check, including the network self-test
holosmith doctor --deploy            # would an install go ahead here? the deploy's preflight, alone
holosmith image build --product      # the two images this binary belongs in, built now
holosmith key vapid                  # the Web Push pair, once; a deploy's tree phase calls this for you
holosmith uninstall [--purge]        # unit, proxies, networks; --purge takes the data root too
```

## Building from source

Rust 1.100+, Node.js and npm for `web/`, and the musl cross linker on `PATH` — or none: `scripts/build.sh` takes it
from `PATH` first, then from this tree's `toolchains/`, and fetches the pinned tarball into `toolchains/` when neither
has one. It writes `dist/<triple>/holosmith` with the `.sha256` a promotion reads beside it, and
`scripts/build.sh --profile dev` writes a debug binary to `target/<triple>/dev/holosmith` without touching `dist/`.
`scripts/verify.sh` is the gate, and `AGENTS.md` has the repository rules. Put the artifact in
a directory on your `PATH` — the quick start uses `~/.local/bin`.
