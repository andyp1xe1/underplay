use super::app::Look;

pub fn prepare() {}

pub fn watch(_: impl FnMut(Look) + Send + 'static) {}
