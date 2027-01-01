use crate::view::{common::member_key, usage::*, widgets::*};
use crate::*;
use cpui::Ui;

/// The limits, resets and costs of every account in use.
pub(super) fn usage_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let usage = &s.stage.usage;
    let mut empty = true;
    for m in s.usage_members() {
        if !usage.show_usage(m.agent) {
            continue;
        }
        let totals = usage.totals(m, None);
        if !m.can_read() && totals.is_none() {
            continue;
        }
        if !std::mem::take(&mut empty) {
            menu_rule(ui, look);
        }
        ui.key(member_key(m), |ui| {
            account_usage(ui, s, look, m, false, totals);
        });
    }
    super::activity::activity(ui, s, look, empty);
}
