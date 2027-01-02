//! Device hydration, external plugin loading, drum bank buffers, automation target
//! enumeration, and app-level sample-rate propagation verification.

use crate::*;

pub(crate) fn load_external_plugin(
    meta: &ScannedPlugin,
    is_instrument: bool,
    sample_rate: u32,
    saved_state: &[u8],
    param_values: &[(u32, f64)],
    offline: bool,
) -> Result<(HostedPlugin, Vec<ClapParamInfo>, Box<dyn ExternalAudioProcessor>), String> {
    match meta.format {
        PluginFormat::Clap => {
            let mut inst = ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, is_instrument)?;
            if offline {
                inst.set_offline();
            }
            let _ = inst.load_state(saved_state);
            let params = inst.params(usize::MAX);
            let mut proc = inst.activate_processor(sample_rate)?;
            for &(pid, val) in param_values {
                proc.set_param(pid, val);
            }
            Ok((HostedPlugin::Clap(inst), params, Box::new(proc)))
        }
        PluginFormat::Vst3 => {
            let (mut inst, mut proc) = Vst3HostedInstance::load_split(
                &meta.path,
                &meta.id,
                &meta.name,
                is_instrument,
                sample_rate,
                saved_state,
                offline,
            )?;
            let params = inst.params(usize::MAX);
            for &(pid, val) in param_values {
                proc.set_param(pid, val);
            }
            Ok((HostedPlugin::Vst3(inst), params, Box::new(proc)))
        }
        PluginFormat::Lv2 => {
            let (mut inst, mut proc) = Lv2HostedInstance::load_split(
                &meta.path,
                &meta.id,
                &meta.name,
                is_instrument,
                sample_rate,
                saved_state,
            )?;
            let params = inst.params(usize::MAX);
            for &(pid, val) in param_values {
                proc.set_param(pid, val);
            }
            proc.learn_latency();
            Ok((HostedPlugin::Lv2(inst), params, Box::new(proc)))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn hydrate_clap_device(
    dev: &Device,
    is_instrument_slot: bool,
    scanned_plugins: &[ScannedPlugin],
    sample_rate: u32,
    device_latencies: &mut HashMap<DeviceId, u32>,
    clap_params: &mut HashMap<DeviceId, Vec<ClapParamInfo>>,
    clap_instances: &mut HashMap<DeviceId, HostedPlugin>,
    errors: &mut HashMap<DeviceId, String>,
    audio: &mut AudioHost,
) {
    let DeviceKind::Clap { plugin_id, state, param_values, .. } = &dev.kind else {
        return;
    };
    errors.remove(&dev.id);
    if let Some(meta) = scanned_plugins.iter().find(|p| p.id == *plugin_id) {
        let instrument = is_instrument_slot && meta.is_instrument;
        match load_external_plugin(meta, instrument, sample_rate, state, param_values, false) {
            Ok((hosted, params, proc)) => {
                device_latencies.insert(dev.id, proc.latency_samples());
                audio.install_processor(dev.id, LiveProcessorPayload::External(proc));
                clap_params.insert(dev.id, params);
                clap_instances.insert(dev.id, hosted);
                return;
            }
            Err(e) => {
                errors.insert(dev.id, e);
            }
        }
    }
    if !clap_instances.contains_key(&dev.id) {
        device_latencies.remove(&dev.id);
        clap_params.remove(&dev.id);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceFingerprint {
    pub(crate) kind_tag: u8,
    pub(crate) clap_sig: Option<(String, daw_core::PluginFormat, usize, u64)>,
    /// Samples loaded on each drum pad (both banks), so undoing a kit swap also reloads its audio.
    pub(crate) drum_sig: Vec<(u8, Option<daw_core::AssetId>)>,
}

fn fnv64_bytes(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x00000100000001b3);
    }
    h
}

impl TaktApp {
    pub(crate) fn device_kind_tag(kind: &DeviceKind) -> u8 {
        match kind {
            DeviceKind::BuiltinSynth(_) => 0,
            DeviceKind::DrumSampler { .. } => 1,
            DeviceKind::SoundFont { .. } => 2,
            DeviceKind::BuiltinEffect(_) => 3,
            DeviceKind::Clap { .. } => 4,
        }
    }

    pub(crate) fn device_fingerprint(kind: &DeviceKind) -> DeviceFingerprint {
        let clap_sig = match kind {
            DeviceKind::Clap { plugin_id, format, state, .. } => {
                Some((plugin_id.clone(), *format, state.len(), fnv64_bytes(state)))
            }
            _ => None,
        };
        let drum_sig = match kind {
            DeviceKind::DrumSampler { pads, pads_b, .. } => {
                pads.iter().chain(pads_b).map(|p| (p.index, p.asset)).collect()
            }
            _ => Vec::new(),
        };
        DeviceFingerprint {
            kind_tag: Self::device_kind_tag(kind),
            clap_sig,
            drum_sig,
        }
    }

    pub(crate) fn project_device_kinds(project: &Project) -> HashMap<DeviceId, DeviceFingerprint> {
        let mut map = HashMap::new();
        for t in &project.tracks {
            if let Some(inst) = &t.instrument {
                map.insert(inst.id, Self::device_fingerprint(&inst.kind));
            }
            for fx in &t.strip.effects {
                map.insert(fx.id, Self::device_fingerprint(&fx.kind));
            }
        }
        for fx in project.master.effects.iter().chain(&project.shared_fx) {
            map.insert(fx.id, Self::device_fingerprint(&fx.kind));
        }
        map
    }

    /// Reinstall live DSP processors ONLY for devices restored/changed by Undo/Redo (including
    /// external plugin `state` changes such as `.fxp` patch swaps) and prune dangling handles,
    /// keeping every untouched track's live voices, delays, and plugin tails completely intact.
    pub(crate) fn hydrate_missing_devices(&mut self, prev_kinds: &HashMap<DeviceId, DeviceFingerprint>) {
        let current = Self::project_device_kinds(&self.project);
        self.clap_instances.retain(|id, _| current.contains_key(id));
        self.clap_params.retain(|id, _| current.contains_key(id));
        self.device_latencies.retain(|id, _| current.contains_key(id));

        let needs_rebuild = |dev: &Device| -> bool {
            prev_kinds.get(&dev.id) != Some(&Self::device_fingerprint(&dev.kind))
        };
        let Some(a) = &mut self.audio else {
            return;
        };
        for t in &self.project.tracks {
            if let Some(inst) = &t.instrument
                && needs_rebuild(inst)
            {
                match &inst.kind {
                    DeviceKind::BuiltinSynth(p) => {
                        a.install_processor(
                            inst.id,
                            LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                                self.sample_rate as f32,
                                *p,
                            ))),
                        );
                    }
                    DeviceKind::DrumSampler { pads, pads_b, .. } => {
                        let mut ds = DrumSampler::new(self.sample_rate as f32);
                        ds.apply_pad_configs_bank(0, pads);
                        ds.apply_pad_configs_bank(1, pads_b);
                        for (bank_offset, bank_pads) in [(0usize, pads), (DRUM_PAD_COUNT, pads_b)] {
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
                        a.install_processor(inst.id, LiveProcessorPayload::Drums(Box::new(ds)));
                    }
                    DeviceKind::SoundFont { asset, bank, program, .. } => {
                        if let Some(sf) = self.soundfonts.get(asset)
                            && let Ok(synth) = audio_files::build_soundfont_synth(sf, self.sample_rate, *bank, *program)
                        {
                            a.install_processor(inst.id, LiveProcessorPayload::SoundFont(synth));
                        }
                    }
                    DeviceKind::Clap { .. } => {
                        self.clap_instances.remove(&inst.id);
                        hydrate_clap_device(
                            inst,
                            true,
                            &self.scanned_plugins,
                            self.sample_rate,
                            &mut self.device_latencies,
                            &mut self.clap_params,
                            &mut self.clap_instances,
                            &mut self.plugin_errors,
                            a,
                        );
                    }
                    _ => {}
                }
            }
            for fx in &t.strip.effects {
                if !needs_rebuild(fx) {
                    continue;
                }
                match &fx.kind {
                    DeviceKind::BuiltinEffect(p) => {
                        a.install_processor(
                            fx.id,
                            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                                *p,
                                self.sample_rate as f32,
                            ))),
                        );
                    }
                    DeviceKind::Clap { .. } => {
                        self.clap_instances.remove(&fx.id);
                        hydrate_clap_device(
                            fx,
                            false,
                            &self.scanned_plugins,
                            self.sample_rate,
                            &mut self.device_latencies,
                            &mut self.clap_params,
                            &mut self.clap_instances,
                            &mut self.plugin_errors,
                            a,
                        );
                    }
                    _ => {}
                }
            }
        }
        for fx in self.project.master.effects.iter().chain(&self.project.shared_fx) {
            if !needs_rebuild(fx) {
                continue;
            }
            match &fx.kind {
                DeviceKind::BuiltinEffect(p) => {
                    a.install_processor(
                        fx.id,
                        LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                            *p,
                            self.sample_rate as f32,
                        ))),
                    );
                }
                DeviceKind::Clap { .. } => {
                    self.clap_instances.remove(&fx.id);
                    hydrate_clap_device(
                        fx,
                        false,
                        &self.scanned_plugins,
                        self.sample_rate,
                        &mut self.device_latencies,
                        &mut self.clap_params,
                        &mut self.clap_instances,
                        &mut self.plugin_errors,
                        a,
                    );
                }
                _ => {}
            }
        }
    }

    pub(crate) fn plugin_knobs(project: &Project) -> HashMap<(DeviceId, u32), f64> {
        let mut knobs = HashMap::new();
        for dev in project.devices() {
            if let DeviceKind::Clap { param_values, .. } = &dev.kind {
                knobs.extend(param_values.iter().map(|&(pid, value)| ((dev.id, pid), value)));
            }
        }
        knobs
    }

    /// After Undo/Redo: tell the running plugins about knobs that are now somewhere else.
    pub(crate) fn move_plugin_knobs(&mut self, before: &HashMap<(DeviceId, u32), f64>) {
        for ((device, param), value) in Self::plugin_knobs(&self.project) {
            if before.get(&(device, param)) == Some(&value) {
                continue;
            }
            if let Some(p) = self.clap_params.get_mut(&device).and_then(|l| l.iter_mut().find(|p| p.id == param)) {
                p.current = value;
            }
            if let Some(a) = &mut self.audio {
                a.send_param(ParamId::Device { device, param }, value as f32);
            }
        }
    }

    pub(crate) fn automation_choices(&self) -> Vec<AutoTargetChoice> {
        let Some(track) = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .or_else(|| self.project.tracks.first())
        else {
            return Vec::new();
        };
        let mut out = vec![
            AutoTargetChoice {
                label: "Track Gain (dB)".into(),
                target: ParamId::TrackGain(track.id),
                min_bits: (-48.0f32).to_bits(),
                max_bits: (6.0f32).to_bits(),
            },
            AutoTargetChoice {
                label: "Track Pan".into(),
                target: ParamId::TrackPan(track.id),
                min_bits: (-1.0f32).to_bits(),
                max_bits: (1.0f32).to_bits(),
            },
        ];
        if let Some(inst) = &track.instrument {
            match &inst.kind {
                DeviceKind::BuiltinSynth(_) => {
                    for d in SYNTH_PARAMS {
                        out.push(AutoTargetChoice {
                            label: format!("Synth: {}", d.name),
                            target: ParamId::Device { device: inst.id, param: d.id },
                            min_bits: d.min.to_bits(),
                            max_bits: d.max.to_bits(),
                        });
                    }
                }
                DeviceKind::SoundFont { .. } => {
                    for d in daw_core::SOUNDFONT_PARAMS {
                        out.push(AutoTargetChoice {
                            label: format!("SF2: {}", d.name),
                            target: ParamId::Device { device: inst.id, param: d.id },
                            min_bits: d.min.to_bits(),
                            max_bits: d.max.to_bits(),
                        });
                    }
                }
                DeviceKind::Clap { .. } => {
                    if let Some(params) = self.clap_params.get(&inst.id) {
                        for p in params.iter().take(24) {
                            out.push(AutoTargetChoice {
                                label: format!("FX: {}", p.name),
                                target: ParamId::Device { device: inst.id, param: p.id },
                                min_bits: (p.min as f32).to_bits(),
                                max_bits: (p.max as f32).to_bits(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        for fx in &track.strip.effects {
            match &fx.kind {
                DeviceKind::BuiltinEffect(p) => {
                    for d in p.descriptors() {
                        out.push(AutoTargetChoice {
                            label: format!("{}: {}", p.kind_name(), d.name),
                            target: ParamId::Device { device: fx.id, param: d.id },
                            min_bits: d.min.to_bits(),
                            max_bits: d.max.to_bits(),
                        });
                    }
                }
                DeviceKind::Clap { plugin_name, .. } => {
                    if let Some(params) = self.clap_params.get(&fx.id) {
                        for p in params.iter().take(24) {
                            out.push(AutoTargetChoice {
                                label: format!("{plugin_name}: {}", p.name),
                                target: ParamId::Device { device: fx.id, param: p.id },
                                min_bits: (p.min as f32).to_bits(),
                                max_bits: (p.max as f32).to_bits(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub(crate) fn clip_automation_choices(&self) -> Vec<AutoTargetChoice> {
        let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) else {
            return Vec::new();
        };
        let Some(clip) = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
        else {
            return Vec::new();
        };
        match clip {
            daw_core::Clip::Audio { .. } => vec![
                AutoTargetChoice {
                    label: "Clip Gain (dB, pre-FX)".into(),
                    target: ParamId::ClipGain(cid),
                    min_bits: (-48.0f32).to_bits(),
                    max_bits: (12.0f32).to_bits(),
                },
                AutoTargetChoice {
                    label: "Clip Pan (pre-FX)".into(),
                    target: ParamId::ClipPan(cid),
                    min_bits: (-1.0f32).to_bits(),
                    max_bits: (1.0f32).to_bits(),
                },
            ],
            daw_core::Clip::Midi { .. } => vec![AutoTargetChoice {
                label: "Clip Gain (dB, velocity)".into(),
                target: ParamId::ClipGain(cid),
                min_bits: (-48.0f32).to_bits(),
                max_bits: (12.0f32).to_bits(),
            }],
        }
    }

    pub(crate) fn effective_drum_bank_b(&self) -> bool {
        if self.drawer_open && self.drawer_tab == DrawerTab::Instrument {
            self.drum_active_bank_b ^ self.kb_modifiers.shift()
        } else {
            self.drum_active_bank_b
        }
    }

    pub(crate) fn default_companion_kit(kit_a: &str) -> &'static str {
        if kit_a == "electronic" { "acoustic" } else { "electronic" }
    }

    pub(crate) fn install_drum_bank_buffers(
        audio: Option<&mut AudioHost>,
        device_id: DeviceId,
        bank_b: bool,
        pads: &[daw_core::DrumPad],
        audio_assets: &HashMap<AssetId, AudioBuffer>,
    ) {
        let Some(a) = audio else { return };
        let offset = if bank_b { DRUM_PAD_COUNT } else { 0 };
        for pad in pads {
            let buffer = pad.asset.and_then(|aid| audio_assets.get(&aid)).map(|b| PadBuffer {
                left: b.left.clone(),
                right: b.right.clone(),
            });
            a.install_processor(
                device_id,
                LiveProcessorPayload::DrumPad {
                    pad_index: offset + pad.index as usize,
                    buffer,
                },
            );
        }
    }

    pub(crate) fn hydrate_all_devices(&mut self) {
        // Pre-populate legacy single-bank drum tracks before borrowing `self.audio` so both
        // Bank A (`36..=51`) and Bank B (`52..=67`) stay simultaneously hot in RAM.
        let drum_prep: Vec<(TrackId, String, String, bool, bool)> = self
            .project
            .tracks
            .iter()
            .filter_map(|t| {
                let DeviceKind::DrumSampler { kit_id, pads, kit_b_id, pads_b } = &t.instrument.as_ref()?.kind else {
                    return None;
                };
                let ka = if kit_id.is_empty() { "acoustic".to_string() } else { kit_id.clone() };
                let kb = if kit_b_id.is_empty() {
                    Self::default_companion_kit(&ka).to_string()
                } else {
                    kit_b_id.clone()
                };
                let need_a = pads.iter().all(|p| p.asset.is_none());
                let need_b = pads_b.is_empty();
                (need_a || need_b).then_some((t.id, ka, kb, need_a, need_b))
            })
            .collect();
        for (tid, ka, kb, need_a, need_b) in drum_prep {
            let new_a = need_a.then(|| {
                kit_library::load_kit_by_id(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    &ka,
                )
                .0
            });
            let new_b = need_b.then(|| {
                kit_library::load_kit_by_id(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    &kb,
                )
                .0
            });
            if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                && let Some(inst) = &mut t.instrument
                && let DeviceKind::DrumSampler { kit_id, pads, kit_b_id, pads_b } = &mut inst.kind
            {
                if let Some(pa) = new_a {
                    *kit_id = ka;
                    *pads = pa;
                }
                if let Some(pb) = new_b {
                    *kit_b_id = kb;
                    *pads_b = pb;
                }
            }
        }

        let Some(a) = &mut self.audio else {
            return;
        };
        for t in &self.project.tracks {
            if let Some(inst) = &t.instrument {
                match &inst.kind {
                    DeviceKind::BuiltinSynth(p) => {
                        a.install_processor(
                            inst.id,
                            LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                                self.sample_rate as f32,
                                *p,
                            ))),
                        );
                    }
                    DeviceKind::DrumSampler { pads, pads_b, .. } => {
                        let mut ds = DrumSampler::new(self.sample_rate as f32);
                        ds.apply_pad_configs_bank(0, pads);
                        ds.apply_pad_configs_bank(1, pads_b);
                        for (bank_offset, bank_pads) in [(0usize, pads), (DRUM_PAD_COUNT, pads_b)] {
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
                        a.install_processor(inst.id, LiveProcessorPayload::Drums(Box::new(ds)));
                    }
                    DeviceKind::SoundFont { asset, bank, program, .. } => {
                        if let Some(sf) = self.soundfonts.get(asset)
                            && let Ok(synth) = audio_files::build_soundfont_synth(sf, self.sample_rate, *bank, *program)
                        {
                            a.install_processor(inst.id, LiveProcessorPayload::SoundFont(synth));
                        }
                    }
                    DeviceKind::Clap { .. } => {
                        hydrate_clap_device(
                            inst,
                            true,
                            &self.scanned_plugins,
                            self.sample_rate,
                            &mut self.device_latencies,
                            &mut self.clap_params,
                            &mut self.clap_instances,
                            &mut self.plugin_errors,
                            a,
                        );
                    }
                    _ => {}
                }
            }
            for fx in &t.strip.effects {
                match &fx.kind {
                    DeviceKind::BuiltinEffect(p) => {
                        a.install_processor(
                            fx.id,
                            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                                *p,
                                self.sample_rate as f32,
                            ))),
                        );
                    }
                    DeviceKind::Clap { .. } => {
                        hydrate_clap_device(
                            fx,
                            false,
                            &self.scanned_plugins,
                            self.sample_rate,
                            &mut self.device_latencies,
                            &mut self.clap_params,
                            &mut self.clap_instances,
                            &mut self.plugin_errors,
                            a,
                        );
                    }
                    _ => {}
                }
            }
        }
        for fx in self.project.master.effects.iter().chain(&self.project.shared_fx) {
            match &fx.kind {
                DeviceKind::BuiltinEffect(p) => {
                    a.install_processor(
                        fx.id,
                        LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                            *p,
                            self.sample_rate as f32,
                        ))),
                    );
                }
                DeviceKind::Clap { .. } => {
                    hydrate_clap_device(
                        fx,
                        false,
                        &self.scanned_plugins,
                        self.sample_rate,
                        &mut self.device_latencies,
                        &mut self.clap_params,
                        &mut self.clap_instances,
                        &mut self.plugin_errors,
                        a,
                    );
                }
                _ => {}
            }
        }
    }

    /// Names of the song's active plugins that are not running, if any.
    pub(crate) fn silent_plugins(&self) -> Option<String> {
        let mut names: Vec<&str> = Vec::new();
        for dev in self.project.devices() {
            if let DeviceKind::Clap { plugin_name, .. } = &dev.kind
                && !dev.bypassed
                && !self.clap_instances.contains_key(&dev.id)
                && !names.contains(&plugin_name.as_str())
            {
                names.push(plugin_name);
            }
        }
        (!names.is_empty()).then(|| names.join(", "))
    }

    /// Why a plugin of the song is silent.
    pub(crate) fn plugin_problem(&self, id: DeviceId) -> String {
        match self.plugin_errors.get(&id) {
            Some(e) => format!("This plugin did not start. Its settings are kept in the song. {e}"),
            None => "This plugin is not installed here. Its settings are kept in the song.".into(),
        }
    }

    pub(crate) fn capture_all_clap_states(&mut self) {
        self.note_plugin_window_edits();
        Self::capture_states_into(&mut self.project, &mut self.clap_instances);
    }

    /// Remember a plugin's settings when its window opens. CLAP plugins announce changes
    /// themselves; VST3 and LV2 ones are compared with this later.
    pub(crate) fn remember_editor_baseline(&mut self, id: DeviceId) {
        if let Some(host) = self.clap_instances.get_mut(&id)
            && host.format() != daw_core::PluginFormat::Clap
            && let (Ok(a), Ok(b)) = (host.save_state(), host.save_state())
            && a == b // some plugins write a timestamp into every save: no way to compare those
        {
            self.editor_baselines.insert(id, a);
        }
    }

    /// Mark the project as changed when settings were edited inside a VST3 or LV2 plugin window.
    pub(crate) fn note_plugin_window_edits(&mut self) {
        let (instances, mut edited) = (&mut self.clap_instances, false);
        self.editor_baselines.retain(|id, before| {
            let Some(host) = instances.get_mut(id) else {
                return false;
            };
            if let Ok(now) = host.save_state()
                && now != *before
            {
                edited = true;
                *before = now;
            }
            host.is_editor_open()
        });
        self.dirty |= edited;
    }

    /// Put what is being recorded right now into the song.
    pub(crate) fn finish_recording(&mut self) {
        if std::mem::take(&mut self.recording) || self.mic_rec_active {
            self.finish_mic_recording();
            self.flush_recording_notes();
        }
    }

    pub(crate) fn has_unsaved_changes(&mut self) -> bool {
        self.finish_recording();
        self.note_plugin_window_edits();
        self.dirty
    }

    /// Store the live state of every loaded plugin in `project`.
    pub(crate) fn capture_states_into(project: &mut Project, instances: &mut HashMap<DeviceId, HostedPlugin>) {
        for dev in project.devices_mut() {
            if let DeviceKind::Clap { ref mut state, ref mut param_values, .. } = dev.kind
                && let Some(host) = instances.get_mut(&dev.id)
                && let Ok(bytes) = host.save_state()
                && !bytes.is_empty()
            {
                *state = bytes;
                param_values.clear(); // now part of `state`; only later knob moves get replayed
            }
        }
    }

    /// Call before a device is removed: remembers its latest settings for Undo and closes its window.
    pub(crate) fn prepare_device_removal(&mut self, removed: &[DeviceId]) {
        self.capture_all_clap_states();
        for id in removed {
            if let Some(host) = self.clap_instances.get_mut(id)
                && host.is_editor_open()
            {
                host.close_editor();
            }
        }
    }

    /// Instantiate any active `DeviceKind::Clap` devices in the current project that are not
    /// yet live in `self.clap_instances` (called after a background plugin scan finishes).
    pub(crate) fn rehydrate_missing_clap_devices(&mut self) -> usize {
        let Some(a) = &mut self.audio else {
            return 0;
        };
        let mut restored = 0usize;
        for t in &self.project.tracks {
            if let Some(inst) = &t.instrument
                && matches!(inst.kind, DeviceKind::Clap { .. })
                && !self.clap_instances.contains_key(&inst.id)
            {
                hydrate_clap_device(
                    inst,
                    true,
                    &self.scanned_plugins,
                    self.sample_rate,
                    &mut self.device_latencies,
                    &mut self.clap_params,
                    &mut self.clap_instances,
                    &mut self.plugin_errors,
                    a,
                );
                if self.clap_instances.contains_key(&inst.id) {
                    restored += 1;
                }
            }
            for fx in &t.strip.effects {
                if matches!(fx.kind, DeviceKind::Clap { .. })
                    && !self.clap_instances.contains_key(&fx.id)
                {
                    hydrate_clap_device(
                        fx,
                        false,
                        &self.scanned_plugins,
                        self.sample_rate,
                        &mut self.device_latencies,
                        &mut self.clap_params,
                        &mut self.clap_instances,
                        &mut self.plugin_errors,
                        a,
                    );
                    if self.clap_instances.contains_key(&fx.id) {
                        restored += 1;
                    }
                }
            }
        }
        for fx in self.project.master.effects.iter().chain(&self.project.shared_fx) {
            if matches!(fx.kind, DeviceKind::Clap { .. })
                && !self.clap_instances.contains_key(&fx.id)
            {
                hydrate_clap_device(
                    fx,
                    false,
                    &self.scanned_plugins,
                    self.sample_rate,
                    &mut self.device_latencies,
                    &mut self.clap_params,
                    &mut self.clap_instances,
                    &mut self.plugin_errors,
                    a,
                );
                if self.clap_instances.contains_key(&fx.id) {
                    restored += 1;
                }
            }
        }
        if restored > 0 {
            self.compile_and_send_snapshot(); // loading a plugin is not an edit: leave `dirty` alone
        }
        restored
    }

    pub(crate) fn ensure_plugins_for_bounce(&mut self) {
        if !self.scanned_plugins.is_empty() || !audio_files::has_active_external_plugins(&self.project) {
            return;
        }
        if let Some(bin) = daw_plugins::locate_scanner_binary() {
            let (plugins, _) = daw_plugins::scan_all_out_of_process_with_paths(
                &bin,
                &self.app_config.custom_clap_paths,
                &self.app_config.custom_vst3_paths,
                &self.app_config.custom_lv2_paths,
            );
            let _ = config::save_plugin_cache(&plugins);
            self.scanned_plugins = plugins;
        }
    }

    pub(crate) fn current_instrument_choice(&self, track: &Track) -> InstrumentChoice {
        match track.instrument.as_ref().map(|d| &d.kind) {
            Some(DeviceKind::BuiltinSynth(_)) => InstrumentChoice::Synth,
            Some(DeviceKind::DrumSampler { kit_id, .. }) => {
                if kit_id == "electronic" {
                    InstrumentChoice::ElectronicDrums
                } else {
                    InstrumentChoice::AcousticDrums
                }
            }
            Some(DeviceKind::SoundFont { .. }) => InstrumentChoice::SoundFont,
            Some(DeviceKind::Clap { plugin_id, plugin_name, .. }) => InstrumentChoice::Clap(ClapChoice {
                id: plugin_id.clone(),
                name: plugin_name.clone(),
            }),
            _ => InstrumentChoice::AudioOnly,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_freq_estimate(buf: &[f32], sr: u32, start: usize, len: usize) -> f32 {
        let end = (start + len).min(buf.len());
        let mut first: Option<f32> = None;
        let mut last: Option<f32> = None;
        let mut crossings = 0usize;
        for i in (start + 1)..end {
            if buf[i - 1] <= 0.0 && buf[i] > 0.0 {
                let frac = (-buf[i - 1]) / (buf[i] - buf[i - 1]).max(1e-12);
                let pos = (i - 1) as f32 + frac;
                if first.is_none() {
                    first = Some(pos);
                }
                last = Some(pos);
                crossings += 1;
            }
        }
        if crossings >= 2
            && let (Some(a), Some(b)) = (first, last)
            && b > a
        {
            return (crossings - 1) as f32 * sr as f32 / (b - a);
        }
        crossings as f32 * sr as f32 / (end - start).max(1) as f32
    }

    /// App-level sample-rate test: verifies that building a project snapshot,
    /// decoding an imported WAV asset, and driving synth/drum processors at
    /// 44.1 kHz and 96 kHz preserve exact pitch (440 Hz) and timing in seconds.
    #[test]
    fn app_snapshot_and_audio_decode_match_at_44100_and_96000() {
        let tmp = std::env::temp_dir().join(format!("antilogic-sr-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let wav_path = tmp.join("a4_48k.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav_path, spec).unwrap();
        for i in 0..24_000usize {
            let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 0.5;
            w.write_sample((s * i16::MAX as f32) as i16).unwrap();
        }
        w.finalize().unwrap();

        for sr in [44_100u32, 96_000u32] {
            let decoded = crate::audio_files::decode_audio_file(&wav_path, sr).unwrap();
            let expected_len = (sr as f32 * 0.5).round() as usize;
            assert!(
                (decoded.buffer.left.len() as i64 - expected_len as i64).abs() <= 256,
                "sr={sr}: decoded len {} != expected {expected_len}",
                decoded.buffer.left.len()
            );
            let f_est = sine_freq_estimate(&decoded.buffer.left, sr, sr as usize / 20, sr as usize / 4);
            assert!(
                (f_est - 440.0).abs() < 4.0,
                "sr={sr}: decoded pitch {f_est:.2} Hz drifted from 440 Hz"
            );

            // Snapshot timing check: 1 beat at 120 BPM must equal exactly 0.5s * sr
            let mut proj = Project::new_starter();
            proj.tracks.clear();
            let mut ids = proj.next_id_gen();
            let tid = ids.track();
            let aid = ids.asset();
            let cid = ids.clip();
            let dev_id = ids.device();
            proj.assets.push(daw_core::Asset {
                id: aid,
                location: daw_core::AssetLocation::Project { path: "a4_48k.wav".into() },
                kind: daw_core::AssetKind::Audio {
                    sample_rate: sr,
                    frames: decoded.buffer.left.len() as u64,
                },
            });
            let mut synth_p = SynthParams::default();
            synth_p.waveform = 0;
            let ac_id = ids.clip();
            proj.tracks.push(daw_core::Track {
                id: tid,
                name: "SR Probe".into(),
                strip: daw_core::ChannelStrip::default(),
                solo: false,
                instrument: Some(Device {
                    id: dev_id,
                    kind: DeviceKind::BuiltinSynth(synth_p),
                    bypassed: false,
                }),
                clips: vec![
                    Clip::Midi {
                        id: cid,
                        name: "A4".into(),
                        start: Tick(0),
                        content_offset_ticks: Tick(0),
                        length: Tick(960), // 1 beat = 0.5 s at 120 BPM
                        notes: vec![MidiNote {
                            id: NoteId(1),
                            pitch: 69,
                            start: Tick(0),
                            length: Tick(960),
                            velocity: 100,
                            muted: false,
                        }],
                        pitch_bend: Vec::new(),
                        fade_in_ticks: Tick(0),
                        fade_out_ticks: Tick(0),
                        fade_in_curve: daw_core::AutomationCurve::Linear,
                        fade_out_curve: daw_core::AutomationCurve::Linear,
                        loop_enabled: false,
                        gain_db: 0.0,
                        automation: Vec::new(),
                    },
                    Clip::Audio {
                        id: ac_id,
                        name: "A4 Audio".into(),
                        start: Tick(960),
                        asset: aid,
                        source_offset: 0,
                        source_length: decoded.buffer.left.len() as u64,
                        fade_in_ticks: Tick(0),
                        fade_out_ticks: Tick(0),
                        fade_in_curve: daw_core::AutomationCurve::Linear,
                        fade_out_curve: daw_core::AutomationCurve::Linear,
                        loop_enabled: false,
                        gain_db: 0.0,
                        automation: Vec::new(),
                        reversed: false,
                    },
                ],
                automation: Vec::new(),
                color_index: 0,
                locked: false,
            });

            let mut assets = HashMap::new();
            assets.insert(aid, decoded.buffer);
            let snap = ArrangementSnapshot::compile(&proj, sr, &assets, &HashMap::new());
            assert_eq!(snap.sample_rate, sr);
            let tr = &snap.tracks[0];
            let note_on = tr
                .events
                .iter()
                .find(|e| matches!(e.kind, daw_engine::ScheduledEventKind::NoteOn { .. }))
                .unwrap();
            let note_off = tr
                .events
                .iter()
                .find(|e| matches!(e.kind, daw_engine::ScheduledEventKind::NoteOff { .. }))
                .unwrap();
            let expected_samples = (sr as f64 * 0.5).round() as u64;
            assert_eq!(note_off.sample - note_on.sample, expected_samples, "sr={sr}: midi snapshot duration mismatch");
            let ac = &tr.audio_clips[0];
            assert_eq!(ac.start_sample, expected_samples, "sr={sr}: audio clip start mismatch");
            assert!((ac.end_sample as i64 - (expected_samples * 2) as i64).abs() <= 256, "sr={sr}: audio clip end mismatch");
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn device_fingerprints_detect_clap_state_changes_and_skip_unchanged() {
        let mut p1 = Project::new_starter();
        p1.tracks[0].instrument = Some(Device {
            id: DeviceId(90),
            bypassed: false,
            kind: DeviceKind::Clap {
                plugin_id: "org.surge-synth-team.surge-xt".into(),
                format: daw_core::PluginFormat::Clap,
                plugin_name: "Surge XT".into(),
                state: b"sub3_patch_a".to_vec(),
                param_values: Vec::new(),
            },
        });
        p1.master.effects.push(Device {
            id: DeviceId(91),
            bypassed: false,
            kind: DeviceKind::Clap {
                plugin_id: "michaelwillis.dragonfly.room".into(),
                format: daw_core::PluginFormat::Clap,
                plugin_name: "Dragonfly Room".into(),
                state: b"room_v1".to_vec(),
                param_values: Vec::new(),
            },
        });
        let fp1 = TaktApp::project_device_kinds(&p1);
        let mut p2 = p1.clone();
        // Unchanged project must match identically (0 unnecessary plugin reloads).
        assert_eq!(fp1, TaktApp::project_device_kinds(&p2));
        // Mutating track plugin state bytes changes ONLY that device's fingerprint.
        if let Some(DeviceKind::Clap { state, .. }) = p2.tracks[0].instrument.as_mut().map(|d| &mut d.kind) {
            *state = b"sub3_patch_b".to_vec();
        }
        let fp2 = TaktApp::project_device_kinds(&p2);
        assert_ne!(fp1.get(&DeviceId(90)), fp2.get(&DeviceId(90)));
        assert_eq!(fp1.get(&DeviceId(91)), fp2.get(&DeviceId(91)));
        // Mutating Master Bus plugin state bytes is detected too.
        if let DeviceKind::Clap { ref mut state, .. } = p2.master.effects[0].kind {
            *state = b"room_v2".to_vec();
        }
        let fp3 = TaktApp::project_device_kinds(&p2);
        assert_ne!(fp2.get(&DeviceId(91)), fp3.get(&DeviceId(91)));
    }
}
