pub fn is_first() -> bool {
    true
}

pub fn watch(_: impl FnMut() + Send + 'static) {}
