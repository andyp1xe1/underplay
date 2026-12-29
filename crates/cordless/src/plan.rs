use crate::Kind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    CancelOpening,
    Open(u32, Kind),
    EndCurrent,
    ShowBlack,
    Start(u32, Kind),
    Discard,
    Report(Kind),
    Finish(Finish),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finish {
    ByDesktop,
    Refused,
}

#[derive(Default)]
pub(crate) struct Plan {
    current: Option<(u32, Kind)>,
    opening: Option<(u32, Kind)>,
    made_way: bool,
    is_lost: bool,
    last: u32,
}

impl Plan {
    pub(crate) fn change(&mut self, kind: Kind) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.opening.take().is_some() {
            actions.push(Action::CancelOpening);
        }
        match self.current {
            Some((_, Kind::Virtual)) if kind == Kind::Virtual => {
                actions.push(Action::Report(kind));
                return actions;
            }
            Some((_, Kind::Virtual)) if kind.asks_the_user() => {
                self.current = None;
                self.made_way = true;
                actions.extend([Action::EndCurrent, Action::ShowBlack]);
            }
            _ => {}
        }
        actions.push(self.open(kind));
        actions
    }

    fn open(&mut self, kind: Kind) -> Action {
        self.last += 1;
        self.opening = Some((self.last, kind));
        Action::Open(self.last, kind)
    }

    pub(crate) fn opened(&mut self, id: u32, succeeded: bool) -> Vec<Action> {
        let Some((_, kind)) = self.opening.take_if(|opening| opening.0 == id) else {
            return vec![Action::Discard];
        };
        if succeeded {
            let old = self.current.replace((id, kind));
            self.made_way = false;
            let end = old.map(|_| Action::EndCurrent);
            let start = [Action::Start(id, kind), Action::Report(kind)];
            return end.into_iter().chain(start).collect();
        }
        if let Some((_, kind)) = self.current {
            return vec![Action::Report(kind)];
        }
        if std::mem::take(&mut self.made_way) {
            return vec![self.open(Kind::Virtual)];
        }
        vec![Action::Finish(Finish::Refused)]
    }

    pub(crate) fn pictures_ended(&self, id: u32) -> Vec<Action> {
        let is_current = self.current.is_some_and(|current| current.0 == id);
        let finish = is_current.then_some(Action::Finish(Finish::ByDesktop));
        finish.into_iter().collect()
    }

    pub(crate) fn connection_lost(&mut self) {
        self.is_lost = true;
    }

    pub(crate) fn connected(&mut self) -> Vec<Action> {
        let was_lost = std::mem::take(&mut self.is_lost);
        let shown = self.current.filter(|_| was_lost && self.opening.is_none());
        shown
            .map(|(_, kind)| Action::Report(kind))
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Action::*;
    use super::*;

    fn showing(kind: Kind) -> Plan {
        let mut plan = Plan::default();
        assert_eq!(plan.change(kind), [Open(1, kind)]);
        assert_eq!(plan.opened(1, true), [Start(1, kind), Report(kind)]);
        plan
    }

    #[test]
    fn a_refusal_at_the_start_ends_the_show() {
        for kind in [Kind::Virtual, Kind::Existing, Kind::Window] {
            let mut plan = Plan::default();
            plan.change(kind);
            assert_eq!(plan.opened(1, false), [Finish(super::Finish::Refused)]);
        }
    }

    #[test]
    fn the_virtual_screen_is_gone_before_the_user_is_asked() {
        for kind in [Kind::Existing, Kind::Window] {
            let actions = showing(Kind::Virtual).change(kind);
            let expected = [EndCurrent, ShowBlack, Open(2, kind)];
            assert_eq!(actions, expected);
        }
    }

    #[test]
    fn a_connection_is_reported_only_if_it_was_lost() {
        let mut plan = showing(Kind::Virtual);
        assert_eq!(plan.connected(), []);
        plan.connection_lost();
        assert_eq!(plan.connected(), [Report(Kind::Virtual)]);
        assert_eq!(plan.connected(), []);
    }

    #[test]
    fn a_connection_during_a_question_is_not_reported() {
        let mut plan = showing(Kind::Existing);
        plan.change(Kind::Window);
        plan.connection_lost();
        assert_eq!(plan.connected(), []);
        assert_eq!(plan.opened(2, false), [Report(Kind::Existing)]);
    }

    #[test]
    fn a_refusal_brings_the_virtual_screen_back() {
        let mut plan = showing(Kind::Virtual);
        plan.change(Kind::Window);
        let reopened = [Open(3, Kind::Virtual)];
        assert_eq!(plan.opened(2, false), reopened);
        let shown = [Start(3, Kind::Virtual), Report(Kind::Virtual)];
        assert_eq!(plan.opened(3, true), shown);
    }

    #[test]
    fn choosing_the_virtual_screen_again_cancels_the_question() {
        let mut plan = showing(Kind::Virtual);
        plan.change(Kind::Window);
        let actions = plan.change(Kind::Virtual);
        let expected = [CancelOpening, Open(3, Kind::Virtual)];
        assert_eq!(actions, expected);
        assert_eq!(plan.opened(2, false), [Discard]);
        assert_eq!(plan.opened(2, true), [Discard]);
    }

    #[test]
    fn other_sources_continue_until_the_new_one_is_chosen() {
        for (old, new) in [
            (Kind::Existing, Kind::Window),
            (Kind::Window, Kind::Virtual),
        ] {
            let mut plan = showing(old);
            assert_eq!(plan.change(new), [Open(2, new)]);
            let swapped = [EndCurrent, Start(2, new), Report(new)];
            assert_eq!(plan.opened(2, true), swapped);
        }
        let mut plan = showing(Kind::Existing);
        plan.change(Kind::Window);
        assert_eq!(plan.opened(2, false), [Report(Kind::Existing)]);
        assert_eq!(plan.current, Some((1, Kind::Existing)));
    }

    #[test]
    fn the_virtual_screen_is_not_replaced_by_itself() {
        let mut plan = showing(Kind::Virtual);
        assert_eq!(plan.change(Kind::Virtual), [Report(Kind::Virtual)]);
    }

    #[test]
    fn the_user_can_choose_another_window() {
        let mut plan = showing(Kind::Window);
        assert_eq!(plan.change(Kind::Window), [Open(2, Kind::Window)]);
        assert_eq!(plan.opened(2, false), [Report(Kind::Window)]);
        plan.change(Kind::Window);
        let swapped = [EndCurrent, Start(3, Kind::Window), Report(Kind::Window)];
        assert_eq!(plan.opened(3, true), swapped);
    }

    #[test]
    fn an_application_can_replace_its_pictures() {
        let mut plan = showing(Kind::App);
        let actions = plan.change(Kind::App);
        assert_eq!(actions, [Open(2, Kind::App)]);
    }

    #[test]
    fn only_the_current_source_can_end_the_show() {
        let mut plan = showing(Kind::Window);
        plan.change(Kind::Virtual);
        plan.opened(2, true);
        assert_eq!(plan.pictures_ended(1), []);
        assert_eq!(plan.pictures_ended(2), [Finish(super::Finish::ByDesktop)]);
    }

    #[test]
    fn something_is_shown_or_opening_until_the_show_ends() {
        let kinds = [Kind::Virtual, Kind::Existing, Kind::Window, Kind::App];
        for number in 0..4096u32 {
            let mut plan = Plan::default();
            plan.change(kinds[(number % 4) as usize]);
            for turn in 1..6 {
                let choice = number >> (2 * turn) & 3;
                let opening = plan.opening.map(|opening| opening.0);
                let actions = match (choice, opening) {
                    (0, Some(id)) => plan.opened(id, true),
                    (1, Some(id)) => plan.opened(id, false),
                    _ => plan.change(kinds[(choice as usize + turn) % 4]),
                };
                let has_ended = actions.iter().any(|action| matches!(action, Finish(_)));
                if has_ended {
                    break;
                }
                let is_visible = plan.current.is_some() || plan.opening.is_some();
                assert!(is_visible, "{number}: {actions:?}");
            }
        }
    }
}
