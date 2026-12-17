# Block Launcher

A small launcher for **Minecraft: Java Edition**, for groups of friends who run their own servers.

- Sign in with **Microsoft**, or with an account on your community's own login server
  ([authlib-injector](https://github.com/yushijinhun/authlib-injector) API, for example [Drasl](https://github.com/unmojang/drasl)).
- A community website sets everything up with one link: login server, servers in Multiplayer, and (optionally) where error reports go.
- Downloads the game and the right **Java** from Mojang's official servers. Nothing else to install.
- About 3 MB on Windows, built with [Tauri](https://tauri.app). Romanian and English.

Block Launcher is not affiliated with Mojang or Microsoft. "Minecraft" is a trademark of Mojang Synergies AB.

## For communities

Put a JSON file on your website (HTTPS only):

```json
{
  "format": 1,
  "name": "Our servers",
  "auth": { "type": "authlib-injector", "url": "https://auth.example.org/authlib-injector" },
  "site": "https://play.example.org/",
  "exchange": "https://play.example.org/launcher/exchange",
  "reports": "https://play.example.org/launcher/report",
  "version": "1.21.4",
  "servers": [ { "name": "Survival", "address": "mc.example.org" } ]
}
```

| Field | Meaning |
|---|---|
| `name` | Shown under the launcher title. |
| `auth` | Optional. Login server (authlib-injector API root). Without it, only Microsoft accounts. |
| `site` | Optional. Opened by "Create one on the website". |
| `exchange` | Optional. `POST {"code": "..."}` → `{"accessToken", "clientToken", "profile": {"id", "name"}}`, for links that sign the player in. |
| `reports` | Optional. Error reports are `POST`ed here as JSON. Without it, nothing is ever sent. |
| `version` | Optional. Minecraft version your servers run, preselected. |
| `servers` | Added at the top of the Multiplayer list (the player's own servers are kept). |

Then link to it from your website:

```
blocklauncher://open?config=https://play.example.org/launcher/config.json
blocklauncher://open?config=https://play.example.org/launcher/config.json&code=ONE-TIME-CODE
```

The launcher re-reads the file at every start, so changes reach everyone. With `code`, the launcher signs in
without the player typing a password: your site makes a login token, keeps it under a random code for a few minutes,
and gives it once to whoever presents the code. Never put passwords or tokens in the file itself.

## Building

Only Docker is needed:

```bash
tools/build.sh image     # once
tools/build.sh test      # unit tests
tools/build.sh linux     # AppImage
tools/build.sh windows   # Windows installer (MinGW cross-build)
```

Releases are built by GitHub Actions (`.github/workflows/release.yml`) when a `v*` tag is pushed.
Automatic updates come from this repository's releases and are verified with the Tauri updater key.

## Download

Get the installer from the [latest release](https://github.com/blklnch/block-launcher/releases/latest).

## Code signing

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).
See the [code signing policy](CODE_SIGNING.md).

## Privacy

The launcher talks only to Mojang/Microsoft, to authlib-injector's download site (once), to the update feed of this
repository, and to the community you chose. It sends nothing to the project maintainers. Your account is stored in
your own app-data folder.

## License

MIT
