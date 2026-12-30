use std::collections::BTreeMap;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub(crate) struct Lent<T> {
    items: BTreeMap<u64, T>,
    next: u64,
    returns: UnboundedSender<u64>,
}

pub(crate) struct Loan {
    id: u64,
    returns: UnboundedSender<u64>,
}

impl Drop for Loan {
    fn drop(&mut self) {
        let _ = self.returns.send(self.id);
    }
}

impl<T> Lent<T> {
    pub(crate) fn new() -> (Lent<T>, UnboundedReceiver<u64>) {
        let (returns, returned) = unbounded_channel();
        let lent = Lent {
            items: BTreeMap::new(),
            next: 0,
            returns,
        };
        (lent, returned)
    }

    pub(crate) fn lend(&mut self, item: T) -> Loan {
        let id = self.next;
        self.next += 1;
        self.items.insert(id, item);
        let returns = self.returns.clone();
        Loan { id, returns }
    }

    pub(crate) fn take_back(&mut self, id: u64) -> Option<T> {
        self.items.remove(&id)
    }

    pub(crate) fn take_all(&mut self) -> impl Iterator<Item = T> {
        std::mem::take(&mut self.items).into_values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_comes_back_when_its_loan_is_dropped() {
        let (mut lent, mut returned) = Lent::new();
        let (first, second) = (lent.lend("first"), lent.lend("second"));
        assert!(returned.try_recv().is_err());
        drop(second);
        let id = returned.try_recv().unwrap();
        assert_eq!(lent.take_back(id), Some("second"));
        assert_eq!(lent.take_all().collect::<Vec<_>>(), ["first"]);
        drop(first);
        let id = returned.try_recv().unwrap();
        assert_eq!(lent.take_back(id), None);
    }
}
