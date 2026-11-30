//! The window's side of a call ringing on the phone: ZapFast neither places
//! nor answers calls, so it only says who is calling and to answer there, in
//! a notification and in the window, and takes that word back once the call
//! is over. The call's entry reaches the chat and the Calls page through the
//! archive, as every other call's does.

use super::{App, notification_sound};
use crate::calls::PhoneCall;
use crate::model::Chat;

impl App {
    /// A call ringing on the phone, from the backend of the account being
    /// handled. It never rings here: while it rings on the phone the window
    /// says who is calling and to answer there, and once it is over the
    /// notification is taken back.
    pub(crate) fn handle_phone_only_call(&mut self, call: PhoneCall) {
        let account = self.account().id.clone();
        if !call.ringing {
            self.notifications.clear_call(&account, &call.chat);
            return;
        }
        let now = crate::util::now();
        let chat = self.chat(&call.chat);
        // A locked chat's call says nothing.
        if chat.is_some_and(|chat| chat.locked) {
            return;
        }
        let eligible = chat.is_none_or(|chat| call_notification_eligible(chat, now));
        let chat_sound = chat.and_then(|chat| chat.notification_sound.clone());
        let text = self.phone_only_call_text(&call);
        if !self.app_lock.is_locked() {
            self.toast(text.clone());
        }
        if !self.account().settings.notifications || !eligible {
            return;
        }
        let (title, body, picture) = if self.app_lock.is_locked() {
            // Behind the app lock the desktop learns that a call came, and
            // nothing about who is calling.
            (
                "ZapFast".to_owned(),
                crate::i18n::gettext(self.locale, "Incoming call").into_owned(),
                None,
            )
        } else {
            (
                self.chat_title_of(&call.chat),
                text,
                self.avatar(&call.chat),
            )
        };
        // Nothing rings here, so the notification makes the chat's own sound.
        let group = crate::model::ChatKind::from_id(&call.chat) == crate::model::ChatKind::Group;
        let sound = notification_sound(&self.settings, chat_sound, group, false);
        let waker = self.waker.clone();
        self.notifications.show(
            title,
            body,
            picture,
            sound,
            crate::notify::NotificationTarget {
                account,
                chat: call.chat.clone(),
                message: None,
            },
            std::sync::Arc::clone(&self.notification_opens),
            move || waker.wake(),
            false,
        );
    }

    /// Who is calling, and to answer on the phone.
    fn phone_only_call_text(&self, call: &PhoneCall) -> String {
        let caller = call.caller.clone().unwrap_or_else(|| call.chat.clone());
        let caller = self.display_name(&caller);
        if crate::model::ChatKind::from_id(&call.chat) == crate::model::ChatKind::Group {
            crate::i18n::gettext(
                self.locale,
                "{caller} is calling {group}. ZapFast doesn't take calls: answer on your phone.",
            )
            .replace("{caller}", &caller)
            .replace("{group}", &self.chat_title_of(&call.chat))
        } else if call.group {
            // A call among several people with no group behind it.
            crate::i18n::gettext(
                self.locale,
                "{caller} is calling you and others. ZapFast doesn't take calls: answer on your phone.",
            )
            .replace("{caller}", &caller)
        } else {
            crate::i18n::gettext(
                self.locale,
                "{caller} is calling you. ZapFast doesn't take calls: answer on your phone.",
            )
            .replace("{caller}", &caller)
        }
    }
}

/// Whether a call in this chat may raise a notification: the quiet rules a
/// message follows, without the unread one, since a call often comes to a
/// chat with nothing unread.
pub(super) fn call_notification_eligible(chat: &Chat, now: i64) -> bool {
    !chat.archived && !chat.muted(now) && !chat.locked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Backend, Command};
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    const ADA: &str = "15550001111@s.whatsapp.net";

    /// A window with one account whose commands a test can read.
    fn app(directory: &std::path::Path) -> (App, tokio::sync::mpsc::UnboundedReceiver<Command>) {
        let mut app = App::headless(AppDirs::under(directory), Settings::default()).0;
        let (backend, commands) = Backend::recording();
        app.backend = backend;
        app.chats.push(Chat::new(ADA.into(), "Ada".into()));
        (app, commands)
    }

    fn ringing(chat: &str, caller: Option<&str>, group: bool) -> PhoneCall {
        PhoneCall {
            chat: chat.to_owned(),
            caller: caller.map(str::to_owned),
            video: false,
            group,
            ringing: true,
        }
    }

    /// A call never rings here: the desktop and the window say who is
    /// calling, and to answer on the phone, and the notification goes once
    /// the call is over.
    #[test]
    fn a_call_is_told_not_rung() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _commands) = app(directory.path());
        let call = ringing(ADA, None, false);
        app.apply_backend_event(
            crate::backend::Event::PhoneOnlyCall(Box::new(call.clone())),
            true,
        );
        let said = "Ada is calling you. ZapFast doesn't take calls: answer on your phone.";
        assert_eq!(app.notifications.shown.len(), 1);
        assert_eq!(app.notifications.shown[0].title, "Ada");
        assert_eq!(app.notifications.shown[0].body, said);
        assert!(app.toasts.iter().any(|toast| toast.message == said));

        // Over: nothing more is said.
        let mut over = call;
        over.ringing = false;
        app.handle_phone_only_call(over);
        assert_eq!(app.notifications.shown.len(), 1);
    }

    /// A group's call names who rang and the group.
    #[test]
    fn a_groups_call_names_its_caller_and_its_group() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _commands) = app(directory.path());
        let group = "120363000000000009@g.us";
        app.chats.push(Chat::new(group.into(), "Book club".into()));
        app.handle_phone_only_call(ringing(group, Some(ADA), true));
        assert_eq!(app.notifications.shown.len(), 1);
        assert_eq!(app.notifications.shown[0].title, "Book club");
        assert_eq!(
            app.notifications.shown[0].body,
            "Ada is calling Book club. ZapFast doesn't take calls: answer on your phone."
        );
    }

    #[test]
    fn a_call_in_a_muted_chat_is_not_announced() {
        let now = crate::util::now();
        let mut chat = Chat::new(ADA.into(), "Ada".into());
        assert!(call_notification_eligible(&chat, now));
        chat.muted_until = Some(now + 3600);
        assert!(!call_notification_eligible(&chat, now));
        chat.muted_until = None;
        chat.archived = true;
        assert!(!call_notification_eligible(&chat, now));
        chat.archived = false;
        chat.locked = true;
        assert!(!call_notification_eligible(&chat, now));
    }
}
