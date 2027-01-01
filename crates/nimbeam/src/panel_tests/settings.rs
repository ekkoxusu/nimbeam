use super::*;
use nimbeam_core::{Chord, ENSEMBLE, Mode, Server};
#[test]
fn settings_remember_the_section_and_apply_read_only_to_new_threads() {
    let mut s = sample();
    press(&mut s, Shortcut::command(','));
    s.update(Msg::Preference(Preference::Mode(Mode::ReadOnly)));
    assert!(
        s.settings.prefs.mode == Mode::ReadOnly && s.save_settings && s.setup.mode == Mode::Ask
    );
    s.update(Msg::Preference(Preference::Show(Section::Appearance)));
    escape(&mut s);
    assert!(!s.in_settings);
    press(&mut s, Shortcut::command(','));
    assert!(s.in_settings && s.page.section == Section::Appearance);
    press(&mut s, Shortcut::command('n'));
    assert!(!s.in_settings && s.current.is_none() && s.setup.mode == Mode::ReadOnly);
}
#[test]
fn escape_cancels_permanent_deletion_without_leaving_the_archive() {
    let mut s = sample();
    s.show_section(Section::Archive);
    s.page.work = None;
    s.page
        .archive
        .get_or_insert_default()
        .push(Thread::new(8, "Archived", s.setup.clone()));
    s.dark = true;
    let delete = Confirmation::Delete(8);
    s.update(Msg::Preference(Preference::Ask(delete)));
    assert_eq!(s.page.confirm, Some(delete));
    assert!(s.page.work.is_none());
    escape(&mut s);
    assert!(s.in_settings && s.page.confirm.is_none() && s.page.work.is_none());
    s.update(Msg::Preference(Preference::Ask(delete)));
    s.update(Msg::Preference(Preference::Confirm(delete)));
    assert_eq!(s.page.work, Some(SettingsWork::Delete(8)));
}
#[test]
fn a_server_is_removed_after_the_question_even_when_the_list_changed() {
    let mut s = sample();
    let server = |name: &str| Server {
        name: name.into(),
        ..Server::default()
    };
    s.settings.servers = vec![server("a"), server("b")];
    let remove = |s: &State, name| {
        let msg = Msg::Server(ServerMsg::Remove(server(name)));
        s.removal(String::new(), msg)
    };
    s.update(remove(&s, "b"));
    assert_eq!(s.page.confirm, Some(Confirmation::Remove));
    s.settings.servers.insert(0, server("c"));
    s.update(Msg::Preference(Preference::Confirm(Confirmation::Remove)));
    assert_eq!(s.settings.servers, [server("c"), server("a")]);
    s.settings.prefs.confirm_delete = false;
    s.update(remove(&s, "a"));
    assert_eq!(s.settings.servers, [server("c")]);
}
#[test]
fn shortcut_overrides_survive_a_settings_round_trip_and_bad_commands_fall_back_independently()
-> serde_json::Result<()> {
    let mut s = sample();
    s.settings = serde_json::from_str(
        r#"{"shortcuts":{"archive_thread":["A+ShIFt+mod","mod+backspace"],"find":"","new_thread":"mod+k","changes":"shift+p","stop":42,"save":"mod+n","settings_about":"F12"}}"#,
    )?;
    assert!(shortcut_notice(&mut s) && !shortcut_notice(&mut s));
    for name in ["new_thread", "changes", "stop"] {
        assert!(s.notice.contains(name))
    }
    assert_eq!(
        shortcut(&s, "New thread"),
        shortcut(&sample(), "New thread")
    );
    assert!(shortcut(&s, "Find in thread").is_empty());
    assert_eq!(shortcut(&s, "Save"), shortcut(&s, "New thread"));
    assert_eq!(shortcut(&s, "Settings / About"), "F12");
    assert!(Chord::parse("shift+a").is_none() && Chord::parse("mod+f13").is_none());
    assert_eq!(Chord::parse("mod+shift+a"), Chord::parse("A+ShIFt+mod"));
    let text = serde_json::to_string(&s.settings)?;
    assert!(text.contains(r#""stop":42"#) && text.contains("A+ShIFt+mod"));
    s.settings = serde_json::from_str(&text)?;
    assert!(window_keys(&s, Shortcut::command('f')).is_none());
    assert!(!s.reading.search.open);
    press(&mut s, Shortcut::command(Key::Backspace));
    assert!(s.current.is_none());
    Ok(())
}
#[test]
fn the_recorder_isolates_typing_cancels_replaces_a_conflict_and_confirms_reset() {
    let mut s = sample();
    s.show_section(Section::Shortcuts);
    let at = s.settings.bindings().index["new_thread"];
    let record = || Msg::Preference(Preference::Shortcut(BindingEdit::Record(at, false)));
    s.update(record());
    assert!(s.page.recorder.is_some() && s.focus == Some(Focus::Menu("capture")));
    press(&mut s, Shortcut::new('a'));
    assert!(s.page.recorder.as_ref().is_some_and(|r| r.error));
    escape(&mut s);
    assert!(s.page.recorder.is_none() && s.in_settings && !s.save_settings);
    s.update(record());
    press(&mut s, Shortcut::command('k'));
    assert!(
        s.page
            .recorder
            .as_ref()
            .is_some_and(|r| r.conflict == "Search threads")
            && !s.timeline.search.open
    );
    s.update(Msg::Preference(Preference::Shortcut(BindingEdit::Replace)));
    assert!(s.save_settings && shortcut(&s, "Search threads").is_empty());
    assert_eq!(
        shortcut(&s, "New thread"),
        shortcut(&sample(), "Search threads")
    );
    s.update(Msg::Preference(Preference::Ask(Confirmation::Shortcuts)));
    assert_eq!(s.page.confirm, Some(Confirmation::Shortcuts));
    s.update(Msg::Preference(Preference::Confirm(
        Confirmation::Shortcuts,
    )));
    assert_eq!(
        serde_json::to_string(&s.settings.shortcuts).expect("bindings"),
        "{}"
    );
    s.update(Msg::Preference(Preference::Shortcut(BindingEdit::Filter(
        "NEW_THREAD".into(),
    ))));
    assert_eq!(s.page.filter, "NEW_THREAD");
    s.update(record());
    s.update(Msg::Preference(Preference::Shortcut(BindingEdit::Remove(
        at,
    ))));
    assert!(shortcut(&s, "New thread").is_empty());
    s.update(Msg::Preference(Preference::Shortcut(BindingEdit::Restore(
        at,
    ))));
    assert_eq!(
        serde_json::to_string(&s.settings.shortcuts).expect("bindings"),
        "{}"
    );
}
#[test]
fn custom_prompt_bindings_respect_input_methods_paste_and_the_send_preset() {
    let mut s = sample();
    s.settings = serde_json::from_str(
        r#"{"shortcuts":{"send":"f2","new_line":"enter","new_thread":"mod+v"}}"#,
    )
    .expect("settings");
    let enter = Key::Enter.into();
    let f2 = Key::F2.into();
    let plain = Mods::default();
    let command = Shortcut::command('v').mods;
    let shifted = Mods {
        shift: true,
        ..command
    };
    let line = |m| matches!(m, Some(Msg::Editor(EditorMsg::InsertLine)));
    assert!(line(prompt_key(&s, enter, plain)));
    assert!(matches!(prompt_key(&s, f2, plain), Some(Msg::Send)));
    assert!(prompt_key(&s, 'v'.into(), command).is_none());
    s.composer.composing = true;
    assert!(prompt_key(&s, f2, plain).is_none());
    s.composer.composing = false;
    s.update(Msg::Preference(Preference::Send(false)));
    assert!(!send_custom(&s) && matches!(prompt_key(&s, enter, plain), Some(Msg::Send)));
    assert!(prompt_key(&s, f2, plain).is_none());
    assert!(line(prompt_key(&s, enter, shifted)));
}
#[test]
fn a_refused_save_wipes_the_input_and_preserves_the_stored_credential() {
    let mut s = State {
        popup: Some(Agent::DeepSeek),
        in_settings: true,
        page: SettingsPage {
            section: Section::Agents,
            ..Default::default()
        },
        ..Default::default()
    };
    s.stage.usage.deepseek.environment = b"fallback".to_vec();
    let mut stored = b"first".to_vec();
    let mut save = KeyWork::new(KeyAction::Save);
    save.bytes = b"second".to_vec();
    let result = key_work(save, |_, _| Err(CredentialError::AccessDenied));
    assert!(result.bytes.is_empty());
    finish_key(&mut s, result);
    assert!(!s.notice.is_empty() && !s.notice.contains("second"));
    finish_key(
        &mut s,
        key_work(KeyWork::new(KeyAction::Read), |_, _| Ok(stored.clone())),
    );
    assert!(s.keys.status == KeyStatus::Stored && s.stage.usage.deepseek.value() == b"first");
    s.stage.usage.deepseek.finish();
    finish_key(
        &mut s,
        key_work(KeyWork::new(KeyAction::Delete), |_, _| {
            wipe(&mut stored);
            Ok(vec![])
        }),
    );
    assert!(s.keys.status == KeyStatus::Missing && s.stage.usage.deepseek.value() == b"fallback");
    assert!(stored.is_empty());
    wipe(&mut s.stage.usage.deepseek.environment);
}
#[test]
fn the_api_field_keeps_text_out_of_the_view_and_the_draft_and_wipes_it_on_escape() {
    let mut s = sample();
    s.installed = ENSEMBLE.to_vec();
    s.dark = true;
    s.setup.conductor = Agent::DeepSeek;
    s.stage.available = vec![s.setup.lead()];
    s.update(Msg::Keys(KeyMsg::Open));
    assert!(s.key_popup() && s.meters.open.is_none());
    finish_key(&mut s, KeyWork::new(KeyAction::Read));
    s.update(Msg::Keys(KeyMsg::Type(b"private-input".to_vec())));
    assert!(s.keys.input_len() == 13 && s.composer.text().is_empty());
    escape(&mut s);
    assert!(s.keys.input_len() == 0 && s.popup.is_none() && s.in_settings);
}

#[test]
fn the_go_key_popup_moves_focus_and_wipes_like_the_deepseek_key_popup() {
    let mut s = sample();
    s.in_settings = true;
    s.page.section = Section::Agents;
    s.popup = Some(Agent::OpenCode);
    finish_oc_key(&mut s, KeyWork::new(KeyAction::Read));
    assert!(s.meters.go_key.status == KeyStatus::Missing);
    s.update(Msg::Meter(MeterMsg::OpenCodeKey(KeyMsg::Edit)));
    assert_eq!(s.focus, Some(Focus::Menu("field")));
    s.update(Msg::Meter(MeterMsg::OpenCodeKey(KeyMsg::Type(
        b"private".to_vec(),
    ))));
    assert!(s.meters.go_key.input_len() == 7 && s.composer.text().is_empty());
    let mut stored = KeyWork::new(KeyAction::Read);
    stored.bytes = b"stored".to_vec();
    finish_oc_key(&mut s, stored);
    assert!(s.meters.go_key.status == KeyStatus::Stored);
    s.update(Msg::Meter(MeterMsg::OpenCodeKey(KeyMsg::Ask)));
    assert_eq!(s.focus, Some(Focus::Menu("cancel")));
    s.update(Msg::Meter(MeterMsg::OpenCodeKey(KeyMsg::Cancel)));
    assert_eq!(s.focus, Some(Focus::Menu("remove")));
    s.update(Msg::Meter(MeterMsg::OpenCodeKey(KeyMsg::Ask)));
    s.update(Msg::Meter(MeterMsg::OpenCodeKey(KeyMsg::Delete)));
    assert!(s.meters.go_key.action == Some(KeyAction::Delete));
}
