//! Track creation, instrument switching, drum bank, SoundFont, built-in FX,
//! Master Bus FX, and CLAP/VST3 plugin message handlers for `TaktApp`.

use crate::*;

fn unique_track_name(tracks: &[Track], base: &str) -> String {
    let trimmed = base.trim();
    if !tracks.iter().any(|t| t.name == trimmed) {
        return trimmed.to_string();
    }
    let stem = trimmed
        .rsplit_once(' ')
        .and_then(|(s, tail)| tail.parse::<u32>().ok().map(|_| s))
        .unwrap_or(trimmed);
    for n in 2..=999 {
        let candidate = format!("{stem} {n}");
        if !tracks.iter().any(|t| t.name == candidate) {
            return candidate;
        }
    }
    format!("{stem} copy")
}

/// Clamp drum pad index `0..=15` and map it onto Bank A (`36..=51`) or Bank B (`52..=67`).
pub(crate) fn drum_pad_midi_note(idx: u8, bank_b: bool) -> (u8, u8) {
    let clamped = idx.min(15);
    let base = if bank_b { DRUM_BANK_B_BASE_NOTE } else { DRUM_BASE_NOTE };
    (clamped, base + clamped)
}

impl TaktApp {
    /// Audition a drum pad live and, when transport is actively recording + playing on an
    /// unlocked drum track, commit the one-shot hit immediately to the active MIDI clip.
    pub(crate) fn trigger_drum_pad(&mut self, idx: u8, bank_b: bool, velocity: u8) -> Option<(u8, bool)> {
        let (clamped, pitch) = drum_pad_midi_note(idx, bank_b);
        let tid = self.selected_track?;
        let is_drum = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .is_some_and(|t| matches!(t.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. })));
        if !is_drum {
            return None;
        }
        self.selected_drum_pad = clamped;
        let vel = velocity.clamp(1, 127);
        if let Some(a) = &mut self.audio {
            a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity: vel });
        }
        let mut recorded = false;
        if self.recording && self.playing && !self.is_track_locked(tid) {
            self.record_note_on(pitch, vel);
            self.record_note_off(pitch);
            recorded = true;
        }
        Some((pitch, recorded))
    }

    pub(crate) fn track_of_device(&self, dev_id: DeviceId) -> Option<TrackId> {
        self.project.tracks.iter().find_map(|t| {
            let on_inst = t.instrument.as_ref().is_some_and(|d| d.id == dev_id);
            let on_fx = t.strip.effects.iter().any(|d| d.id == dev_id);
            (on_inst || on_fx).then_some(t.id)
        })
    }

    pub(crate) fn start_plugin_scan(&mut self) {
        if self.plugin_scan_rx.is_some() {
            self.notice = "Plugin scan already running...".into();
            return;
        }
        let Some(bin) = daw_plugins::locate_scanner_binary() else {
            self.notice = "daw-scan binary not found next to anti-logic executable.".into();
            return;
        };
        let clap_paths = self.app_config.custom_clap_paths.clone();
        let vst3_paths = self.app_config.custom_vst3_paths.clone();
        let lv2_paths = self.app_config.custom_lv2_paths.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (plugins, failures) = daw_plugins::scan_all_out_of_process_with_paths(
                &bin,
                &clap_paths,
                &vst3_paths,
                &lv2_paths,
            );
            let _ = tx.send((plugins, failures.len()));
        });
        self.plugin_scan_rx = Some(rx);
        self.notice = "Scanning CLAP, VST3 & LV2 plugins...".into();
    }

    pub(crate) fn handle_track_msg(&mut self, msg: Message) -> Result<iced::Task<Message>, Message> {
        match msg {
            Message::AddTrackByChoice(choice) => match choice {
                TrackAddChoice::Synth => return Ok(self.update(Message::AddSynthTrack)),
                TrackAddChoice::AcousticDrums => return Ok(self.update(Message::AddDrumTrack(false))),
                TrackAddChoice::ElectronicDrums => return Ok(self.update(Message::AddDrumTrack(true))),
                TrackAddChoice::SoundFont => return Ok(self.update(Message::AddSoundFontTrack)),
                TrackAddChoice::AudioTrack => {
                    let before = self.project.clone();
                    let tid = self.ids.track();
                    let idx = self.project.tracks.len();
                    self.project.tracks.push(Track {
                        id: tid,
                        name: format!("Audio {}", idx + 1),
                        strip: Default::default(),
                        solo: false,
                        instrument: None,
                        clips: Vec::new(),
                        automation: Vec::new(),
                        color_index: (idx % 8) as u8,
                        locked: false,
                    });
                    self.selected_track = Some(tid);
                    self.selected_clip = None;
                    self.sync_drafts();
                    self.commit_edit("Add Audio Track", before);
                    self.invalidate_timeline();
                }
                TrackAddChoice::Clap(c) => return Ok(self.update(Message::AddClapInstrument(c))),
            },
            Message::SwitchTrackInstrument(choice) => {
                let Some(tid) = self.selected_track else {
                    return Ok(iced::Task::none());
                };
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to switch instruments".into();
                    return Ok(iced::Task::none());
                }
                let before = self.project.clone();
                let new_dev: Option<Device> = match choice {
                    InstrumentChoice::Synth => {
                        let params = SynthParams::default();
                        let dev_id = self.ids.device();
                        if let Some(a) = &mut self.audio {
                            a.install_processor(
                                dev_id,
                                LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                                    self.sample_rate as f32,
                                    params,
                                ))),
                            );
                        }
                        Some(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::BuiltinSynth(params),
                        })
                    }
                    InstrumentChoice::AcousticDrums | InstrumentChoice::ElectronicDrums => {
                        let elec = matches!(choice, InstrumentChoice::ElectronicDrums);
                        let (pads, _) = kits::load_drum_kit(
                            &mut self.project,
                            &mut self.ids,
                            &mut self.audio_assets,
                            &mut self.peaks,
                            self.sample_rate,
                            elec,
                        );
                        let kit_a = if elec { "electronic" } else { "acoustic" };
                        let kit_b = Self::default_companion_kit(kit_a);
                        let (pads_b, _) = kit_library::load_kit_by_id(
                            &mut self.project,
                            &mut self.ids,
                            &mut self.audio_assets,
                            &mut self.peaks,
                            self.sample_rate,
                            kit_b,
                        );
                        let dev_id = self.ids.device();
                        let mut ds = DrumSampler::new(self.sample_rate as f32);
                        ds.apply_pad_configs_bank(0, &pads);
                        ds.apply_pad_configs_bank(1, &pads_b);
                        for (bank_offset, bank_pads) in [(0usize, &pads), (DRUM_PAD_COUNT, &pads_b)] {
                            for pad in bank_pads {
                                if let Some(aid) = pad.asset
                                    && let Some(buf) = self.audio_assets.get(&aid)
                                {
                                    ds.swap_pad_buffer(
                                        bank_offset + pad.index as usize,
                                        Some(PadBuffer {
                                            left: buf.left.clone(),
                                            right: buf.right.clone(),
                                        }),
                                    );
                                }
                            }
                        }
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::Drums(Box::new(ds)));
                        }
                        Some(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::DrumSampler {
                                kit_id: kit_a.into(),
                                pads,
                                kit_b_id: kit_b.into(),
                                pads_b,
                            },
                        })
                    }
                    InstrumentChoice::SoundFont => {
                        if let Some(path) = project_io::resolve_bundled_key("generaluser-gs") {
                            match audio_files::load_soundfont(&path) {
                                Ok(sf) => {
                                    let existing_aid = self.project.assets.iter().find_map(|a| {
                                        if matches!(&a.location, AssetLocation::Bundled { key } if key == "generaluser-gs") {
                                            Some(a.id)
                                        } else {
                                            None
                                        }
                                    });
                                    let aid = if let Some(id) = existing_aid {
                                        id
                                    } else {
                                        let id = self.ids.asset();
                                        self.project.assets.push(Asset {
                                            id,
                                            location: AssetLocation::Bundled { key: "generaluser-gs".into() },
                                            kind: AssetKind::SoundFont,
                                        });
                                        id
                                    };
                                    self.soundfonts.insert(aid, sf.clone());
                                    let dev = kits::make_soundfont_device(&mut self.ids, aid, 0, 0);
                                    if let Ok(synth) = audio_files::build_soundfont_synth(&sf, self.sample_rate, 0, 0)
                                        && let Some(a) = &mut self.audio
                                    {
                                        a.install_processor(dev.id, LiveProcessorPayload::SoundFont(synth));
                                    }
                                    Some(dev)
                                }
                                Err(e) => {
                                    self.notice = format!("SF2 load failed: {e}");
                                    return Ok(iced::Task::none());
                                }
                            }
                        } else {
                            self.notice = "GeneralUser GS not found. Run scripts/fetch-assets.sh.".into();
                            return Ok(iced::Task::none());
                        }
                    }
                    InstrumentChoice::AudioOnly => None,
                    InstrumentChoice::Clap(c) => {
                        let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == c.id).cloned() else {
                            return Ok(iced::Task::none());
                        };
                        match load_external_plugin(&meta, true, self.sample_rate, &[], &[]) {
                            Ok((hosted, params, proc)) => {
                                let dev_id = self.ids.device();
                                self.device_latencies.insert(dev_id, proc.latency_samples());
                                if let Some(a) = &mut self.audio {
                                    a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                                }
                                let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                                self.clap_params.insert(dev_id, params);
                                self.clap_instances.insert(dev_id, hosted);
                                Some(Device {
                                    id: dev_id,
                                    bypassed: false,
                                    kind: DeviceKind::Clap {
                                        plugin_id: meta.id,
                                        format: meta.format,
                                        plugin_name: meta.name,
                                        state: Vec::new(),
                                        param_values: pvals,
                                    },
                                })
                            }
                            Err(e) => {
                                self.notice = e;
                                return Ok(iced::Task::none());
                            }
                        }
                    }
                };
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.instrument = new_dev;
                }
                self.auto_frame_piano_roll();
                self.commit_edit("Switch Instrument", before);
                self.invalidate_timeline();
                self.notice = "Switched track instrument".into();
            }
            Message::SelectSoundFontPreset(preset) => {
                let Some(tid) = self.selected_track else {
                    return Ok(iced::Task::none());
                };
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to change presets".into();
                    return Ok(iced::Task::none());
                }
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont { bank: ref mut b, program: ref mut p, .. } = inst.kind
                {
                    *b = preset.bank;
                    *p = preset.program;
                }
                self.commit_edit("Change SoundFont Preset", before);
                self.notice = format!("Preset: {}", preset.name);
            }
            Message::AddSynthTrack => {
                let before = self.project.clone();
                let tid = self.ids.track();
                let dev_id = self.ids.device();
                let idx = self.project.tracks.len();
                let params = SynthParams::default();
                let track = Track {
                    id: tid,
                    name: unique_track_name(&self.project.tracks, "Synth"),
                    strip: Default::default(),
                    solo: false,
                    instrument: Some(Device {
                        id: dev_id,
                        bypassed: false,
                        kind: DeviceKind::BuiltinSynth(params),
                    }),
                    clips: Vec::new(),
                    automation: Vec::new(),
                    color_index: (idx % 6) as u8,
                    locked: false,
                };
                if let Some(a) = &mut self.audio {
                    a.install_processor(
                        dev_id,
                        LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                            self.sample_rate as f32,
                            params,
                        ))),
                    );
                }
                self.project.tracks.push(track);
                self.selected_track = Some(tid);
                self.selected_clip = None;
                self.sync_drafts();
                self.commit_edit("Add Synth Track", before);
                self.invalidate_timeline();
            }
            Message::AddDrumTrack(electronic) => {
                let before = self.project.clone();
                let (pads, missing) = kits::load_drum_kit(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    electronic,
                );
                let kit_a = if electronic { "electronic" } else { "acoustic" };
                let kit_b = Self::default_companion_kit(kit_a);
                let (pads_b, _) = kit_library::load_kit_by_id(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    kit_b,
                );
                let tid = self.ids.track();
                let dev_id = self.ids.device();
                let idx = self.project.tracks.len();
                let mut ds = DrumSampler::new(self.sample_rate as f32);
                ds.apply_pad_configs_bank(0, &pads);
                ds.apply_pad_configs_bank(1, &pads_b);
                for (bank_offset, bank_pads) in [(0usize, &pads), (DRUM_PAD_COUNT, &pads_b)] {
                    for pad in bank_pads {
                        if let Some(aid) = pad.asset
                            && let Some(buf) = self.audio_assets.get(&aid)
                        {
                            ds.swap_pad_buffer(
                                bank_offset + pad.index as usize,
                                Some(PadBuffer {
                                    left: buf.left.clone(),
                                    right: buf.right.clone(),
                                }),
                            );
                        }
                    }
                }
                if let Some(a) = &mut self.audio {
                    a.install_processor(dev_id, LiveProcessorPayload::Drums(Box::new(ds)));
                }
                self.project.tracks.push(Track {
                    id: tid,
                    name: unique_track_name(
                        &self.project.tracks,
                        if electronic { "Elec Drums" } else { "Acoustic Drums" },
                    ),
                    strip: Default::default(),
                    solo: false,
                    instrument: Some(Device {
                        id: dev_id,
                        bypassed: false,
                        kind: DeviceKind::DrumSampler {
                            kit_id: kit_a.into(),
                            pads,
                            kit_b_id: kit_b.into(),
                            pads_b,
                        },
                    }),
                    clips: Vec::new(),
                    automation: Vec::new(),
                    color_index: (idx % 6) as u8,
                    locked: false,
                });
                self.selected_track = Some(tid);
                self.selected_clip = None;
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::Instrument;
                self.sync_drafts();
                self.commit_edit("Add Drum Track", before);
                self.invalidate_timeline();
                if !missing.is_empty() {
                    self.notice = format!("Missing drum samples: {}", missing.join(", "));
                }
            }
            Message::AddSoundFontTrack => {
                if let Some(path) = project_io::resolve_bundled_key("generaluser-gs") {
                    let existing_aid = self.project.assets.iter().find_map(|a| {
                        if matches!(&a.location, AssetLocation::Bundled { key } if key == "generaluser-gs") {
                            Some(a.id)
                        } else {
                            None
                        }
                    });
                    let sf_res = if let Some(id) = existing_aid
                        && let Some(sf) = self.soundfonts.get(&id).cloned()
                    {
                        Ok((id, sf))
                    } else {
                        audio_files::load_soundfont(&path).map(|sf| {
                            let id = existing_aid.unwrap_or_else(|| self.ids.asset());
                            (id, sf)
                        })
                    };
                    match sf_res {
                        Ok((aid, sf)) => {
                            let before = self.project.clone();
                            if existing_aid.is_none() {
                                self.project.assets.push(Asset {
                                    id: aid,
                                    location: AssetLocation::Bundled { key: "generaluser-gs".into() },
                                    kind: AssetKind::SoundFont,
                                });
                            }
                            self.soundfonts.entry(aid).or_insert_with(|| sf.clone());
                            let dev = kits::make_soundfont_device(&mut self.ids, aid, 0, 0);
                            if let Ok(synth) = audio_files::build_soundfont_synth(&sf, self.sample_rate, 0, 0)
                                && let Some(a) = &mut self.audio
                            {
                                a.install_processor(dev.id, LiveProcessorPayload::SoundFont(synth));
                            }
                            let tid = self.ids.track();
                            let idx = self.project.tracks.len();
                            let tname = unique_track_name(&self.project.tracks, "GeneralUser GS");
                            self.project.tracks.push(Track {
                                id: tid,
                                name: tname.clone(),
                                strip: Default::default(),
                                solo: false,
                                instrument: Some(dev),
                                clips: Vec::new(),
                                automation: Vec::new(),
                                color_index: (idx % 6) as u8,
                                locked: false,
                            });
                            self.selected_track = Some(tid);
                            self.selected_clip = None;
                            self.drawer_open = true;
                            self.drawer_tab = DrawerTab::Instrument;
                            self.sync_drafts();
                            self.commit_edit("Add SoundFont Track", before);
                            self.invalidate_timeline();
                            self.notice = format!("Added '{tname}' (reusing loaded SF2)");
                        }
                        Err(e) => self.notice = format!("SoundFont load failed: {e}"),
                    }
                } else {
                    self.notice = "GeneralUser GS not found. Run scripts/fetch-assets.sh or load a custom .sf2.".into();
                }
            }
            Message::LoadCustomSoundFont => {
                if let Some(src) = rfd::FileDialog::new()
                    .set_title("Load SoundFont (.sf2)")
                    .add_filter("SoundFont", &["sf2", "SF2"])
                    .pick_file()
                {
                    match audio_files::load_soundfont(&src) {
                        Ok(sf) => {
                            let before = self.project.clone();
                            let aid = self.ids.asset();
                            if self.project_folder.is_none() {
                                self.project_folder = project_io::create_session_dir("unsaved").ok();
                            }
                            let loc = if let Some(dir) = &self.project_folder {
                                match project_io::copy_asset_into_project(dir, &src) {
                                    Ok(rel) => AssetLocation::Project { path: rel },
                                    Err(e) => {
                                        self.notice = e;
                                        return Ok(iced::Task::none());
                                    }
                                }
                            } else {
                                AssetLocation::Project {
                                    path: format!("assets/{}", src.file_name().unwrap_or_default().to_string_lossy()),
                                }
                            };
                            self.project.assets.push(Asset { id: aid, location: loc, kind: AssetKind::SoundFont });
                            self.soundfonts.insert(aid, sf.clone());
                            let dev = kits::make_soundfont_device(&mut self.ids, aid, 0, 0);
                            if let Ok(synth) = audio_files::build_soundfont_synth(&sf, self.sample_rate, 0, 0)
                                && let Some(a) = &mut self.audio
                            {
                                a.install_processor(dev.id, LiveProcessorPayload::SoundFont(synth));
                            }
                            let tid = self.ids.track();
                            let idx = self.project.tracks.len();
                            let name = src.file_stem().and_then(|s| s.to_str()).unwrap_or("SF2").to_string();
                            self.project.tracks.push(Track {
                                id: tid,
                                name,
                                strip: Default::default(),
                                solo: false,
                                instrument: Some(dev),
                                clips: Vec::new(),
                                automation: Vec::new(),
                                color_index: (idx % 6) as u8,
                                locked: false,
                            });
                            self.selected_track = Some(tid);
                            self.selected_clip = None;
                            self.drawer_open = true;
                            self.drawer_tab = DrawerTab::Instrument;
                            self.sync_drafts();
                            self.commit_edit("Load SoundFont", before);
                            self.invalidate_timeline();
                        }
                        Err(e) => self.notice = format!("SF2 load failed: {e}"),
                    }
                }
            }
            Message::ToggleDrumBank => {
                self.drum_active_bank_b = !self.drum_active_bank_b;
                self.tour_on_action(tour::TourEvent::LockedOrFlippedDrum);
                self.notice = format!(
                    "Active Drum Bank: {} (hold Shift on Instrument & FX to peek)",
                    if self.drum_active_bank_b { "B (MIDI 52–67)" } else { "A (MIDI 36–51)" }
                );
            }
            Message::SelectDrumBankKit { bank_b, kit_id } => {
                if let Some(tid) = self.selected_track {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to swap drum kits".into();
                        return Ok(iced::Task::none());
                    }
                    let before = self.project.clone();
                    let (new_pads, _) = kit_library::load_kit_by_id(
                        &mut self.project,
                        &mut self.ids,
                        &mut self.audio_assets,
                        &mut self.peaks,
                        self.sample_rate,
                        &kit_id,
                    );
                    let kit_name = kit_library::find_kit(&kit_id).name;
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                        && let Some(inst) = &mut t.instrument
                        && matches!(inst.kind, DeviceKind::DrumSampler { .. })
                    {
                        Self::install_drum_bank_buffers(
                            self.audio.as_mut(),
                            inst.id,
                            bank_b,
                            &new_pads,
                            &self.audio_assets,
                        );
                        if let DeviceKind::DrumSampler { kit_id: ka, pads: pa, kit_b_id: kb, pads_b: pb } = &mut inst.kind {
                            if bank_b {
                                *kb = kit_id.clone();
                                *pb = new_pads;
                            } else {
                                *ka = kit_id.clone();
                                *pa = new_pads;
                            }
                        }
                    }
                    self.commit_edit(if bank_b { "Set Drum Bank B Kit" } else { "Set Drum Bank A Kit" }, before);
                    self.notice = format!("Bank {} kit: {kit_name}", if bank_b { "B" } else { "A" });
                }
            }
            Message::TriggerDrumPad(idx) => {
                let bank_b = self.effective_drum_bank_b();
                self.trigger_drum_pad(idx, bank_b, self.kb.velocity);
            }
            Message::DrumPadParamChanged(pad_idx, param_id, val) => {
                if self.selected_track.is_some_and(|t| !self.is_track_locked(t)) {
                    self.undo.begin_group("Adjust Drum Pad", &self.project);
                }
                let bank_b = self.effective_drum_bank_b();
                if let Some(tid) = self.selected_track
                    && !self.is_track_locked(tid)
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::DrumSampler { ref mut pads, ref mut pads_b, .. } = inst.kind
                {
                    let target_pads = if bank_b { pads_b } else { pads };
                    if let Some(p) = target_pads.iter_mut().find(|p| p.index == pad_idx) {
                        match param_id {
                            x if x == DrumPadParamId::GainDb as u32 => p.gain_db = val,
                            x if x == DrumPadParamId::Pan as u32 => p.pan = val,
                            x if x == DrumPadParamId::TuneSemitones as u32 => p.tune_semitones = val,
                            _ => {}
                        }
                        if let Some(a) = &mut self.audio {
                            let slot = if bank_b { pad_idx + DRUM_PAD_COUNT as u8 } else { pad_idx };
                            a.send_param(ParamId::DrumPad { device: inst.id, pad: slot, param: param_id }, val);
                        }
                        self.dirty = true;
                    }
                }
            }
            Message::DrumPadToggleMute(pad_idx) => {
                let bank_b = self.effective_drum_bank_b();
                let Some(tid) = self.selected_track else {
                    return Ok(iced::Task::none());
                };
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to mute drum pads".into();
                    return Ok(iced::Task::none());
                }
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::DrumSampler { ref mut pads, ref mut pads_b, .. } = inst.kind
                {
                    let target_pads = if bank_b { pads_b } else { pads };
                    if let Some(p) = target_pads.iter_mut().find(|p| p.index == pad_idx) {
                        p.muted = !p.muted;
                    }
                }
                self.commit_edit("Toggle Drum Pad Mute", before);
            }
            Message::SoundFontProgramChanged(program) => {
                let Some(tid) = self.selected_track else {
                    return Ok(iced::Task::none());
                };
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to change presets".into();
                    return Ok(iced::Task::none());
                }
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont { program: ref mut p, .. } = inst.kind
                {
                    *p = program.min(127);
                }
                self.commit_edit("Change SF2 Program", before);
            }
            Message::SoundFontParamChanged(param_id, val) => {
                if self.selected_track.is_some_and(|t| !self.is_track_locked(t)) {
                    self.undo.begin_group("Adjust Instrument", &self.project);
                }
                if let Some(tid) = self.selected_track
                    && !self.is_track_locked(tid)
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont {
                        ref mut volume,
                        ref mut pan,
                        ref mut expression,
                        ref mut reverb_send,
                        ref mut chorus_send,
                        ref mut gain_db,
                        ..
                    } = inst.kind
                {
                    match param_id {
                        x if x == SoundFontParamId::Volume as u32 => *volume = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::Pan as u32 => *pan = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::Expression as u32 => *expression = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::ReverbSend as u32 => *reverb_send = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::ChorusSend as u32 => *chorus_send = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::GainDb as u32 => *gain_db = val.clamp(-24.0, 12.0),
                        _ => {}
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::Device { device: inst.id, param: param_id }, val);
                    }
                    self.dirty = true;
                }
            }
            Message::AddBuiltinEffect(params) => {
                if let Some(tid) = self.selected_track {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to add effects".into();
                        return Ok(iced::Task::none());
                    }
                    let before = self.project.clone();
                    let dev_id = self.ids.device();
                    if let Some(a) = &mut self.audio {
                        a.install_processor(
                            dev_id,
                            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                                params,
                                self.sample_rate as f32,
                            ))),
                        );
                    }
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.strip.effects.push(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::BuiltinEffect(params),
                        });
                    }
                    self.drawer_open = true;
                    self.drawer_tab = DrawerTab::Instrument;
                    self.commit_edit("Add Effect", before);
                }
            }
            Message::ToggleEffectBypass(fx_id) => {
                if self.track_of_device(fx_id).is_some_and(|tid| self.is_track_locked(tid)) {
                    self.notice = "Track is locked — unlock it to bypass effects".into();
                    return Ok(iced::Task::none());
                }
                let before = self.project.clone();
                for t in &mut self.project.tracks {
                    if let Some(fx) = t.strip.effects.iter_mut().find(|d| d.id == fx_id) {
                        fx.bypassed = !fx.bypassed;
                    }
                }
                self.commit_edit("Toggle Effect Bypass", before);
            }
            Message::RemoveEffect(fx_id) => {
                if self.track_of_device(fx_id).is_some_and(|tid| self.is_track_locked(tid)) {
                    self.notice = "Track is locked — unlock it to remove effects".into();
                    return Ok(iced::Task::none());
                }
                self.prepare_device_removal(&[fx_id]);
                let before = self.project.clone();
                for t in &mut self.project.tracks {
                    t.strip.effects.retain(|d| d.id != fx_id);
                }
                self.commit_edit("Remove Effect", before);
            }
            Message::EffectParamChanged(fx_id, param_id, val) => {
                if self.track_of_device(fx_id).is_some_and(|tid| self.is_track_locked(tid)) {
                    return Ok(iced::Task::none());
                }
                self.undo.begin_group("Adjust Effect", &self.project);
                for t in &mut self.project.tracks {
                    if let Some(fx) = t.strip.effects.iter_mut().find(|d| d.id == fx_id)
                        && let DeviceKind::BuiltinEffect(ref mut p) = fx.kind
                    {
                        p.set(param_id, val);
                    }
                }
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::Device { device: fx_id, param: param_id }, val);
                }
                self.dirty = true;
            }
            Message::SelectTrack(tid) => {
                self.selected_track = Some(tid);
                self.selected_clip = self
                    .project
                    .tracks
                    .iter()
                    .find(|t| t.id == tid)
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.selected_notes.clear();
                self.piano_isolate_notes = false;
                if self.clip_preview_raw {
                    self.clip_preview_raw = false;
                    self.compile_and_send_snapshot();
                }
                self.auto_frame_piano_roll();
                // Auto-scroll timeline vertically so the newly selected track lane is visible
                if let Some(idx) = self.project.tracks.iter().position(|t| t.id == tid) {
                    let top = idx as f32 * timeline::TRACK_HEIGHT;
                    let body_h = (self.win_size.height - 90.0).max(240.0);
                    let tl_h = if self.drawer_open && matches!(self.editor_mode, PanelMode::Docked) {
                        body_h * self.drawer_ratio
                    } else {
                        body_h
                    };
                    let lanes_h = (tl_h - 108.0).max(timeline::TRACK_HEIGHT);
                    if top < self.scroll_y_px {
                        self.scroll_y_px = top;
                    } else if top + timeline::TRACK_HEIGHT > self.scroll_y_px + lanes_h {
                        self.scroll_y_px = (top + timeline::TRACK_HEIGHT - lanes_h + 12.0).max(0.0);
                    }
                }
                self.sync_drafts();
                self.grid_cache.clear();
                self.clips_cache.clear();
            }
            Message::DuplicateTrack(tid) => {
                let Some(src_idx) = self.project.tracks.iter().position(|t| t.id == tid) else {
                    return Ok(iced::Task::none());
                };
                self.capture_all_clap_states(); // copy the plugin as it sounds now
                let orig = self.project.tracks[src_idx].clone();
                let prev_kinds = Self::project_device_kinds(&self.project);
                let before = self.project.clone();
                let new_tid = self.ids.track();
                let mut dev_map = HashMap::new();
                let clone_device = |d: &Device, ids: &mut IdGen, map: &mut HashMap<DeviceId, DeviceId>| {
                    let nd = ids.device();
                    map.insert(d.id, nd);
                    Device {
                        id: nd,
                        bypassed: d.bypassed,
                        kind: d.kind.clone(),
                    }
                };
                let new_inst = orig
                    .instrument
                    .as_ref()
                    .map(|d| clone_device(d, &mut self.ids, &mut dev_map));
                let new_fx: Vec<Device> = orig
                    .strip
                    .effects
                    .iter()
                    .map(|d| clone_device(d, &mut self.ids, &mut dev_map))
                    .collect();
                let new_clips: Vec<Clip> = orig
                    .clips
                    .iter()
                    .map(|c| match c {
                        Clip::Midi {
                            name,
                            start,
                            length,
                            content_offset_ticks,
                            fade_in_ticks,
                            fade_out_ticks,
                            fade_in_curve,
                            fade_out_curve,
                            notes,
                            pitch_bend,
                            loop_enabled,
                            gain_db,
                            automation,
                            ..
                        } => {
                            let new_cid = self.ids.clip();
                            Clip::Midi {
                                id: new_cid,
                                name: name.clone(),
                                start: *start,
                                length: *length,
                                content_offset_ticks: *content_offset_ticks,
                                fade_in_ticks: *fade_in_ticks,
                                fade_out_ticks: *fade_out_ticks,
                                fade_in_curve: *fade_in_curve,
                                fade_out_curve: *fade_out_curve,
                                notes: notes
                                    .iter()
                                    .map(|n| MidiNote { id: self.ids.note(), ..*n })
                                    .collect(),
                                pitch_bend: pitch_bend.clone(),
                                loop_enabled: *loop_enabled,
                                gain_db: *gain_db,
                                automation: daw_core::remap_clip_automation(automation, new_cid),
                            }
                        }
                        Clip::Audio {
                            name,
                            start,
                            asset,
                            source_offset,
                            source_length,
                            fade_in_ticks,
                            fade_out_ticks,
                            fade_in_curve,
                            fade_out_curve,
                            loop_enabled,
                            gain_db,
                            automation,
                            reversed,
                            ..
                        } => {
                            let new_cid = self.ids.clip();
                            Clip::Audio {
                                id: new_cid,
                                name: name.clone(),
                                start: *start,
                                asset: *asset,
                                source_offset: *source_offset,
                                source_length: *source_length,
                                fade_in_ticks: *fade_in_ticks,
                                fade_out_ticks: *fade_out_ticks,
                                fade_in_curve: *fade_in_curve,
                                fade_out_curve: *fade_out_curve,
                                loop_enabled: *loop_enabled,
                                gain_db: *gain_db,
                                automation: daw_core::remap_clip_automation(automation, new_cid),
                                reversed: *reversed,
                            }
                        }
                    })
                    .collect();
                let new_auto: Vec<AutomationLane> = orig
                    .automation
                    .iter()
                    .map(|lane| {
                        let target = match &lane.target {
                            ParamId::TrackGain(_) => ParamId::TrackGain(new_tid),
                            ParamId::TrackPan(_) => ParamId::TrackPan(new_tid),
                            ParamId::Device { device, param } => ParamId::Device {
                                device: dev_map.get(device).copied().unwrap_or(*device),
                                param: *param,
                            },
                            ParamId::DrumPad { device, pad, param } => ParamId::DrumPad {
                                device: dev_map.get(device).copied().unwrap_or(*device),
                                pad: *pad,
                                param: *param,
                            },
                            other => other.clone(),
                        };
                        AutomationLane {
                            target,
                            points: lane.points.clone(),
                            mode: lane.mode,
                        }
                    })
                    .collect();
                let new_name = unique_track_name(&self.project.tracks, &orig.name);
                let first_clip = new_clips.first().map(|c| c.id());
                let new_track = Track {
                    id: new_tid,
                    name: new_name.clone(),
                    strip: daw_core::ChannelStrip {
                        gain_db: orig.strip.gain_db,
                        pan: orig.strip.pan,
                        muted: orig.strip.muted,
                        effects: new_fx,
                    },
                    solo: false,
                    instrument: new_inst,
                    clips: new_clips,
                    automation: new_auto,
                    color_index: (orig.color_index + 1) % 8,
                    locked: false,
                };
                self.project.tracks.insert(src_idx + 1, new_track);
                self.hydrate_missing_devices(&prev_kinds);
                self.selected_track = Some(new_tid);
                self.selected_clip = first_clip;
                self.heal_selection();
                self.sync_drafts();
                self.commit_edit("Duplicate Track", before);
                self.invalidate_timeline();
                self.tour_on_action(tour::TourEvent::DuplicatedTrack);
                self.notice = format!("Duplicated as '{new_name}' — swap its instrument or preset freely");
            }
            Message::ToggleTrackLock(tid) => {
                let before = self.project.clone();
                let mut now_locked = false;
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.locked = !t.locked;
                    now_locked = t.locked;
                }
                self.commit_edit(if now_locked { "Lock Track" } else { "Unlock Track" }, before);
                self.invalidate_timeline();
                if now_locked {
                    self.tour_on_action(tour::TourEvent::LockedOrFlippedDrum);
                }
                self.notice = if now_locked {
                    "Track locked (edits & delete blocked)".into()
                } else {
                    "Track unlocked".into()
                };
            }
            Message::DeleteTrack(tid) => {
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to delete".into();
                    return Ok(iced::Task::none());
                }
                if self.project.tracks.len() > 1 {
                    let doomed: Vec<DeviceId> = self
                        .project
                        .tracks
                        .iter()
                        .filter(|t| t.id == tid)
                        .flat_map(|t| t.instrument.iter().chain(&t.strip.effects).map(|d| d.id))
                        .collect();
                    self.prepare_device_removal(&doomed);
                    let before = self.project.clone();
                    self.project.tracks.retain(|t| t.id != tid);
                    self.selected_track = self.project.tracks.first().map(|t| t.id);
                    self.selected_clip = self
                        .project
                        .tracks
                        .first()
                        .and_then(|t| t.clips.first())
                        .map(|c| c.id());
                    self.heal_selection();
                    self.sync_drafts();
                    self.commit_edit("Delete Track", before);
                    self.invalidate_timeline();
                }
            }
            Message::TrackNameChanged(s) => {
                self.text_focus[1] = true;
                self.kb.enabled = false;
                self.track_name_draft = s;
            }
            Message::TrackNameCommit => {
                self.text_focus = [false; 4];
                self.kb.enabled = !self.settings_open;
                if let Some(tid) = self.selected_track {
                    if self.is_track_locked(tid) {
                        self.sync_drafts();
                        self.notice = "Track is locked — unlock it to rename".into();
                        return Ok(iced::Task::none());
                    }
                    let name = self.track_name_draft.trim().to_string();
                    if name.is_empty() {
                        return Ok(iced::Task::none());
                    }
                    let changed = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == tid)
                        .is_some_and(|t| t.name != name);
                    if !changed {
                        return Ok(iced::Task::none());
                    }
                    let before = self.project.clone();
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.name = name;
                    }
                    self.commit_edit("Rename Track", before);
                    self.grid_cache.clear();
                }
            }
            Message::TrackGainChanged(v) => {
                if let Some(tid) = self.selected_track {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to adjust volume".into();
                        return Ok(iced::Task::none());
                    }
                    self.undo.begin_group("Track Volume", &self.project);
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.strip.gain_db = v;
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::TrackGain(tid), v);
                    }
                    self.push_snapshot();
                    self.grid_cache.clear();
                }
            }
            Message::TrackPanChanged(v) => {
                if let Some(tid) = self.selected_track {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to adjust pan".into();
                        return Ok(iced::Task::none());
                    }
                    self.undo.begin_group("Track Pan", &self.project);
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.strip.pan = v;
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::TrackPan(tid), v);
                    }
                    self.push_snapshot();
                }
            }
            Message::ToggleMute(tid) => {
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.strip.muted = !t.strip.muted;
                }
                self.commit_edit("Toggle Mute", before);
                self.invalidate_timeline();
            }
            Message::ToggleSolo(tid) => {
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.solo = !t.solo;
                }
                self.commit_edit("Toggle Solo", before);
                self.invalidate_timeline();
            }
            Message::SynthParamChanged(param_id, val) => {
                if self.selected_track.is_some_and(|t| !self.is_track_locked(t)) {
                    self.undo.begin_group("Adjust Synth", &self.project);
                }
                if let Some(tid) = self.selected_track
                    && !self.is_track_locked(tid)
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::BuiltinSynth(ref mut p) = inst.kind
                {
                    p.set(param_id, val);
                    if let Some(a) = &mut self.audio {
                        a.send_param(
                            ParamId::Device {
                                device: inst.id,
                                param: param_id,
                            },
                            val,
                        );
                    }
                    self.dirty = true;
                }
            }
            Message::WaveformSelected(name) => {
                if let Some(idx) = SYNTH_WAVEFORMS.iter().position(|w| *w == name) {
                    return Ok(self.update(Message::SynthParamChanged(
                        SynthParamId::Waveform as u32,
                        idx as f32,
                    )));
                }
            }
            Message::ScanClapPlugins => {
                self.start_plugin_scan();
            }
            Message::ToggleClapBrowser => {
                if self.clap_browser_open {
                    self.clap_browser_open = false;
                    self.text_focus[3] = false;
                    self.kb.enabled = !self.settings_open && !self.text_focus.iter().any(|&b| b);
                } else {
                    self.clap_browser_open = true;
                    self.tour_on_action(tour::TourEvent::OpenedPluginsOrPrefs);
                    if self.scanned_plugins.is_empty() && self.plugin_scan_rx.is_none() {
                        self.start_plugin_scan();
                    }
                }
            }
            Message::PluginBrowserSearchChanged(s) => {
                self.text_focus[3] = true;
                self.kb.enabled = false;
                self.clap_browser_search = s;
                return Ok(iced::widget::operation::snap_to(
                    clap_browser::plugin_scroll_id(),
                    iced::widget::operation::RelativeOffset::START,
                ));
            }
            Message::PluginBrowserSearchSubmit => {
                self.text_focus[3] = false;
                self.kb.enabled = !self.settings_open && !self.text_focus.iter().any(|&b| b);
            }
            Message::ClearPluginBrowserSearch => {
                self.clap_browser_search.clear();
                self.text_focus[3] = false;
                self.kb.enabled = !self.settings_open && !self.text_focus.iter().any(|&b| b);
                return Ok(iced::widget::operation::snap_to(
                    clap_browser::plugin_scroll_id(),
                    iced::widget::operation::RelativeOffset::START,
                ));
            }
            Message::PluginBrowserFormatSelected(fmt) => {
                self.clap_browser_format = fmt;
                return Ok(iced::widget::operation::snap_to(
                    clap_browser::plugin_scroll_id(),
                    iced::widget::operation::RelativeOffset::START,
                ));
            }
            Message::ClapFilterChanged(s) => {
                self.text_focus[2] = true;
                self.kb.enabled = false;
                self.clap_param_filter = s;
            }
            Message::ClearClapFilter => {
                self.clap_param_filter.clear();
                self.text_focus[2] = false;
                self.kb.enabled = !self.settings_open && !self.text_focus.iter().any(|&b| b);
            }
            Message::ClapFilterSubmit => {
                self.text_focus[2] = false;
                self.kb.enabled = !self.settings_open && !self.text_focus.iter().any(|&b| b);
            }
            Message::ToggleClapShowAll => {
                self.clap_show_all_params = !self.clap_show_all_params;
            }
            Message::SetFxScopeMaster(is_master) => {
                self.fx_scope_master = is_master;
            }
            Message::MasterGainChanged(v) => {
                self.undo.begin_group("Master Volume", &self.project);
                self.project.master.gain_db = v;
                self.push_snapshot();
            }
            Message::MasterPanChanged(v) => {
                self.undo.begin_group("Master Pan", &self.project);
                self.project.master.pan = v;
                self.push_snapshot();
            }
            Message::AddMasterEffect(params) => {
                let before = self.project.clone();
                let dev_id = self.ids.device();
                if let Some(a) = &mut self.audio {
                    a.install_processor(
                        dev_id,
                        LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                            params,
                            self.sample_rate as f32,
                        ))),
                    );
                }
                self.project.master.effects.push(Device {
                    id: dev_id,
                    bypassed: false,
                    kind: DeviceKind::BuiltinEffect(params),
                });
                self.fx_scope_master = true;
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::Instrument;
                self.commit_edit("Add Master Effect", before);
            }
            Message::ToggleMasterEffectBypass(fx_id) => {
                let before = self.project.clone();
                if let Some(fx) = self.project.master.effects.iter_mut().find(|d| d.id == fx_id) {
                    fx.bypassed = !fx.bypassed;
                }
                self.commit_edit("Toggle Master Effect Bypass", before);
            }
            Message::RemoveMasterEffect(fx_id) => {
                self.prepare_device_removal(&[fx_id]);
                let before = self.project.clone();
                self.project.master.effects.retain(|d| d.id != fx_id);
                self.commit_edit("Remove Master Effect", before);
            }
            Message::MasterEffectParamChanged(fx_id, param_id, val) => {
                self.undo.begin_group("Adjust Master Effect", &self.project);
                if let Some(fx) = self.project.master.effects.iter_mut().find(|d| d.id == fx_id)
                    && let DeviceKind::BuiltinEffect(ref mut p) = fx.kind
                {
                    p.set(param_id, val);
                }
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::Device { device: fx_id, param: param_id }, val);
                }
                self.dirty = true;
            }
            Message::AddClapMasterEffect(choice) => {
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return Ok(iced::Task::none());
                };
                match load_external_plugin(&meta, false, self.sample_rate, &[], &[]) {
                    Ok((hosted, params, proc)) => {
                        let before = self.project.clone();
                        let dev_id = self.ids.device();
                        self.device_latencies.insert(dev_id, proc.latency_samples());
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                        }
                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                        self.clap_params.insert(dev_id, params);
                        self.clap_instances.insert(dev_id, hosted);
                        self.project.master.effects.push(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::Clap {
                                plugin_id: meta.id,
                                format: meta.format,
                                plugin_name: meta.name,
                                state: Vec::new(),
                                param_values: pvals,
                            },
                        });
                        self.fx_scope_master = true;
                        self.drawer_open = true;
                        self.drawer_tab = DrawerTab::Instrument;
                        self.clap_browser_open = false;
                        self.commit_edit("Add Master Plugin Effect", before);
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::ToggleKeysStrip => self.keys_strip_open = !self.keys_strip_open,
            Message::KeysStrip(kmsg) => match kmsg {
                KeysStripMsg::Press(pitch) => {
                    self.last_note_label = format!("{} v{}", TypingKeyboard::note_name(pitch), self.kb.velocity);
                    if let Some(tid) = self.selected_track
                        && let Some(a) = &mut self.audio
                    {
                        a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity: self.kb.velocity });
                    }
                    if self.recording && self.playing {
                        self.record_note_on(pitch, self.kb.velocity);
                    }
                }
                KeysStripMsg::Release(pitch) => {
                    if let Some(tid) = self.selected_track
                        && let Some(a) = &mut self.audio
                    {
                        a.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch });
                    }
                    if self.recording_notes.contains_key(&pitch) {
                        self.record_note_off(pitch);
                    }
                }
            },
            Message::AddClapInstrument(choice) => {
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return Ok(iced::Task::none());
                };
                match load_external_plugin(&meta, true, self.sample_rate, &[], &[]) {
                    Ok((hosted, params, proc)) => {
                        let before = self.project.clone();
                        let tid = self.ids.track();
                        let dev_id = self.ids.device();
                        self.device_latencies.insert(dev_id, proc.latency_samples());
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                        }
                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                        self.clap_params.insert(dev_id, params);
                        self.clap_instances.insert(dev_id, hosted);
                        let idx = self.project.tracks.len();
                        self.project.tracks.push(Track {
                            id: tid,
                            name: meta.name.clone(),
                            strip: Default::default(),
                            solo: false,
                            instrument: Some(Device {
                                id: dev_id,
                                bypassed: false,
                                kind: DeviceKind::Clap {
                                    plugin_id: meta.id,
                                    format: meta.format,
                                    plugin_name: meta.name,
                                    state: Vec::new(),
                                    param_values: pvals,
                                },
                            }),
                            clips: Vec::new(),
                            automation: Vec::new(),
                            color_index: (idx % 6) as u8,
                            locked: false,
                        });
                        self.selected_track = Some(tid);
                        self.selected_clip = None;
                        self.drawer_open = true;
                        self.drawer_tab = DrawerTab::Instrument;
                        self.sync_drafts();
                        self.commit_edit("Add Plugin Instrument", before);
                        self.invalidate_timeline();
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::AddClapEffect(choice) => {
                let Some(tid) = self.selected_track else {
                    return Ok(iced::Task::none());
                };
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to add plugin effects".into();
                    return Ok(iced::Task::none());
                }
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return Ok(iced::Task::none());
                };
                match load_external_plugin(&meta, false, self.sample_rate, &[], &[]) {
                    Ok((hosted, params, proc)) => {
                        let before = self.project.clone();
                        let dev_id = self.ids.device();
                        self.device_latencies.insert(dev_id, proc.latency_samples());
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                        }
                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                        self.clap_params.insert(dev_id, params);
                        self.clap_instances.insert(dev_id, hosted);
                        if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                            t.strip.effects.push(Device {
                                id: dev_id,
                                bypassed: false,
                                kind: DeviceKind::Clap {
                                    plugin_id: meta.id,
                                    format: meta.format,
                                    plugin_name: meta.name,
                                    state: Vec::new(),
                                    param_values: pvals,
                                },
                            });
                        }
                        self.drawer_open = true;
                        self.drawer_tab = DrawerTab::Instrument;
                        self.commit_edit("Add Plugin Effect", before);
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::ToggleClapEditor(dev_id) => {
                // Find owning track name & Logic accent color for cohesive floating window chrome.
                let mut meta = ("Master Bus".to_string(), 0x58DAC6u32);
                for t in &self.project.tracks {
                    let on_inst = t.instrument.as_ref().is_some_and(|d| d.id == dev_id);
                    let on_fx = t.strip.effects.iter().any(|d| d.id == dev_id);
                    if on_inst || on_fx {
                        let c = theme::track_color(t.color_index);
                        let rgb = (((c.r * 255.0) as u32) << 16)
                            | (((c.g * 255.0) as u32) << 8)
                            | ((c.b * 255.0) as u32);
                        meta = (t.name.clone(), rgb);
                        break;
                    }
                }
                if let Some(inst) = self.clap_instances.get_mut(&dev_id) {
                    if inst.is_editor_open() {
                        inst.close_editor();
                        self.note_plugin_window_edits();
                    } else if let Err(e) = inst.open_editor_with_meta(&meta.0, meta.1) {
                        self.notice = format!("Editor error: {e}");
                    } else {
                        self.remember_editor_baseline(dev_id);
                    }
                } else {
                    self.notice = "Plugin not loaded (missing or open Plugins browser first)".into();
                }
            }
            Message::ClapParamChanged(dev_id, pid, val) => {
                if self.track_of_device(dev_id).is_some_and(|tid| self.is_track_locked(tid)) {
                    return Ok(iced::Task::none());
                }
                if let Some(list) = self.clap_params.get_mut(&dev_id)
                    && let Some(p) = list.iter_mut().find(|p| p.id == pid)
                {
                    p.current = val as f64;
                }
                let set_param = |dev: &mut Device| {
                    if dev.id == dev_id
                        && let DeviceKind::Clap { ref mut param_values, .. } = dev.kind
                    {
                        if let Some(e) = param_values.iter_mut().find(|(id, _)| *id == pid) {
                            e.1 = val as f64;
                        } else {
                            param_values.push((pid, val as f64));
                        }
                    }
                };
                for t in &mut self.project.tracks {
                    if let Some(inst) = &mut t.instrument {
                        set_param(inst);
                    }
                    for fx in &mut t.strip.effects {
                        set_param(fx);
                    }
                }
                for fx in &mut self.project.master.effects {
                    set_param(fx);
                }
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::Device { device: dev_id, param: pid }, val);
                }
                self.dirty = true;
            }
            Message::SaveClapStates => {
                self.capture_all_clap_states();
                self.dirty = true;
                self.notice = "Captured plugin states".into();
            }
            other => return Err(other),
        }
        Ok(iced::Task::none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drum_pad_midi_note_clamps_and_maps_banks() {
        assert_eq!(drum_pad_midi_note(0, false), (0, 36));
        assert_eq!(drum_pad_midi_note(15, false), (15, 51));
        assert_eq!(drum_pad_midi_note(0, true), (0, 52));
        assert_eq!(drum_pad_midi_note(15, true), (15, 67));
        assert_eq!(drum_pad_midi_note(255, false), (15, 51));
        assert_eq!(drum_pad_midi_note(255, true), (15, 67));
    }
}
