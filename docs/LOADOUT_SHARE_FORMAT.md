# Sharing a mod list: file format

**Not built yet.** This is a design note, so that the manager and a short-link server can agree
before either is built. Today the app shares loadouts as `FMM1:` codes (`loadouts.rs`), and those
stay.

A list says which mods to use, in which order, with which settings, and where to get them. It never
holds the mods. Whoever opens it gets the mods from their authors.

## The file

UTF-8 JSON, ending in `.fablelist`, sent as `application/vnd.fablex.modlist+json`. The same JSON is
what a server would store.

| Field | Rule |
| --- | --- |
| `format` | Always `"fablex-modpack"`. |
| `version` | Whole number, now `1`. |
| `name` | 1 to 80 characters, no control characters. |
| `note` | Optional, up to 2,000 characters, shown as plain text. |
| `mods` | 1 to 500 mods in load order. A later one wins. No `id` twice. |

Each mod:

| Field | Rule |
| --- | --- |
| `id` | The mod's `mod_id`, by the SDK's rules. |
| `name` | Up to 80 characters. |
| `version` | Up to 64 characters, as in the manifest. |
| `enabled` | `true` or `false`. |
| `link` | Optional page to get the mod from. Must pass `SourceUrl`: `https` only, at most 1,024 bytes, no port, login, IP address or lookalike letters. |
| `source` | Optional, see below. |
| `settings` | Optional text of the mod's settings file (TOML). |
| `archive` | Optional `{ "sha256", "size" }` of the original download. |
| `content` | Optional `{ "sha256", "size" }` of the installed files. |

The whole file is at most 256 KB.

### `source`

- `{ "type": "nexus", "game", "mod_id", "file_id" }`: `game` is the name in Nexus addresses.
  `file_id` is there only if the exact file is known. It is never guessed, for example from the
  newest file.
- `{ "type": "github", "owner", "repo", "tag", "asset" }`
- `{ "type": "other" }`: only `link` says where.
- `{ "type": "none" }`: unknown, or a mod the sender made. The same as leaving `source` out.

### The two fingerprints

`archive` is the SHA-256 of the file as downloaded, which the app already records for `.zip`, `.7z`
and `.rar`. A mod added from a folder has none. `content` is over the installed files, sorted by path,
without the app's own install record. The same mod packed twice has two `archive` values and one
`content` value. **The two are never compared with each other.** Both only tell whether it is the same
file. Neither says that a mod is safe.

## Never in a list

Mod files, folder paths, user or PC names, other loadouts, saves, install dates, account names, keys,
and download addresses that hold a login or expire. The sender sees links and settings before
sharing and can leave them out.

## Reading a list

- Everything in it comes from a stranger. Check all of it before showing any of it.
- Unknown fields are ignored. An unknown `source` type counts as `other`.
- A higher `version` is refused with "Update the app to open this list". New optional fields do not
  raise it. Only a change that an old reader would get wrong does.
- One bad link does not spoil a list: the app drops it and says so. A server refuses the whole list, so
  the app must leave out links that `SourceUrl` refuses before it sends one.
- Opening a list installs nothing and switches nothing on. It becomes a new loadout next to the
  person's own.

## Examples

Small:

```json
{
  "format": "fablex-modpack",
  "version": 1,
  "name": "Night walk",
  "mods": [{ "id": "night_sky", "name": "Night Sky", "version": "1.4.0", "enabled": true }]
}
```

Full (made-up numbers):

```json
{
  "format": "fablex-modpack",
  "version": 1,
  "name": "Night walk",
  "note": "Best after the first quest.",
  "mods": [
    {
      "id": "night_sky",
      "name": "Night Sky",
      "version": "1.4.0",
      "enabled": true,
      "link": "https://www.nexusmods.com/examplegame/mods/12",
      "source": { "type": "nexus", "game": "examplegame", "mod_id": 12, "file_id": 345 },
      "settings": "stars = 400\n",
      "archive": {
        "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        "size": 48213
      }
    },
    {
      "id": "lantern",
      "name": "Lantern",
      "version": "0.3.1",
      "enabled": false,
      "link": "https://github.com/example/lantern/releases",
      "source": {
        "type": "github",
        "owner": "example",
        "repo": "lantern",
        "tag": "v0.3.1",
        "asset": "lantern.zip"
      }
    }
  ]
}
```

## Open questions

- Nexus' own address name for the game, and whether its terms allow what a server would do.
- Whether `content` is worth its cost before something uses it.
