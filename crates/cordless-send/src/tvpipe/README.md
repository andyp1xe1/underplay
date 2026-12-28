# tvpipe subset

Copied from [tvpipe](https://github.com/mitsuhiko/tvpipe) `crates/tvpipe/src`, commit
`22111c0007e4241d7426b7c9e0e54f9859df8c0f`, Apache-2.0. References to `ARCHITECTURE.md` in
comments point to that repository.

Contains discovery and the pairing store, which will move to `system/`. Excluded from clippy and
from the comment rules.

## Changes

- `storage.rs`: rewritten. Stores pairings only, on disk or in memory.
- `net/mdns.rs`: also queries from port 5353.
- `net/discover.rs`, `net/device.rs`: removed Chromecast discovery and table and JSON output.
- Removed tests that depend on removed code.
