# Remote access: your phone, and the tailnet

Read this to drive the machine from a phone or another computer: the LAN path, the tailnet path, and where TLS comes
from. [Back to README](../README.md).

Edit `/var/lib/holosmith/config.toml` on the host or through the cli service, then restart the controller so it reads
the new values: `docker compose restart controller` (run from this repository's checkout). `docker compose --profile cli
run --rm cli holosmith config validate` checks an edit before you restart.

## From your phone, on the same wifi

Listen beyond loopback and answer the address the phone types (`ip -4 -o addr show scope global`):

```toml
control_listen = "0.0.0.0:8080"
control_origin = "http://192.168.1.42:8080"
allowed_hosts  = ["192.168.1.42"]
```

Open `http://192.168.1.42:8080` on the phone, and open 8080 on the firewall if there is one.

- **Only `control_origin` may change anything, and it holds one address**, port included; `allowed_hosts` is a list and
  `localhost` always loads. A new LAN address is therefore an edit plus a controller restart — give the machine a DHCP
  reservation, or use the name it answers on, rather than chasing the address.
- **Plain HTTP on the wifi is not a secure context**: no installable app, and narrower rules for
  browser storage and the clipboard. The tailnet section is how to get HTTPS.
- **Anyone on the wifi who types the address can drive every session.** The host and origin checks stop another web
  page, not a person; the tailnet is how to stay off the shared network.

## Over a tailnet

`tailscale serve` is the operator's own step — the listener is your process, the tailnet is root's. The app is served
on **443** on the node's name, so the origin is that name.

1. `tailscale up` if this node is not logged in; `tailscale status --json | jq -r .Self.DNSName` gives the name
   (`laptop.tailnet.ts.net.`, trailing dot dropped).
2. Put it in `/var/lib/holosmith/config.toml` first — without it the tailnet page loads and every action is refused.
   The listener stays on loopback, because that is where `tailscale serve` connects from:

   ```toml
   control_origin = "https://laptop.tailnet.ts.net"
   allowed_hosts  = ["laptop.tailnet.ts.net"]
   ```

3. Restart the controller (`docker compose restart controller`) and then forward the port; the entry survives a
   reboot:

   ```bash
   sudo tailscale serve --bg --yes --https=443 http://127.0.0.1:8080
   ```

4. Open `https://laptop.tailnet.ts.net` from any device on the tailnet.

**Headscale issues no certificates**, so `--https` fails there: serve `--http=8080` instead, put the matching `:8080`
origin and name in `allowed_hosts`, and accept plain HTTP's cost.

## On a phone's home screen

Once the app answers on an `https` origin, the browser's own menu offers to add it to the home screen, and the
manifest an install reads lists the icons the app ships rather than leaving the tile to the launcher. It then opens
standalone — no address bar, no tabs — and it is the same app, on the same origin, as the browser tab.

- **Only a secure context can be installed.** That is the tailnet's `https` name or a certificate of your own; the
  wifi path above (`http://192.168.1.42:8080`) never is, so a browser there offers a plain bookmark and nothing else.
- **A launcher keeps the icon and the name it read at install time.** Remove the app and add it again after an icon
  changes: the server is right and the home screen still shows the old tile, because nothing re-reads it.

## A certificate of your own

The third way is to terminate TLS in front of `127.0.0.1:8080` and point the origins at that name — `docs/config.md`
has the block. The listener stays on loopback; only the proxy in front is reachable from outside.

## Optional hardening

`owner = "<your tailnet login>"` makes every request require that login, which `tailscale serve` supplies as a header.
Direct LAN access carries no header and is unaffected.
