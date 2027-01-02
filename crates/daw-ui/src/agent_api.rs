//! Live `TaktApp` handlers for the opt-in localhost AI Agent Bridge (`agent_bridge.rs`).
//! Every mutating endpoint runs directly against `self`, updates the live audio engine snapshot,
//! respects Track Lock, and records Undo history so users can `Ctrl+Z` any agent change.

use crate::agent_bridge::{AgentBridgeHandle, AgentRequest};
use crate::*;
use serde_json::{Value, json};

const MAX_AGENT_REQUESTS_PER_TICK: usize = 16;

/// Upper bound for ticks accepted over the API (~1M bars), keeping tick and sample math far from overflow.
pub(crate) const MAX_AGENT_TICK: i64 = 1 << 32;

impl TaktApp {
    /// Start or stop the localhost bridge to match `self.app_config` (or explicit CLI override).
    pub(crate) fn sync_agent_bridge(&mut self) {
        if !self.app_config.agent_bridge_enabled {
            self.agent_bridge = None;
            self.agent_bridge_error = None;
            return;
        }
        if self.app_config.agent_bridge_token.trim().is_empty() {
            self.app_config.agent_bridge_token = config::generate_agent_token();
            let _ = config::save_config(&self.app_config);
        }
        let port = self.app_config.agent_bridge_port;
        let token = self.app_config.agent_bridge_token.clone();
        if self
            .agent_bridge
            .as_ref()
            .is_some_and(|h| h.port == port && h.token == token)
        {
            return;
        }
        self.agent_bridge = None;
        match AgentBridgeHandle::start(port, token) {
            Ok(h) => {
                let bound = h.port;
                self.agent_bridge = Some(h);
                self.agent_bridge_error = None;
                self.notice = format!("AI Agent Bridge listening on http://127.0.0.1:{bound}");
            }
            Err(e) => {
                self.agent_bridge_error = Some(e.clone());
                self.notice = format!("Agent bridge failed: {e}");
            }
        }
    }

    pub(crate) fn start_agent_bridge_cli(&mut self, port: u16, token: String) {
        match AgentBridgeHandle::start(port, token) {
            Ok(h) => {
                self.agent_bridge_error = None;
                self.agent_bridge = Some(h);
            }
            Err(e) => {
                self.agent_bridge_error = Some(e.clone());
                eprintln!("Agent bridge CLI bind failed: {e}");
            }
        }
    }

    pub(crate) fn poll_agent_bridge(&mut self) {
        let mut pending = Vec::new();
        if let Some(h) = &self.agent_bridge {
            for _ in 0..MAX_AGENT_REQUESTS_PER_TICK {
                match h.rx.try_recv() {
                    Ok(req) => pending.push(req),
                    Err(_) => break,
                }
            }
        }
        for req in pending {
            if (req.method.as_str(), req.path.as_str()) == ("POST", "/v1/bounce") {
                if let Some(resp) = self.agent_bounce(&req.body, &req.reply) {
                    let _ = req.reply.send(resp);
                }
                continue;
            }
            if (req.method.as_str(), req.path.as_str()) == ("POST", "/v1/screenshot") {
                match req.body.get("output_path").and_then(Value::as_str) {
                    Some(out) => self.screenshot_to = Some((PathBuf::from(out), req.reply.clone())),
                    None => {
                        let _ = req.reply.send((400, json!({ "error": "Missing 'output_path' (.png)" })));
                    }
                }
                continue;
            }
            let resp = self.dispatch_agent_request(&req);
            let _ = req.reply.send(resp);
        }
    }

    pub(crate) fn save_screenshot(&mut self, shot: &iced::window::Screenshot) {
        let Some((out, reply)) = self.screenshot_to.take() else { return };
        let save = || -> Result<(), String> {
            let file = std::fs::File::create(&out).map_err(|e| e.to_string())?;
            let mut png = png::Encoder::new(std::io::BufWriter::new(file), shot.size.width, shot.size.height);
            png.set_color(png::ColorType::Rgba);
            let mut writer = png.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&shot.rgba).map_err(|e| e.to_string())
        };
        let _ = reply.send(match save() {
            Ok(()) => (200, json!({ "ok": true, "output_path": out, "width": shot.size.width, "height": shot.size.height })),
            Err(e) => (500, json!({ "error": e })),
        });
    }

    fn dispatch_agent_request(&mut self, req: &AgentRequest) -> (u16, Value) {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/v1/health") => (
                200,
                json!({
                    "ok": true,
                    "app": "Anti-Logic",
                    "version": env!("CARGO_PKG_VERSION"),
                    "project": self.project.name,
                    "tracks": self.project.tracks.len(),
                    "playing": self.playing,
                    "plugins_cached": self.scanned_plugins.len(),
                    "plugins_hydrated": self.clap_instances.len(),
                }),
            ),
            ("GET", "/v1/state") => (200, self.agent_state_json()),
            ("GET", "/v1/plugins") => {
                let list: Vec<Value> = self
                    .scanned_plugins
                    .iter()
                    .map(|p| {
                        json!({
                            "id": p.id,
                            "format": format!("{:?}", p.format),
                            "name": p.name,
                            "vendor": p.vendor,
                            "is_instrument": p.is_instrument,
                        })
                    })
                    .collect();
                (200, json!({ "count": list.len(), "plugins": list, "not_usable": self.plugin_scan_failures }))
            }
            ("POST", "/v1/plugins/scan") => {
                let _ = self.update(Message::ScanClapPlugins);
                (200, json!({ "ok": true, "count": self.scanned_plugins.len(), "message": self.notice }))
            }
            ("GET", "/v1/plugins/free") => {
                let list: Vec<Value> = free_plugins::FREE_PLUGINS
                    .iter()
                    .map(|p| json!({
                        "id": p.id, "name": p.name, "about": p.about, "megabytes": p.megabytes,
                        "installed": p.is_installed(&self.scanned_plugins),
                    }))
                    .collect();
                (200, json!({ "plugins": list }))
            }
            ("POST", "/v1/plugins/install") => {
                match self.install_free_plugin(req.body.get("id").and_then(Value::as_str).unwrap_or_default()) {
                    Ok(()) => (200, self.ai_task_json()),
                    Err(e) => (400, json!({ "error": e })),
                }
            }
            ("POST", "/v1/plugins/add") => self.agent_add_plugin(&req.body),
            ("POST", "/v1/plugins/window") => {
                let Some(dev) = req.body.get("device_id").and_then(Value::as_u64).map(DeviceId) else {
                    return (400, json!({ "error": "Missing numeric 'device_id'" }));
                };
                let Some(is_open) = self.clap_instances.get(&dev).map(|p| p.is_editor_open()) else {
                    return (404, json!({ "error": "No loaded plugin has this device_id" }));
                };
                let open = req.body.get("open").and_then(Value::as_bool).unwrap_or(true);
                if open != is_open {
                    let _ = self.update(Message::ToggleClapEditor(dev));
                }
                match self.clap_instances.get(&dev).is_some_and(|p| p.is_editor_open()) {
                    now if now == open => (200, json!({ "ok": true, "open": now })),
                    _ => (500, json!({ "error": self.notice })),
                }
            }
            ("GET", "/v1/kits") => {
                let kits: Vec<Value> = kit_library::discover_drum_kits()
                    .into_iter()
                    .map(|k| json!({ "id": k.id, "name": k.name }))
                    .collect();
                (200, json!({ "kits": kits }))
            }
            ("GET", "/v1/notes") => self.agent_get_notes(&req.query),
            ("POST", "/v1/transport") => self.agent_transport(&req.body),
            ("POST", "/v1/track/mix") => self.agent_track_mix(&req.body),
            ("POST", "/v1/track/select") => self.agent_track_select(&req.body),
            ("POST", "/v1/track/drum_kit") => self.agent_track_drum_kit(&req.body),
            ("POST", "/v1/trigger_pad") => self.agent_trigger_pad(&req.body),
            ("POST", "/v1/track/fx/add") => self.agent_track_fx_add(&req.body),
            ("POST", "/v1/track/fx/bypass") => self.agent_track_fx_bypass(&req.body),
            ("GET", "/v1/plugin/params") => {
                let Some(id) = req.query.get("device_id").and_then(|s| s.parse::<u64>().ok()) else {
                    return (400, json!({ "error": "Missing numeric query param 'device_id'" }));
                };
                let Some(list) = self.clap_params.get(&DeviceId(id)) else {
                    return (404, json!({ "error": "No loaded plugin has this device_id" }));
                };
                let wanted = req.query.get("search").map(|s| s.to_lowercase()).unwrap_or_default();
                let params: Vec<Value> = list
                    .iter()
                    .filter(|p| p.name.to_lowercase().contains(&wanted))
                    .map(|p| json!({ "id": p.id, "name": p.name, "min": p.min, "max": p.max, "value": p.current }))
                    .collect();
                (200, json!({ "device_id": id, "params": params }))
            }
            ("POST", "/v1/track/fx/param") => self.agent_track_fx_param(&req.body),
            ("POST", "/v1/track/load_fxp") => self.agent_track_load_fxp(&req.body),
            ("POST", "/v1/notes") => self.agent_edit_notes(&req.body),
            ("POST", "/v1/undo") => {
                let _ = self.update(Message::Undo);
                (200, json!({ "ok": true, "project": self.project.name }))
            }
            ("POST", "/v1/redo") => {
                let _ = self.update(Message::Redo);
                (200, json!({ "ok": true, "project": self.project.name }))
            }
            ("POST", "/v1/project/save") => self.agent_project_save(&req.body),
            ("POST", "/v1/project/open") => self.agent_project_open(&req.body),
            ("POST", "/v1/project/new") => {
                if let Some(refused) = self.agent_discard_guard(&req.body) {
                    return refused;
                }
                let name = req.body.get("template").and_then(Value::as_str).unwrap_or("blank");
                let Some(template) = templates::Template::parse(name) else {
                    return (400, json!({ "error": "'template' must be blank, beat, vocals or song" }));
                };
                self.new_from_template(template);
                (200, json!({ "ok": true, "project": self.project.name }))
            }
            ("GET", "/v1/export") => (200, self.agent_export_status()),
            ("GET", "/v1/task") => (200, self.ai_task_json()),
            ("POST", "/v1/task/cancel") => {
                self.cancel_ai_task();
                (200, self.ai_task_json())
            }
            ("POST", "/v1/import_audio") => match req.body.get("path").and_then(Value::as_str) {
                Some(path) => match self.import_audio_path(std::path::Path::new(path)) {
                    Ok(()) => (200, json!({
                        "ok": true,
                        "track_id": self.selected_track.map(|t| t.0),
                        "clip_id": self.selected_clip.map(|c| c.0),
                    })),
                    Err(e) => (400, json!({ "error": e })),
                },
                None => (400, json!({ "error": "Missing 'path'" })),
            },
            ("POST", "/v1/clip/split" | "/v1/clip/crossfade" | "/v1/clip/speed" | "/v1/clip/take") => {
                let id = |key: &str| req.body.get(key).and_then(Value::as_u64);
                let number = |key: &str| req.body.get(key).and_then(Value::as_f64);
                let (Some(tid), Some(cid)) = (id("track_id"), id("clip_id")) else {
                    return (400, json!({ "error": "Missing numeric 'track_id' and 'clip_id'" }));
                };
                let (tid, cid) = (TrackId(tid), ClipId(cid));
                let res = if req.path.ends_with("/split") {
                    let at = id("tick").map_or_else(|| self.current_tick(), |t| Tick(t as i64));
                    self.split_clip(tid, cid, at).map(|(l, r)| json!({ "ok": true, "left_clip_id": l.0, "right_clip_id": r.0 }))
                } else if req.path.ends_with("/take") {
                    let n = id("take").and_then(|n| n.checked_sub(1)).ok_or("Missing 'take', counted from 1".to_string());
                    n.and_then(|n| self.pick_take(tid, cid, n as usize)).map(|()| json!({ "ok": true }))
                } else if req.path.ends_with("/crossfade") {
                    let secs = number("seconds").unwrap_or(clip_ops::CROSSFADE_SECS).clamp(0.01, 10.0);
                    self.crossfade_clip(tid, cid, secs).map(|()| json!({ "ok": true }))
                } else if req.body.get("fit_to_bars").and_then(Value::as_bool) == Some(true) {
                    self.fit_clip_to_bars(tid, cid).map(|()| self.ai_task_json())
                } else {
                    let (speed, semitones) = self.clip_speed(tid, cid).unwrap_or((1.0, 0.0));
                    let speed = number("speed").unwrap_or(speed);
                    let semitones = number("semitones").map_or(semitones, |v| v as f32);
                    self.set_clip_speed(tid, cid, speed, semitones).map(|()| self.ai_task_json())
                };
                match res {
                    Ok(reply) => (200, reply),
                    Err(e) => (409, json!({ "error": e })),
                }
            }
            ("POST", "/v1/clip/clean" | "/v1/clip/clean/toggle") => {
                let id = |key: &str| req.body.get(key).and_then(Value::as_u64);
                let (Some(tid), Some(cid)) = (id("track_id"), id("clip_id")) else {
                    return (400, json!({ "error": "Missing numeric 'track_id' and 'clip_id'" }));
                };
                let name = req.body.get("strength").and_then(Value::as_str).unwrap_or("normal");
                let res = if req.path.ends_with("/toggle") {
                    self.toggle_clean_version(TrackId(tid), ClipId(cid))
                } else if let Some(s) = clean_vocal::CleanStrength::from_name(name) {
                    self.clean_clip(TrackId(tid), ClipId(cid), s)
                } else {
                    return (400, json!({ "error": "'strength' must be light, normal or strong" }));
                };
                match res {
                    Ok(()) => (200, self.ai_task_json()),
                    Err(e) => (409, json!({ "error": e })),
                }
            }
            ("POST", "/v1/track/vocal_polish") => {
                let tid = req.body.get("track_id").and_then(Value::as_u64).unwrap_or(0);
                match self.add_vocal_polish(TrackId(tid)) {
                    Ok(()) => (200, json!({ "ok": true })),
                    Err(e) => (409, json!({ "error": e })),
                }
            }
            ("GET", "/v1/mic") | ("POST", "/v1/mic") => {
                if let Some(name) = req.body.get("device").and_then(Value::as_str) {
                    self.refresh_mic_devices();
                    if !self.mic_devices.iter().any(|d| d == name) {
                        return (404, json!({ "error": "No such microphone", "devices": self.mic_devices }));
                    }
                    self.select_mic_device(name.to_string());
                }
                if req.body.get("armed").and_then(Value::as_bool).is_some_and(|on| on != self.mic_armed) {
                    self.toggle_mic_arm();
                }
                if self.mic_devices.len() <= 1 {
                    self.refresh_mic_devices();
                }
                (200, json!({
                    "ok": true, "armed": self.mic_armed, "connected": self.mic_input.is_some(), "recording": self.mic_rec_active,
                    "device": self.selected_mic_label(), "devices": self.mic_devices, "level": self.mic_level,
                }))
            }
            ("GET", "/v1/audio") | ("POST", "/v1/audio") => {
                let (body, mut changed) = (&req.body, false);
                if let Some(v) = body.get("asio_driver") {
                    let driver = v.as_str().map(str::to_string);
                    if driver.as_ref().is_some_and(|d| !self.asio_drivers.contains(d)) {
                        return (404, json!({ "error": "No such ASIO driver", "asio_drivers": self.asio_drivers }));
                    }
                    let _ = self.update(Message::SetSoundOutput(SoundOutput(driver)));
                    changed = true;
                }
                for (key, allowed) in [("buffer_size", 32..=8192), ("sample_rate", 8_000..=192_000)] {
                    let Some(v) = body.get(key) else { continue };
                    let Some(v) = v.as_u64().and_then(|v| u32::try_from(v).ok()).filter(|v| allowed.contains(v)) else {
                        return (400, json!({ "error": format!("'{key}' is out of range") }));
                    };
                    let message = if key == "buffer_size" { Message::SetConfigBufferSize(v) } else { Message::SetConfigSampleRate(v) };
                    let _ = self.update(message);
                    changed = true;
                }
                let info = self.audio.as_ref().map(|a| a.info());
                (200, json!({
                    "ok": true, "restart_needed": changed,
                    "asio_driver": self.app_config.asio_driver, "asio_drivers": self.asio_drivers,
                    "buffer_size": self.app_config.buffer_size, "sample_rate": self.app_config.sample_rate,
                    "in_use": info.map(|i| json!({
                        "system": i.host_name, "device": i.device_name, "sample_rate": i.sample_rate,
                        "buffer_size": i.requested_buffer, "dropouts": self.xruns,
                    })),
                }))
            }
            ("GET", "/v1/midi") | ("POST", "/v1/midi") => {
                if let Some(on) = req.body.get("enabled").and_then(Value::as_bool) {
                    self.set_midi_input(on);
                }
                if let Some(on) = req.body.get("typing").and_then(Value::as_bool) {
                    self.set_typing_keys(on);
                }
                let devices = self.midi_inputs.as_ref().map_or(&[][..], |m| m.devices());
                (200, json!({ "ok": true, "enabled": self.app_config.midi_input, "devices": devices,
                    "typing": self.keys_strip_open, "plays_track": self.midi_target().map(|t| t.0),
                }))
            }
            ("POST", "/v1/view") => {
                if let Some(page) = req.body.get("preferences").and_then(Value::as_str) {
                    self.settings_tab = match page {
                        "audio" => SettingsTab::Audio,
                        "folders" => SettingsTab::Paths,
                        "hotkeys" => SettingsTab::Shortcuts,
                        "layouts" => SettingsTab::Layouts,
                        "advanced" => SettingsTab::Neural,
                        "close" => {
                            self.settings_open = false;
                            return (200, json!({ "ok": true }));
                        }
                        _ => {
                            return (400, json!({ "error": "'preferences' must be audio, folders, hotkeys, layouts, advanced or close" }));
                        }
                    };
                    self.settings_open = true;
                    self.kb.enabled = false;
                    return (200, json!({ "ok": true }));
                }
                if let Some(window) = req.body.get("window").and_then(Value::as_str) {
                    if !["file_menu", "clip_menu", "recent", "plugins", "free_plugins", "manual", "close"].contains(&window) {
                        return (400, json!({ "error": "'window' must be file_menu, clip_menu, recent, plugins, free_plugins, manual or close" }));
                    }
                    self.file_menu_open = window == "file_menu";
                    self.clip_menu = match (self.selected_track, self.selected_clip) {
                        (Some(t), Some(c)) if window == "clip_menu" => Some((t, c, 600.0, 200.0)),
                        _ => None,
                    };
                    self.recent_menu_open = window == "recent";
                    self.clap_browser_open = window.ends_with("plugins");
                    self.free_plugins_open = window == "free_plugins";
                    self.manual_open = window == "manual";
                    if window == "close" {
                        self.notice.clear();
                    }
                    return (200, json!({ "ok": true }));
                }
                let tab = match req.body.get("tab").and_then(Value::as_str) {
                    Some("piano_roll") => DrawerTab::PianoRoll,
                    Some("automation") => DrawerTab::Automation,
                    Some("instrument") => DrawerTab::Instrument,
                    Some("mixer") => DrawerTab::Mixer,
                    _ => return (400, json!({ "error": "'tab' must be piano_roll, automation, instrument or mixer" })),
                };
                self.drawer_open = true;
                let _ = self.update(Message::SelectDrawerTab(tab));
                (200, json!({ "ok": true }))
            }
            ("POST", "/v1/group/mix") => {
                let name = req.body.get("group").and_then(Value::as_str).unwrap_or_default();
                let before = self.project.clone();
                let Some(g) = self.project.groups.iter_mut().find(|g| g.name == name) else {
                    return (404, json!({ "error": "Group not found. Create one by setting 'group' in /v1/track/mix" }));
                };
                if let Some(v) = req.body.get("gain_db").and_then(Value::as_f64) {
                    g.gain_db = (v as f32).clamp(-48.0, 6.0);
                }
                if let Some(m) = req.body.get("muted").and_then(Value::as_bool) {
                    g.muted = m;
                }
                let reply = json!({ "ok": true, "group": g.name, "gain_db": g.gain_db, "muted": g.muted });
                self.commit_edit("Agent Group Mix", before);
                (200, reply)
            }
            ("POST", "/v1/track/freeze") => {
                let tid = req.body.get("track_id").and_then(Value::as_u64).unwrap_or(0);
                match self.toggle_freeze(TrackId(tid)) {
                    Ok(()) => (200, self.ai_task_json()),
                    Err(e) => (409, json!({ "error": e })),
                }
            }
            ("POST", "/v1/project/share_copy") => match req.body.get("path").and_then(Value::as_str) {
                Some(path) => match self.save_sharing_copy(PathBuf::from(path)) {
                    Ok(()) => (200, self.ai_task_json()),
                    Err(e) => (409, json!({ "error": e })),
                },
                None => (400, json!({ "error": "Missing 'path'" })),
            },
            ("POST", "/v1/clip/notes") => {
                let id = |key: &str| req.body.get(key).and_then(Value::as_u64);
                let (Some(tid), Some(cid)) = (id("track_id"), id("clip_id")) else {
                    return (400, json!({ "error": "Missing numeric 'track_id' and 'clip_id'" }));
                };
                match self.clip_to_notes(TrackId(tid), ClipId(cid)) {
                    Ok(()) => (200, self.ai_task_json()),
                    Err(e) => (409, json!({ "error": e })),
                }
            }
            ("POST", "/v1/clip/separate") => {
                let id = |key: &str| req.body.get(key).and_then(Value::as_u64);
                let (Some(tid), Some(cid)) = (id("track_id"), id("clip_id")) else {
                    return (400, json!({ "error": "Missing numeric 'track_id' and 'clip_id'" }));
                };
                let two = req.body.get("parts").and_then(Value::as_u64).unwrap_or(2) != 4;
                let voice = match req.body.get("voice_model").and_then(Value::as_str) {
                    None => self.app_config.voice_model,
                    Some(k) => match config::VoiceModel::ALL.iter().find(|m| m.key() == k) {
                        Some(m) => *m,
                        None => return (400, json!({ "error": "'voice_model' must be kim, viperx or demucs" })),
                    },
                };
                match self.separate_clip_with(TrackId(tid), ClipId(cid), two, voice) {
                    Ok(()) => (200, self.ai_task_json()),
                    Err(e) => (409, json!({ "error": e })),
                }
            }
            ("POST", "/v1/export/cancel") => {
                self.cancel_export();
                (200, json!({ "ok": true, "was_running": self.export_job.is_some() }))
            }
            ("POST", path) if let Some(answer) = self.agent_edit(path, &req.body) => answer,
            _ => (
                404,
                json!({ "error": format!("Unknown endpoint {} {}", req.method, req.path) }),
            ),
        }
    }

    fn agent_state_json(&self) -> Value {
        let ph_tick = self.tempo_map.samples_to_tick(self.playhead_samples, self.sample_rate);
        let tracks: Vec<Value> = self
            .project
            .tracks
            .iter()
            .map(|t| {
                let inst = t.instrument.as_ref().map(|d| match &d.kind {
                    DeviceKind::BuiltinSynth(_) => json!({ "id": d.id.0, "kind": "BuiltinSynth", "hydrated": true }),
                    DeviceKind::DrumSampler { kit_id, kit_b_id, .. } => json!({
                        "id": d.id.0, "kind": "DrumSampler", "kit_a": kit_id, "kit_b": kit_b_id, "hydrated": true
                    }),
                    DeviceKind::SoundFont { bank, program, gain_db, .. } => json!({
                        "id": d.id.0, "kind": "SoundFont", "bank": bank, "program": program, "gain_db": gain_db, "hydrated": true
                    }),
                    DeviceKind::Clap { plugin_id, format, plugin_name, .. } => json!({
                        "id": d.id.0, "kind": "Plugin", "plugin_id": plugin_id,
                        "format": format!("{format:?}"), "name": plugin_name,
                        "hydrated": self.clap_instances.contains_key(&d.id),
                    }),
                    DeviceKind::BuiltinEffect(_) => json!({ "id": d.id.0, "kind": "BuiltinEffect" }),
                });
                let effects: Vec<Value> = t
                    .strip
                    .effects
                    .iter()
                    .map(|fx| match &fx.kind {
                        DeviceKind::BuiltinEffect(p) => json!({
                            "id": fx.id.0, "kind": p.kind_name(), "bypassed": fx.bypassed, "hydrated": true
                        }),
                        DeviceKind::Clap { plugin_id, format, plugin_name, .. } => json!({
                            "id": fx.id.0, "kind": "Plugin", "plugin_id": plugin_id,
                            "format": format!("{format:?}"), "name": plugin_name,
                            "bypassed": fx.bypassed, "hydrated": self.clap_instances.contains_key(&fx.id),
                        }),
                        _ => json!({ "id": fx.id.0, "bypassed": fx.bypassed }),
                    })
                    .collect();
                let clips: Vec<Value> = t
                    .clips
                    .iter()
                    .map(|c| match c {
                        Clip::Midi { id, name, start, length, notes, loop_enabled, .. } => json!({
                            "id": id.0, "kind": "Midi", "name": name, "start": start.0,
                            "length": length.0, "note_count": notes.len(), "loop_enabled": loop_enabled
                        }),
                        Clip::Audio { id, name, start, source_length, loop_enabled, fade_in_ticks, fade_out_ticks, .. } => json!({
                            "speed": self.clip_speed(t.id, *id).map(|s| s.0), "semitones": self.clip_speed(t.id, *id).map(|s| s.1),
                            "takes": self.clip_takes(c).map_or(1, |t| t.0), "take": self.clip_takes(c).map_or(1, |t| t.1 + 1),
                            "fade_in": fade_in_ticks.0, "fade_out": fade_out_ticks.0,
                            "id": id.0, "kind": "Audio", "name": name, "start": start.0,
                            "source_length_frames": source_length, "loop_enabled": loop_enabled
                        }),
                    })
                    .collect();
                json!({
                    "id": t.id.0,
                    "name": t.name,
                    "gain_db": t.strip.gain_db,
                    "pan": t.strip.pan,
                    "muted": t.strip.muted,
                    "solo": t.solo,
                    "reverb_send": t.strip.sends[0],
                    "delay_send": t.strip.sends[1],
                    "group": t.strip.group.and_then(|id| self.project.groups.iter().find(|g| g.id == id)).map(|g| &g.name),
                    "locked": t.locked,
                    "armed": self.is_track_armed(t.id),
                    "instrument": inst,
                    "effects": effects,
                    "clips": clips,
                    "automation_lanes": t.automation.len(),
                    "automation": t.automation.iter().map(|l| json!({
                        "target": format!("{:?}", l.target), "relative": l.mode == daw_core::AutomationMode::Relative,
                        "points": l.points.iter().map(|p| json!({ "tick": p.tick.0, "value": p.value })).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let master_fx: Vec<Value> = self
            .project
            .master
            .effects
            .iter()
            .map(|fx| match &fx.kind {
                DeviceKind::BuiltinEffect(p) => json!({ "id": fx.id.0, "kind": p.kind_name(), "bypassed": fx.bypassed }),
                DeviceKind::Clap { plugin_id, plugin_name, .. } => json!({
                    "id": fx.id.0, "kind": "Plugin", "plugin_id": plugin_id, "name": plugin_name,
                    "bypassed": fx.bypassed, "hydrated": self.clap_instances.contains_key(&fx.id),
                }),
                _ => json!({ "id": fx.id.0, "bypassed": fx.bypassed }),
            })
            .collect();
        json!({
            "project": self.project.name,
            "project_file": self.project_file.as_ref().map(|p| p.display().to_string()),
            "dirty": self.dirty,
            "bpm": self.project.tempo_map.first().map(|e| e.bpm).unwrap_or(120.0),
            "time_sig": [self.project.time_sig.0, self.project.time_sig.1],
            "playing": self.playing,
            "recording": self.recording,
            "playhead_samples": self.playhead_samples,
            "playhead_bbt": ph_tick.format_bbt(self.project.time_sig),
            "loop_enabled": self.project.loop_enabled,
            "loop_start": self.project.loop_start.0,
            "loop_end": self.project.loop_end.0,
            "selected_track": self.selected_track.map(|id| id.0),
            "selected_clip": self.selected_clip.map(|id| id.0),
            "peak_l": self.peak_l,
            "peak_r": self.peak_r,
            "loudness": {
                "lufs": self.lufs,
                "lufs_now": self.lufs_now,
                "true_peak_db": 20.0 * self.true_peak.max(1e-5).log10(),
            },
            "cpu_load": self.cpu_load,
            "xruns": self.xruns,
            "cores_used": 1 + self.audio_helpers,
            "master": {
                "gain_db": self.project.master.gain_db,
                "pan": self.project.master.pan,
                "muted": self.project.master.muted,
                "effects": master_fx,
            },
            "tracks": tracks,
        })
    }

    fn agent_get_notes(&self, query: &HashMap<String, String>) -> (u16, Value) {
        let Some(tid) = query.get("track_id").and_then(|s| s.parse::<u64>().ok()).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric query param 'track_id'" }));
        };
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else {
            return (404, json!({ "error": "Track not found" }));
        };
        let cid_opt = query.get("clip_id").and_then(|s| s.parse::<u64>().ok()).map(ClipId);
        let clip = if let Some(cid) = cid_opt {
            track.clips.iter().find(|c| c.id() == cid)
        } else {
            track.clips.first()
        };
        let Some(Clip::Midi { id, name, notes, pitch_bend, .. }) = clip else {
            return (404, json!({ "error": "MIDI clip not found" }));
        };
        let list: Vec<Value> = notes
            .iter()
            .map(|n| json!({ "id": n.id.0, "pitch": n.pitch, "start": n.start.0, "length": n.length.0, "velocity": n.velocity, "muted": n.muted }))
            .collect();
        let bends: Vec<Value> = pitch_bend.iter().map(|(t, v)| json!({ "tick": t.0, "value": v })).collect();
        (200, json!({ "track_id": tid.0, "clip_id": id.0, "name": name, "notes": list, "pitch_bend": bends }))
    }

    fn agent_transport(&mut self, body: &Value) -> (u16, Value) {
        let action = body.get("action").and_then(Value::as_str).unwrap_or("");
        match action {
            "play" => {
                if !self.playing {
                    let _ = self.update(Message::TogglePlay);
                }
            }
            "stop" => {
                let _ = self.update(Message::Stop);
            }
            "record" => {
                let want = body.get("enabled").and_then(Value::as_bool).unwrap_or(!self.recording);
                if want != self.recording {
                    let _ = self.update(Message::ToggleRecord);
                }
            }
            "seek" => {
                let samples = if let Some(s) = body.get("samples").and_then(Value::as_u64) {
                    s
                } else if let Some(tick) = body.get("tick").and_then(Value::as_i64) {
                    self.tempo_map.tick_to_samples(Tick(tick.max(0)), self.sample_rate)
                } else {
                    return (400, json!({ "error": "seek requires 'samples' or 'tick'" }));
                };
                self.playhead_samples = samples;
                if let Some(a) = &mut self.audio {
                    a.send_transport(TransportCmd::Seek(samples));
                }
            }
            "bpm" => {
                let Some(bpm) = body.get("bpm").and_then(Value::as_f64) else {
                    return (400, json!({ "error": "Missing numeric 'bpm'" }));
                };
                let before = self.project.clone();
                let clamped = bpm.clamp(20.0, 400.0);
                if let Some(ev) = self.project.tempo_map.first_mut() {
                    ev.bpm = clamped;
                } else {
                    self.project.tempo_map.push(TempoEvent::new(Tick::ZERO, clamped));
                }
                self.bpm_draft = looper::bpm_text(clamped);
                self.tempo_map = self.project.build_tempo_map();
                self.commit_edit("Set BPM", before);
            }
            "loop" => {
                let enabled = body.get("enabled").and_then(Value::as_bool).unwrap_or(self.project.loop_enabled);
                let before = self.project.clone();
                self.project.loop_enabled = enabled;
                let old_len = (self.project.loop_end.0 - self.project.loop_start.0).max(1);
                if let Some(s) = body.get("start").and_then(Value::as_i64) {
                    self.project.loop_start = Tick(s.clamp(0, MAX_AGENT_TICK));
                }
                if let Some(e) = body.get("end").and_then(Value::as_i64) {
                    self.project.loop_end = Tick(e.min(MAX_AGENT_TICK).max(self.project.loop_start.0 + 1));
                } else if self.project.loop_end <= self.project.loop_start {
                    self.project.loop_end = Tick(self.project.loop_start.0 + old_len);
                }
                self.commit_edit("Set Loop", before);
            }
            "metronome" => {
                let on = body.get("enabled").and_then(Value::as_bool).unwrap_or(!self.metronome_on);
                self.metronome_on = on;
                if let Some(a) = &mut self.audio {
                    a.send_transport(TransportCmd::SetMetronome(on));
                }
            }
            _ => return (400, json!({ "error": format!("Unsupported transport action '{action}'") })),
        }
        (200, json!({ "ok": true, "playing": self.playing, "playhead_samples": self.playhead_samples }))
    }

    fn agent_track_select(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        if !self.project.tracks.iter().any(|t| t.id == tid) {
            return (404, json!({ "error": "Track not found" }));
        }
        self.selected_track = Some(tid);
        if let Some(cid) = body.get("clip_id").and_then(Value::as_u64).map(ClipId) {
            self.selected_clip = Some(cid);
        } else {
            self.selected_clip = self
                .project
                .tracks
                .iter()
                .find(|t| t.id == tid)
                .and_then(|t| t.clips.first())
                .map(|c| c.id());
        }
        self.sync_drafts();
        self.invalidate_timeline();
        (200, json!({ "ok": true, "selected_track": tid.0, "selected_clip": self.selected_clip.map(|c| c.0) }))
    }

    /// Instruments get a new track; effects go on `track_id`, or on the Master without it.
    fn agent_add_plugin(&mut self, body: &Value) -> (u16, Value) {
        let wanted = body.get("id").and_then(Value::as_str).unwrap_or_default();
        let Some(plugin) = self.scanned_plugins.iter().find(|p| p.id == wanted) else {
            return (404, json!({ "error": "Plugin not found. Get its 'id' from /v1/plugins, or run /v1/plugins/scan first" }));
        };
        let choice = ClapChoice { id: plugin.id.clone(), name: plugin.name.clone() };
        let loaded: HashSet<DeviceId> = self.clap_instances.keys().copied().collect();
        let message = if plugin.is_instrument {
            Message::AddClapInstrument(choice)
        } else if let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) {
            if !self.project.tracks.iter().any(|t| t.id == tid) {
                return (404, json!({ "error": "Track not found" }));
            }
            if self.is_track_locked(tid) {
                return (423, json!({ "error": "Track is locked" }));
            }
            let _ = self.update(Message::SelectTrack(tid));
            Message::AddClapEffect(choice)
        } else {
            Message::AddClapMasterEffect(choice)
        };
        self.notice.clear();
        let _ = self.update(message);
        match self.clap_instances.keys().find(|d| !loaded.contains(d)) {
            Some(dev) => (200, json!({ "ok": true, "device_id": dev.0, "track_id": self.track_of_device(*dev).map(|t| t.0) })),
            None => (500, json!({ "error": self.notice })),
        }
    }

    fn agent_track_mix(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        let Some(idx) = self.project.tracks.iter().position(|t| t.id == tid) else {
            return (404, json!({ "error": "Track not found" }));
        };
        let unlocking = body.get("locked").and_then(Value::as_bool) == Some(false);
        if self.project.tracks[idx].locked && !unlocking {
            // Allow mute/solo toggle even when locked? Respect strict lock semantics for edits.
            if ["gain_db", "pan", "reverb_send", "delay_send", "group"].iter().any(|k| body.get(k).is_some()) || body.get("name").is_some() {
                return (423, json!({ "error": "Track is locked — pass locked:false to unlock first" }));
            }
        }
        if let Some(on) = body.get("armed").and_then(Value::as_bool) {
            self.set_track_armed(tid, on);
            if self.is_track_armed(tid) != on {
                return (409, json!({ "error": self.notice }));
            }
        }
        let before = self.project.clone();
        let t = &mut self.project.tracks[idx];
        if let Some(g) = body.get("gain_db").and_then(Value::as_f64) {
            t.strip.gain_db = (g as f32).clamp(-48.0, 6.0);
        }
        if let Some(p) = body.get("pan").and_then(Value::as_f64) {
            t.strip.pan = (p as f32).clamp(-1.0, 1.0);
        }
        if let Some(m) = body.get("muted").and_then(Value::as_bool) {
            t.strip.muted = m;
        }
        if let Some(s) = body.get("solo").and_then(Value::as_bool) {
            t.solo = s;
        }
        if let Some(l) = body.get("locked").and_then(Value::as_bool) {
            t.locked = l;
        }
        if let Some(nm) = body.get("name").and_then(Value::as_str) {
            t.name = nm.to_string();
        }
        for (i, key) in ["reverb_send", "delay_send"].into_iter().enumerate() {
            if let Some(v) = body.get(key).and_then(Value::as_f64) {
                self.project.tracks[idx].strip.sends[i] = (v as f32).clamp(0.0, 1.0);
                self.ensure_shared_fx();
            }
        }
        match body.get("group") {
            Some(Value::Null) => self.project.tracks[idx].strip.group = None,
            Some(Value::String(name)) => {
                let id = self.group_named(name);
                self.project.tracks[idx].strip.group = Some(id);
            }
            _ => {}
        }
        self.sync_drafts();
        self.commit_edit("Agent Mix", before);
        self.invalidate_timeline();
        (200, json!({ "ok": true, "track_id": tid.0 }))
    }

    fn agent_track_drum_kit(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        let Some(kit_id) = body.get("kit_id").and_then(Value::as_str) else {
            return (400, json!({ "error": "Missing 'kit_id'" }));
        };
        if self.is_track_locked(tid) {
            return (423, json!({ "error": "Track is locked" }));
        }
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else {
            return (404, json!({ "error": "Track not found" }));
        };
        if !matches!(track.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. })) {
            return (400, json!({ "error": "Target track is not a DrumSampler track" }));
        }
        if !kit_library::discover_drum_kits().iter().any(|k| k.id == kit_id) {
            return (400, json!({ "error": format!("Unknown kit_id '{kit_id}'") }));
        }
        let bank_b = matches!(body.get("bank").and_then(Value::as_str), Some("B" | "b"));
        self.selected_track = Some(tid);
        let _ = self.update(Message::SelectDrumBankKit {
            bank_b,
            kit_id: kit_id.to_string(),
        });
        (200, json!({ "ok": true, "track_id": tid.0, "bank": if bank_b { "B" } else { "A" }, "kit_id": kit_id }))
    }

    fn agent_trigger_pad(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        let Some(pad_raw) = body.get("pad").and_then(Value::as_u64) else {
            return (400, json!({ "error": "Missing numeric 'pad' (0..=15)" }));
        };
        if pad_raw > 15 {
            return (400, json!({ "error": format!("pad {pad_raw} out of range (expected 0..=15)") }));
        }
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else {
            return (404, json!({ "error": "Track not found" }));
        };
        if !matches!(track.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. })) {
            return (400, json!({ "error": "Target track is not a DrumSampler track" }));
        }
        if self.recording && self.playing && track.locked {
            return (423, json!({ "error": "Track is locked — unlock it before recording pad hits" }));
        }
        let bank_b = matches!(body.get("bank").and_then(Value::as_str), Some("B" | "b"));
        let vel = body.get("velocity").and_then(Value::as_u64).unwrap_or(self.kb.velocity as u64).clamp(1, 127) as u8;
        self.selected_track = Some(tid);
        if self.selected_clip.is_none_or(|cid| !self.project.tracks.iter().any(|t| t.id == tid && t.clips.iter().any(|c| c.id() == cid))) {
            self.selected_clip = self
                .project
                .tracks
                .iter()
                .find(|t| t.id == tid)
                .and_then(|t| t.clips.first())
                .map(|c| c.id());
        }
        match self.trigger_drum_pad(pad_raw as u8, bank_b, vel) {
            Some((pitch, recorded)) => (
                200,
                json!({
                    "ok": true,
                    "track_id": tid.0,
                    "pad": pad_raw,
                    "bank": if bank_b { "B" } else { "A" },
                    "pitch": pitch,
                    "velocity": vel,
                    "recorded": recorded,
                }),
            ),
            None => (400, json!({ "error": "Failed to trigger drum pad" })),
        }
    }

    fn agent_track_fx_add(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        if self.is_track_locked(tid) {
            return (423, json!({ "error": "Track is locked" }));
        }
        let kind = body.get("kind").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let params = match kind.as_str() {
            "filter" => EffectParams::default_filter(),
            "eq" => EffectParams::default_eq(),
            "comp" | "compressor" => EffectParams::default_compressor(),
            "delay" => EffectParams::default_delay(),
            "reverb" => EffectParams::default_reverb(),
            "drive" => EffectParams::default_drive(),
            "tune" | "vocal_tune" | "autotune" => EffectParams::default_vocal_tune(),
            "pitch_correct" => EffectParams::default_pitch_correct(),
            _ => return (400, json!({ "error": format!("Unknown effect kind '{kind}'") })),
        };
        if !self.project.tracks.iter().any(|t| t.id == tid) {
            return (404, json!({ "error": "Track not found" }));
        }
        self.selected_track = Some(tid);
        let _ = self.update(Message::AddBuiltinEffect(params));
        let dev_id = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .and_then(|t| t.strip.effects.last())
            .map(|d| d.id.0);
        (200, json!({ "ok": true, "device_id": dev_id, "kind": kind }))
    }

    fn agent_track_fx_bypass(&mut self, body: &Value) -> (u16, Value) {
        let Some(did) = body.get("device_id").and_then(Value::as_u64).map(DeviceId) else {
            return (400, json!({ "error": "Missing numeric 'device_id'" }));
        };
        if self.track_of_device(did).is_some_and(|tid| self.is_track_locked(tid)) {
            return (423, json!({ "error": "Track is locked" }));
        }
        if self.project.master.effects.iter().any(|d| d.id == did) {
            let _ = self.update(Message::ToggleMasterEffectBypass(did));
        } else if self.track_of_device(did).is_some() {
            let _ = self.update(Message::ToggleEffectBypass(did));
        } else {
            return (404, json!({ "error": "Device not found" }));
        }
        (200, json!({ "ok": true, "device_id": did.0 }))
    }

    fn agent_track_fx_param(&mut self, body: &Value) -> (u16, Value) {
        let Some(did) = body.get("device_id").and_then(Value::as_u64).map(DeviceId) else {
            return (400, json!({ "error": "Missing numeric 'device_id'" }));
        };
        let Some(pid) = body.get("param_id").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()) else {
            return (400, json!({ "error": "Missing or out-of-range numeric 'param_id'" }));
        };
        let Some(val) = body.get("value").and_then(Value::as_f64) else {
            return (400, json!({ "error": "Missing numeric 'value'" }));
        };
        let on_master = self.project.master.effects.iter().chain(&self.project.shared_fx).any(|d| d.id == did);
        if !on_master && self.track_of_device(did).is_none() {
            return (404, json!({ "error": "Device not found" }));
        }
        if !on_master && self.track_of_device(did).is_some_and(|tid| self.is_track_locked(tid)) {
            return (423, json!({ "error": "Track is locked" }));
        }
        let is_plugin = self
            .project
            .devices()
            .any(|d| d.id == did && matches!(d.kind, DeviceKind::Clap { .. }));
        if !is_plugin {
            self.undo.begin_group("Agent FX Param", &self.project);
        }
        let msg = if is_plugin {
            Message::ClapParamChanged(did, pid, val as f32)
        } else if on_master {
            Message::MasterEffectParamChanged(did, pid, val as f32)
        } else {
            Message::EffectParamChanged(did, pid, val as f32)
        };
        let _ = self.update(msg);
        self.undo.commit_group(&self.project);
        self.push_snapshot();
        (200, json!({ "ok": true, "device_id": did.0, "param_id": pid, "value": val, "master": on_master }))
    }

    fn agent_track_load_fxp(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        let Some(path_str) = body.get("fxp_path").and_then(Value::as_str) else {
            return (400, json!({ "error": "Missing 'fxp_path'" }));
        };
        if self.is_track_locked(tid) {
            return (423, json!({ "error": "Track is locked" }));
        }
        let raw = match std::fs::read(path_str) {
            Ok(b) => b,
            Err(e) => return (400, json!({ "error": format!("Failed to read .fxp: {e}") })),
        };
        let Some(pos) = raw.windows(4).position(|w| w == b"sub3") else {
            return (400, json!({ "error": "Not a Surge XT .fxp (missing sub3 chunk)" }));
        };
        let chunk = raw[pos..].to_vec();
        self.capture_all_clap_states(); // for Undo
        let before = self.project.clone();
        let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) else {
            return (404, json!({ "error": "Track not found" }));
        };
        let Some(inst) = &mut t.instrument else {
            return (400, json!({ "error": "Track has no instrument" }));
        };
        let dev_id = inst.id;
        let DeviceKind::Clap { ref plugin_id, ref mut state, ref mut param_values, .. } = inst.kind else {
            return (400, json!({ "error": "Track instrument is not an external plugin" }));
        };
        if plugin_id != "org.surge-synth-team.surge-xt" {
            return (400, json!({ "error": format!("Expected Surge XT, got {plugin_id}") }));
        }
        *state = chunk;
        param_values.clear();
        let previous = self.clap_instances.remove(&dev_id);
        let restored = self.rehydrate_missing_clap_devices();
        if self.audio.is_some() && !self.clap_instances.contains_key(&dev_id) {
            // The plugin refused to load: keep the patch that is still playing.
            self.project = before;
            if let Some(host) = previous {
                self.clap_instances.insert(dev_id, host);
            }
            return (500, json!({ "error": "Surge XT could not be loaded with this patch — nothing was changed" }));
        }
        self.commit_edit("Load FXP Patch", before);
        (200, json!({ "ok": true, "track_id": tid.0, "bytes": raw.len() - pos, "restored": restored }))
    }

    fn agent_edit_notes(&mut self, body: &Value) -> (u16, Value) {
        let Some(tid) = body.get("track_id").and_then(Value::as_u64).map(TrackId) else {
            return (400, json!({ "error": "Missing numeric 'track_id'" }));
        };
        if self.is_track_locked(tid) {
            return (423, json!({ "error": "Track is locked" }));
        }
        let op = body.get("op").and_then(Value::as_str).unwrap_or("add");
        let cid_opt = body.get("clip_id").and_then(Value::as_u64).map(ClipId);
        // The first notes of an empty track get a clip that is long enough for them.
        if op != "clear" && cid_opt.is_none() && self.project.tracks.iter().any(|t| t.id == tid && t.clips.is_empty()) {
            let at = |n: &Value, key: &str, or| n.get(key).and_then(Value::as_i64).unwrap_or(or).clamp(0, MAX_AGENT_TICK);
            let notes = body.get("notes").and_then(Value::as_array);
            let end = notes.into_iter().flatten().map(|n| at(n, "start", 0) + at(n, "length", 480)).max().unwrap_or(0);
            let bar = daw_core::ticks_per_bar(self.project.time_sig);
            let length = ((end + bar - 1) / bar).max(1) * bar;
            if let Err((code, error)) = self.agent_new_clip(&json!({ "track_id": tid.0, "length": length })) {
                return (code, json!({ "error": error }));
            }
        }
        let before = self.project.clone();
        let Some(track) = self.project.tracks.iter_mut().find(|t| t.id == tid) else {
            return (404, json!({ "error": "Track not found" }));
        };
        let clip_idx = if let Some(cid) = cid_opt {
            track.clips.iter().position(|c| c.id() == cid)
        } else {
            track.clips.first().map(|_| 0)
        };
        let Some(ci) = clip_idx else {
            return (404, json!({ "error": "Clip not found" }));
        };
        let Clip::Midi { notes, pitch_bend, .. } = &mut track.clips[ci] else {
            return (400, json!({ "error": "Target clip is not MIDI" }));
        };
        let new_bend = body.get("pitch_bend").and_then(Value::as_array);
        match op {
            "clear" => {
                notes.clear();
                pitch_bend.clear();
            }
            "add" if new_bend.is_some() && body.get("notes").is_none() => {}
            "add" | "replace" => {
                let Some(arr) = body.get("notes").and_then(Value::as_array) else {
                    return (400, json!({ "error": "Missing 'notes' array" }));
                };
                if op == "replace" {
                    notes.clear();
                }
                for item in arr {
                    let pitch = item.get("pitch").and_then(Value::as_u64).unwrap_or(60).min(127) as u8;
                    let start = item.get("start").and_then(Value::as_i64).unwrap_or(0).clamp(0, MAX_AGENT_TICK);
                    let length = item.get("length").and_then(Value::as_i64).unwrap_or(480).clamp(1, MAX_AGENT_TICK);
                    let vel = item.get("velocity").and_then(Value::as_u64).unwrap_or(100).clamp(1, 127) as u8;
                    notes.push(MidiNote {
                        id: self.ids.note(),
                        pitch,
                        start: Tick(start),
                        length: Tick(length),
                        velocity: vel,
                        muted: item.get("muted").and_then(Value::as_bool).unwrap_or(false),
                    });
                }
                notes.sort_by_key(|n| (n.start, n.pitch));
            }
            _ => return (400, json!({ "error": format!("Unknown notes op '{op}'") })),
        }
        if let Some(points) = new_bend {
            let number = |p: &Value, key: &str| p.get(key).and_then(Value::as_i64).unwrap_or(0);
            *pitch_bend = points
                .iter()
                .map(|p| (Tick(number(p, "tick").clamp(0, MAX_AGENT_TICK)), number(p, "value").clamp(-8192, 8191) as i16))
                .collect();
            pitch_bend.sort_by_key(|p| p.0);
        }
        let count = notes.len();
        self.commit_edit("Agent Edit Notes", before);
        (200, json!({ "ok": true, "note_count": count }))
    }

    fn agent_project_save(&mut self, body: &Value) -> (u16, Value) {
        let target = body
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .or_else(|| self.project_file.clone());
        let Some(path) = target else {
            return (400, json!({ "error": "Project has no path yet — pass 'path'" }));
        };
        match self.save_to(&path) {
            Ok(saved_path) => {
                self.project_file = Some(saved_path.clone());
                self.dirty = false;
                self.clear_own_recovery();
                (200, json!({ "ok": true, "path": saved_path.display().to_string() }))
            }
            Err(e) => (500, json!({ "error": e })),
        }
    }

    /// Opening or starting another project must not silently throw away the user's unsaved work.
    fn agent_discard_guard(&mut self, body: &Value) -> Option<(u16, Value)> {
        let discard = body.get("discard_changes").and_then(Value::as_bool).unwrap_or(false);
        (!discard && self.has_unsaved_changes()).then(|| {
            (409, json!({ "error": "The open project has unsaved changes. Save it first, or pass \"discard_changes\": true." }))
        })
    }

    fn agent_project_open(&mut self, body: &Value) -> (u16, Value) {
        if let Some(refused) = self.agent_discard_guard(body) {
            return refused;
        }
        let Some(path) = body.get("path").and_then(Value::as_str) else {
            return (400, json!({ "error": "Missing 'path'" }));
        };
        if !self.load_folder(std::path::Path::new(path)) {
            return (400, json!({ "error": self.notice.clone() }));
        }
        (200, json!({ "ok": true, "project": self.project.name }))
    }
}
