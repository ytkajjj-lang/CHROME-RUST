//! Bounded, privacy-minimal interpretation of the Chromium Media inspector.
//! No generic DevTools commands, URLs, credentials, titles or raw event logs.
//!
//! Sources: Chromium media/base/decoder.cc, media_log_properties.h and
//! media_log_events.h; DevTools Protocol Media domain.
#![cfg(any(windows, test))]

use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const MAX_MESSAGE: usize = 96 * 1024;
const MAX_CAPTURE_BYTES: usize = 512 * 1024;
const MAX_MESSAGES: usize = 256;
const MAX_PLAYERS: usize = 8;
// One destruction ID can be observed per accepted playerEventsAdded packet.
// This set cannot exceed the existing per-request message budget.
const MAX_TOMBSTONES: usize = MAX_MESSAGES;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Playback {
    #[default]
    Unknown,
    Playing,
    Paused,
    Ended,
    Suspended,
    Destroyed,
}
impl Playback {
    fn label(self) -> &'static str {
        match self {
            Self::Unknown => "нет подтверждённого события воспроизведения",
            Self::Playing => "последнее событие: воспроизведение",
            Self::Paused => "последнее событие: пауза",
            Self::Ended => "последнее событие: окончание",
            Self::Suspended => "последнее событие: приостановка",
            Self::Destroyed => "плеер уничтожен",
        }
    }
}

#[derive(Default)]
struct Player {
    video_decoder: Option<&'static str>,
    audio_decoder: Option<&'static str>,
    platform_video: Option<bool>,
    resolution: Option<(u32, u32)>,
    playback: Playback,
    last_event: Option<f64>,
}

// Fixed names from Chromium's GetDecoderName, never copy an untrusted string
// into a report. A newly introduced decoder is reported as unknown.
fn decoder_name(value: &str, video: bool) -> Option<&'static str> {
    let value = scalar(value);
    Some(match (video, value.as_ref()) {
        (true, "FFmpegVideoDecoder") => "FFmpegVideoDecoder",
        (true, "VpxVideoDecoder") => "VpxVideoDecoder",
        (true, "AomVideoDecoder") => "AomVideoDecoder",
        (true, "Dav1dVideoDecoder") => "Dav1dVideoDecoder",
        (true, "Dav2dVideoDecoder") => "Dav2dVideoDecoder",
        (true, "MojoVideoDecoder") => "MojoVideoDecoder",
        (true, "DecryptingVideoDecoder") => "DecryptingVideoDecoder",
        (true, "D3D11VideoDecoder") => "D3D11VideoDecoder",
        (true, "D3D12VideoDecoder") => "D3D12VideoDecoder",
        (true, "VideoDecoderBroker") => "VideoDecoderBroker",
        (true, "MediaCodecVideoDecoder") => "MediaCodecVideoDecoder",
        (true, "VideoToolboxVideoDecoder") => "VideoToolboxVideoDecoder",
        (true, "VaapiVideoDecoder") => "VaapiVideoDecoder",
        (true, "OOPVideoDecoder") => "OOPVideoDecoder",
        (false, "FFmpegAudioDecoder") => "FFmpegAudioDecoder",
        (false, "MojoAudioDecoder") => "MojoAudioDecoder",
        (false, "DecryptingAudioDecoder") => "DecryptingAudioDecoder",
        (false, "AudioDecoderBroker") => "AudioDecoderBroker",
        (false, "MediaFoundationAudioDecoder") => "MediaFoundationAudioDecoder",
        (false, "OpusAudioDecoder") => "OpusAudioDecoder",
        (false, "SymphoniaAudioDecoder") => "SymphoniaAudioDecoder",
        _ => return None,
    })
}
// Chromium's media property value is a string; some versions serialize scalar
// values as JSON strings. Accept only the scalar, then fixed enum/boolean/size.
fn scalar(input: &str) -> Cow<'_, str> {
    if input.starts_with('"') && input.len() <= 128 {
        serde_json::from_str::<String>(input)
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(input))
    } else {
        Cow::Borrowed(input)
    }
}
fn boolean(value: &str) -> Option<bool> {
    match scalar(value).as_ref() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}
fn resolution(value: &str) -> Option<(u32, u32)> {
    let value = scalar(value);
    let (a, b) = value.split_once('x')?;
    if a.is_empty()
        || b.is_empty()
        || a.len() > 5
        || b.len() > 5
        || !a.bytes().all(|c| c.is_ascii_digit())
        || !b.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let (w, h) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
    ((1..=32768).contains(&w) && (1..=32768).contains(&h)).then_some((w, h))
}
fn valid_id(id: &str) -> bool {
    // Opaque correlation key, not shown to the user or kept after the request.
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Properties<'a> {
    #[serde(borrow)]
    player_id: Cow<'a, str>,
    #[serde(borrow)]
    properties: Vec<Property<'a>>,
}
#[derive(Deserialize)]
struct Property<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(borrow)]
    value: Option<Cow<'a, str>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Events<'a> {
    #[serde(borrow)]
    player_id: Cow<'a, str>,
    #[serde(borrow)]
    events: Vec<Event<'a>>,
}
#[derive(Deserialize)]
struct Event<'a> {
    timestamp: f64,
    #[serde(borrow)]
    value: Cow<'a, str>,
}
#[derive(Deserialize)]
struct EventKind<'a> {
    #[serde(borrow)]
    event: Cow<'a, str>,
}
fn playback_event(event: &Event<'_>) -> Option<Playback> {
    if !event.timestamp.is_finite() || event.value.len() > 4096 {
        return None;
    }
    let decoded = serde_json::from_str::<EventKind<'_>>(&event.value).ok()?;
    Some(match decoded.event.as_ref() {
        "kPlay" => Playback::Playing,
        "kPause" => Playback::Paused,
        "kEnded" => Playback::Ended,
        "kSuspended" => Playback::Suspended,
        "kWebMediaPlayerDestroyed" => Playback::Destroyed,
        _ => return None,
    })
}
#[derive(Deserialize)]
struct Created<'a> {
    #[serde(borrow)]
    player: PlayerIdentity<'a>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlayerIdentity<'a> {
    #[serde(borrow)]
    player_id: Cow<'a, str>,
}
#[derive(Deserialize)]
struct CreatedList<'a> {
    #[serde(borrow)]
    players: Vec<Cow<'a, str>>,
}

#[derive(Default)]
pub(crate) struct MediaSnapshot {
    players: BTreeMap<String, Player>,
    destroyed: BTreeSet<String>,
    messages: usize,
    bytes: usize,
    limited: bool,
}
impl MediaSnapshot {
    fn player(&mut self, id: &str) -> Option<&mut Player> {
        if !valid_id(id) || self.destroyed.contains(id) {
            return None;
        }
        if !self.players.contains_key(id)
            && (self.players.len() >= MAX_PLAYERS || self.destroyed.len() >= MAX_TOMBSTONES)
        {
            self.limited = true;
            return None;
        }
        Some(self.players.entry(id.to_owned()).or_default())
    }
    fn remember_destroyed(&mut self, id: &str) {
        // Drop the summary/free the live slot, but never resurrect a known
        // destroyed player when Chrome replays late property/creation packets.
        self.players.remove(id);
        if self.destroyed.len() < MAX_TOMBSTONES {
            self.destroyed.insert(id.to_owned());
        } else {
            // Fail closed on new players when identity storage is saturated.
            self.limited = true;
        }
    }
    pub(crate) fn accept(&mut self, method: &str, bytes: &[u8]) {
        if !matches!(
            method,
            "Media.playerPropertiesChanged"
                | "Media.playerEventsAdded"
                | "Media.playerCreated"
                | "Media.playersCreated"
        ) {
            return;
        }
        if bytes.len() > MAX_MESSAGE
            || self.messages >= MAX_MESSAGES
            || self.bytes.saturating_add(bytes.len()) > MAX_CAPTURE_BYTES
        {
            self.limited = true;
            return;
        }
        self.messages += 1;
        self.bytes += bytes.len();
        match method {
            "Media.playerPropertiesChanged" => {
                let Ok(p) = serde_json::from_slice::<Properties<'_>>(bytes) else {
                    return;
                };
                let Some(player) = self.player(&p.player_id) else {
                    return;
                };
                for property in p.properties {
                    let value = property.value.as_deref().unwrap_or_default();
                    match property.name.as_ref() {
                        "kVideoDecoderName" => player.video_decoder = decoder_name(value, true),
                        "kAudioDecoderName" => player.audio_decoder = decoder_name(value, false),
                        "kIsPlatformVideoDecoder" => player.platform_video = boolean(value),
                        "kResolution" => player.resolution = resolution(value),
                        _ => {}
                    }
                }
            }
            "Media.playerEventsAdded" => {
                let Ok(p) = serde_json::from_slice::<Events<'_>>(bytes) else {
                    return;
                };
                if !valid_id(&p.player_id) || self.destroyed.contains(p.player_id.as_ref()) {
                    return;
                }
                let mut destroyed = false;
                if let Some(player) = self.player(&p.player_id) {
                    for e in p.events {
                        if player.last_event.is_some_and(|t| t > e.timestamp) {
                            continue;
                        }
                        let Some(state) = playback_event(&e) else {
                            continue;
                        };
                        player.last_event = Some(e.timestamp);
                        if state == Playback::Destroyed {
                            destroyed = true;
                            break;
                        }
                        player.playback = state;
                    }
                } else {
                    // A replayed player might never have acquired one of the
                    // eight live slots. Remember its terminal event anyway so
                    // that later data cannot falsely revive it after a slot frees.
                    destroyed = p
                        .events
                        .iter()
                        .any(|e| playback_event(e) == Some(Playback::Destroyed));
                }
                if destroyed {
                    self.remember_destroyed(&p.player_id);
                }
            }
            "Media.playerCreated" => {
                if let Ok(p) = serde_json::from_slice::<Created<'_>>(bytes) {
                    let _ = self.player(&p.player.player_id);
                }
            }
            "Media.playersCreated" => {
                if let Ok(p) = serde_json::from_slice::<CreatedList<'_>>(bytes) {
                    for id in p.players {
                        let _ = self.player(&id);
                    }
                }
            }
            _ => {}
        }
    }
    pub(crate) fn report(&self) -> String {
        use std::fmt::Write as _;
        let active = self.players.values();
        let mut text = String::new();
        if self.players.is_empty() {
            text.push_str(
                "CEF Media: данные текущих плееров не получены. Текущий декодер неизвестен.",
            );
        } else {
            let _ = writeln!(
                text,
                "CEF Media: получено сведений о плеерах текущей вкладки: {}.",
                self.players.len()
            );
            // No ID, URI, title, raw messages or media metadata beyond fixed
            // decoder labels, boolean platform flag, numeric resolution/state.
            for (i, p) in active.enumerate() {
                let _ = writeln!(text, "Плеер {}: {}.", i + 1, p.playback.label());
                let _ = writeln!(
                    text,
                    "  Видео: {}; аудио: {}.",
                    p.video_decoder.unwrap_or("неизвестно"),
                    p.audio_decoder.unwrap_or("неизвестно")
                );
                let platform = match p.platform_video {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "неизвестно",
                };
                let _ = writeln!(text, "  kIsPlatformVideoDecoder: {platform}.");
                if let Some((w, h)) = p.resolution {
                    let _ = writeln!(text, "  Размер: {w}×{h}.");
                }
            }
            text.push_str("Флаг платформенного декодера и имя получены от Chromium, но не измеряют загрузку физической GPU.");
        }
        if self.limited {
            text.push_str("\nСнимок ограничен; возможны дополнительные плееры или свойства.");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn feed(m: &mut MediaSnapshot, method: &str, value: serde_json::Value) {
        m.accept(method, &serde_json::to_vec(&value).unwrap());
    }
    #[test]
    fn exact_decoders_playback_and_platform_report_never_exposes_untrusted_text() {
        let mut m = MediaSnapshot::default();
        feed(
            &mut m,
            "Media.playerCreated",
            json!({"player":{"playerId":"opaque-a","domNodeId":43}}),
        );
        feed(
            &mut m,
            "Media.playerPropertiesChanged",
            json!({"playerId":"opaque-a","properties":[
            {"name":"kVideoDecoderName","value":"VpxVideoDecoder"},{"name":"kAudioDecoderName","value":"FFmpegAudioDecoder"},
            {"name":"kIsPlatformVideoDecoder","value":"false"},{"name":"kResolution","value":"1280x720"},
            {"name":"kFrameUrl","value":"https://private.example/?token=credential"},{"name":"kFrameTitle","value":"private title"}]}),
        );
        feed(
            &mut m,
            "Media.playerEventsAdded",
            json!({"playerId":"opaque-a","events":[{"timestamp":1.0,"value":"{\"event\":\"kPlay\",\"url\":\"https://private.example/\"}"}]}),
        );
        let out = m.report();
        assert!(
            out.contains("VpxVideoDecoder")
                && out.contains("false")
                && out.contains("1280×720")
                && out.contains("воспроизведение")
        );
        for forbidden in ["private.example", "credential", "opaque-a", "private title"] {
            assert!(!out.contains(forbidden));
        }
        feed(
            &mut m,
            "Media.playerPropertiesChanged",
            json!({"playerId":"opaque-a","properties":[{"name":"kVideoDecoderName","value":"https://private.example/"},{"name":"kIsPlatformVideoDecoder","value":"yes"}]}),
        );
        assert!(!m.report().contains("VpxVideoDecoder"));
        assert!(!m.report().contains("private.example"));
        assert!(m.report().contains("неизвестно"));
    }
    #[test]
    fn destroyed_players_are_not_attributed_and_out_of_order_events_do_not_rewind() {
        let mut m = MediaSnapshot::default();
        feed(
            &mut m,
            "Media.playersCreated",
            json!({"players":["id-a","id-b"]}),
        );
        for (t, event) in [(2.0, "kPause"), (1.0, "kPlay")] {
            feed(
                &mut m,
                "Media.playerEventsAdded",
                json!({"playerId":"id-a","events":[{"timestamp":t,"value":json!({"event":event}).to_string()}]}),
            );
        }
        assert!(m.report().contains("пауза"));
        feed(
            &mut m,
            "Media.playerEventsAdded",
            json!({"playerId":"id-a","events":[{"timestamp":3.0,"value":"{\"event\":\"kWebMediaPlayerDestroyed\"}"}]}),
        );
        feed(
            &mut m,
            "Media.playerPropertiesChanged",
            json!({"playerId":"id-a","properties":[{"name":"kVideoDecoderName","value":"D3D11VideoDecoder"}]}),
        );
        assert!(!m.report().contains("D3D11VideoDecoder"));
        assert!(m.report().contains("текущей вкладки: 1"));
    }
    #[test]
    fn destroyed_replay_frees_live_slots_and_late_packets_do_not_resurrect() {
        let mut m = MediaSnapshot::default();
        for i in 0..MAX_PLAYERS {
            feed(
                &mut m,
                "Media.playerCreated",
                json!({"player":{"playerId":format!("old-{i}")}}),
            );
        }
        assert_eq!(m.players.len(), MAX_PLAYERS);
        for i in 0..MAX_PLAYERS {
            feed(
                &mut m,
                "Media.playerEventsAdded",
                json!({"playerId":format!("old-{i}"),"events":[{"timestamp":1.0,"value":"{\"event\":\"kWebMediaPlayerDestroyed\"}"}]}),
            );
        }
        assert!(m.players.is_empty());
        assert_eq!(m.destroyed.len(), MAX_PLAYERS);
        feed(
            &mut m,
            "Media.playerPropertiesChanged",
            json!({"playerId":"ninth-live","properties":[{"name":"kVideoDecoderName","value":"VpxVideoDecoder"}]}),
        );
        for i in 0..MAX_PLAYERS {
            let id = format!("old-{i}");
            feed(
                &mut m,
                "Media.playerCreated",
                json!({"player":{"playerId":id}}),
            );
            feed(
                &mut m,
                "Media.playerPropertiesChanged",
                json!({"playerId":id,"properties":[{"name":"kVideoDecoderName","value":"D3D11VideoDecoder"}]}),
            );
            feed(
                &mut m,
                "Media.playerEventsAdded",
                json!({"playerId":id,"events":[{"timestamp":2.0,"value":"{\"event\":\"kPlay\"}"}]}),
            );
        }
        assert_eq!(m.players.len(), 1);
        let report = m.report();
        assert!(report.contains("VpxVideoDecoder") && report.contains("текущей вкладки: 1"));
        assert!(
            !report.contains("D3D11") && !report.contains("ninth-live") && !report.contains("old-")
        );
    }
    #[test]
    fn full_slot_untracked_terminal_events_are_bounded_and_stale_destroy_is_ignored() {
        let mut m = MediaSnapshot::default();
        for i in 0..MAX_PLAYERS {
            feed(
                &mut m,
                "Media.playerCreated",
                json!({"player":{"playerId":format!("p-{i}")}}),
            );
        }
        feed(
            &mut m,
            "Media.playerEventsAdded",
            json!({"playerId":"untracked-old","events":[{"timestamp":1.0,"value":"{\"event\":\"kWebMediaPlayerDestroyed\"}"}]}),
        );
        assert!(m.destroyed.contains("untracked-old"));
        assert_eq!(m.players.len(), MAX_PLAYERS);
        feed(
            &mut m,
            "Media.playerEventsAdded",
            json!({"playerId":"p-0","events":[{"timestamp":3.0,"value":"{\"event\":\"kPlay\"}"},{"timestamp":2.0,"value":"{\"event\":\"kWebMediaPlayerDestroyed\"}"}]}),
        );
        assert!(m.players.contains_key("p-0"));
        assert!(!m.destroyed.contains("p-0"));
        feed(
            &mut m,
            "Media.playerEventsAdded",
            json!({"playerId":"p-0","events":[{"timestamp":4.0,"value":"{\"event\":\"kWebMediaPlayerDestroyed\"}"}]}),
        );
        assert_eq!(m.players.len(), MAX_PLAYERS - 1);
        feed(
            &mut m,
            "Media.playerCreated",
            json!({"player":{"playerId":"untracked-old"}}),
        );
        assert_eq!(m.players.len(), MAX_PLAYERS - 1);
        feed(
            &mut m,
            "Media.playerCreated",
            json!({"player":{"playerId":"new"}}),
        );
        assert_eq!(m.players.len(), MAX_PLAYERS);
    }
    #[test]
    fn hostile_or_unknown_events_are_bounded_and_no_decoder_is_guessed() {
        let mut m = MediaSnapshot::default();
        m.accept(
            "Network.requestWillBeSent",
            b"{\"url\":\"https://private.example/\"}",
        );
        assert_eq!(m.messages, 0);
        m.accept(
            "Media.playerPropertiesChanged",
            &vec![b'x'; MAX_MESSAGE + 1],
        );
        assert!(m.limited);
        assert_eq!(m.messages, 0);
        for i in 0..MAX_PLAYERS + 3 {
            feed(
                &mut m,
                "Media.playerCreated",
                json!({"player":{"playerId":format!("p-{i}")}}),
            );
        }
        assert_eq!(m.players.len(), MAX_PLAYERS);
        assert!(!m.report().contains("D3D11"));
        assert!(m.report().contains("ограничен"));
        for _ in 0..MAX_MESSAGES + 3 {
            m.accept("Media.playerEventsAdded", b"{}");
        }
        assert_eq!(m.messages, MAX_MESSAGES);
    }
    #[test]
    fn property_removal_and_scalar_encodings_are_conservative() {
        let mut m = MediaSnapshot::default();
        feed(
            &mut m,
            "Media.playerPropertiesChanged",
            json!({"playerId":"id","properties":[{"name":"kVideoDecoderName","value":"\"D3D11VideoDecoder\""},{"name":"kIsPlatformVideoDecoder","value":"\"true\""}]}),
        );
        assert!(m.report().contains("D3D11VideoDecoder"));
        assert!(m.report().contains("true"));
        feed(
            &mut m,
            "Media.playerPropertiesChanged",
            json!({"playerId":"id","properties":[{"name":"kVideoDecoderName"},{"name":"kIsPlatformVideoDecoder"}]}),
        );
        assert!(!m.report().contains("D3D11VideoDecoder"));
        assert!(!m.report().contains("true"));
    }
}
