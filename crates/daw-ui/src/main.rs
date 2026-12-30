//! Takt DAW — Phase 1: Live 8-voice subtractive synth, QWERTY typing keyboard, meters, and queues.

mod keyboard;
mod theme;

use daw_audio::AudioHost;
use daw_core::{
    ParamId, Project, SYNTH_PARAMS, SYNTH_WAVEFORMS, SynthParamId, TrackId,
};
use daw_engine::{ArrangementSnapshot, LiveMidiMsg, TransportCmd};
use iced::event::{self, Event};
use iced::keyboard::Event as KbEvent;
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Frame, Geometry};
use iced::widget::{
    button, column, container, pick_list, row, slider, space, text,
};
use iced::window::Event as WinEvent;
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Subscription, Theme};
use keyboard::{KeyAction, TypingKeyboard};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DEFAULT_SR: u32 = 48_000;
const DEFAULT_BUFFER: u32 = 128;

#[derive(Debug, Clone)]
enum Message {
    TogglePlay,
    Stop,
    Panic,
    TrackGainChanged(f32),
    TrackPanChanged(f32),
    SynthParamChanged(u32, f32),
    WaveformSelected(String),
    OctaveDown,
    OctaveUp,
    VelocityDown,
    VelocityUp,
    KeyPressed(u8),
    KeyReleased(u8),
    AppEvent(Event),
    FrameTick,
}

struct MeterProgram {
    peak_l: f32,
    peak_r: f32,
}

impl canvas::Program<Message> for MeterProgram {
    type State = ();
    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_WELL);
        let h = (bounds.height - 6.0) * 0.5;
        for (i, peak) in [self.peak_l, self.peak_r].iter().enumerate() {
            let y = 2.0 + i as f32 * (h + 2.0);
            let frac = peak.clamp(0.0, 1.0);
            let color = if *peak > 0.95 {
                theme::ACCENT_RED
            } else if *peak > 0.72 {
                theme::ACCENT_AMBER
            } else {
                theme::ACCENT_GREEN
            };
            frame.fill_rectangle(Point::new(2.0, y), Size::new((bounds.width - 4.0) * frac, h), color);
        }
        vec![frame.into_geometry()]
    }
}

struct TaktApp {
    project: Project,
    audio: Option<AudioHost>,
    audio_error: Option<String>,
    kb: TypingKeyboard,
    playing: bool,
    playhead_samples: u64,
    peak_l: f32,
    peak_r: f32,
    cpu_load: f32,
    xruns: u64,
    status_line: String,
    active_ui_notes: Vec<u8>,
}

impl TaktApp {
    fn new() -> Self {
        let project = Project::new_starter();
        let snap = Arc::new(ArrangementSnapshot::compile(
            &project,
            DEFAULT_SR,
            &HashMap::new(),
            &HashMap::new(),
        ));
        let (audio, audio_error, status_line) = match AudioHost::start(DEFAULT_SR, DEFAULT_BUFFER, snap) {
            Ok(host) => {
                let info = host.info();
                let st = format!("{} | {} Hz / {}f", info.host_name, info.sample_rate, info.requested_buffer);
                (Some(host), None, st)
            }
            Err(e) => (None, Some(e.clone()), format!("Audio offline: {e}")),
        };
        Self {
            project,
            audio,
            audio_error,
            kb: TypingKeyboard::default(),
            playing: false,
            playhead_samples: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            cpu_load: 0.0,
            xruns: 0,
            status_line,
            active_ui_notes: Vec::new(),
        }
    }

    fn active_track_id(&self) -> TrackId {
        self.project.tracks[0].id
    }

    fn update(&mut self, msg: Message) -> iced::Task<Message> {
        let tid = self.active_track_id();
        match msg {
            Message::TogglePlay => {
                self.playing = !self.playing;
                if let Some(a) = &mut self.audio {
                    a.send_transport(if self.playing {
                        TransportCmd::Play
                    } else {
                        TransportCmd::Stop
                    });
                }
            }
            Message::Stop => {
                self.playing = false;
                if let Some(a) = &mut self.audio {
                    a.send_transport(TransportCmd::Stop);
                    a.send_transport(TransportCmd::Seek(0));
                }
            }
            Message::Panic => {
                self.kb.release_all();
                self.active_ui_notes.clear();
                if let Some(a) = &mut self.audio {
                    a.all_notes_off();
                }
            }
            Message::TrackGainChanged(v) => {
                self.project.tracks[0].strip.gain_db = v;
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::TrackGain(tid), v);
                }
            }
            Message::TrackPanChanged(v) => {
                self.project.tracks[0].strip.pan = v;
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::TrackPan(tid), v);
                }
            }
            Message::SynthParamChanged(param_id, val) => {
                if let Some(inst) = &mut self.project.tracks[0].instrument
                    && let daw_core::DeviceKind::BuiltinSynth(ref mut p) = inst.kind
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
                }
            }
            Message::WaveformSelected(name) => {
                if let Some(idx) = SYNTH_WAVEFORMS.iter().position(|w| *w == name) {
                    return self.update(Message::SynthParamChanged(SynthParamId::Waveform as u32, idx as f32));
                }
            }
            Message::OctaveDown => self.kb.octave = (self.kb.octave - 1).clamp(1, 7),
            Message::OctaveUp => self.kb.octave = (self.kb.octave + 1).clamp(1, 7),
            Message::VelocityDown => self.kb.velocity = self.kb.velocity.saturating_sub(12).max(16),
            Message::VelocityUp => self.kb.velocity = (self.kb.velocity + 12).min(127),
            Message::KeyPressed(pitch) => {
                if !self.active_ui_notes.contains(&pitch) {
                    self.active_ui_notes.push(pitch);
                    if let Some(a) = &mut self.audio {
                        a.send_live_midi(
                            tid,
                            LiveMidiMsg::NoteOn {
                                pitch,
                                velocity: self.kb.velocity,
                            },
                        );
                    }
                }
            }
            Message::KeyReleased(pitch) => {
                self.active_ui_notes.retain(|&p| p != pitch);
                if let Some(a) = &mut self.audio {
                    a.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch });
                }
            }
            Message::AppEvent(ev) => match ev {
                Event::Keyboard(KbEvent::KeyPressed { physical_key, repeat, .. }) => {
                    match self.kb.handle_press(physical_key, repeat) {
                        KeyAction::NoteOn { pitch, velocity } => {
                            if let Some(a) = &mut self.audio {
                                a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity });
                            }
                        }
                        _ => {}
                    }
                }
                Event::Keyboard(KbEvent::KeyReleased { physical_key, .. }) => {
                    if let KeyAction::NoteOff { pitch } = self.kb.handle_release(physical_key)
                        && let Some(a) = &mut self.audio
                    {
                        a.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch });
                    }
                }
                Event::Window(WinEvent::Unfocused) => {
                    self.kb.release_all();
                    self.active_ui_notes.clear();
                    if let Some(a) = &mut self.audio {
                        a.all_notes_off();
                    }
                }
                _ => {}
            },
            Message::FrameTick => {
                if let Some(a) = &mut self.audio {
                    a.reclaim_retired();
                    if let Some(t) = a.poll_telemetry() {
                        self.playhead_samples = t.playhead_samples;
                        self.peak_l = t.master_peak_l.max(self.peak_l * 0.85);
                        self.peak_r = t.master_peak_r.max(self.peak_r * 0.85);
                        self.cpu_load = t.cpu_load;
                        self.xruns = t.xruns;
                    } else {
                        self.peak_l *= 0.85;
                        self.peak_r *= 0.85;
                    }
                    let info = a.info();
                    self.status_line = format!(
                        "{} | {}Hz/{}f | {} p{}",
                        info.host_name, info.sample_rate, info.requested_buffer, info.rt_policy, info.rt_priority
                    );
                }
            }
        }
        iced::Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            event::listen().map(Message::AppEvent),
            iced::window::frames().map(|_| Message::FrameTick),
        ])
    }

    fn view(&self) -> Element<'_, Message> {
        let tempo_map = self.project.build_tempo_map();
        let bbt = tempo_map
            .samples_to_tick(self.playhead_samples, DEFAULT_SR)
            .format_bbt(self.project.time_sig);

        let topbar = container(
            row![
                text("TAKT").size(18).color(theme::ACCENT_BLUE),
                button(if self.playing { "Pause" } else { "Play" }).on_press(Message::TogglePlay),
                button("Stop").on_press(Message::Stop),
                button("All Notes Off").on_press(Message::Panic),
                container(text(bbt).size(18).color(theme::ACCENT_GREEN)).padding([4, 10]).style(theme::well_style),
                text(format!("{:.0} BPM", tempo_map.initial_bpm())).size(14),
                space::horizontal(),
                text(format!("Oct {} ", self.kb.octave)).size(13),
                button("-").on_press(Message::OctaveDown),
                button("+").on_press(Message::OctaveUp),
                text(format!("Vel {} ", self.kb.velocity)).size(13),
                button("-").on_press(Message::VelocityDown),
                button("+").on_press(Message::VelocityUp),
                space::horizontal(),
                text(format!("CPU {:>4.1}% | XRUN {} | {}", self.cpu_load * 100.0, self.xruns, self.status_line))
                    .size(12)
                    .color(if self.xruns > 0 { theme::ACCENT_RED } else { theme::TEXT_MUTED }),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .style(theme::topbar_style);

        let strip = &self.project.tracks[0].strip;
        let inspector = container(
            column![
                text("CHANNEL STRIP").size(11).color(theme::TEXT_MUTED),
                text(&self.project.tracks[0].name).size(15),
                text(format!("Gain: {:.1} dB", strip.gain_db)).size(12),
                slider(-48.0..=6.0, strip.gain_db, Message::TrackGainChanged).step(0.5_f32),
                text(format!("Pan: {:+.2}", strip.pan)).size(12),
                slider(-1.0..=1.0, strip.pan, Message::TrackPanChanged).step(0.01_f32),
                text("Master Output").size(12).color(theme::TEXT_MUTED),
                Canvas::new(MeterProgram {
                    peak_l: self.peak_l,
                    peak_r: self.peak_r,
                })
                .width(Length::Fill)
                .height(Length::Fixed(34.0)),
            ]
            .spacing(8),
        )
        .padding(12)
        .width(Length::Fixed(220.0))
        .height(Length::Fill)
        .style(theme::panel_style);

        let mut synth_col = column![
            text("8-VOICE SUBTRACTIVE SYNTH").size(13).color(theme::ACCENT_BLUE),
        ]
        .spacing(8);

        if let Some(inst) = &self.project.tracks[0].instrument
            && let daw_core::DeviceKind::BuiltinSynth(p) = inst.kind
        {
            let wf_label = SYNTH_WAVEFORMS[p.waveform as usize % SYNTH_WAVEFORMS.len()].to_string();
            let wf_options: Vec<String> = SYNTH_WAVEFORMS.iter().map(|s| s.to_string()).collect();
            synth_col = synth_col.push(
                row![
                    text("Waveform").width(Length::Fixed(90.0)).size(13),
                    pick_list(wf_options, Some(wf_label), Message::WaveformSelected),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
            for desc in SYNTH_PARAMS.iter().skip(1) {
                let val = p.get(desc.id).unwrap_or(desc.default);
                let id = desc.id;
                synth_col = synth_col.push(
                    row![
                        text(desc.name).width(Length::Fixed(90.0)).size(13),
                        slider(desc.min..=desc.max, val, move |v| Message::SynthParamChanged(id, v))
                            .width(Length::Fill),
                        text(format!("{val:.1} {}", desc.unit))
                            .width(Length::Fixed(80.0))
                            .size(12)
                            .color(theme::TEXT_MUTED),
                    ]
                    .spacing(10)
                    .align_y(iced::Alignment::Center),
                );
            }
        }

        // Clickable / highlighted typing-keyboard strip
        let held = self.kb.held_pitches();
        let keys_map = [
            ("A", 0), ("W", 1), ("S", 2), ("E", 3), ("D", 4), ("F", 5),
            ("T", 6), ("G", 7), ("Y", 8), ("H", 9), ("U", 10), ("J", 11),
            ("K", 12), ("O", 13), ("L", 14), ("P", 15), (";", 16),
        ];
        let mut key_row = row![].spacing(4);
        for (lbl, semi) in keys_map {
            let pitch = ((self.kb.octave as i16 + 1) * 12 + semi as i16).clamp(0, 127) as u8;
            let active = held.contains(&pitch) || self.active_ui_notes.contains(&pitch);
            let is_black = matches!(semi % 12, 1 | 3 | 6 | 8 | 10);
            let label = if active { format!("[{lbl}]") } else { lbl.to_string() };
            let b = button(text(label).size(12).color(if active {
                Color::BLACK
            } else if is_black {
                theme::ACCENT_AMBER
            } else {
                theme::TEXT_PRIMARY
            }))
            .on_press(if active {
                Message::KeyReleased(pitch)
            } else {
                Message::KeyPressed(pitch)
            })
            .width(Length::Fill);
            key_row = key_row.push(b);
        }

        let main_area = container(
            column![
                container(synth_col).padding(16).width(Length::Fill).style(theme::panel_style),
                space::vertical(),
                container(
                    column![
                        text("TYPING KEYBOARD — A..; white keys, W/E/T/Y/U/O/P black keys, Z/X octave, C/V velocity")
                            .size(11)
                            .color(theme::TEXT_MUTED),
                        key_row,
                    ]
                    .spacing(6),
                )
                .padding(12)
                .width(Length::Fill)
                .style(theme::panel_style),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .height(Length::Fill);

        let err_banner: Element<'_, Message> = if let Some(err) = &self.audio_error {
            container(text(format!("Audio error: {err}")).color(theme::ACCENT_RED))
                .padding(6)
                .into()
        } else {
            text("").size(1).into()
        };

        container(
            column![
                topbar,
                err_banner,
                row![inspector, main_area].spacing(10).padding(10).height(Length::Fill),
            ]
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| container::Style {
            background: Some(iced::Background::Color(theme::BG_ROOT)),
            text_color: Some(theme::TEXT_PRIMARY),
            ..Default::default()
        })
        .into()
    }
}

/// Automated PipeWire live-stream soak test (128 frames / 48 kHz) exercising playback,
/// note triggering, snapshot swapping, and retirement without needing a desktop GUI.
fn run_headless_soak(seconds: u64) -> Result<(), String> {
    let project = Project::new_starter();
    let tid = project.tracks[0].id;
    let snap = Arc::new(ArrangementSnapshot::compile(
        &project,
        DEFAULT_SR,
        &HashMap::new(),
        &HashMap::new(),
    ));
    let mut audio = AudioHost::start(DEFAULT_SR, DEFAULT_BUFFER, snap.clone())?;
    audio.send_transport(TransportCmd::Play);

    let start = Instant::now();
    let mut iter = 0u64;
    let mut max_peak = 0.0f32;
    let mut max_cpu = 0.0f32;
    let mut retired = 0usize;

    while start.elapsed() < Duration::from_secs(seconds) {
        if iter % 5 == 0 {
            let note = 48 + ((iter / 5) % 24) as u8;
            audio.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch: note, velocity: 90 });
        } else if iter % 5 == 3 {
            let note = 48 + (((iter - 3) / 5) % 24) as u8;
            audio.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch: note });
        }
        if iter % 50 == 0 {
            audio.send_snapshot(snap.clone());
        }
        if let Some(t) = audio.poll_telemetry() {
            max_peak = max_peak.max(t.master_peak_l).max(t.master_peak_r);
            max_cpu = max_cpu.max(t.cpu_load);
        }
        retired += audio.reclaim_retired();
        iter += 1;
        std::thread::sleep(Duration::from_millis(20));
    }
    audio.all_notes_off();
    std::thread::sleep(Duration::from_millis(50));
    retired += audio.reclaim_retired();

    let info = audio.info();
    println!(
        "headless soak ({seconds}s @ {}Hz/{}f): host={} policy={} prio={} nice={} xruns={} rt_warn={} max_cpu={:.1}% max_peak={:.3} retired={retired}",
        info.sample_rate,
        info.requested_buffer,
        info.host_name,
        info.rt_policy,
        info.rt_priority,
        info.nice,
        audio.xruns(),
        audio.non_rt_warnings(),
        max_cpu * 100.0,
        max_peak
    );
    if audio.xruns() > 0 {
        return Err(format!("Detected {} xruns during soak test", audio.xruns()));
    }
    Ok(())
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--headless-soak") {
        let secs = args.get(pos + 1).and_then(|s| s.parse().ok()).unwrap_or(5);
        if let Err(e) = run_headless_soak(secs) {
            eprintln!("Soak failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    iced::application(TaktApp::new, TaktApp::update, TaktApp::view)
        .title("Takt DAW")
        .subscription(TaktApp::subscription)
        .window_size(Size::new(1280.0, 760.0))
        .theme(Theme::Dark)
        .run()
}
