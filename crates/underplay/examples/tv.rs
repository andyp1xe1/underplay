//! Shows a second screen, an existing screen or a window on a receiver.
//!
//! ```sh
//! cargo run --release -p underplay --example tv -- "Living Room" [existing|window]
//! ```
//!
//! Enter `second`, `existing` or `window` to change it. Ends with Ctrl-C, on the receiver, or by
//! stopping the screen in the desktop.

#![allow(clippy::disallowed_methods)]

use std::sync::Arc;
use std::time::Duration;

use underplay::{find, show, CancellationToken, Directory, Options, Receiver, Source, Step};

fn source(name: &str) -> Source {
    match name.trim() {
        "existing" => Source::Existing,
        "window" => Source::Window,
        _ => Source::Virtual,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("give the receiver's name or address")?;
    let cancel = CancellationToken::new();
    let on_signal = cancel.clone();
    ctrlc::set_handler(move || on_signal.cancel())?;
    let receiver = match Receiver::at(&name) {
        Ok(receiver) => receiver,
        Err(_) => find(&name, Duration::from_secs(10), &cancel)?,
    };
    let options = Options {
        storage: Arc::new(
            Directory::for_app("underplay-examples").ok_or("no configuration directory")?,
        ),
        cancel,
        ..Options::default()
    };
    let first = source(&args.next().unwrap_or_default());
    let (tv, steps) = show(&receiver, first, options)?;
    let mut tv = Some(tv);
    for step in steps {
        match step {
            Step::AwaitingApproval => println!("Waiting. If the TV or Mac asks, choose Accept."),
            Step::Code(code, answer) => {
                println!("{code:?}:");
                if let Some(Ok(line)) = std::io::stdin().lines().next() {
                    answer.send(line);
                }
            }
            Step::WrongCode => println!("Wrong code."),
            Step::Opening(kind) => println!("Opening {kind:?}. The desktop may ask."),
            Step::Showing(kind) => {
                println!("Showing {kind:?}. The speaker is {:?}.", receiver.name());
                if let Some(tv) = tv.take() {
                    std::thread::spawn(move || {
                        for line in std::io::stdin().lines().map_while(Result::ok) {
                            tv.change(source(&line));
                        }
                        std::mem::forget(tv);
                    });
                }
            }
            Step::Interrupted => println!("Connection lost. Trying again."),
            Step::Problem(error) => println!("{error}"),
            Step::Ended(end) => println!("Ended: {end:?}"),
            _ => {}
        }
    }
    Ok(())
}
