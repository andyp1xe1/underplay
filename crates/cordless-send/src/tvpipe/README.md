# tvpipe subset

Copied from [tvpipe](https://github.com/mitsuhiko/tvpipe) `crates/tvpipe/src`, commit
`22111c0007e4241d7426b7c9e0e54f9859df8c0f`, Apache-2.0. References to
`docs/airplay-mirroring.md` and `ARCHITECTURE.md` in comments point to that repository.

Being replaced, see [`docs/ARCHITECTURE.md`](../../../../docs/ARCHITECTURE.md). Excluded from
clippy and from the comment rules.

| Files | Replacement |
|---|---|
| `codec/`, `net/http.rs` | Adapters for `wire/` |
| `airplay/secure.rs`, `airplay/timing.rs` | Adapters for `airplay/channel` and `airplay/time` |
| `airplay/pairing.rs`, `airplay/legacy_pair.rs` | Send the messages built by `airplay/pairing` and `airplay/legacy` |
| Other files in `airplay/`, `media/` | `airplay/` |
| `net/`, `storage.rs`, `types.rs`, `error.rs`, `util/` | `engine/`, `system/` |

## Changes

- `storage.rs`: rewritten. Stores pairings only, on disk or in memory.
- Audio is always ALAC and latency is always automatic. AAC-ELD and the latency and
  resolution options were removed.
- `airplay/session.rs`: FairPlay is always compiled in and used when the receiver offers it.
- `airplay/session.rs`: a SETUP refused after more than 1.5 s returns `not-approved`. It is not
  retried and not recorded as a PTP failure.
- `airplay/pair.rs`: removed the `pair` and `unpair` commands. Added `ON_OPEN`, called when a
  control connection opens.
- `airplay/pairing.rs`: status 400 from `/pair-pin-start` returns `not-approved`.
- `airplay/sink.rs`, `types.rs`: added `Sink::check`, which polls the connection state.
  `VideoInfo` carries SPS and PPS instead of `avcC`.
- `net/mdns.rs`: also queries from port 5353.
- `net/discover.rs`, `net/device.rs`: removed Chromecast discovery and table and JSON output.
- Removed tests that depend on removed code.
