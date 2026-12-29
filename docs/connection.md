# Printers and network

Sailhand finds the Moonraker on its own host by itself. This page is for several printers, a login, HTTPS and Wi-Fi.

## Several printers

One Sailhand operates several printers, one at a time. System → Printers lists the printer in use, saved printers
that answer, printers found on the network and saved printers that do not answer. A tap switches and saves; the bin
removes a saved printer with its login and certificate. **Add** takes an address by hand, e.g. `http://voron.local`
behind nginx. A running print goes on when switching.

Printers announce themselves when Moonraker's zeroconf component is enabled in `moonraker.conf`:

```ini
[zeroconf]
```

Sailhand connects to the printer chosen last, else to `--moonraker`, else to `http://127.0.0.1:7125`. If the printer
does not answer, the screen offers the list; it never switches by itself. Hidden macros are kept per printer; presets,
step sizes and display settings apply to all.

## Moonraker login

On the printer host Moonraker usually trusts `localhost` (`trusted_clients`), and no login is needed. Otherwise, for
example with Sailhand on another machine or `force_logins: True`, the screen asks for a login:

- **Log in on the screen** with a Moonraker user. Sailhand keeps only the refresh token, not the password, until it
  expires (`login_timeout`, 90 days by default) or the user logs out. Logging out, also in Mainsail or Fluidd, ends
  every login of that user, so give the display a user of its own.
- **API key** in the credentials file. Moonraker hands it out to a trusted client:

  ```bash
  curl http://localhost:7125/access/api_key
  ```

The credentials are kept per address in `~/.config/sailhand/credentials.json` (Windows:
`%APPDATA%\sailhand\credentials.json`), readable by the owner only, and never in `printer_data`, which Moonraker serves.

```json
{
  "moonraker": {
    "http://printer.local:7125": { "api_key": "<Moonraker's API key>" }
  }
}
```

Newer Moonraker versions also check the host name in the address:

- A trusted display stays trusted under an IP address of the printer, `localhost`, `<hostname>` and `<hostname>.local`.
  Under another name, e.g. `voron.fritz.box`, the screen asks for a login and shows "Unauthorized Host domain". Use one
  of the addresses above or allow the name in `moonraker.conf`.
- Once `allowed_hosts` is set, Moonraker answers only under the names listed there, otherwise the screen shows
  "Moonraker refuses this address". List every name and IP address in use, also `127.0.0.1` for a display on the
  printer host:

  ```ini
  [authorization]
  allowed_hosts:
    127.0.0.1:7125
    voron.fritz.box:7125
  ```

## Encrypted connection (HTTPS)

An `https://` address connects with TLS, e.g. `https://printer.local:7130`. Moonraker serves TLS on `ssl_port` (7130
by default) once `ssl_certificate_path` and `ssl_key_path` are set in its `[server]` section; a reverse proxy such as
nginx works as well. With `http://` the connection, and the password of a login, is not encrypted.

Sailhand offers the post-quantum key exchange X25519MLKEM768 first. The server uses it only if its TLS library knows
it (OpenSSL 3.5 or later); otherwise the connection uses X25519 as before.

A certificate the system trusts (e.g. Let's Encrypt) is accepted. For a self-signed one the screen shows the SHA-256
fingerprint and asks. Compare it on the printer host first:

```bash
openssl x509 -noout -fingerprint -sha256 -in <ssl_certificate_path>
```

Trusted certificates are kept per address in the credentials file. If the printer later presents another one, the
screen shows both fingerprints and asks again. To forget a certificate, delete its line:

```json
{
  "moonraker": {},
  "certificates": {
    "https://printer.local:7130": "3F:A1:9C:07:…:5E:22:B0:4D"
  }
}
```

`sailhand --report` uses the trusted certificates as well.

## Wi-Fi and Ethernet

Moonraker reports the network but cannot change it, so Sailhand talks to NetworkManager over D-Bus. Wi-Fi (connect
including WPA3 and hidden networks, forget, on and off) and Ethernet (connect, disconnect) are offered when:

- Sailhand runs on Linux with NetworkManager (default on Raspberry Pi OS Bookworm and newer);
- Moonraker runs on the same host (`localhost`), so the changed network is the printer's;
- the user is in the group `netdev`, which the polkit rule `50-sailhand.rules` allows the NetworkManager actions.

The installer sets up both. With a package add the user yourself and restart Sailhand:

```bash
sudo groupadd -f netdev
sudo usermod -aG netdev $USER
```

Otherwise the page only shows the host's interfaces and addresses as Moonraker reports them. Changing the network
while printing asks first, since the connection may drop.
