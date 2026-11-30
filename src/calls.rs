//! Calls, as far as ZapFast goes: it neither places nor answers them.
//!
//! A call to the account rings on the phone, and the window only says who is calling and to
//! answer there. The call's entry is filed among the chat's messages once it is over, beside the
//! entries the phone's own call log brings, which is what the Calls page lists.

use std::time::{Duration, Instant};

use whatsapp_rust::prelude::Jid;
use whatsapp_rust::types::call::{CallAction, IncomingCall};

/// How a call turned out: the status a call entry keeps, as data rather than as a finished
/// sentence. The words belong to the history, which knows the reader's language.
pub use crate::model::CallStatus as CallOutcome;

/// How long a call may ring with no word of how it ended. WhatsApp stops ringing an unanswered
/// call well within this, so a call still ringing past it lost its ending.
pub const RING_LIMIT: Duration = Duration::from_secs(120);

/// What the window is told about a call ringing on the phone: who is calling, in which chat, and
/// whether it still rings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneCall {
    /// The chat the call rings in, as an archive id: the caller's, or the group's.
    pub chat: String,
    /// Who rang, for a group call: the member who started it. `None` reads as the chat.
    pub caller: Option<String>,
    pub video: bool,
    /// Whether the call is a group's, or one among several people with no group behind it.
    pub group: bool,
    /// Whether the call still rings. Once it does not, the window takes back its word about it.
    pub ringing: bool,
}

/// A call ringing on the phone: kept until its end arrives, so it is filed in its chat.
#[derive(Clone, Debug)]
pub struct RingingCall {
    call_id: String,
    chat: String,
    caller: Option<String>,
    video: bool,
    group: bool,
    /// When the call began to ring, Unix seconds: the time its entry in the chat carries.
    began: i64,
    /// When the call began to ring, on the monotonic clock, so a change to the computer's clock
    /// never ends or prolongs a ring.
    rang: Instant,
    outcome: Option<CallOutcome>,
}

impl RingingCall {
    /// An offer that rings in `chat`. `caller` is who rang, for a group call.
    pub fn new(chat: String, caller: Option<String>, incoming: &IncomingCall) -> Self {
        let call_id = incoming.action.call_id().to_owned();
        let video = offer_is_video(&incoming.action);
        let group = offer_is_group(incoming);
        log::info!("[CALL] rings on the phone call_id={call_id} video={video} group={group}");
        Self {
            call_id,
            chat,
            caller,
            video,
            group,
            began: crate::util::now(),
            rang: Instant::now(),
            outcome: None,
        }
    }

    /// The WhatsApp call id, which is how signaling for this call is told from any other's.
    pub fn call_id(&self) -> &str {
        &self.call_id
    }

    pub fn chat(&self) -> &str {
        &self.chat
    }

    pub fn caller(&self) -> Option<&str> {
        self.caller.as_deref()
    }

    pub fn is_video(&self) -> bool {
        self.video
    }

    pub fn is_group(&self) -> bool {
        self.group
    }

    /// When the call began to ring, Unix seconds.
    pub fn began(&self) -> i64 {
        self.began
    }

    /// How the call ended, once it has.
    pub fn outcome(&self) -> Option<CallOutcome> {
        self.outcome
    }

    /// What the window is told about this call now.
    pub fn notice(&self) -> PhoneCall {
        PhoneCall {
            chat: self.chat.clone(),
            caller: self.caller.clone(),
            video: self.video,
            group: self.group,
            ringing: self.outcome.is_none(),
        }
    }

    /// Applies one signaling stanza for this call. Returns whether the call ended with it.
    pub fn signaling(&mut self, action: &CallAction) -> bool {
        if action.call_id() != self.call_id || self.outcome.is_some() {
            return false;
        }
        match action {
            CallAction::Terminate { reason, .. } => {
                self.outcome = Some(match reason.as_deref() {
                    Some("accepted_elsewhere") => CallOutcome::AnsweredElsewhere,
                    Some("rejected_elsewhere") => CallOutcome::DeclinedElsewhere,
                    _ => CallOutcome::Missed,
                });
                true
            }
            // One invited member's answer speaks for that member alone; a group's call goes on.
            CallAction::Reject { .. } if !self.group => {
                self.outcome = Some(CallOutcome::DeclinedElsewhere);
                true
            }
            _ => false,
        }
    }

    /// The call was resolved on another of the account's devices (`elsewhere` says how), or the
    /// caller gave up (`None`). Returns whether the call ended with it.
    pub fn resolved_elsewhere(&mut self, elsewhere: Option<CallOutcome>) -> bool {
        if self.outcome.is_some() {
            return false;
        }
        self.outcome = Some(elsewhere.unwrap_or(CallOutcome::Missed));
        true
    }

    /// Whether the call has rung longer than [`RING_LIMIT`]: the stanza that ended it never
    /// arrived, and it is over all the same.
    pub fn ring_lapsed(&self, now: Instant) -> bool {
        self.outcome.is_none() && now.saturating_duration_since(self.rang) > RING_LIMIT
    }

    /// Ends a call whose ring lapsed as a missed call.
    pub fn lapse_ring(&mut self) {
        if self.outcome.is_none() {
            log::warn!(
                "[CALL] the ring lapsed with no word of its end call_id={}",
                self.call_id
            );
            self.outcome = Some(CallOutcome::Missed);
        }
    }

    /// Puts a call's ring `ago` in the past, for tests of what a long ring does.
    #[cfg(test)]
    pub fn rang_ago(&mut self, ago: Duration) {
        self.rang = Instant::now() - ago;
    }
}

/// Whether an offer announces video.
pub fn offer_is_video(action: &CallAction) -> bool {
    match action {
        CallAction::Offer { is_video, .. } => *is_video,
        _ => false,
    }
}

/// Whether a stanza is an offer, which is the only one that may start ringing.
pub fn is_offer(action: &CallAction) -> bool {
    matches!(action, CallAction::Offer { .. })
}

/// Who rang us with `incoming`: the member named on the call wrapper when the call service sent it
/// (an invitation into a call already running), else the device that sent the offer, else the call's
/// creator.
pub fn offer_caller(incoming: &IncomingCall) -> Jid {
    let from_service = matches!(incoming.from.server, whatsapp_rust::prelude::Server::Call);
    let caller = if from_service {
        incoming.participant.as_ref()
    } else {
        Some(&incoming.from)
    };
    caller
        .unwrap_or_else(|| incoming.action.call_creator())
        .to_non_ad()
}

/// The group an offer belongs to, when it names one.
pub fn offer_group(incoming: &IncomingCall) -> Option<Jid> {
    match &incoming.action {
        CallAction::Offer {
            group_jid: Some(group),
            ..
        } => Some(group.clone()),
        _ => incoming
            .group
            .as_deref()
            .and_then(|update| update.group_jid.clone()),
    }
}

/// Whether an offer is a group call's, which rings under its group rather than its sender: it
/// names its group (`group-jid`), carries the call's roster, or both. A call among several people
/// with no group behind it carries the roster alone.
pub fn offer_is_group(incoming: &IncomingCall) -> bool {
    incoming.group.is_some()
        || matches!(
            &incoming.action,
            CallAction::Offer {
                group_jid: Some(_),
                ..
            }
        )
}

#[cfg(test)]
mod tests {
    use super::test_offers::*;
    use super::*;

    #[test]
    fn a_group_offer_rings_under_its_group_and_its_caller() {
        let offer = group_offer();
        assert!(offer_is_group(&offer));
        assert_eq!(offer_group(&offer).map(|jid| jid.to_string()), Some(GROUP.to_owned()));
        assert_eq!(offer_caller(&offer).to_string(), CREATOR);
        assert!(!offer_is_group(&direct_offer(false)));
    }

    #[test]
    fn a_ring_ends_once_and_says_how() {
        let mut call = RingingCall::new(PEER.to_owned(), None, &direct_offer(true));
        assert!(call.notice().ringing);
        assert!(call.is_video());
        assert!(call.signaling(&terminate(Some("accepted_elsewhere"))));
        assert_eq!(call.outcome(), Some(CallOutcome::AnsweredElsewhere));
        assert!(!call.notice().ringing);
        // A stanza after the end leaves the answer it recorded.
        assert!(!call.signaling(&terminate(None)));
        assert!(!call.resolved_elsewhere(None));
        assert_eq!(call.outcome(), Some(CallOutcome::AnsweredElsewhere));
    }

    #[test]
    fn a_caller_who_gives_up_leaves_a_missed_call() {
        let mut call = RingingCall::new(PEER.to_owned(), None, &direct_offer(false));
        assert!(call.signaling(&terminate(None)));
        assert_eq!(call.outcome(), Some(CallOutcome::Missed));
    }

    #[test]
    fn one_members_refusal_does_not_end_a_groups_call() {
        let mut call = RingingCall::new(GROUP.to_owned(), None, &group_offer());
        let reject = CallAction::Reject {
            call_id: CALL_ID.to_owned(),
            call_creator: CREATOR.parse().unwrap(),
            reason: None,
        };
        assert!(!call.signaling(&reject));
        assert!(call.notice().ringing);
    }

    #[test]
    fn a_ring_whose_end_never_came_lapses_as_missed() {
        let mut call = RingingCall::new(PEER.to_owned(), None, &direct_offer(false));
        call.rang_ago(RING_LIMIT - Duration::from_secs(5));
        assert!(!call.ring_lapsed(Instant::now()));
        call.rang_ago(RING_LIMIT + Duration::from_secs(1));
        assert!(call.ring_lapsed(Instant::now()));
        call.lapse_ring();
        assert_eq!(call.outcome(), Some(CallOutcome::Missed));
        assert!(!call.ring_lapsed(Instant::now()));
    }
}

/// Call offers as the library hands them over, for the tests here and the worker's.
#[cfg(test)]
pub(crate) mod test_offers {
    use super::*;
    use whatsapp_rust::types::group_call::{GroupCallParticipant, GroupCallUpdate};

    pub const CALL_ID: &str = "3EB0CALLID";
    pub const CREATOR: &str = "200000000000001@lid";
    pub const PEER: &str = "15550001111@s.whatsapp.net";

    pub const GROUP: &str = "120363000000000001@g.us";

    /// One member on a group call's roster, by privacy id, joined or only asked.
    pub fn member(lid: &str, joined: bool) -> GroupCallParticipant {
        let mut person =
            GroupCallParticipant::new(format!("{lid}@lid").parse().unwrap(), Vec::new());
        person.state = joined.then(|| "connected".to_owned());
        person
    }

    pub fn roster(transaction: u32, participants: Vec<GroupCallParticipant>) -> GroupCallUpdate {
        GroupCallUpdate::builder()
            .call_id(CALL_ID.to_owned())
            .call_creator(CREATOR.parse::<Jid>().unwrap())
            .group_jid(GROUP.parse().unwrap())
            .transaction_id(transaction)
            .media("audio".to_owned())
            .connected_limit(32)
            .joinable(true)
            .av_upgradable(false)
            .rekey_requested(false)
            .participants(participants)
            .build()
    }

    /// A group's offer as it rings: sent by the member who started the call, naming the group and
    /// carrying the roster.
    pub fn group_offer() -> IncomingCall {
        IncomingCall::builder()
            .from("200000000000001:3@lid".parse().unwrap())
            .stanza_id("STANZA".to_owned())
            .offline(false)
            .action(CallAction::Offer {
                call_id: CALL_ID.to_owned(),
                call_creator: CREATOR.parse::<Jid>().unwrap(),
                caller_pn: None,
                caller_country_code: None,
                device_class: None,
                joinable: true,
                is_video: false,
                audio: Vec::new(),
                group_jid: Some(GROUP.parse().unwrap()),
            })
            .group(Box::new(roster(1, vec![member("200000000000001", true)])))
            .build()
    }

    /// A person's offer, straight from their phone.
    pub fn direct_offer(video: bool) -> IncomingCall {
        IncomingCall::builder()
            .from("15550001111:3@s.whatsapp.net".parse().unwrap())
            .stanza_id("STANZA".to_owned())
            .offline(false)
            .action(CallAction::Offer {
                call_id: CALL_ID.to_owned(),
                call_creator: PEER.parse::<Jid>().unwrap(),
                caller_pn: None,
                caller_country_code: None,
                device_class: None,
                joinable: false,
                is_video: video,
                audio: Vec::new(),
                group_jid: None,
            })
            .build()
    }

    /// The caller's `<terminate>`, with the reason it gave.
    pub fn terminate(reason: Option<&str>) -> CallAction {
        CallAction::Terminate {
            call_id: CALL_ID.to_owned(),
            call_creator: CREATOR.parse().unwrap(),
            reason: reason.map(str::to_owned),
            duration: None,
            audio_duration: None,
        }
    }
}
