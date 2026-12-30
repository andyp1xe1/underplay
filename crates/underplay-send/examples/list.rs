//! Lists the receivers on the network each time something changes.
//!
//! ```sh
//! cargo run --release -p underplay-send --example list
//! ```

#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use underplay_send::{watch, CancellationToken};

fn main() -> underplay_send::Result<()> {
    let start = Instant::now();
    for receivers in watch(&CancellationToken::new())? {
        println!("{:.1?}: {} receivers", start.elapsed(), receivers.len());
        for receiver in receivers {
            let model = receiver.model().unwrap_or("unknown model");
            println!("  {}, {model}, {}", receiver.name(), receiver.address());
        }
    }
    Ok(())
}
