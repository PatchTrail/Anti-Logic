//! AI Bridge commands that edit tracks, clips and automation. They go through the same messages
//! as the buttons, so locks, undo and sound follow the same rules.
use crate::agent_api::MAX_AGENT_TICK;
use crate::timeline::TimelineMsg;
use crate::types::{InstrumentChoice, Message, TrackAddChoice};
use crate::TaktApp;
use daw_core::{
    ticks_per_bar, AutomationCurve, AutomationLane, AutomationMode, AutomationPoint, Clip, ClipId, DeviceId, DeviceKind,
    ParamId, Tick, TrackId,
};
use serde_json::{json, Value};

type Answer = Result<Value, (u16, String)>;

fn number(body: &Value, key: &str) -> Result<u64, (u16, String)> {
    body.get(key).and_then(Value::as_u64).ok_or_else(|| (400, format!("Missing numeric '{key}'")))
}

fn tick(body: &Value, key: &str) -> Option<Tick> {
    body.get(key).and_then(Value::as_i64).map(|t| Tick(t.clamp(0, MAX_AGENT_TICK)))
}

impl TaktApp {
    /// `None`: this is not one of the commands here.
    pub(crate) fn agent_edit(&mut self, path: &str, body: &Value) -> Option<(u16, Value)> {
        let answer = match path {
            "/v1/track/add" => self.agent_add_track(body),
            "/v1/track/duplicate" | "/v1/track/delete" | "/v1/track/instrument" | "/v1/track/synth" => {
                self.agent_edit_track(path, body)
            }
            "/v1/track/fx/remove" => self.agent_remove_effect(body),
            "/v1/clip/new" => self.agent_new_clip(body),
            "/v1/clip/edit" => self.agent_edit_clip(body),
            "/v1/automation" => self.agent_automation(body),
            _ => return None,
        };
        Some(match answer {
            Ok(v) => (200, v),
            Err((code, error)) => (code, json!({ "error": error })),
        })
    }

    fn agent_unlocked_track(&self, body: &Value) -> Result<TrackId, (u16, String)> {
        let tid = TrackId(number(body, "track_id")?);
        if !self.project.tracks.iter().any(|t| t.id == tid) {
            return Err((404, "Track not found".into()));
        }
        if self.is_track_locked(tid) {
            return Err((423, "Track is locked".into()));
        }
        Ok(tid)
    }

    fn agent_add_track(&mut self, body: &Value) -> Answer {
        let choice = match body.get("instrument").and_then(Value::as_str) {
            Some("synth") => TrackAddChoice::Synth,
            Some("acoustic_drums") => TrackAddChoice::AcousticDrums,
            Some("electronic_drums") => TrackAddChoice::ElectronicDrums,
            Some("soundfont") => TrackAddChoice::SoundFont,
            Some("audio") => TrackAddChoice::AudioTrack,
            _ => {
                let all = "synth, acoustic_drums, electronic_drums, soundfont or audio";
                return Err((400, format!("'instrument' must be {all}. Plugins: /v1/plugins/add")));
            }
        };
        let tracks = self.project.tracks.len();
        let _ = self.update(Message::AddTrackByChoice(choice));
        match self.selected_track {
            Some(tid) if self.project.tracks.len() > tracks => Ok(json!({ "ok": true, "track_id": tid.0 })),
            _ => Err((500, self.notice.clone())),
        }
    }

    fn agent_edit_track(&mut self, path: &str, body: &Value) -> Answer {
        let tid = TrackId(number(body, "track_id")?);
        if path.ends_with("/duplicate") {
            if !self.project.tracks.iter().any(|t| t.id == tid) {
                return Err((404, "Track not found".into()));
            }
            let tracks = self.project.tracks.len();
            let _ = self.update(Message::DuplicateTrack(tid));
            return match self.selected_track {
                Some(new) if self.project.tracks.len() > tracks => Ok(json!({ "ok": true, "track_id": new.0 })),
                _ => Err((500, self.notice.clone())),
            };
        }
        let tid = self.agent_unlocked_track(body)?;
        if path.ends_with("/delete") {
            let _ = self.update(Message::DeleteTrack(tid));
            if self.project.tracks.iter().any(|t| t.id == tid) {
                return Err((409, "A song keeps at least one track".into()));
            }
            return Ok(json!({ "ok": true }));
        }
        let choice = match body.get("instrument").and_then(Value::as_str) {
            _ if path.ends_with("/synth") => None,
            Some("synth") => Some(InstrumentChoice::Synth),
            Some("acoustic_drums") => Some(InstrumentChoice::AcousticDrums),
            Some("electronic_drums") => Some(InstrumentChoice::ElectronicDrums),
            Some("soundfont") => Some(InstrumentChoice::SoundFont),
            _ => return Err((400, "'instrument' must be synth, acoustic_drums, electronic_drums or soundfont".into())),
        };
        let _ = self.update(Message::SelectTrack(tid));
        if let Some(choice) = choice {
            let _ = self.update(Message::SwitchTrackInstrument(choice));
            return Ok(json!({ "ok": true, "track_id": tid.0, "message": self.notice }));
        }
        let is_synth = |t: &&daw_core::Track| {
            t.id == tid && t.instrument.as_ref().is_some_and(|i| matches!(i.kind, DeviceKind::BuiltinSynth(_)))
        };
        if !self.project.tracks.iter().any(|t| is_synth(&t)) {
            return Err((400, "This track has no built-in synth".into()));
        }
        let param = u32::try_from(number(body, "param_id")?).map_err(|_| (400, "'param_id' is out of range".to_string()))?;
        let value = body.get("value").and_then(Value::as_f64).ok_or((400, "Missing numeric 'value'".to_string()))?;
        let _ = self.update(Message::SynthParamChanged(param, value as f32));
        self.undo.commit_group(&self.project);
        Ok(json!({ "ok": true }))
    }

    fn agent_remove_effect(&mut self, body: &Value) -> Answer {
        let id = DeviceId(number(body, "device_id")?);
        let on_master = self.project.master.effects.iter().any(|d| d.id == id);
        let track = self.project.tracks.iter().find(|t| t.strip.effects.iter().any(|d| d.id == id)).map(|t| t.id);
        if track.is_some_and(|t| self.is_track_locked(t)) {
            return Err((423, "Track is locked".into()));
        }
        if !on_master && track.is_none() {
            return Err((404, "No track or Master effect has this device_id".into()));
        }
        let _ = self.update(if on_master { Message::RemoveMasterEffect(id) } else { Message::RemoveEffect(id) });
        Ok(json!({ "ok": true }))
    }

    pub(crate) fn agent_new_clip(&mut self, body: &Value) -> Answer {
        let tid = self.agent_unlocked_track(body)?;
        if self.project.tracks.iter().any(|t| t.id == tid && t.instrument.is_none()) {
            return Err((400, "This is an audio track. Use /v1/import_audio for it".into()));
        }
        let start = tick(body, "start").unwrap_or(Tick::ZERO);
        let length = tick(body, "length").map_or(Tick(ticks_per_bar(self.project.time_sig)), |l| l.max(Tick(1)));
        let _ = self.update(Message::Timeline(TimelineMsg::CreateMidiClip { track: tid, start }));
        let cid = self.selected_clip.ok_or((500, self.notice.clone()))?;
        if let Some(Clip::Midi { length: l, .. }) = self.find_clip_mut(tid, cid) {
            *l = length;
        }
        self.push_snapshot();
        self.invalidate_timeline();
        Ok(json!({ "ok": true, "track_id": tid.0, "clip_id": cid.0 }))
    }

    fn agent_edit_clip(&mut self, body: &Value) -> Answer {
        let tid = self.agent_unlocked_track(body)?;
        let cid = ClipId(number(body, "clip_id")?);
        let Some(clip) = self.find_clip_mut(tid, cid) else { return Err((404, "Clip not found".into())) };
        let (looped, reversed) = (clip.loop_enabled(), clip.is_reversed());
        let fades = (clip.fade_in_ticks(), clip.fade_out_ticks());
        let is_audio = matches!(clip, Clip::Audio { .. });
        let action = body.get("action").and_then(Value::as_str);
        let message = match action {
            None => None,
            Some("delete") => Some(Message::Timeline(TimelineMsg::DeleteClip(tid, cid))),
            Some("duplicate") => Some(Message::DuplicateClip(tid, cid)),
            Some("quantize") if !is_audio => Some(Message::QuantizeActiveClip),
            Some("normalize") if is_audio => Some(Message::NormalizeClip(tid, cid)),
            Some("melody_to_notes") if is_audio => Some(Message::ConvertClipToMidi(tid, cid)),
            Some(other) => return Err((400, format!("'{other}' does not work on this clip"))),
        };
        let flag = |key: &str| body.get(key).and_then(Value::as_bool);
        let mut edits = Vec::new();
        if let Some(start) = tick(body, "start") {
            edits.push(Message::Timeline(TimelineMsg::DragClipTo { track: tid, clip: cid, start }));
        }
        if let Some(target_tick) = tick(body, "end") {
            edits.push(Message::Timeline(TimelineMsg::ResizeClipRight { track: tid, clip: cid, target_tick }));
        }
        if let Some(db) = body.get("gain_db").and_then(Value::as_f64) {
            let gain_db = (db as f32).clamp(-48.0, 12.0);
            edits.push(Message::Timeline(TimelineMsg::SetClipGain { track: tid, clip: cid, gain_db }));
        }
        let (fade_in, fade_out) = (tick(body, "fade_in"), tick(body, "fade_out"));
        if fade_in.is_some() || fade_out.is_some() {
            let (fade_in, fade_out) = (fade_in.unwrap_or(fades.0), fade_out.unwrap_or(fades.1));
            edits.push(Message::Timeline(TimelineMsg::SetClipFade { track: tid, clip: cid, fade_in, fade_out }));
        }
        if flag("loop").is_some_and(|on| on != looped) {
            edits.push(Message::ToggleClipLoop(tid, cid));
        }
        if is_audio && flag("reverse").is_some_and(|on| on != reversed) {
            edits.push(Message::ToggleClipReverse(tid, cid));
        }
        self.selected_track = Some(tid);
        self.selected_clip = Some(cid);
        for edit in edits.into_iter().chain(message) {
            let _ = self.update(edit);
            self.undo.commit_group(&self.project);
        }
        self.invalidate_timeline();
        Ok(json!({ "ok": true, "selected_clip": self.selected_clip.map(|c| c.0), "message": self.notice }))
    }

    fn agent_automation(&mut self, body: &Value) -> Answer {
        let tid = self.agent_unlocked_track(body)?;
        let clip = body.get("clip_id").and_then(Value::as_u64).map(ClipId);
        if clip.is_some_and(|c| self.find_clip_mut(tid, c).is_none()) {
            return Err((404, "Clip not found".into()));
        }
        let (target, lo, hi) = match (body.get("target").and_then(Value::as_str), clip) {
            (Some("volume"), None) => (ParamId::TrackGain(tid), -48.0, 6.0),
            (Some("pan"), None) => (ParamId::TrackPan(tid), -1.0, 1.0),
            (Some("volume"), Some(c)) => (ParamId::ClipGain(c), -48.0, 12.0),
            (Some("pan"), Some(c)) => (ParamId::ClipPan(c), -1.0, 1.0),
            (Some("device"), None) => {
                let device = DeviceId(number(body, "device_id")?);
                if self.track_of_device(device) != Some(tid) {
                    return Err((404, "This track has no such device".into()));
                }
                let param = u32::try_from(number(body, "param_id")?).map_err(|_| (400, "'param_id' is out of range".to_string()))?;
                (ParamId::Device { device, param }, f32::MIN, f32::MAX)
            }
            _ => return Err((400, "'target' must be volume, pan or (for tracks) device".into())),
        };
        let list = body.get("points").and_then(Value::as_array).ok_or((400, "Missing 'points' array".to_string()))?;
        let mut points = Vec::with_capacity(list.len());
        for p in list {
            let (Some(tick), Some(value)) = (tick(p, "tick"), p.get("value").and_then(Value::as_f64)) else {
                return Err((400, "Every point needs a 'tick' and a 'value'".into()));
            };
            let curve = match p.get("curve").and_then(Value::as_str) {
                None | Some("linear") => AutomationCurve::Linear,
                Some("step") => AutomationCurve::Step,
                Some("ease_in") => AutomationCurve::EaseIn,
                Some("ease_out") => AutomationCurve::EaseOut,
                Some(other) => return Err((400, format!("Unknown curve '{other}'"))),
            };
            points.push(AutomationPoint { tick, value: (value as f32).clamp(lo, hi), curve });
        }
        let relative = body.get("relative").and_then(Value::as_bool).unwrap_or(clip.is_some());
        let mode = if relative { AutomationMode::Relative } else { AutomationMode::Absolute };
        let before = self.project.clone();
        let lanes = match clip {
            Some(c) => self.find_clip_mut(tid, c).map(Clip::automation_mut),
            None => self.project.tracks.iter_mut().find(|t| t.id == tid).map(|t| &mut t.automation),
        };
        let Some(lanes) = lanes else { return Err((404, "Track not found".into())) };
        lanes.retain(|l| l.target != target);
        let count = points.len();
        if count > 0 {
            let mut lane = AutomationLane { target, points, mode };
            lane.sort_points();
            lanes.push(lane);
        }
        self.commit_edit("Agent Automation", before);
        self.invalidate_timeline();
        Ok(json!({ "ok": true, "points": count }))
    }
}
