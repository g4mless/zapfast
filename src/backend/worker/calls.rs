//! The worker's side of calls: a call ringing on the phone, and the entries the Calls page lists.
//!
//! ZapFast neither places nor answers calls. An offer that reaches this device is told to the
//! window (who is calling, and to answer on the phone), and nothing goes back to WhatsApp, so the
//! phone keeps ringing. As the call ends it is filed in its chat, beside the entries the phone's
//! own call log brings.

use super::*;
use crate::calls::{self, RingingCall};
use whatsapp_rust::types::call::IncomingCall;

impl Worker {
    /// Routes one inbound `<call>` stanza: either it ends a call ringing on the phone, or it is a
    /// new offer to tell the window about.
    pub(super) fn call_signaling(&mut self, incoming: &IncomingCall) {
        let action = &incoming.action;
        if let Some(index) = self.phone_only_call(action.call_id()) {
            if self.phone_only_calls[index].signaling(action) {
                self.phone_only_ended(index);
            }
            return;
        }
        if !calls::is_offer(action) {
            return;
        }
        let group = calls::offer_is_group(incoming);
        let chat = self.offer_chat(incoming, group);
        // A broadcast or newsletter offer is no chat's call, and neither is a group's offer that
        // names something other than a group.
        if !rings_in(&chat, group) {
            log::warn!("[CALL] ignored an offer from a chat that cannot be called group={group}");
            return;
        }
        // A group call names who rang; a one-to-one call's caller is its chat.
        let caller = group.then(|| self.canonical(&calls::offer_caller(incoming)));
        let call = RingingCall::new(chat, caller, incoming);
        let notice = call.notice();
        if self.phone_only_calls.len() >= MAX_PHONE_ONLY_CALLS {
            self.phone_only_calls.remove(0);
        }
        self.phone_only_calls.push(call);
        self.emit(Event::PhoneOnlyCall(Box::new(notice)));
    }

    /// The chat an offer rings in. A group call rings under its group, as WhatsApp files it; a
    /// call among several people with no group behind it rings under the person who started it.
    fn offer_chat(&self, incoming: &IncomingCall, group: bool) -> ChatId {
        match calls::offer_group(incoming) {
            Some(jid) => self.canonical(&jid),
            None if group => self.canonical(&incoming.action.call_creator().to_non_ad()),
            None => self.canonical(&incoming.from),
        }
    }

    /// Where the call `call_id` is among the calls ringing on the phone.
    fn phone_only_call(&self, call_id: &str) -> Option<usize> {
        self.phone_only_calls
            .iter()
            .position(|call| call.call_id() == call_id)
    }

    /// A call ringing on the phone is over: it is filed in its chat and the window takes back its
    /// word about it.
    fn phone_only_ended(&mut self, index: usize) {
        let call = self.phone_only_calls.remove(index);
        self.file_finished_call(&call);
        self.emit(Event::PhoneOnlyCall(Box::new(call.notice())));
    }

    /// A call ringing on the phone was resolved on another of the account's devices (`elsewhere`
    /// says how), or the caller gave up before anyone answered (`None`).
    ///
    /// Returns whether the call was one this worker knew of, which files its entry as it ends.
    pub(super) fn call_resolved(
        &mut self,
        call_id: &str,
        elsewhere: Option<calls::CallOutcome>,
    ) -> bool {
        let Some(index) = self.phone_only_call(call_id) else {
            return false;
        };
        if self.phone_only_calls[index].resolved_elsewhere(elsewhere) {
            self.phone_only_ended(index);
        }
        true
    }

    /// Re-sends the calls still ringing after privacy recovery, since their notices are withheld
    /// while the lock state is unknown.
    pub(super) fn replay_ringing_calls(&mut self) {
        let notices: Vec<calls::PhoneCall> = self
            .phone_only_calls
            .iter()
            .map(RingingCall::notice)
            .collect();
        for notice in notices {
            self.emit(Event::PhoneOnlyCall(Box::new(notice)));
        }
    }

    /// Ends the calls whose ring lapsed with no word of their end (see
    /// [`RingingCall::ring_lapsed`]), filing each as missed.
    pub(super) fn let_lapsed_rings_go(&mut self) {
        let now = std::time::Instant::now();
        while let Some(index) = self
            .phone_only_calls
            .iter()
            .position(|call| call.ring_lapsed(now))
        {
            self.phone_only_calls[index].lapse_ring();
            self.phone_only_ended(index);
        }
    }
}

/// How many calls ringing on the phone are kept at once. A call the phone never says the end of
/// is let go once this many newer ones have come.
const MAX_PHONE_ONLY_CALLS: usize = 4;
/// A call to file among a chat's messages.
pub(super) struct CallEntry {
    pub chat: ChatId,
    /// Who placed a call we did not: the chat itself for a one-to-one call, the member who rang
    /// for a group's. `None` reads as the chat.
    pub caller: Option<String>,
    pub call_id: String,
    pub from_me: bool,
    pub timestamp: i64,
    pub video: bool,
    pub status: calls::CallOutcome,
    pub duration: u64,
    pub group: bool,
    /// How many people were on a group call, this account included; `None` when the entry's
    /// record does not name who took part.
    pub participants: Option<u32>,
}

impl Worker {
    /// Files a call among its chat's messages, as WhatsApp shows calls, unless
    /// the chat already has an entry for it (the phone's own call-log
    /// message). The entry is local: an id of ZapFast's own, never sent, never
    /// unread.
    pub(super) fn file_call_entry(&mut self, entry: CallEntry) {
        if entry.chat.is_empty() || entry.call_id.is_empty() || entry.timestamp <= 0 {
            return;
        }
        // Nobody calls themselves: a person's call under our own chat
        // named us for the other side.
        if !entry.group && self.is_me(&entry.chat) {
            log::debug!("[CALL] not filing a call under our own chat");
            return;
        }
        let id = format!("{}{}", crate::model::CALL_ENTRY_PREFIX, entry.call_id);
        match self
            .archive
            .call_entry_near(&entry.chat, entry.timestamp, entry.from_me, &id)
        {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => {
                log::warn!("[CALL] the chat's call entries could not be read: {error}");
                return;
            }
        }
        let link = entry.chat == crate::model::CALL_LINK_CHAT;
        if !link {
            self.ensure_chat(&entry.chat, None);
        }
        let sender = if entry.from_me {
            self.me()
        } else {
            entry.caller.clone().unwrap_or_else(|| entry.chat.clone())
        };
        let message = Message {
            id,
            chat: entry.chat.clone(),
            sender,
            sender_name: None,
            from_me: entry.from_me,
            timestamp: entry.timestamp,
            history_order: None,
            content: Content::Call {
                video: entry.video,
                status: entry.status,
                duration: entry.duration,
                group: entry.group,
                participants: entry.participants,
            },
            status: Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        };
        if let Err(error) = self.archive.insert_message(&message, None) {
            log::warn!("[CALL] a call entry could not be filed: {error}");
            return;
        }
        if link {
            // No chat shows it: the Calls page is where it goes.
            self.emit_call_log();
            return;
        }
        self.emit(Event::Messages {
            chat: entry.chat.clone(),
            messages: vec![message],
            older: false,
            complete: false,
        });
        self.emit_chat(&entry.chat);
    }

    /// Removes ZapFast's own entries for a call once the phone's own message
    /// for it is filed, so the chat shows the call once.
    pub(super) fn retire_local_call_twins(&mut self, message: &Message) {
        if !matches!(message.content, Content::Call { .. })
            || message.id.starts_with(crate::model::CALL_ENTRY_PREFIX)
        {
            return;
        }
        let twins =
            match self
                .archive
                .local_call_twins(&message.chat, message.timestamp, message.from_me)
            {
                Ok(twins) => twins,
                Err(error) => {
                    log::warn!("[CALL] the chat's call entries could not be read: {error}");
                    return;
                }
            };
        for id in twins {
            match self.archive.delete_message(&message.chat, &id) {
                Ok(_) => self.emit(Event::MessageDeleted {
                    chat: message.chat.clone(),
                    id,
                }),
                Err(error) => log::warn!("[CALL] a duplicate call entry stays: {error}"),
            }
        }
    }

    /// Files a call that rang on the phone once it is over.
    fn file_finished_call(&mut self, call: &RingingCall) {
        let Some(status) = call.outcome() else {
            return;
        };
        self.file_call_entry(CallEntry {
            chat: call.chat().to_owned(),
            caller: call.caller().map(str::to_owned),
            call_id: call.call_id().to_owned(),
            from_me: false,
            timestamp: call.began(),
            video: call.is_video(),
            status,
            duration: 0,
            group: call.is_group(),
            // Who was on it is the phone's to say: its own call log files the count.
            participants: None,
        });
    }

    /// Files a call the phone reports as missed while this device was away.
    pub(super) fn missed_call_entry(&mut self, call: &whatsapp_rust::types::call::MissedCall) {
        // A group call's notice can come from the call service itself (`@call`), which is no chat
        // to file it in; the phone's own call log files that one in its group.
        if matches!(call.from.server, whatsapp_rust::prelude::Server::Call) {
            return;
        }
        let chat = self.canonical(&call.from);
        self.file_call_entry(CallEntry {
            chat,
            caller: None,
            call_id: call.call_id.clone(),
            from_me: false,
            timestamp: call.timestamp.timestamp(),
            video: false,
            status: calls::CallOutcome::Missed,
            duration: 0,
            group: false,
            // The notice names nobody on the call.
            participants: None,
        });
    }

    /// Files a call from the phone's call log: synced as it happens, or sent
    /// with history when this device was linked.
    pub(super) fn call_log_entry(
        &mut self,
        call_id: &str,
        creator: Option<&Jid>,
        from_me: Option<bool>,
        record: &wa::CallLogRecord,
    ) {
        use wa::call_log_record::CallResult;
        let Some(from_me) = from_me else {
            return;
        };
        let Some(status) = record_status(record, from_me) else {
            return;
        };
        let group = record
            .group_jid
            .as_deref()
            .and_then(|jid| jid.parse::<Jid>().ok());
        let chat = match (&group, from_me) {
            (Some(group), _) => self.canonical(group),
            (None, false) => match creator {
                Some(creator) => self.canonical(&creator.to_non_ad()),
                None => return,
            },
            // Our own call: the other side is its participant. The record
            // can list us too, and a call filed under us lands in "Message
            // yourself" (#919).
            (None, true) => match record
                .participants
                .iter()
                .filter_map(|participant| participant.user_jid.as_deref())
                .filter_map(|jid| jid.parse::<Jid>().ok())
                .map(|peer| self.canonical(&peer.to_non_ad()))
                .find(|peer| !self.is_me(peer))
            {
                Some(peer) => peer,
                None => return,
            },
        };
        // The phone's record names who placed a group call it did not.
        let caller = (group.is_some() && !from_me)
            .then(|| creator.map(|creator| self.canonical(&creator.to_non_ad())))
            .flatten();
        let participants = group.is_some().then(|| {
            counted_people(
                record
                    .participants
                    .iter()
                    .filter(|participant| participant.call_result == Some(CallResult::CONNECTED))
                    .filter_map(|participant| participant.user_jid.as_deref()),
                account_was_on_call(status),
            )
        });
        self.file_call_entry(CallEntry {
            chat,
            caller,
            call_id: call_id.to_owned(),
            from_me,
            timestamp: record.start_time.unwrap_or(0),
            video: record.is_video.unwrap_or(false),
            status,
            duration: record.duration.unwrap_or(0).max(0) as u64,
            group: group.is_some(),
            participants: participants.flatten(),
        });
    }

    /// Hands the Calls page this account's calls.
    pub(super) fn emit_call_log(&mut self) {
        match self.archive.call_log(crate::archive::CALL_LOG_LIMIT) {
            Ok(entries) => self.emit(Event::CallLog(entries)),
            Err(error) => log::warn!("[CALL] the call log could not be read: {error}"),
        }
    }

    /// Hands Settings the microphones, speakers and cameras it can offer, and keeps them:
    /// they are how a device that goes away is named by the description the user saw.
    pub(super) async fn emit_call_devices(&mut self) -> calls::DeviceList {
        let devices = discover_devices().await;
        self.publish_call_devices(devices.clone());
        devices
    }

    /// Stores and publishes a device list, so the pickers share one snapshot of the machine.
    pub(super) fn publish_call_devices(&mut self, devices: calls::DeviceList) {
        self.call_devices = devices.clone();
        self.emit(Event::CallDevices(Box::new(devices)));
    }
}

/// Device discovery off the worker thread: enumerating opens every audio device to name it, so it
/// runs on a blocking thread rather than on the async loop, where a slow device would hold up
/// message handling.
async fn discover_devices() -> calls::DeviceList {
    tokio::task::spawn_blocking(calls::devices)
        .await
        .unwrap_or_default()
}


/// What a call-log record says became of a call; `None` for a call that has
/// not happened yet or is still going on.
fn record_status(record: &wa::CallLogRecord, from_me: bool) -> Option<calls::CallOutcome> {
    use calls::CallOutcome as Status;
    use wa::call_log_record::CallResult;
    Some(match record.call_result? {
        CallResult::CONNECTED => Status::Answered,
        CallResult::REJECTED => Status::Declined,
        CallResult::ACCEPTEDELSEWHERE => Status::AnsweredElsewhere,
        CallResult::MISSED => Status::Missed,
        CallResult::CANCELLED | CallResult::ABANDONED | CallResult::UNAVAILABLE => {
            if from_me {
                Status::NoAnswer
            } else {
                Status::Missed
            }
        }
        CallResult::INVALID | CallResult::FAILED => Status::Failed,
        CallResult::UPCOMING | CallResult::ONGOING => return None,
        _ => return None,
    })
}

/// A call-log message in a chat, as WhatsApp files a call there.
pub(super) fn call_log_content(log: &wa::message::CallLogMessage) -> Content {
    use calls::CallOutcome as Status;
    use wa::message::call_log_message::CallOutcome;
    let status = match log.call_outcome {
        Some(CallOutcome::CONNECTED) | None => Status::Answered,
        Some(CallOutcome::REJECTED) => Status::Declined,
        Some(CallOutcome::ACCEPTED_ELSEWHERE) => Status::AnsweredElsewhere,
        Some(CallOutcome::FAILED) => Status::Failed,
        Some(CallOutcome::ONGOING) => Status::Answered,
        // Missed, silenced while Do Not Disturb was on or for an unknown
        // caller: either way nobody answered.
        _ => Status::Missed,
    };
    let group = log.participants.len() > 1;
    let participants = if group {
        counted_people(
            log.participants
                .iter()
                .filter(|participant| participant.call_outcome == Some(CallOutcome::CONNECTED))
                .filter_map(|participant| participant.jid.as_deref()),
            account_was_on_call(status),
        )
    } else {
        None
    };
    Content::Call {
        video: log.is_video.unwrap_or(false),
        status,
        duration: log.duration_secs.unwrap_or(0).max(0) as u64,
        group,
        participants,
    }
}

/// Whether this account was on the call: answered here or on another of its devices, or cut off
/// after the call was up. One that only rang, one refused, and one that never connected did not
/// put this account on it, and so must not be counted among the people who were.
fn account_was_on_call(status: calls::CallOutcome) -> bool {
    use calls::CallOutcome as Status;
    matches!(
        status,
        Status::Answered | Status::AnsweredElsewhere | Status::ConnectionLost
    )
}

/// How many people a call's own record says were on it: the people it lists as having connected,
/// each counted once, plus this account when the record says it was on the call.
///
/// A record can list a person's device more than once, so the ids are compared without their
/// device suffix. Only the count comes back: who was on the call is never kept.
fn counted_people<'a>(ids: impl Iterator<Item = &'a str>, ours: bool) -> Option<u32> {
    let mut people: Vec<String> = Vec::new();
    for id in ids {
        let Ok(jid) = id.parse::<Jid>() else {
            continue;
        };
        let person = jid.to_non_ad_string();
        if !people.contains(&person) {
            people.push(person);
        }
    }
    let count = people.len() as u32 + u32::from(ours);
    (count > 0).then_some(count)
}

/// A missed call the phone filed as a bare notice in a chat's history.
pub(super) fn missed_call_stub(stub: wa::web_message_info::StubType) -> Option<Content> {
    use wa::web_message_info::StubType;
    let (video, group) = match stub {
        StubType::CALL_MISSED_VOICE => (false, false),
        StubType::CALL_MISSED_VIDEO => (true, false),
        StubType::CALL_MISSED_GROUP_VOICE => (false, true),
        StubType::CALL_MISSED_GROUP_VIDEO => (true, true),
        _ => return None,
    };
    Some(Content::Call {
        video,
        status: calls::CallOutcome::Missed,
        duration: 0,
        group,
        // A notice that the call was missed carries no roster.
        participants: None,
    })
}


/// Whether an offer may ring in `chat`: a one-to-one offer in a direct chat, a group call's in its
/// group, or, for a call among several people with no group behind it, in its creator's chat.
fn rings_in(chat: &str, group: bool) -> bool {
    match crate::model::ChatKind::from_id(chat) {
        crate::model::ChatKind::Direct => true,
        crate::model::ChatKind::Group => group,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    /// A call ringing on the phone is told to the window, sends WhatsApp nothing, and is filed in
    /// its chat as it ends, under the member who rang for a group's.
    #[test]
    fn a_group_call_rings_on_the_phone_and_is_filed_in_its_group() {
        use crate::calls::test_offers::{CALL_ID, GROUP, group_offer};
        let (mut worker, events, _, _) = super::super::receipt_tests::worker();
        worker.archive.ensure_chat(GROUP, "Book club").unwrap();
        worker
            .lid_to_pn
            .insert("200000000000001".to_owned(), "15550002222".to_owned());
        let incoming = group_offer();
        worker.call_signaling(&incoming);
        let told = events
            .try_iter()
            .find_map(|event| match event {
                Event::PhoneOnlyCall(notice) => Some(notice),
                _ => None,
            })
            .expect("the window is told");
        assert_eq!(told.chat, GROUP);
        assert!(told.ringing && told.group);
        assert_eq!(told.caller.as_deref(), Some("15550002222@s.whatsapp.net"));
        // The same offer again is the same call.
        worker.call_signaling(&incoming);
        assert_eq!(worker.phone_only_calls.len(), 1);

        // Answered on the phone: filed in the group, and the window takes its word back.
        assert!(worker.call_resolved(CALL_ID, Some(calls::CallOutcome::AnsweredElsewhere)));
        assert!(worker.phone_only_calls.is_empty());
        let filed = worker.archive.call_log(10).unwrap();
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].chat, GROUP);
        assert_eq!(filed[0].sender, "15550002222@s.whatsapp.net");
        assert!(!filed[0].from_me);
        assert!(matches!(
            filed[0].content,
            Content::Call {
                group: true,
                status: calls::CallOutcome::AnsweredElsewhere,
                ..
            }
        ));
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PhoneOnlyCall(notice) if !notice.ringing
        )));
    }

    /// A person's call the caller gives up on is filed as missed in their chat.
    #[test]
    fn a_call_the_caller_gives_up_on_is_filed_as_missed() {
        use crate::calls::test_offers::{PEER, direct_offer, terminate};
        let (mut worker, _events, _, _) = super::super::receipt_tests::worker();
        worker.archive.ensure_chat(PEER, "Ada").unwrap();
        worker.call_signaling(&direct_offer(true));
        assert_eq!(worker.phone_only_calls.len(), 1);
        let mut end = direct_offer(true);
        end.action = terminate(None);
        worker.call_signaling(&end);
        assert!(worker.phone_only_calls.is_empty());
        let filed = worker.archive.call_log(10).unwrap();
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].chat, PEER);
        assert!(matches!(
            filed[0].content,
            Content::Call {
                video: true,
                group: false,
                status: calls::CallOutcome::Missed,
                ..
            }
        ));
    }

    /// A ring whose end never came is let go on the heartbeat, filed as missed.
    #[test]
    fn a_ring_whose_end_never_came_is_filed_as_missed() {
        use crate::calls::test_offers::{PEER, direct_offer};
        let (mut worker, _events, _, _) = super::super::receipt_tests::worker();
        worker.archive.ensure_chat(PEER, "Ada").unwrap();
        worker.call_signaling(&direct_offer(false));
        worker.let_lapsed_rings_go();
        assert_eq!(worker.phone_only_calls.len(), 1, "still ringing");
        worker.phone_only_calls[0].rang_ago(calls::RING_LIMIT + std::time::Duration::from_secs(1));
        worker.let_lapsed_rings_go();
        assert!(worker.phone_only_calls.is_empty());
        let filed = worker.archive.call_log(10).unwrap();
        assert_eq!(filed.len(), 1);
        assert!(matches!(
            filed[0].content,
            Content::Call {
                status: calls::CallOutcome::Missed,
                ..
            }
        ));
    }
    /// A call joined through a link is filed under the id kept for such calls, which no chat
    /// has, and reaches the Calls page without making a chat of it.
    #[test]
    fn a_call_link_call_is_filed_for_the_calls_page_only() {
        let (mut worker, events, _, _) = super::super::receipt_tests::worker();
        worker.file_call_entry(CallEntry {
            chat: crate::model::CALL_LINK_CHAT.to_owned(),
            caller: None,
            call_id: "LINKCALL".to_owned(),
            from_me: true,
            timestamp: 1_000,
            video: true,
            status: calls::CallOutcome::Answered,
            duration: 75,
            group: true,
            participants: None,
        });
        let filed = worker.archive.call_log(10).unwrap();
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].chat, crate::model::CALL_LINK_CHAT);
        assert!(
            worker
                .archive
                .chat(crate::model::CALL_LINK_CHAT)
                .unwrap()
                .is_none(),
            "no chat is made for it"
        );
        let events: Vec<Event> = events.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::CallLog(_)))
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Messages { .. } | Event::ChatUpdated(_)))
        );
    }

    #[test]
    fn a_group_call_rings_in_its_group_and_nowhere_else() {
        assert!(rings_in("15551234567@s.whatsapp.net", false));
        assert!(
            rings_in("15551234567@s.whatsapp.net", true),
            "a call with no group"
        );
        assert!(rings_in("12345-67890@g.us", true));
        assert!(
            !rings_in("12345-67890@g.us", false),
            "a one-to-one offer never rings as a group's"
        );
        assert!(!rings_in("1234567890@broadcast", true));
        assert!(!rings_in("1234567890@newsletter", true));
    }

    #[test]
    fn the_phones_call_log_says_how_each_call_ended() {
        use calls::CallOutcome as Status;
        use wa::call_log_record::CallResult;
        let record = |result| {
            let mut record = wa::CallLogRecord::default();
            record.call_result = result;
            record
        };
        assert_eq!(
            record_status(&record(Some(CallResult::CONNECTED)), true),
            Some(Status::Answered)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::REJECTED)), false),
            Some(Status::Declined)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::ACCEPTEDELSEWHERE)), false),
            Some(Status::AnsweredElsewhere)
        );
        // A call nobody picked up: unanswered when we placed it, missed when
        // it rang here.
        assert_eq!(
            record_status(&record(Some(CallResult::CANCELLED)), true),
            Some(Status::NoAnswer)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::CANCELLED)), false),
            Some(Status::Missed)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::FAILED)), true),
            Some(Status::Failed)
        );
        // Calls still to come or still going on are not filed yet.
        assert_eq!(
            record_status(&record(Some(CallResult::ONGOING)), true),
            None
        );
        assert_eq!(record_status(&record(None), true), None);
    }

    #[test]
    fn a_call_log_message_reads_as_a_call() {
        use wa::message::call_log_message::CallOutcome;
        let mut log = wa::message::CallLogMessage::default();
        log.is_video = Some(true);
        log.call_outcome = Some(CallOutcome::CONNECTED);
        log.duration_secs = Some(754);
        assert!(matches!(
            call_log_content(&log),
            Content::Call {
                video: true,
                status: calls::CallOutcome::Answered,
                duration: 754,
                group: false,
                participants: None,
            }
        ));
        let mut missed = wa::message::CallLogMessage::default();
        missed.call_outcome = Some(CallOutcome::MISSED);
        assert!(matches!(
            call_log_content(&missed),
            Content::Call {
                video: false,
                status: calls::CallOutcome::Missed,
                duration: 0,
                ..
            }
        ));
    }

    /// How many people a call's own record says were on it: the ids it lists as connected, each
    /// person once, plus this account when the record says it was on the call. A record that names
    /// nobody leaves the entry without a count rather than with zero people.
    #[test]
    fn a_records_people_are_counted_once_each() {
        let ids = [
            "4917000000001@lid",
            "4917000000001:4@lid",
            "not a jid",
            "4917000000002@s.whatsapp.net",
        ];
        assert_eq!(
            counted_people(ids.into_iter(), false),
            Some(2),
            "the same person under two device ids is one person, and a malformed id is nobody"
        );
        assert_eq!(
            counted_people(ids.into_iter(), true),
            Some(3),
            "the account is one of the people on the call"
        );
        assert_eq!(counted_people(["not a jid"].into_iter(), false), None);
        assert_eq!(counted_people(std::iter::empty(), false), None);
        assert_eq!(counted_people(std::iter::empty(), true), Some(1));
    }

    /// Whether the entry's own outcome puts this account on the call: a call that only rang, one
    /// refused, and one that never connected did not.
    #[test]
    fn only_an_answered_call_puts_this_account_on_it() {
        use calls::CallOutcome as Status;
        for status in [
            Status::Answered,
            Status::AnsweredElsewhere,
            Status::ConnectionLost,
        ] {
            assert!(account_was_on_call(status), "{status:?}");
        }
        for status in [
            Status::Missed,
            Status::NoAnswer,
            Status::Declined,
            Status::DeclinedElsewhere,
            Status::Busy,
            Status::Failed,
        ] {
            assert!(!account_was_on_call(status), "{status:?}");
        }
    }

    /// A group's call-log message counts the people it lists as having connected, and only them:
    /// a member who refused, a member named twice, and an id that is not one are not people who
    /// were on the call.
    #[test]
    fn a_group_call_log_message_counts_who_connected() {
        use wa::message::call_log_message::{CallOutcome, CallParticipant};
        let participant = |jid: &str, outcome: CallOutcome| {
            let mut person = CallParticipant::default();
            person.jid = Some(jid.to_owned());
            person.call_outcome = Some(outcome);
            person
        };
        let mut log = wa::message::CallLogMessage::default();
        log.is_video = Some(true);
        log.call_outcome = Some(CallOutcome::CONNECTED);
        log.duration_secs = Some(754);
        log.participants = vec![
            participant("4917000000001@s.whatsapp.net", CallOutcome::CONNECTED),
            participant("4917000000001:4@s.whatsapp.net", CallOutcome::CONNECTED),
            participant("4917000000002@s.whatsapp.net", CallOutcome::REJECTED),
        ];
        assert!(
            matches!(
                call_log_content(&log),
                Content::Call {
                    group: true,
                    status: calls::CallOutcome::Answered,
                    participants: Some(2),
                    ..
                }
            ),
            "we were on it and so was one other person: {:?}",
            call_log_content(&log)
        );

        // Nobody connected: a missed group call shows no count rather than zero people.
        let mut missed = wa::message::CallLogMessage::default();
        missed.call_outcome = Some(CallOutcome::MISSED);
        missed.participants = vec![
            participant("4917000000001@s.whatsapp.net", CallOutcome::REJECTED),
            participant("4917000000002@s.whatsapp.net", CallOutcome::REJECTED),
        ];
        assert!(matches!(
            call_log_content(&missed),
            Content::Call {
                group: true,
                status: calls::CallOutcome::Missed,
                participants: None,
                ..
            }
        ));

        // A one-to-one call has nobody to count.
        let mut alone = wa::message::CallLogMessage::default();
        alone.call_outcome = Some(CallOutcome::CONNECTED);
        alone.participants = vec![participant(
            "4917000000001@s.whatsapp.net",
            CallOutcome::CONNECTED,
        )];
        assert!(matches!(
            call_log_content(&alone),
            Content::Call {
                group: false,
                participants: None,
                ..
            }
        ));
    }

    /// The phone's own record of a group call files how many people were on it, and only that:
    /// no name, number, or id of anyone on the call is kept.
    #[tokio::test]
    async fn the_phones_group_record_files_how_many_were_on_the_call() {
        use wa::call_log_record::{CallResult, ParticipantInfo};
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        let group = "120363000000000009@g.us";
        let person = |jid: &str, result: CallResult| {
            let mut info = ParticipantInfo::default();
            info.user_jid = Some(jid.to_owned());
            info.call_result = Some(result);
            info
        };
        let mut record = wa::CallLogRecord::default();
        record.call_result = Some(CallResult::CONNECTED);
        record.group_jid = Some(group.to_owned());
        record.duration = Some(754);
        record.start_time = Some(1_700_000_000);
        record.participants = vec![
            person("4917000000001@s.whatsapp.net", CallResult::CONNECTED),
            person("4917000000001:9@s.whatsapp.net", CallResult::CONNECTED),
            person("4917000000002@s.whatsapp.net", CallResult::REJECTED),
        ];
        worker.call_log_entry("CALLGROUP1", None, Some(true), &record);
        let filed = worker.archive.call_log(10).unwrap();
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].chat, group);
        assert!(
            matches!(
                filed[0].content,
                Content::Call {
                    group: true,
                    status: calls::CallOutcome::Answered,
                    participants: Some(2),
                    ..
                }
            ),
            "this account and one other person: {:?}",
            filed[0].content
        );
        let stored = serde_json::to_string(&filed[0].content).unwrap();
        assert!(stored.contains("\"participants\":2"), "{stored}");
        assert!(
            !stored.contains("4917000000001") && !stored.contains("4917000000002"),
            "only the number is kept: {stored}"
        );
    }

    /// The phone's record of our own call can list this account beside the person called: the
    /// call is filed under that person, never under "Message yourself", and a record naming
    /// nobody else is not filed at all (#919).
    #[tokio::test]
    async fn our_own_call_is_filed_under_the_person_called_not_ourselves() {
        use wa::call_log_record::{CallResult, ParticipantInfo};
        let me = "4917000000001@s.whatsapp.net";
        let peer = "4917000000002@s.whatsapp.net";
        let person = |jid: &str| {
            let mut info = ParticipantInfo::default();
            info.user_jid = Some(jid.to_owned());
            info.call_result = Some(CallResult::CONNECTED);
            info
        };
        let record = |people: &[&str]| {
            let mut record = wa::CallLogRecord::default();
            record.call_result = Some(CallResult::CONNECTED);
            record.duration = Some(7);
            record.start_time = Some(1_700_000_000);
            record.participants = people.iter().map(|jid| person(jid)).collect();
            record
        };
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.me_pn = Some(me.to_owned());
        worker.me_lid = Some("200000000000009@lid".to_owned());
        worker.call_log_entry(
            "CALLOWN1",
            None,
            Some(true),
            &record(&["4917000000001:9@s.whatsapp.net", peer]),
        );
        worker.call_log_entry(
            "CALLOWN2",
            None,
            Some(true),
            &record(&["200000000000009@lid", me]),
        );
        let filed = worker.archive.call_log(10).unwrap();
        assert_eq!(filed.len(), 1, "{filed:?}");
        assert_eq!(filed[0].chat, peer);
        assert!(filed[0].from_me);
    }


    #[test]
    fn only_missed_call_notices_become_calls() {
        use wa::web_message_info::StubType;
        assert!(matches!(
            missed_call_stub(StubType::CALL_MISSED_GROUP_VIDEO),
            Some(Content::Call {
                video: true,
                group: true,
                status: calls::CallOutcome::Missed,
                ..
            })
        ));
        assert!(matches!(
            missed_call_stub(StubType::CALL_MISSED_VOICE),
            Some(Content::Call {
                video: false,
                group: false,
                ..
            })
        ));
        assert!(missed_call_stub(StubType::GROUP_CREATE).is_none());
    }
}
