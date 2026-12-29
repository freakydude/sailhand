# Android

A phone or tablet near the printer can serve as its touch screen. It needs Android 7.0 or newer on a 64-bit ARM device
and a Moonraker reachable over the network. So far it has been tried in the emulator and on one phone.

## Install

Download `sailhand-<version>-arm64-v8a-prod-release.apk` from the
[releases](https://github.com/freakydude/sailhand/releases) and open it on the device. Allow installing from unknown
sources when Android asks. Then choose the printer on System → Printers.

<details>
<summary>Check the signature</summary>

```bash
apksigner verify --print-certs sailhand-<version>-arm64-v8a-prod-release.apk
```

The output must contain:

```text
Signer #1 certificate SHA-256 digest: bd3c83f2cd1096bc1eee5b43ad452781b0888510297b474c842a1b5e255aea16
```

</details>

## Update

Sailhand looks for a newer release once a day and shows it on System → Settings → About. **Download** opens the APK in
the browser; open the finished download to install it. The channel there follows the first build you installed and can
be changed or turned off.

[Obtainium](https://github.com/ImranR98/Obtainium) works as well: add the repository `freakydude/sailhand`, with
pre-releases for `beta`.

## Good to know

- The [live print picture](features.md#print) downloads the G-code over Wi-Fi. Switch it off under System → Settings →
  Display if that is too much.
- For a [bug report](bug-reports.md), System → Settings → Logs → **Export log** writes one text file with addresses, host
  names, uuids and user names replaced. It lands in `Download/Sailhand` (Android 7 to 9:
  `Android/data/de.freakydu.sailhand/files/Download`).
- The APK of a pull request (`…-dev-release.apk`) installs as a separate app, Sailhand Dev, with its own settings.
