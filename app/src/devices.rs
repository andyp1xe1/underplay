use std::sync::Arc;

use cordless::{watch, CancellationToken, Options, Receiver};
use cordless_storage::{Directory, Memory, Storage};

pub const APP: &str = if cfg!(feature = "fake") {
    "cordless-dev"
} else {
    "cordless"
};

pub fn storage() -> Arc<dyn Storage> {
    match Directory::for_app(APP) {
        Some(directory) => Arc::new(directory),
        None => Arc::new(Memory::default()),
    }
}

pub fn options() -> Options {
    Options {
        storage: storage(),
        ..Options::default()
    }
}

pub fn lists(cancel: &CancellationToken) -> impl Iterator<Item = Vec<Receiver>> {
    let simulated = simulated();
    let lists = watch(cancel).into_iter().flatten();
    lists.map(move |mut found| {
        found.extend(simulated.iter().cloned());
        found
    })
}

#[cfg(feature = "fake")]
fn simulated() -> Vec<Receiver> {
    let all = cordless::fake::Fake::ALL.into_iter();
    all.filter_map(|fake| fake.start().ok()).collect()
}

#[cfg(not(feature = "fake"))]
fn simulated() -> Vec<Receiver> {
    Vec::new()
}
