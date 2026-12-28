# From tvpipe

Copied from [tvpipe](https://github.com/mitsuhiko/tvpipe) `crates/tvpipe/src`, commit
`22111c0007e4241d7426b7c9e0e54f9859df8c0f`, Apache-2.0. Comments that mention
`docs/airplay-mirroring.md` or `ARCHITECTURE.md` mean the files in that repository.

Taken: `airplay`, `crypto`, most of `codec`, and parts of `net`, `media` and `util`.

Changed, apart from module paths and formatting:

- `storage.rs`: rewritten; keeps only pairings, in a folder or in memory.
- `airplay/session.rs`: FairPlay is always built in and used when the receiver offers it.
- `airplay/session.rs`: a receiver that takes long to refuse a session was asking someone:
  code `not-approved`, no second try, and no clock failure is remembered.
- `airplay/pair.rs`: the `pair` and `unpair` commands are gone; `ON_OPEN` tells when a
  receiver took a connection.
- `airplay/pairing.rs`: a PIN request nobody accepted has the code `not-approved`.
- `airplay/sink.rs`, `types.rs`: `Sink::check` tells whether the receiver is still there.
- `net/mdns.rs`: also searches from port 5353, which firewalls let through.
- `net/discover.rs`, `net/device.rs`: no Chromecast search, no tables or JSON.
- Tests that need the removed parts are gone.
