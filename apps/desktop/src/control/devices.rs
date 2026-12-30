use std::sync::Arc;

use cordless::{paired, watch, CancellationToken, Options, Receiver};
use cordless_storage::{Directory, Memory, Storage};

use super::settings::Settings;
use crate::platform;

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

pub fn options(settings: &Settings) -> Options {
    let mut options = Options {
        storage: storage(),
        ..Options::default()
    };
    if let Some(name) = platform::computer_name() {
        options.name = name;
    }
    settings.apply(&mut options);
    options
}

pub fn are_saved() -> bool {
    paired(&*storage()).is_ok_and(|names| !names.is_empty())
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
