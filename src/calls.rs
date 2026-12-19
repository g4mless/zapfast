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

/// A microphone or speaker the platform reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    /// The name the platform reports and accepts back when a stream is opened.
    pub id: String,
    /// What the picker shows.
    pub label: String,
}

/// A camera the platform reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraDevice {
    /// What [`crate::camera::Source::open`] takes back: an index, or the platform's own id.
    pub id: String,
    /// The name the platform reports.
    pub label: String,
}

/// The devices the Settings pickers offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceList {
    pub microphones: Vec<AudioDevice>,
    pub speakers: Vec<AudioDevice>,
    pub cameras: Vec<CameraDevice>,
}

impl DeviceList {
    /// The name the machine lists a device under, if it lists it.
    pub fn label(&self, kind: DeviceKind, id: &str) -> Option<&str> {
        match kind {
            DeviceKind::Microphone => self
                .microphones
                .iter()
                .find(|d| d.id == id)
                .map(|d| &d.label),
            DeviceKind::Speaker => self.speakers.iter().find(|d| d.id == id).map(|d| &d.label),
            DeviceKind::Camera => self.cameras.iter().find(|d| d.id == id).map(|d| &d.label),
        }
        .map(String::as_str)
    }
}

/// Which of the three kinds of device a selection belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Microphone,
    Speaker,
    Camera,
}

/// What a set of selections resolved to against the machine's own list.
#[derive(Clone, Debug, Default)]
pub struct ResolvedDevices {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    pub camera: Option<String>,
    /// Whatever had to be given up, so the reader can be told in their language.
    pub lost_devices: Vec<LostDevice>,
}

/// A device that had to be given up because the machine no longer has it.
///
/// Kept as data rather than as a finished sentence: the words belong to
/// whoever shows it, which is the only place that knows the reader's language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LostDevice {
    pub kind: DeviceKind,
    /// The friendliest name at hand: what the picker showed, or the node itself.
    pub name: String,
}

/// The friendliest name for `id` in `list`: the description the picker showed, or the node itself.
pub fn device_name(list: &DeviceList, kind: DeviceKind, id: &str) -> String {
    list.label(kind, id).unwrap_or(id).to_owned()
}

/// Checks selections against what the machine has, falling back to the system default.
///
/// A selection is kept when its list is empty: that means device discovery could not run, not that
/// nothing is plugged in, and dropping the choice over a broken tool would be a lie. The returned
/// note names what moved, so a fallback says so instead of quietly using another device.
pub fn resolve_devices(
    list: &DeviceList,
    microphone: Option<String>,
    speaker: Option<String>,
    camera: Option<String>,
) -> ResolvedDevices {
    let microphones: Vec<&str> = list.microphones.iter().map(|d| d.id.as_str()).collect();
    let speakers: Vec<&str> = list.speakers.iter().map(|d| d.id.as_str()).collect();
    let cameras: Vec<&str> = list.cameras.iter().map(|d| d.id.as_str()).collect();
    let mut lost: Vec<LostDevice> = Vec::new();

    let checked =
        |kind: DeviceKind, wanted: Option<String>, known: &[&str], lost: &mut Vec<LostDevice>| {
            match wanted {
                // Nothing is known about a list that came back empty, so the choice stands.
                Some(id) if known.is_empty() => Some(id),
                Some(id) if known.contains(&id.as_str()) => Some(id),
                Some(id) => {
                    lost.push(LostDevice {
                        kind,
                        name: device_name(list, kind, &id),
                    });
                    None
                }
                None => None,
            }
        };
    let microphone = checked(DeviceKind::Microphone, microphone, &microphones, &mut lost);
    let speaker = checked(DeviceKind::Speaker, speaker, &speakers, &mut lost);
    // A camera has no system default the way an audio device does, so the picker's "First camera"
    // has to mean the first camera the machine reports. A named camera the machine no longer has
    // falls back the same way, and the fallback is reported.
    let camera = checked(DeviceKind::Camera, camera, &cameras, &mut lost)
        .or_else(|| default_camera(list, None));

    ResolvedDevices {
        microphone,
        speaker,
        camera,
        lost_devices: lost,
    }
}

/// Reads the picker's "First camera" as a camera that exists.
///
/// A camera has no system default the way a sound card does, so `None` means the first camera the
/// machine reports — the same reading [`resolve_devices`] applies. A camera the machine no longer
/// has falls back the same way. `None` comes back only when nothing is named and nothing is listed.
pub fn default_camera(list: &DeviceList, camera: Option<String>) -> Option<String> {
    let named = camera.filter(|id| !id.is_empty());
    match named {
        // A camera the machine still reports is kept, even when the list is empty: an empty list
        // means discovery could not run, not that nothing is plugged in.
        Some(id) if list.cameras.is_empty() || list.cameras.iter().any(|c| c.id == id) => Some(id),
        // A camera the machine no longer has, or no choice at all: the first one it does have.
        _ => list.cameras.first().map(|camera| camera.id.clone()),
    }
}

/// The camera picked that the machine no longer reports, which [`default_camera`] replaces with
/// the first one it has. An empty list says nothing about what is plugged in, so it loses nothing.
pub fn lost_camera(list: &DeviceList, camera: Option<&str>) -> Option<LostDevice> {
    let id = camera.filter(|id| !id.is_empty())?;
    if list.cameras.is_empty() || list.cameras.iter().any(|c| c.id == id) {
        return None;
    }
    Some(LostDevice {
        kind: DeviceKind::Camera,
        name: device_name(list, DeviceKind::Camera, id),
    })
}

/// Lists microphones, speakers and cameras for the Settings pickers.
///
/// Sound devices come from fastframe-audio, the layer recording and playback open them through,
/// so a picker offers what the app can actually take, on every platform.
pub fn devices() -> DeviceList {
    DeviceList {
        microphones: audio_devices(discovered_microphones()),
        speakers: audio_devices(discovered_speakers()),
        cameras: crate::camera::cameras()
            .into_iter()
            .map(|(id, label)| CameraDevice { id, label })
            .collect(),
    }
}

/// The microphones the platform reports, as `(id, label)`.
fn discovered_microphones() -> Vec<(String, String)> {
    match crate::audio::microphones() {
        Ok(inputs) => dedupe(
            inputs
                .into_iter()
                .map(|(id, name)| {
                    let label = if name.is_empty() {
                        "Microphone".to_owned()
                    } else {
                        name
                    };
                    (id, label)
                })
                .collect(),
        ),
        Err(error) => {
            log::warn!("the input device list could not be read: {error}");
            Vec::new()
        }
    }
}

/// The speakers the platform reports, as `(id, label)`.
fn discovered_speakers() -> Vec<(String, String)> {
    match fastframe_audio::output_devices() {
        Ok(devices) => dedupe(
            devices
                .into_iter()
                .map(|device| {
                    let label = if device.name.is_empty() {
                        "Speaker".to_owned()
                    } else {
                        device.name
                    };
                    (device.id.as_str().to_owned(), label)
                })
                .collect(),
        ),
        Err(error) => {
            log::warn!("the output device list could not be read: {error}");
            Vec::new()
        }
    }
}

/// Keeps one entry per name, in label order, which is what a picker wants.
fn dedupe(mut found: Vec<(String, String)>) -> Vec<(String, String)> {
    found.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

/// Wraps the names the platform reports as picker entries.
fn audio_devices(found: Vec<(String, String)>) -> Vec<AudioDevice> {
    found
        .into_iter()
        .map(|(id, label)| AudioDevice { id, label })
        .collect()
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


#[cfg(test)]
mod device_tests {
    use super::*;

    /// A machine with one of each, named the way a picker would show them.
    fn machine() -> DeviceList {
        DeviceList {
            microphones: vec![AudioDevice {
                id: "alsa_input.usb-mic".to_owned(),
                label: "USB Headset Microphone".to_owned(),
            }],
            speakers: vec![AudioDevice {
                id: "alsa_output.usb-speakers".to_owned(),
                label: "USB Headset Stereo".to_owned(),
            }],
            cameras: vec![CameraDevice {
                id: "0".to_owned(),
                label: "Laptop Camera".to_owned(),
            }],
        }
    }

    #[test]
    fn no_camera_picked_means_the_first_one_the_machine_reports() {
        let resolved = resolve_devices(&machine(), None, None, None);
        assert_eq!(resolved.camera.as_deref(), Some("0"));
        assert!(resolved.lost_devices.is_empty());
        assert_eq!(resolve_devices(&DeviceList::default(), None, None, None).camera, None);
    }

    #[test]
    fn a_camera_turned_on_reads_the_default_the_same_way() {
        let machine = machine();
        assert_eq!(default_camera(&machine, None).as_deref(), Some("0"));
        assert_eq!(default_camera(&machine, Some("0".to_owned())).as_deref(), Some("0"));
        assert_eq!(default_camera(&DeviceList::default(), None), None);
        assert_eq!(
            default_camera(&DeviceList::default(), Some("3".to_owned())).as_deref(),
            Some("3")
        );
        assert_eq!(
            lost_camera(&machine(), Some("7")),
            Some(LostDevice { kind: DeviceKind::Camera, name: "7".to_owned() })
        );
        assert_eq!(lost_camera(&DeviceList::default(), Some("7")), None);
    }

    #[test]
    fn the_devices_a_person_picked_are_the_ones_kept() {
        let machine = machine();
        let resolved = resolve_devices(
            &machine,
            Some(machine.microphones[0].id.clone()),
            Some(machine.speakers[0].id.clone()),
            Some("0".to_owned()),
        );
        assert_eq!(resolved.microphone, Some(machine.microphones[0].id.clone()));
        assert_eq!(resolved.speaker, Some(machine.speakers[0].id.clone()));
        assert_eq!(resolved.camera.as_deref(), Some("0"));
        assert!(resolved.lost_devices.is_empty());
    }

    #[test]
    fn a_headset_that_is_gone_falls_back_and_is_reported() {
        let resolved = resolve_devices(
            &machine(),
            Some("bluez_input.gone".to_owned()),
            Some("bluez_output.gone".to_owned()),
            Some("7".to_owned()),
        );
        assert_eq!(resolved.microphone, None);
        assert_eq!(resolved.speaker, None);
        assert_eq!(resolved.camera.as_deref(), Some("0"));
        assert_eq!(
            resolved.lost_devices,
            vec![
                LostDevice { kind: DeviceKind::Microphone, name: "bluez_input.gone".to_owned() },
                LostDevice { kind: DeviceKind::Speaker, name: "bluez_output.gone".to_owned() },
                LostDevice { kind: DeviceKind::Camera, name: "7".to_owned() },
            ]
        );
    }

    #[test]
    fn an_empty_list_is_a_broken_tool_rather_than_an_empty_machine() {
        let resolved = resolve_devices(
            &DeviceList::default(),
            Some("bluez_input.AC".to_owned()),
            Some("bluez_output.AC".to_owned()),
            Some("0".to_owned()),
        );
        assert_eq!(resolved.microphone.as_deref(), Some("bluez_input.AC"));
        assert_eq!(resolved.speaker.as_deref(), Some("bluez_output.AC"));
        assert_eq!(resolved.camera.as_deref(), Some("0"));
        assert!(resolved.lost_devices.is_empty());
    }

    #[test]
    fn a_device_is_named_the_way_the_picker_named_it() {
        let machine = machine();
        assert_eq!(device_name(&machine, DeviceKind::Camera, "0"), "Laptop Camera");
        assert_eq!(device_name(&machine, DeviceKind::Microphone, "mic-gone"), "mic-gone");
    }
}
