# Remote access: your phone, and the tailnet

Read this to drive the machine from a phone or another computer. The controller listens on loopback; the fixed
`tls-proxy` Compose service is the one supported external listener, serving HTTPS on the tailnet address.
[Back to README](../README.md).

Edit `/var/lib/holosmith/config.toml` on the host or through the cli service, then validate the edit. A changed
origin needs both the controller and `tls-proxy` restarted so they read the new values:

```bash
docker compose --profile cli run --rm cli holosmith config validate
docker compose restart controller tls-proxy
```

## Prerequisites

- The machine is on a tailnet: `tailscale up` on the host, or a Headscale tailnet whose daemon provides the
  `tailscale0` interface. Holosmith does not install or configure Tailscale or Headscale.
- `tls-proxy` is the fixed Compose service built from the `tls` target. It is not one of the session proxies and is
  not attached to a session network.
- The controller stays on its loopback listener; `tls-proxy` forwards to the configured loopback `control_listen`
  (default `127.0.0.1:8080`) and refuses a non-loopback or port-0 value.

## Serve the app over the tailnet

1. Find this node's tailnet name (`tailscale status --json`, or the name your Headscale administrator gave the
   node). Use the bare name the browser will open, without a path or trailing dot.
2. Put the name and a non-zero port in `/var/lib/holosmith/config.toml`. The origin must be `https://`: `tls-proxy`
   takes its site host and listening port from `control_origin` and refuses a non-HTTPS origin, port 0 or an invalid
   port. It holds no capabilities, so use an unprivileged port such as 8080. `allowed_hosts` is the controller's
   separate `Host` allow-list, so list the bare name there:

   ```toml
   control_origin = "https://laptop.tailnet.ts.net:8080"
   allowed_hosts  = ["laptop.tailnet.ts.net"]
   ```

3. Start or restart the stack (`docker compose up -d --build`, or `docker compose restart controller tls-proxy` after
   editing the file) and open `https://laptop.tailnet.ts.net:8080` from a device on the tailnet. The tailnet ACL must
   allow that TCP port.
4. Install the **TLS root** on that device once. The public certificate is
   `<data_root>/tls/root.crt` (by default `/var/lib/holosmith/data/tls/root.crt`), exposed as a symlink into Caddy's
   state; its private key stays on the host under `<data_root>/tls` (mode 0700 directories, 0600 files). On a phone or
   laptop, download or copy `root.crt` and trust it as a CA certificate for the browser/device. Never copy the private
   key.

Modern browsers show a certificate warning until the device trusts this root. The root stays the same across
Caddy's automatic certificate renewals, and because the symlink is relative, moving the whole data root (and
updating `data_root` in the config) keeps the same root and trust working. Delete the data root and the CA is
recreated with a new root, so each device must install the new `root.crt` again.

- **Tailscale and Headscale both work.** `tls-proxy` issues its certificates from Caddy's internal CA, not from
  Tailscale's own certificate authority, so Headscale's lack of node certificates is not a limitation.
- **Only the tailnet address is bound.** `tls-proxy` discovers the single IPv4 address of `tailscale0` and binds
  that address on the port named by `control_origin`. It fails closed when the interface or its IPv4 address is
  missing — no tailnet, no listener — and never falls back to `0.0.0.0` or a LAN address. Exposing the machine to the
  open Internet or an untrusted LAN is intentionally unsupported; use tailnet ACLs to decide which devices may reach
  the node.
- **`owner` is not supplied by `tls-proxy`.** `tls-proxy` does not inject a `Tailscale-User-Login` header, so setting
  `owner` does not restrict clients through this path; rely on tailnet ACLs instead.
- **Plain HTTP on a LAN is not a supported remote path.** The tailnet name over HTTPS with the installed root is the
  remote route.
- **Dictation needs a secure context.** The browser microphone is available on the tailnet HTTPS origin once the
  device trusts `root.crt`, and on `http://localhost` on the machine itself; a plain HTTP LAN address cannot record.
  The dictation service stays local to the machine on loopback and is never an external listener; `tls-proxy` remains
  the only external listener.

## On a phone's home screen

Once the app answers on an `https` origin, the browser's own menu offers to add it to the home screen, and the
manifest an install reads lists the icons the app ships rather than leaving the tile to the launcher. It then opens
standalone — no address bar, no tabs — and it is the same app, on the same origin, as the browser tab.

- **Only a secure context can be installed.** The tailnet `https` origin is secure once the device trusts
  `root.crt`; plain HTTP never is, so a browser there offers a plain bookmark and nothing else.
- **A launcher keeps the icon and the name it read at install time.** Remove the app and add it again after an icon
  changes: the server is right and the home screen still shows the old tile, because nothing re-reads it.
