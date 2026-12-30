pub(crate) struct Latest<T> {
    newest: Option<T>,
    is_wanted: bool,
}

impl<T> Default for Latest<T> {
    fn default() -> Latest<T> {
        Latest {
            newest: None,
            is_wanted: false,
        }
    }
}

impl<T> Latest<T> {
    pub(crate) fn put(&mut self, value: T) -> Option<T> {
        self.newest = Some(value);
        self.take_if_wanted()
    }

    pub(crate) fn want(&mut self) -> Option<T> {
        self.is_wanted = true;
        self.take_if_wanted()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn take(&mut self) -> Option<T> {
        self.newest.take()
    }

    fn take_if_wanted(&mut self) -> Option<T> {
        let value = self.newest.take_if(|_| self.is_wanted)?;
        self.is_wanted = false;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_only_the_newest_and_only_on_request() {
        let mut latest = Latest::default();
        assert_eq!((latest.put(1), latest.put(2)), (None, None));
        assert_eq!(latest.want(), Some(2));
        assert_eq!(latest.want(), None);
        assert_eq!((latest.put(3), latest.put(4)), (Some(3), None));
        assert_eq!(latest.want(), Some(4));
    }
}
