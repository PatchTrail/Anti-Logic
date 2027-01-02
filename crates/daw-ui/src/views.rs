//! Top-level Anti-Logic UI layout (`impl TaktApp` view composition).
//! Extracted from `main.rs` so state/update logic and UI layout stay cleanly separated.

use crate::templates::Template;
use super::*;
use iced::widget::column;

pub(crate) fn format_fx_param(val: f32, d: &daw_core::ParamDescriptor) -> String {
    if !d.enum_labels.is_empty() {
        let idx = (val.round() as usize).min(d.enum_labels.len() - 1);
        d.enum_labels[idx].to_string()
    } else if (d.max - d.min) <= 2.5 {
        format!("{val:.2}")
    } else {
        format!("{val:.1}")
    }
}

impl TaktApp {
    pub(crate) fn view(&self) -> Element<'_, Message> {
        let playhead_tick = self.tempo_map.samples_to_tick(self.playhead_samples, self.sample_rate);
        let bbt = playhead_tick.format_bbt(self.project.time_sig);
        let peak_max = self.peak_l.max(self.peak_r);

        // --- Logic Pro 3-Zone Top Control Bar ---
        let tour_hl = self.tour_state.highlight();
        let wide_bar = self.win_size.width >= 1240.0;
        let xwide_bar = self.win_size.width >= 1370.0;
        let proj_title: String = {
            let max_px = if wide_bar { 96.0 } else { 72.0 };
            let base = crate::timeline::truncate_canvas_text(&self.project.name, max_px, 11.0);
            if self.dirty { format!("{base} *") } else { base }
        };
        let left_controls = row![
            image(self.logo_handle.clone()).width(Length::Fixed(22.0)).height(Length::Fixed(22.0)),
            text("ANTI-LOGIC").size(13.5).color(theme::text_primary()).wrapping(iced::widget::text::Wrapping::None),
            text("/").size(12.5).color(theme::text_muted()),
            text(proj_title).size(12.5).color(theme::lcd_teal()).wrapping(iced::widget::text::Wrapping::None),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(20.0)).style(theme::divider_v_style),
            with_tooltip(
                button(text("File ▾").size(12.0).wrapping(iced::widget::text::Wrapping::None))
                    .style(theme::btn_tab(self.file_menu_open))
                    .padding([5, 8])
                    .on_press(Message::ToggleFileMenu),
                "New, Open, Recent, Save, Import & Export",
            ),
            with_tooltip(
                icon_btn(IconKind::Undo, theme::text_secondary(), Message::Undo, theme::btn_ghost, [5, 5]),
                "Undo last edit (Ctrl+Z)",
            ),
            with_tooltip(
                icon_btn(IconKind::Redo, theme::text_secondary(), Message::Redo, theme::btn_ghost, [5, 5]),
                "Redo edit (Ctrl+Shift+Z)",
            ),
            tour::highlight_box(
                tour_hl == tour::TourHighlight::PluginsAndPrefs,
                with_tooltip(
                    button(
                        row![
                            icon(IconKind::Plugin, 12.0, if self.scanned_plugins.is_empty() { theme::text_secondary() } else { theme::lcd_teal() }),
                            text(if self.plugin_scan_rx.is_some() && self.scanned_plugins.is_empty() {
                                "Scan...".to_string()
                            } else if self.scanned_plugins.is_empty() || !wide_bar {
                                "Plugins".to_string()
                            } else {
                                format!("Plugins ({})", self.scanned_plugins.len())
                            })
                            .size(12.0)
                            .wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(4)
                        .align_y(iced::Alignment::Center),
                    )
                    .style(if self.clap_browser_open { theme::btn_blue } else { theme::btn_control })
                    .padding([5, 7])
                    .on_press(Message::ToggleClapBrowser),
                    "Browse & load CLAP, VST3 & LV2 plugins",
                ),
            ),
        ]
        .spacing(3)
        .align_y(iced::Alignment::Center);

        let transport_cluster = row![
            with_tooltip(
                icon_btn(IconKind::Rewind, theme::text_primary(), Message::Rewind, theme::btn_control, [6, 7]),
                "Jump to start (Bar 1)",
            ),
            with_tooltip(
                icon_btn(IconKind::Stop, theme::text_primary(), Message::Stop, theme::btn_control, [6, 7]),
                "Stop playback & silence notes",
            ),
            tour::highlight_box(
                tour_hl == tour::TourHighlight::Play,
                with_tooltip(
                    icon_btn(
                        if self.playing { IconKind::Pause } else { IconKind::Play },
                        if self.playing { iced::Color::WHITE } else { theme::accent_green() },
                        Message::TogglePlay,
                        if self.playing { theme::btn_green } else { theme::btn_control },
                        [6, 9],
                    ),
                    "Play or Pause (Space)",
                ),
            ),
            with_tooltip(
                icon_btn(
                    IconKind::Record,
                    if self.recording { iced::Color::WHITE } else { theme::accent_red() },
                    Message::ToggleRecord,
                    if self.recording { theme::btn_red } else { theme::btn_control },
                    [6, 7],
                ),
                "Record live MIDI / Mic onto track",
            ),
            with_tooltip(
                icon_btn(
                    IconKind::Cycle,
                    if self.project.loop_enabled {
                        iced::Color::from_rgb(0.08, 0.07, 0.03)
                    } else {
                        theme::accent_yellow()
                    },
                    Message::ToggleLoop,
                    theme::btn_cycle(self.project.loop_enabled),
                    [6, 7],
                ),
                "Toggle yellow Cycle range (repeats whole song section)",
            ),
            with_tooltip(
                button(text(if self.metronome_on { "Click ON" } else { "Click" }).size(11.5).wrapping(iced::widget::text::Wrapping::None))
                    .style(theme::btn_tab(self.metronome_on))
                    .padding([5, 7])
                    .on_press(Message::ToggleMetronome),
                "Toggle metronome click",
            ),
        ]
        .spacing(2)
        .align_y(iced::Alignment::Center);

        let mut lcd_row = row![
            column![
                text("Position").size(11.0).color(theme::lcd_muted()),
                text(bbt).size(14.0).font(theme::FONT_NUMBERS).color(theme::lcd_text()),
            ]
            .width(Length::Fixed(74.0))
            .spacing(1)
            .align_x(iced::Alignment::Center),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(22.0)).style(theme::divider_v_style),
            column![
                text("BPM").size(11.0).color(theme::lcd_muted()),
                text_input("BPM", &self.bpm_draft)
                    .id(iced::widget::Id::new(TEXT_INPUT_IDS[0]))
                    .style(theme::lcd_input_style)
                    .font(theme::FONT_NUMBERS)
                    .on_input(Message::BpmInputChanged)
                    .on_submit(Message::BpmCommit)
                    .size(13.0)
                    .padding([1, 3])
                    .width(Length::Fixed(52.0)),
            ]
            .width(Length::Fixed(54.0))
            .spacing(1)
            .align_x(iced::Alignment::Center),
            column![
                text("Time").size(11.0).color(theme::lcd_muted()),
                with_tooltip(
                    button(
                        text(format!("{}/{}", self.project.time_sig.0, self.project.time_sig.1))
                            .size(13.0)
                            .font(theme::FONT_NUMBERS)
                            .color(theme::lcd_teal()),
                    )
                    .style(theme::btn_ghost)
                    .padding([0, 2])
                    .on_press(Message::CycleTimeSig),
                    "Click to cycle time signature",
                ),
            ]
            .width(Length::Fixed(34.0))
            .spacing(1)
            .align_x(iced::Alignment::Center),
        ]
        .spacing(5)
        .align_y(iced::Alignment::Center);

        if xwide_bar {
            lcd_row = lcd_row
                .push(container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(22.0)).style(theme::divider_v_style))
                .push(
                    column![
                        text("CPU / Drops").size(11.0).color(theme::lcd_muted()),
                        text(format!("{:4.1}% | {:<2}", self.cpu_load * 100.0, self.xruns))
                            .size(11.5)
                            .font(theme::FONT_NUMBERS)
                            .color(if self.xruns > 0 { theme::accent_red() } else { theme::lcd_text() }),
                    ]
                    .width(Length::Fixed(84.0))
                    .spacing(1)
                    .align_x(iced::Alignment::Center),
                );
        }
        if wide_bar {
            lcd_row = lcd_row
                .push(container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(22.0)).style(theme::divider_v_style))
                .push(
                    column![
                        text("Note").size(11.0).color(theme::lcd_muted()),
                        text(&self.last_note_label)
                            .size(11.5)
                            .font(theme::FONT_NUMBERS)
                            .wrapping(iced::widget::text::Wrapping::None)
                            .color(theme::lcd_teal()),
                    ]
                    .width(Length::Fixed(86.0))
                    .height(Length::Fixed(28.0))
                    .spacing(1)
                    .clip(true)
                    .align_x(iced::Alignment::Center),
                );
        }

        let lcd = container(lcd_row)
            .padding([3, 7])
            .style(theme::lcd_style);

        let right_controls = row![
            tour::highlight_box(
                tour_hl == tour::TourHighlight::LoopRecAndKeys,
                with_tooltip(
                    icon_label_btn(
                        IconKind::Cycle,
                        "Looper",
                        if self.looper_open { iced::Color::WHITE } else { theme::accent_yellow() },
                        Message::ToggleLooperBar,
                        theme::btn_tab(self.looper_open),
                    ),
                    "Show/hide live Looper overdub bar (R)",
                ),
            ),
            with_tooltip(
                icon_label_btn(
                    IconKind::SoundFontKeys,
                    "Typing",
                    if self.keys_strip_open { iced::Color::WHITE } else { theme::text_secondary() },
                    Message::ToggleKeysStrip,
                    theme::btn_tab(self.keys_strip_open),
                ),
                if self.keys_strip_open { "Typing is on: letter keys play notes. Click to turn it off" } else { "Play notes with the letter keys" },
            ),
            with_tooltip(
                icon_btn(IconKind::Panic, theme::accent_amber(), Message::Panic, theme::btn_control, [5, 6]),
                "Panic: immediately silence all stuck notes",
            ),
            tour::highlight_box(
                tour_hl == tour::TourHighlight::PluginsAndPrefs,
                with_tooltip(
                    button(text("Prefs").size(12.0).wrapping(iced::widget::text::Wrapping::None))
                        .style(theme::btn_tab(self.settings_open))
                        .padding([5, 7])
                        .on_press(Message::ToggleSettings),
                    "Audio, folders, hotkeys & appearance settings",
                ),
            ),
            with_tooltip(
                icon_label_btn(
                    IconKind::Help,
                    "?",
                    if self.manual_open { iced::Color::WHITE } else { theme::lcd_teal() },
                    Message::ToggleManual,
                    if self.manual_open { theme::btn_blue } else { theme::btn_control },
                ),
                "Open User Manual & replay Guided Tour",
            ),
            with_tooltip(
                icon_btn(
                    IconKind::Drawer,
                    if self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized) {
                        iced::Color::WHITE
                    } else {
                        theme::text_secondary()
                    },
                    Message::ToggleInspector,
                    theme::btn_tab(self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized)),
                    [5, 6],
                ),
                "Show/hide left Track Inspector panel",
            ),
        ]
        .spacing(3)
        .align_y(iced::Alignment::Center);

        let topbar = container(
            row![
                left_controls,
                space::horizontal(),
                transport_cluster,
                lcd,
                space::horizontal(),
                right_controls,
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center),
        )
        .padding([5, 8])
        .width(Length::Fill)
        .style(theme::topbar_style);

        // --- Left Inspector Channel Strip ---
        let sel_track = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .or_else(|| self.project.tracks.first());

        let mut track_list = column![].spacing(3);
        for t in &self.project.tracks {
            let active = self.selected_track == Some(t.id);
            let col = theme::track_color(t.color_index);
            let label = crate::timeline::truncate_canvas_text(&t.name, (self.inspector_w - 64.0).max(80.0), 11.0);
            track_list = track_list.push(
                button(
                    row![
                        icon(track_icon_kind(t), 12.0, col),
                        text(label).size(12.5),
                    ]
                    .spacing(6)
                    .align_y(iced::Alignment::Center),
                )
                .style(theme::btn_track(active, col))
                .padding([5, 8])
                .on_press(Message::SelectTrack(t.id))
                .width(Length::Fill),
            );
        }

        let mut add_opts = vec![
            TrackAddChoice::Synth,
            TrackAddChoice::AcousticDrums,
            TrackAddChoice::ElectronicDrums,
            TrackAddChoice::SoundFont,
            TrackAddChoice::AudioTrack,
        ];
        let mut inst_opts = vec![
            InstrumentChoice::Synth,
            InstrumentChoice::AcousticDrums,
            InstrumentChoice::ElectronicDrums,
            InstrumentChoice::SoundFont,
            InstrumentChoice::AudioOnly,
        ];
        for p in &self.scanned_plugins {
            if p.is_instrument {
                let cc = ClapChoice { id: p.id.clone(), name: p.name.clone() };
                add_opts.push(TrackAddChoice::Clap(cc.clone()));
                inst_opts.push(InstrumentChoice::Clap(cc));
            }
        }

        let insp_is_undocked = matches!(self.inspector_mode, PanelMode::Undocked { .. });
        let insp_header: Element<'_, Message> = if insp_is_undocked {
            row![
                mouse_area(
                    row![
                        icon(IconKind::Drawer, 11.0, theme::lcd_teal()),
                        text("Tracks (drag to move)").size(11.0).color(theme::text_primary()),
                        space::horizontal(),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .on_press(Message::BeginDrag(DragHandle::FloatMove(PanelId::Inspector)))
                .interaction(mouse::Interaction::Grab),
                icon_btn(IconKind::Minimize, theme::text_secondary(), Message::SetPanelMode(PanelId::Inspector, PanelMode::Minimized), theme::btn_ghost, [2, 4]),
                icon_btn(IconKind::Redock, theme::lcd_teal(), Message::RedockPanel(PanelId::Inspector), theme::btn_ghost, [2, 4]),
            ]
            .spacing(2)
            .align_y(iced::Alignment::Center)
            .into()
        } else {
            row![
                text("Tracks").size(11.0).color(theme::text_muted()),
                space::horizontal(),
                icon_btn(
                    IconKind::Undock,
                    theme::text_secondary(),
                    Message::SetPanelMode(PanelId::Inspector, PanelMode::Undocked { x: 24.0, y: 74.0, w: self.inspector_w.max(260.0), h: 560.0 }),
                    theme::btn_ghost,
                    [2, 4],
                ),
                icon_btn(
                    IconKind::Minimize,
                    theme::text_secondary(),
                    Message::SetPanelMode(PanelId::Inspector, PanelMode::Minimized),
                    theme::btn_ghost,
                    [2, 4],
                ),
            ]
            .spacing(2)
            .align_y(iced::Alignment::Center)
            .into()
        };

        let mut inspector_col = column![
            insp_header,
            pick_list(add_opts, None::<TrackAddChoice>, Message::AddTrackByChoice)
                .style(theme::pick_list_style)
                .menu_style(theme::menu_style)
                .text_size(12.5)
                .placeholder("+ Add Track...")
                .width(Length::Fill),
            scrollable(track_list).style(theme::scrollable_style).height(Length::Fixed(186.0)),
            container(space::vertical().height(1)).width(Length::Fill).height(Length::Fixed(1.0)).style(theme::divider_v_style),
            text("Selected Track").size(11.0).color(theme::text_muted()),
        ]
        .spacing(5);

        if let Some(t) = sel_track {
            let tid = t.id;
            let accent = theme::track_color(t.color_index);
            let cur_inst = self.current_instrument_choice(t);
            let inst_label = t.instrument.as_ref().map(|d| d.display_name()).unwrap_or_else(|| "Audio".into());
            inspector_col = inspector_col
                .push(
                    text_input("Track name", &self.track_name_draft)
                        .id(iced::widget::Id::new(TEXT_INPUT_IDS[1]))
                        .style(theme::text_input_style)
                        .on_input(Message::TrackNameChanged)
                        .on_submit(Message::TrackNameCommit)
                        .size(13.5)
                        .padding([4, 7]),
                )
                .push(
                    column![
                        text("Instrument").size(10.5).color(theme::text_muted()),
                        pick_list(inst_opts, Some(cur_inst), Message::SwitchTrackInstrument)
                            .style(theme::pick_list_style)
                            .menu_style(theme::menu_style)
                            .text_size(12.5)
                            .width(Length::Fill),
                        row![
                        text(format!(
                            "{} · {} clip(s){}{}",
                            inst_label,
                            t.clips.len(),
                            if t.clips.iter().any(|c| c.loop_enabled()) { " · LOOP" } else { "" },
                            if t.locked { " · LOCKED" } else { "" }
                        ))
                            .size(11.0)
                            .color(theme::text_muted()),
                            space::horizontal(),
                        with_tooltip(
                            button(text("Freeze").size(11.0))
                                .style(theme::btn_tab(self.is_track_frozen(tid)))
                                .padding([2, 6])
                                .on_press(Message::ToggleFreeze(tid)),
                            "Play this track from a recording to save processing power",
                        ),
                        ]
                        .align_y(iced::Alignment::Center),
                    ]
                    .spacing(3),
                )
                .push(
                    row![
                        with_tooltip(
                            button(text("M").size(12.5))
                                .style(theme::btn_mute(t.strip.muted))
                                .padding([4, 10])
                                .on_press(Message::ToggleMute(tid)),
                            "Mute track (F1–F9)",
                        ),
                        with_tooltip(
                            button(text("S").size(12.5))
                                .style(theme::btn_solo(t.solo))
                                .padding([4, 10])
                                .on_press(Message::ToggleSolo(tid)),
                            "Solo track",
                        ),
                        with_tooltip(
                            button(
                                row![
                                    icon(
                                        IconKind::Mic,
                                        11.0,
                                        if self.mic_armed { iced::Color::WHITE } else { theme::accent_red() }
                                    ),
                                    text("Mic").size(11.0),
                                ]
                                .spacing(3)
                                .align_y(iced::Alignment::Center),
                            )
                            .style(if self.mic_armed { theme::btn_red } else { theme::btn_control })
                            .padding([4, 7])
                            .on_press(Message::ToggleMicArm),
                            "Arm microphone input (creates Audio track if needed)",
                        ),
                        space::horizontal(),
                        tour::highlight_box(
                            tour_hl == tour::TourHighlight::DuplicateTrack,
                            with_tooltip(
                                icon_btn(
                                    IconKind::Copy,
                                    theme::text_secondary(),
                                    Message::DuplicateTrack(tid),
                                    theme::btn_neutral,
                                    [4, 6],
                                ),
                                "Duplicate track with instrument, clips & FX (Ctrl+D)",
                            ),
                        ),
                        tour::highlight_box(
                            tour_hl == tour::TourHighlight::LockAndDrums,
                            with_tooltip(
                                icon_btn(
                                    if t.locked { IconKind::Lock } else { IconKind::Unlock },
                                    if t.locked { iced::Color::from_rgb(0.10, 0.07, 0.02) } else { theme::text_secondary() },
                                    Message::ToggleTrackLock(tid),
                                    if t.locked { theme::btn_yellow } else { theme::btn_neutral },
                                    [4, 6],
                                ),
                                if t.locked { "Unlock track for editing (Alt+L)" } else { "Lock track to prevent edits/deletes (Alt+L)" },
                            ),
                        ),
                        with_tooltip(
                            icon_btn(
                                IconKind::Trash,
                                if t.locked { theme::text_muted() } else { theme::text_secondary() },
                                Message::DeleteTrack(tid),
                                theme::btn_neutral,
                                [4, 6],
                            ),
                            if t.locked { "Track locked — unlock first to delete" } else { "Delete selected track" },
                        ),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .push(
                    container(
                        column![
                            row![
                                text("Volume").size(10.5).color(theme::text_muted()),
                                space::horizontal(),
                                text(format!("{:+.1} dB", t.strip.gain_db)).size(12.0).color(theme::lcd_teal()),
                            ],
                            slider(-48.0..=6.0, t.strip.gain_db, Message::TrackGainChanged)
                                .step(0.5_f32)
                                .style(theme::fader_style),
                            row![
                                text("Pan (left / right)").size(10.5).color(theme::text_muted()),
                                space::horizontal(),
                                text(format!("{:+.2}", t.strip.pan)).size(12.0).color(theme::text_secondary()),
                            ],
                            slider(-1.0..=1.0, t.strip.pan, Message::TrackPanChanged)
                                .step(0.01_f32)
                                .style(theme::slider_style(accent)),
                        ]
                        .spacing(4),
                    )
                    .padding(8)
                    .style(theme::card_style),
                );
        }
        let (loudness_text, loudness_color) = loudness_hint(self.lufs, self.true_peak);
        inspector_col = inspector_col
            .push(space::vertical())
            .push(
                container(
                    column![
                        row![
                            text("Master Output").size(11.0).color(theme::text_muted()),
                            space::horizontal(),
                            text(peak_db_label(peak_max))
                                .size(11.5)
                                .color(if peak_max > 0.95 {
                                    theme::accent_red()
                                } else if peak_max > 0.72 {
                                    theme::accent_yellow()
                                } else {
                                    theme::lcd_teal()
                                }),
                        ],
                        Canvas::new(MeterProgram {
                            peak_l: self.peak_l,
                            peak_r: self.peak_r,
                        })
                        .width(Length::Fill)
                        .height(Length::Fixed(24.0)),
                        row![
                            text("Song loudness").size(11.0).color(theme::text_secondary()),
                            space::horizontal(),
                            text(if self.lufs <= daw_engine::SILENCE_LUFS {
                                "--".to_string()
                            } else {
                                format!("{:.1} LUFS", self.lufs)
                            })
                            .size(11.5)
                            .color(theme::lcd_teal()),
                        ],
                        text(loudness_text).size(10.5).color(loudness_color),
                    ]
                    .spacing(3),
                )
                .padding(7)
                .style(theme::well_style),
            )
            .push(
                row![
                    text(&self.status_line).size(11.0).color(theme::text_muted()).width(Length::Fill),
                    text(concat!("v", env!("CARGO_PKG_VERSION"))).size(11.0).color(theme::text_secondary()),
                ]
                .spacing(6),
            );

        let mut inspector_inner = Some(
            container(inspector_col)
                .padding(9)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::panel_style),
        );

        // --- Center Tracks Timeline Area (with Adobe Audition-style Overview Minimap!) ---
        let total_beats = self
            .project
            .end_tick(&self.tempo_map, self.sample_rate)
            .as_beats_f64()
            .max(16.0) as f32;
        let vis_beats = self.timeline_visible_beats();

        let overview_canvas = Canvas::new(TimelineOverviewCanvas {
            project: &self.project,
            tempo_map: &self.tempo_map,
            sample_rate: self.sample_rate,
            playhead_tick,
            scroll_x_beats: self.scroll_x_beats,
            visible_beats: vis_beats,
            total_beats,
        })
        .width(Length::Fill)
        .height(Length::Fixed(32.0));

        let live_rec_preview = if self.mic_rec_active {
            self.mic_rec_target_track.map(|track_id| crate::timeline::LiveRecordingPreview {
                track_id,
                start_tick: self.mic_rec_start_tick,
                end_tick: playhead_tick,
                bins: &self.mic_live_bins,
            })
        } else {
            None
        };
        let timeline_canvas = Canvas::new(TimelineCanvas {
            project: &self.project,
            tempo_map: &self.tempo_map,
            sample_rate: self.sample_rate,
            playhead_tick,
            recording: self.recording,
            selected_track: self.selected_track,
            armed_tracks: &self.armed_tracks,
            selected_clip: self.selected_clip,
            modifiers: self.kb_modifiers,
            scroll_x_beats: self.scroll_x_beats,
            scroll_y_px: self.scroll_y_px,
            px_per_beat: self.px_per_beat,
            grid_cache: &self.grid_cache,
            clips_cache: &self.clips_cache,
            peaks: &self.peaks,
            live_rec_preview,
            tour_highlight_loop: tour_hl == tour::TourHighlight::TimelineLoopClip,
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let tl_portion = ((self.drawer_ratio * 1000.0).round() as u16).clamp(250, 820);
        let ed_portion = 1000u16.saturating_sub(tl_portion).max(180);
        let editor_docked = self.drawer_open && matches!(self.editor_mode, PanelMode::Docked);

        let mic_hot = self.mic_armed || self.mic_rec_active;
        let mic_open = self.mic_bar_open;
        let mut tl_col = column![
            row![
                text(crate::timeline::truncate_canvas_text(&self.project.name, 120.0, 11.0))
                    .size(12.5)
                    .color(theme::text_primary())
                    .wrapping(iced::widget::text::Wrapping::None),
                space::horizontal(),
                with_tooltip(
                    button(
                        row![
                            icon(
                                IconKind::Mic,
                                11.0,
                                if self.mic_armed || self.mic_rec_active {
                                    iced::Color::WHITE
                                } else {
                                    theme::accent_red()
                                }
                            ),
                            text(if self.mic_rec_active { "REC" } else { "Mic" }).size(11.5).wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(3)
                        .align_y(iced::Alignment::Center),
                    )
                    .style(move |th, st| {
                        if mic_hot {
                            theme::btn_red(th, st)
                        } else {
                            theme::btn_tab(mic_open)(th, st)
                        }
                    })
                    .padding([3, 6])
                    .on_press(Message::ToggleMicBar),
                    "Show/hide microphone recording bar",
                ),
                with_tooltip(
                    button(text("+Chords").size(11.5).wrapping(iced::widget::text::Wrapping::None))
                        .style(theme::btn_blue)
                        .padding([3, 7])
                        .on_press(Message::InsertChordProgression(self.chord_mood)),
                    "Generate a 3-track chord progression using the chosen mood preset",
                ),
                with_tooltip(
                    pick_list(
                        chords::ChordMoodPreset::ALL,
                        Some(self.chord_mood),
                        Message::SelectChordMood,
                    )
                    .style(theme::pick_list_style)
                    .menu_style(theme::menu_style)
                    .text_size(11.0)
                    .width(Length::Fixed(178.0)),
                    "Chord progression mood preset (does not change project key)",
                ),
                with_tooltip(
                    button(text("Follow").size(11.5).wrapping(iced::widget::text::Wrapping::None))
                        .style(theme::btn_tab(self.timeline_follow_playhead))
                        .padding([3, 7])
                        .on_press(Message::ToggleTimelineFollow),
                    "Auto-scroll timeline with playhead",
                ),
                with_tooltip(
                    button(text("Del Clip").size(11.5).wrapping(iced::widget::text::Wrapping::None))
                        .style(theme::btn_control)
                        .padding([3, 7])
                        .on_press(Message::DeleteSelectedClip),
                    "Delete selected clip (Delete)",
                ),
                with_tooltip(
                    button(text("Fit").size(11.5).wrapping(iced::widget::text::Wrapping::None))
                        .style(theme::btn_control)
                        .padding([3, 7])
                        .on_press(Message::FitTimeline),
                    "Fit full song horizontally in view",
                ),
                with_tooltip(
                    icon_btn(IconKind::ZoomOut, theme::text_secondary(), Message::ZoomOut, theme::btn_ghost, [3, 5]),
                    "Zoom out timeline (Ctrl+Wheel)",
                ),
                with_tooltip(
                    icon_btn(IconKind::ZoomIn, theme::text_secondary(), Message::ZoomIn, theme::btn_ghost, [3, 5]),
                    "Zoom in timeline (Ctrl+Wheel)",
                ),
                with_tooltip(
                    button(
                        row![
                            icon(
                                IconKind::Drawer,
                                12.0,
                                if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) { iced::Color::WHITE } else { theme::text_secondary() },
                            ),
                            text(if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) { "Hide Editor" } else { "Editor" })
                                .size(12.0)
                                .wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(4)
                        .align_y(iced::Alignment::Center),
                    )
                    .style(theme::btn_tab(self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized)))
                    .padding([4, 8])
                    .on_press(Message::ToggleDrawer),
                    "Show/hide bottom Piano Roll, Automation & FX editor",
                ),
            ]
            .spacing(4)
            .align_y(iced::Alignment::Center),
        ]
        .spacing(5);
        if !self.missing_assets.is_empty() {
            tl_col = tl_col.push(
                container(
                    row![
                        text(format!(
                            "Missing asset(s): {} — project layout & clips preserved safely.",
                            self.missing_assets.join(", ")
                        ))
                        .size(11.5)
                        .color(theme::accent_yellow()),
                        space::horizontal(),
                        button(text("Dismiss").size(11.0))
                            .style(theme::btn_neutral)
                            .padding([2, 7])
                            .on_press(Message::DismissMissingAssets),
                    ]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
                )
                .padding([4, 8])
                .width(Length::Fill)
                .style(theme::card_style),
            );
        }
        tl_col = tl_col
            .push(Element::from(overview_canvas).map(Message::Timeline))
            .push(Element::from(timeline_canvas).map(Message::Timeline));

        let timeline_box = container(tl_col)
        .padding(7)
        .width(Length::Fill)
        .height(if editor_docked { Length::FillPortion(tl_portion) } else { Length::Fill })
        .style(theme::panel_style);

        // --- Bottom Editor Dock / Floating Panel Builder ---
        let mut center_col = column![timeline_box].spacing(0).height(Length::Fill);

        let build_editor_panel = |is_float: bool| -> Element<'_, Message> {
            let mut tab_bar = row![
                icon_label_btn(
                    IconKind::PianoRoll,
                    "Piano Roll",
                    if self.drawer_tab == DrawerTab::PianoRoll { iced::Color::WHITE } else { theme::text_secondary() },
                    Message::SelectDrawerTab(DrawerTab::PianoRoll),
                    theme::btn_tab(self.drawer_tab == DrawerTab::PianoRoll),
                ),
                icon_label_btn(
                    IconKind::Automation,
                    "Automation",
                    if self.drawer_tab == DrawerTab::Automation { iced::Color::WHITE } else { theme::text_secondary() },
                    Message::SelectDrawerTab(DrawerTab::Automation),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Automation),
                ),
                icon_label_btn(
                    IconKind::SmartControls,
                    "Instrument & FX",
                    if self.drawer_tab == DrawerTab::Instrument { iced::Color::WHITE } else { theme::text_secondary() },
                    Message::SelectDrawerTab(DrawerTab::Instrument),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Instrument),
                ),
                icon_label_btn(
                    IconKind::Mixer,
                    "Mixer",
                    if self.drawer_tab == DrawerTab::Mixer { iced::Color::WHITE } else { theme::text_secondary() },
                    Message::SelectDrawerTab(DrawerTab::Mixer),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Mixer),
                ),
                space::horizontal(),
            ]
            .spacing(5)
            .align_y(iced::Alignment::Center);

            if is_float {
                tab_bar = tab_bar.push(
                    mouse_area(text("⠿ Drag").size(11.5).color(theme::lcd_teal()))
                        .on_press(Message::BeginDrag(DragHandle::FloatMove(PanelId::Editor)))
                        .interaction(mouse::Interaction::Grab),
                );
            }

            if self.drawer_tab == DrawerTab::PianoRoll {
                let is_drums = sel_track.is_some_and(|t| {
                    matches!(
                        t.instrument.as_ref().map(|d| &d.kind),
                        Some(DeviceKind::DrumSampler { .. })
                    )
                });
                if !is_drums {
                    tab_bar = tab_bar
                        .push(with_tooltip(
                            icon_btn(IconKind::ChevronDown, theme::text_secondary(), Message::PianoOctDown, theme::btn_control, [4, 6]),
                            "Scroll piano roll down one octave",
                        ))
                        .push(with_tooltip(
                            icon_btn(IconKind::ChevronUp, theme::text_secondary(), Message::PianoOctUp, theme::btn_control, [4, 6]),
                            "Scroll piano roll up one octave",
                        ));
                }
                tab_bar = tab_bar
                    .push(with_tooltip(
                        button(text("Follow").size(11.5).wrapping(iced::widget::text::Wrapping::None))
                            .style(theme::btn_tab(self.piano_follow_playhead))
                            .padding([4, 7])
                            .on_press(Message::TogglePianoFollow),
                        "Auto-scroll Piano Roll with playhead",
                    ))
                    .push(with_tooltip(
                        button(text("-").size(12.0)).style(theme::btn_control).padding([4, 7]).on_press(Message::PianoZoomOut),
                        "Zoom out Piano Roll (Ctrl+Wheel)",
                    ))
                    .push(with_tooltip(
                        button(text("+").size(12.0)).style(theme::btn_control).padding([4, 7]).on_press(Message::PianoZoomIn),
                        "Zoom in Piano Roll (Ctrl+Wheel)",
                    ))
                    .push(with_tooltip(
                        button(text("Fit").size(11.5)).style(theme::btn_control).padding([4, 7]).on_press(Message::PianoZoomFit),
                        "Fit all notes inside Piano Roll",
                    ));
            }
            if is_float {
                tab_bar = tab_bar
                    .push(with_tooltip(
                        icon_btn(IconKind::Minimize, theme::text_secondary(), Message::SetPanelMode(PanelId::Editor, PanelMode::Minimized), theme::btn_ghost, [3, 5]),
                        "Minimize editor panel",
                    ))
                    .push(with_tooltip(
                        icon_btn(IconKind::Redock, theme::lcd_teal(), Message::RedockPanel(PanelId::Editor), theme::btn_ghost, [3, 5]),
                        "Redock editor into main window",
                    ));
            } else {
                tab_bar = tab_bar
                    .push(with_tooltip(
                        icon_btn(IconKind::Undock, theme::text_secondary(), Message::SetPanelMode(PanelId::Editor, PanelMode::Undocked { x: 260.0, y: 310.0, w: 960.0, h: 420.0 }), theme::btn_ghost, [3, 5]),
                        "Pop editor out as floating panel",
                    ))
                    .push(with_tooltip(
                        icon_btn(IconKind::Minimize, theme::text_secondary(), Message::SetPanelMode(PanelId::Editor, PanelMode::Minimized), theme::btn_ghost, [3, 5]),
                        "Minimize editor panel",
                    ));
            }

            let helper_bar: Element<'_, Message> = if self.drawer_tab == DrawerTab::PianoRoll {
                let sel_count = self.selected_notes.len();
                let iso_label = if sel_count > 0 {
                    format!("Solo Sel ({sel_count})")
                } else {
                    "Solo Sel".into()
                };
                let mute_label = if sel_count > 1 { format!("Mute ({sel_count})") } else { "Mute Note".into() };
                let del_label = if sel_count > 1 { format!("Del ({sel_count})") } else { "Del Note".into() };
                let iso_on = self.piano_isolate_notes && sel_count > 0;
                let drum_kits = self.selected_track.and_then(|tid| {
                    let t = self.project.tracks.iter().find(|t| t.id == tid)?;
                    let DeviceKind::DrumSampler { kit_id, kit_b_id, .. } = &t.instrument.as_ref()?.kind else {
                        return None;
                    };
                    let ka = if kit_id.is_empty() { "acoustic" } else { kit_id.as_str() };
                    let kb = if kit_b_id.is_empty() {
                        if ka == "electronic" { "acoustic" } else { "electronic" }
                    } else {
                        kit_b_id.as_str()
                    };
                    Some((ka.to_string(), kb.to_string()))
                });
                let mut hbar = row![].spacing(5).align_y(iced::Alignment::Center);
                if let Some((cur_a_id, cur_b_id)) = drum_kits {
                    let all_kits = kit_library::discover_drum_kits();
                    let cur_a = all_kits.iter().find(|k| k.id == cur_a_id).cloned();
                    let cur_b = all_kits.iter().find(|k| k.id == cur_b_id).cloned();
                    hbar = hbar
                        .push(text("A:").size(11.0).color(theme::text_muted()))
                        .push(with_tooltip(
                            pick_list(all_kits.clone(), cur_a, |k| Message::SelectDrumBankKit {
                                bank_b: false,
                                kit_id: k.id,
                            })
                            .style(theme::pick_list_style)
                            .menu_style(theme::menu_style)
                            .text_size(11.0)
                            .width(Length::Fixed(156.0)),
                            "Bank A drum kit (MIDI 36–51 / number row)",
                        ))
                        .push(text("B:").size(11.0).color(theme::text_muted()))
                        .push(with_tooltip(
                            pick_list(all_kits, cur_b, |k| Message::SelectDrumBankKit {
                                bank_b: true,
                                kit_id: k.id,
                            })
                            .style(theme::pick_list_style)
                            .menu_style(theme::menu_style)
                            .text_size(11.0)
                            .width(Length::Fixed(156.0)),
                            "Bank B drum kit (MIDI 52–67 / press 9 or split numpad mode)",
                        ));
                } else {
                    hbar = hbar.push(
                        text("Click add · Drag move · Shift+drag select · Alt+drag mute · Ctrl+wheel zoom")
                            .size(11.0)
                            .color(theme::text_muted()),
                    );
                }
                hbar.push(space::horizontal())
                    .push(with_tooltip(
                        button(text(iso_label).size(11.5).wrapping(iced::widget::text::Wrapping::None))
                            .style(theme::btn_cycle(iso_on))
                            .padding([3, 7])
                            .on_press(Message::ToggleIsolateNotes),
                        "Temporarily mute unselected notes (Ctrl+I)",
                    ))
                    .push(with_tooltip(
                        button(text(mute_label).size(11.5).wrapping(iced::widget::text::Wrapping::None))
                            .style(theme::btn_neutral)
                            .padding([3, 7])
                            .on_press(Message::ToggleSelectedNoteMute),
                        "Mute/unmute selected note(s)",
                    ))
                    .push(with_tooltip(
                        button(text(del_label).size(11.5).wrapping(iced::widget::text::Wrapping::None))
                            .style(theme::btn_neutral)
                            .padding([3, 7])
                            .on_press(Message::DeleteSelectedNote),
                        "Delete selected note(s) (Delete)",
                    ))
                    .into()
            } else {
                row![
                    text(match self.drawer_tab {
                        DrawerTab::Automation => "Click = add node · Drag = reshape curve · Right-click = delete node",
                        DrawerTab::Mixer => "Balance all tracks in one place. Reverb and Delay are shared, so the song sounds like one room",
                        _ => "Edit instrument params, SoundFont presets, or insert/toggle FX",
                    })
                    .size(11.0)
                    .color(theme::text_muted()),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center)
                .into()
            };

            let drawer_body: Element<'_, Message> = match self.drawer_tab {
                DrawerTab::PianoRoll => {
                    if let Some(tid) = self.selected_track
                        && let Some(track) = self.project.tracks.iter().find(|t| t.id == tid)
                        && let Some(cid) = self.selected_clip
                        && let Some(clip) = track.clips.iter().find(|c| c.id() == cid)
                        && matches!(clip, Clip::Midi { .. })
                    {
                        let drum_pads = match track.instrument.as_ref().map(|d| &d.kind) {
                            Some(DeviceKind::DrumSampler { pads, pads_b, .. }) => {
                                Some(if self.drum_active_bank_b { pads_b } else { pads }.as_slice())
                            }
                            _ => None,
                        };
                        let (lo, hi) = if drum_pads.is_some() {
                            if self.drum_active_bank_b { (52, 67) } else { (36, 51) }
                        } else {
                            let span = self.piano_pitch_span.clamp(12, 60);
                            (self.piano_low_pitch, (self.piano_low_pitch + span - 1).min(108))
                        };
                        let held_pitches = self.kb.held_pitches();
                        Element::from(
                            Canvas::new(PianoRollCanvas {
                                track_id: tid,
                                clip,
                                selected_notes: &self.selected_notes,
                                isolate_notes: self.piano_isolate_notes,
                                playhead_tick,
                                recording: self.recording,
                                modifiers: self.kb_modifiers,
                                scroll_x_beats: self.piano_scroll_x_beats,
                                px_per_beat: self.piano_px_per_beat,
                                time_sig: self.project.time_sig,
                                accent: theme::track_color(track.color_index),
                                low_pitch: lo,
                                high_pitch: hi,
                                drum_pads,
                                active_pitches: held_pitches,
                            })
                            .width(Length::Fill)
                            .height(Length::Fill),
                        )
                        .map(Message::PianoRoll)
                    } else if let Some(tid) = self.selected_track
                        && let Some(track) = self.project.tracks.iter().find(|t| t.id == tid)
                        && let Some(cid) = self.selected_clip
                        && let Some(clip) = track.clips.iter().find(|c| c.id() == cid)
                        && let Clip::Audio {
                            asset,
                            source_offset,
                            source_length,
                            gain_db,
                            reversed,
                            start,
                            ..
                        } = clip
                    {
                        let total_frames = self
                            .audio_assets
                            .get(asset)
                            .map(|b| b.len() as u64)
                            .unwrap_or(source_offset.saturating_add(*source_length))
                            .max(1);
                        let clip_len_ticks = self.clip_duration_ticks(clip).0.max(1) as f32;
                        let fi_frac = (clip.fade_in_ticks().0.max(0) as f32 / clip_len_ticks).clamp(0.0, 1.0);
                        let fo_frac = (clip.fade_out_ticks().0.max(0) as f32 / clip_len_ticks).clamp(0.0, 1.0);
                        let s0 = self.tempo_map.tick_to_samples(*start, self.sample_rate);
                        let s1 = s0.saturating_add(*source_length);
                        let ph_frac = (self.playhead_samples >= s0 && self.playhead_samples <= s1)
                            .then(|| (self.playhead_samples - s0) as f32 / (*source_length).max(1) as f32);
                        let cname = if clip.name().is_empty() {
                            "Audio Clip".to_string()
                        } else {
                            clip.name().chars().take(28).collect()
                        };
                        let wave_bar = row![
                            text("Waveform").size(11.5).color(theme::lcd_teal()),
                            text(cname).size(12.5).color(theme::text_primary()),
                            container(space::horizontal().width(1))
                                .width(Length::Fixed(1.0))
                                .height(Length::Fixed(16.0))
                                .style(theme::divider_v_style),
                            text("Gain").size(12.0).color(theme::text_muted()),
                            with_tooltip(
                                button(text(format!("{gain_db:+.1} dB")).size(11.5))
                                    .style(theme::btn_neutral)
                                    .padding([2, 7])
                                    .on_press(Message::ResetClipGainFor(tid, cid)),
                                "Click to reset clip gain to 0.0 dB (or drag yellow line directly)",
                            ),
                            with_tooltip(
                                button(text(if *reversed { "Reversed" } else { "Reverse" }).size(12.0))
                                    .style(if *reversed { theme::btn_blue } else { theme::btn_control })
                                    .padding([3, 9])
                                    .on_press(Message::ToggleClipReverse(tid, cid)),
                                "Play this audio clip backwards non-destructively (original WAV unchanged)",
                            ),
                            with_tooltip(
                                button(text("Normalize (as loud as possible)").size(12.0))
                                    .style(theme::btn_control)
                                    .padding([3, 9])
                                    .on_press(Message::NormalizeClip(tid, cid)),
                                "Set clip gain so its loudest peak inside the trimmed window hits -1.0 dBFS",
                            ),
                            button(text("Clip Auto").size(12.0))
                                .style(theme::btn_control)
                                .padding([3, 9])
                                .on_press(Message::OpenClipAutomation(tid, cid)),
                            with_tooltip(
                                button(
                                    text(if self.clip_preview_raw { "Previewing Clip" } else { "Preview Clip" })
                                        .size(12.0),
                                )
                                .style(if self.clip_preview_raw { theme::btn_yellow } else { theme::btn_control })
                                .padding([3, 9])
                                .on_press(Message::ToggleClipPreviewRaw),
                                "Hear only this clip with its own edits — track volume, pan, automation & FX bypassed",
                            ),
                        ]
                        .spacing(6)
                        .align_y(iced::Alignment::Center);
                        let wave_canvas = Element::from(
                            Canvas::new(waveform_view::WaveformEditorCanvas {
                                track_id: tid,
                                clip_id: cid,
                                peaks: self.peaks.get(asset),
                                total_frames,
                                source_offset: *source_offset,
                                source_length: *source_length,
                                gain_db: *gain_db,
                                reversed: *reversed,
                                fade_in_frac: fi_frac,
                                fade_out_frac: fo_frac,
                                playhead_frac: ph_frac,
                                sample_rate: self.sample_rate,
                                accent: theme::track_color(track.color_index),
                                locked: track.locked,
                            })
                            .width(Length::Fill)
                            .height(Length::Fill),
                        )
                        .map(Message::Waveform);
                        column![wave_bar, wave_canvas].spacing(6).height(Length::Fill).into()
                    } else {
                        let can_make_clip = sel_track.is_some_and(|t| !t.locked && t.instrument.is_some());
                        let mut empty_col = column![
                            text("No MIDI clip selected — double-click an instrument lane, or create one below.")
                                .size(12.5)
                                .color(theme::text_muted()),
                        ]
                        .spacing(8)
                        .align_x(iced::Alignment::Center);
                        if can_make_clip {
                            empty_col = empty_col.push(
                                button(text("+ New MIDI Clip").size(12.5))
                                    .style(theme::btn_blue)
                                    .padding([5, 12])
                                    .on_press(Message::CreateClipOnSelectedTrack),
                            );
                        }
                        container(empty_col)
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .into()
                    }
                }
                DrawerTab::Automation => 'auto: {
                    let Some(tid) = self.selected_track else {
                        break 'auto container(
                            text("Select a track to edit automation.").color(theme::text_muted()),
                        )
                        .padding(16)
                        .into();
                    };
                    let track_ref = self.project.tracks.iter().find(|t| t.id == tid);
                    let bpm_now = self.tempo_map.bpm_at_tick(playhead_tick);
                    let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                        self.inspector_w + 14.0
                    } else {
                        0.0
                    };
                    let avail_w = (self.win_size.width - insp - 96.0).max(200.0);
                    let curve_opts = vec![
                        "Linear".to_string(),
                        "Step".to_string(),
                        "EaseIn".to_string(),
                        "EaseOut".to_string(),
                    ];
                    let cur_curve = format!("{:?}", self.auto_curve);

                    let scope_btn = |label: &'static str, scope: AutomationScope| {
                        let active = self.auto_scope == scope;
                        button(text(label).size(12.0))
                            .style(if active { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 10])
                            .on_press(Message::SelectAutoScope(scope))
                    };

                    let mut controls = row![
                        scope_btn("Track", AutomationScope::Track),
                        scope_btn("Clip", AutomationScope::Clip),
                        container(space::horizontal().width(1))
                            .width(Length::Fixed(1.0))
                            .height(Length::Fixed(18.0))
                            .style(theme::divider_v_style),
                    ]
                    .spacing(6)
                    .align_y(iced::Alignment::Center);

                    match self.auto_scope {
                        AutomationScope::Track => {
                            let choices = self.automation_choices();
                            if choices.is_empty() {
                                break 'auto container(
                                    text("Select a track to edit automation.").color(theme::text_muted()),
                                )
                                .padding(16)
                                .into();
                            }
                            let sel_idx = self.auto_target_idx.min(choices.len() - 1);
                            let sel = choices[sel_idx].clone();
                            let lane = track_ref
                                .and_then(|t| t.automation.iter().find(|l| l.target == sel.target));
                            let is_fader_target = matches!(
                                sel.target,
                                ParamId::TrackGain(_) | ParamId::TrackPan(_)
                            );
                            let mode_label = match lane.map(|l| l.mode).unwrap_or_default() {
                                daw_core::AutomationMode::Absolute => "Mode: Abs",
                                daw_core::AutomationMode::Relative => "Mode: +Fader",
                            };
                            let unit_label = if matches!(sel.target, ParamId::TrackGain(_)) {
                                " dB"
                            } else {
                                ""
                            };
                            let total_beats = self
                                .project
                                .end_tick(&self.tempo_map, self.sample_rate)
                                .as_beats_f64()
                                .max(16.0) as f32;
                            let fit_ppb = (avail_w / total_beats).clamp(2.0, 120.0);

                            controls = controls
                                .push(text("Target").size(12.5).color(theme::text_muted()))
                                .push(
                                    pick_list(choices, Some(sel.clone()), Message::SelectAutoTarget)
                                        .style(theme::pick_list_style)
                                        .menu_style(theme::menu_style)
                                        .text_size(12.5),
                                );
                            if is_fader_target {
                                controls = controls.push(with_tooltip(
                                    button(text(mode_label).size(12.0))
                                        .style(if lane.is_some_and(|l| l.mode == daw_core::AutomationMode::Relative) {
                                            theme::btn_blue
                                        } else {
                                            theme::btn_control
                                        })
                                        .padding([3, 8])
                                        .on_press(Message::ToggleAutoMode),
                                    "Abs sets the exact fader value (legacy default). +Fader adds onto the track fader.",
                                ));
                            }
                            controls = controls
                                .push(text("Curve").size(12.5).color(theme::text_muted()))
                                .push(
                                    pick_list(curve_opts, Some(cur_curve), Message::SelectAutoCurve)
                                        .style(theme::pick_list_style)
                                        .menu_style(theme::menu_style)
                                        .text_size(12.5),
                                )
                                .push(
                                    container(space::horizontal().width(1))
                                        .width(Length::Fixed(1.0))
                                        .height(Length::Fixed(18.0))
                                        .style(theme::divider_v_style),
                                )
                                .push(
                                    button(text("Fade In").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([3, 8])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::FadeIn)),
                                )
                                .push(
                                    button(text("Fade Out").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([3, 8])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::FadeOut)),
                                )
                                .push(
                                    button(text("Swell").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([3, 8])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::Swell)),
                                )
                                .push(
                                    button(text("Clear").size(12.0))
                                        .style(theme::btn_neutral)
                                        .padding([3, 8])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::Clear)),
                                );
                            if self.clip_preview_raw {
                                controls = controls.push(
                                    button(text("Stop Preview").size(12.0))
                                        .style(theme::btn_yellow)
                                        .padding([3, 8])
                                        .on_press(Message::ToggleClipPreviewRaw),
                                );
                            }
                            let canvas = Element::from(
                                Canvas::new(AutomationCanvas {
                                    track_id: tid,
                                    clip_id: None,
                                    target: sel.target,
                                    lane,
                                    ghost_lane: None,
                                    ghost_flat_value: None,
                                    clip_origin_tick: Tick::ZERO,
                                    bpm: bpm_now,
                                    unit_label,
                                    min_val: f32::from_bits(sel.min_bits),
                                    max_val: f32::from_bits(sel.max_bits),
                                    total_beats,
                                    px_per_beat: fit_ppb,
                                    playhead_tick,
                                    time_sig: self.project.time_sig,
                                    default_curve: self.auto_curve,
                                })
                                .width(Length::Fill)
                                .height(Length::Fill),
                            )
                            .map(Message::Automation);
                            column![controls, canvas].spacing(6).height(Length::Fill).into()
                        }
                        AutomationScope::Clip => {
                            let choices = self.clip_automation_choices();
                            let clip_ref = self.selected_clip.and_then(|cid| {
                                track_ref.and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                            });
                            let Some(clip) = clip_ref else {
                                break 'auto column![
                                    controls,
                                    container(
                                        text("Select a clip on the Timeline to edit its automation and preview it without track edits.")
                                            .color(theme::text_muted())
                                    )
                                    .padding(16),
                                ]
                                .spacing(6)
                                .height(Length::Fill)
                                .into();
                            };
                            let cid = clip.id();
                            let clip_gain = clip.gain_db();
                            let clip_name = if clip.name().is_empty() {
                                "Clip".to_string()
                            } else {
                                clip.name().chars().take(20).collect()
                            };
                            let sel_idx = self.auto_clip_target_idx.min(choices.len() - 1);
                            let sel = choices[sel_idx].clone();
                            let lane = clip.automation().iter().find(|l| l.target == sel.target);
                            let (ghost_lane, ghost_flat_value, unit_label) = if self.clip_preview_raw {
                                (
                                    None,
                                    None,
                                    if matches!(sel.target, ParamId::ClipGain(_)) { " dB" } else { "" },
                                )
                            } else if matches!(sel.target, ParamId::ClipGain(_)) {
                                let gl = track_ref.and_then(|t| {
                                    t.automation.iter().find(|l| {
                                        matches!(l.target, ParamId::TrackGain(_))
                                            && l.mode == daw_core::AutomationMode::Absolute
                                            && !l.points.is_empty()
                                    })
                                });
                                let flat = gl
                                    .is_none()
                                    .then(|| track_ref.map(|t| t.strip.gain_db))
                                    .flatten();
                                (gl, flat, " dB")
                            } else {
                                let gl = track_ref.and_then(|t| {
                                    t.automation.iter().find(|l| {
                                        matches!(l.target, ParamId::TrackPan(_))
                                            && l.mode == daw_core::AutomationMode::Absolute
                                            && !l.points.is_empty()
                                    })
                                });
                                let flat = gl
                                    .is_none()
                                    .then(|| track_ref.map(|t| t.strip.pan))
                                    .flatten();
                                (gl, flat, "")
                            };
                            let clip_len_ticks = self.clip_duration_ticks(clip);
                            let total_beats = clip_len_ticks.as_beats_f64().max(1.0) as f32;
                            let fit_ppb = (avail_w / total_beats).clamp(2.0, 240.0);

                            controls = controls
                                .push(text(clip_name).size(12.5).color(theme::text_primary()))
                                .push(
                                    pick_list(choices, Some(sel.clone()), Message::SelectAutoTarget)
                                        .style(theme::pick_list_style)
                                        .menu_style(theme::menu_style)
                                        .text_size(12.5),
                                )
                                .push(text("Gain").size(12.0).color(theme::text_muted()))
                                .push(
                                    slider(-24.0..=12.0, clip_gain.clamp(-24.0, 12.0), Message::ClipGainChanged)
                                    .on_release(Message::Timeline(TimelineMsg::EndClipDrag))
                                        .step(0.5_f32)
                                        .width(Length::Fixed(78.0))
                                        .style(theme::slider_style(theme::accent_yellow())),
                                )
                                .push(with_tooltip(
                                    button(text(format!("{clip_gain:+.1} dB")).size(11.5))
                                        .style(theme::btn_neutral)
                                        .padding([2, 6])
                                        .on_press(Message::ResetClipGain),
                                    "Click to reset clip gain to 0.0 dB",
                                ))
                                .push(
                                    pick_list(curve_opts, Some(cur_curve), Message::SelectAutoCurve)
                                        .style(theme::pick_list_style)
                                        .menu_style(theme::menu_style)
                                        .text_size(12.5),
                                )
                                .push(
                                    button(text("Fade In").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([3, 7])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::FadeIn)),
                                )
                                .push(
                                    button(text("Fade Out").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([3, 7])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::FadeOut)),
                                )
                                .push(
                                    button(text("Clear").size(12.0))
                                        .style(theme::btn_neutral)
                                        .padding([3, 7])
                                        .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::Clear)),
                                )
                                .push(with_tooltip(
                                    button(
                                        text(if self.clip_preview_raw {
                                            "Previewing Clip"
                                        } else {
                                            "Preview Clip"
                                        })
                                        .size(12.0),
                                    )
                                    .style(if self.clip_preview_raw {
                                        theme::btn_yellow
                                    } else {
                                        theme::btn_control
                                    })
                                    .padding([3, 9])
                                    .on_press(Message::ToggleClipPreviewRaw),
                                    "Hear only this clip with its own edits — track volume, pan, automation & FX are bypassed.",
                                ));
                            let canvas = Element::from(
                                Canvas::new(AutomationCanvas {
                                    track_id: tid,
                                    clip_id: Some(cid),
                                    target: sel.target,
                                    lane,
                                    ghost_lane,
                                    ghost_flat_value,
                                    clip_origin_tick: clip.start(),
                                    bpm: bpm_now,
                                    unit_label,
                                    min_val: f32::from_bits(sel.min_bits),
                                    max_val: f32::from_bits(sel.max_bits),
                                    total_beats,
                                    px_per_beat: fit_ppb,
                                    playhead_tick,
                                    time_sig: self.project.time_sig,
                                    default_curve: self.auto_curve,
                                })
                                .width(Length::Fill)
                                .height(Length::Fill),
                            )
                            .map(Message::Automation);
                            column![controls, canvas].spacing(6).height(Length::Fill).into()
                        }
                    }
                }
                DrawerTab::Mixer => self.mixer_view(),
                DrawerTab::Instrument => {
                    let mut left_col = column![].spacing(6).width(Length::FillPortion(3));
                    if let Some(t) = sel_track
                        && let Some(inst) = &t.instrument
                    {
                        let accent = theme::track_color(t.color_index);
                        match &inst.kind {
                            DeviceKind::BuiltinSynth(p) => {
                                let wf_label = SYNTH_WAVEFORMS[p.waveform as usize % SYNTH_WAVEFORMS.len()].to_string();
                                let opts: Vec<String> = SYNTH_WAVEFORMS.iter().map(|s| s.to_string()).collect();
                                let mut card = column![
                                    row![
                                        icon(IconKind::SynthWave, 14.0, accent),
                                        text("Synthesizer").size(13.0).color(theme::text_primary()),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    row![
                                        text("Waveform").width(Length::Fixed(92.0)).size(12.5).color(theme::text_secondary()),
                                        pick_list(opts, Some(wf_label), Message::WaveformSelected)
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(12.5),
                                    ]
                                    .spacing(8)
                                    .align_y(iced::Alignment::Center),
                                ]
                                .spacing(5);
                                for desc in SYNTH_PARAMS.iter().skip(1) {
                                    let val = p.get(desc.id).unwrap_or(desc.default);
                                    let id = desc.id;
                                    card = card.push(
                                        row![
                                            text(desc.name).width(Length::Fixed(92.0)).size(12.5).color(theme::text_secondary()),
                                            slider(desc.min..=desc.max, val, move |v| Message::SynthParamChanged(id, v))
                                                .style(theme::slider_style(accent))
                                                .width(Length::Fill),
                                            container(
                                                text(format!("{val:.1} {}", desc.unit))
                                                    .size(11.5)
                                                    .color(theme::lcd_teal()),
                                            )
                                            .padding([2, 6])
                                            .width(Length::Fixed(74.0))
                                            .style(theme::well_style),
                                        ]
                                        .spacing(8)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            DeviceKind::DrumSampler { kit_id, pads, kit_b_id, pads_b } => {
                                let all_kits = kit_library::discover_drum_kits();
                                let cur_a_id = if kit_id.is_empty() { "acoustic" } else { kit_id.as_str() };
                                let cur_b_id = if kit_b_id.is_empty() {
                                    if cur_a_id == "electronic" { "acoustic" } else { "electronic" }
                                } else {
                                    kit_b_id.as_str()
                                };
                                let cur_a = all_kits.iter().find(|k| k.id == cur_a_id).cloned();
                                let cur_b = all_kits.iter().find(|k| k.id == cur_b_id).cloned();
                                let active_b = self.effective_drum_bank_b();
                                let peeking = self.kb_modifiers.shift() && self.drawer_tab == DrawerTab::Instrument;
                                let vis_pads = if active_b { pads_b } else { pads };
                                let badge_label = match (active_b, peeking) {
                                    (false, false) => "BANK A (36-51)",
                                    (true, false) => "BANK B (52-67)",
                                    (false, true) => "PEEK A (Shift)",
                                    (true, true) => "PEEK B (Shift)",
                                };
                                let mut card = column![
                                    row![
                                        icon(IconKind::DrumPads, 14.0, accent),
                                        text("Drum Kits").size(12.5).color(theme::text_primary()),
                                        button(text(badge_label).size(11.0))
                                            .style(move |th, st| {
                                                if peeking {
                                                    theme::btn_cycle(true)(th, st)
                                                } else {
                                                    theme::btn_tab(active_b)(th, st)
                                                }
                                            })
                                            .padding([3, 7])
                                            .on_press(Message::ToggleDrumBank),
                                        with_tooltip(
                                            button(
                                                row![
                                                    icon(
                                                        IconKind::Record,
                                                        11.0,
                                                        if self.recording { iced::Color::WHITE } else { theme::accent_red() },
                                                    ),
                                                    text("Rec").size(11.0),
                                                ]
                                                .spacing(3)
                                                .align_y(iced::Alignment::Center),
                                            )
                                            .style(if self.recording { theme::btn_red } else { theme::btn_control })
                                            .padding([3, 7])
                                            .on_press(Message::ToggleRecord),
                                            "Toggle Recording onto this track (synced with top Rec)",
                                        ),
                                        space::horizontal(),
                                        text("A:").size(11.0).color(theme::text_muted()),
                                        pick_list(all_kits.clone(), cur_a, |k| Message::SelectDrumBankKit { bank_b: false, kit_id: k.id })
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(11.5)
                                            .width(Length::Fixed(132.0)),
                                        text("B:").size(11.0).color(theme::text_muted()),
                                        pick_list(all_kits, cur_b, |k| Message::SelectDrumBankKit { bank_b: true, kit_id: k.id })
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(11.5)
                                            .width(Length::Fixed(132.0)),
                                    ]
                                    .spacing(5)
                                    .align_y(iced::Alignment::Center)
                                    .wrap(),
                                ]
                                .spacing(5);
                                for r in 0..4u8 {
                                    let mut prow = row![].spacing(5);
                                    for c in 0..4u8 {
                                        let pi = r * 4 + c;
                                        let (label, muted) = vis_pads
                                            .iter()
                                            .find(|p| p.index == pi)
                                            .map(|p| (format!("{}: {}", pi + 1, p.name), p.muted))
                                            .unwrap_or_else(|| (format!("Pad {}", pi + 1), false));
                                        let sel = self.selected_drum_pad == pi;
                                        prow = prow.push(
                                            button(text(label).size(12.0))
                                                .style(theme::btn_pad(sel, muted))
                                                .padding([6, 6])
                                                .on_press(Message::TriggerDrumPad(pi))
                                                .width(Length::Fill),
                                        );
                                    }
                                    card = card.push(prow);
                                }
                                if let Some(pad) = vis_pads.iter().find(|p| p.index == self.selected_drum_pad) {
                                    let pi = pad.index;
                                    card = card.push(
                                        row![
                                            text(format!(
                                                "Bank {} Pad {} ({}) · Keys 1–8 trigger · 9 flips Bank A/B · Shift peeks",
                                                if active_b { "B" } else { "A" },
                                                pi + 1,
                                                pad.name
                                            ))
                                            .size(11.0)
                                            .color(theme::text_muted()),
                                            space::horizontal(),
                                            button(text(if pad.muted { "Unmute" } else { "Mute" }).size(12.0))
                                                .style(theme::btn_mute(pad.muted))
                                                .padding([3, 8])
                                                .on_press(Message::DrumPadToggleMute(pi)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                    card = card.push(
                                        row![
                                            text(format!("Gain {:.1}dB", pad.gain_db)).width(Length::Fixed(72.0)).size(11.5).color(theme::lcd_teal()),
                                            slider(-48.0..=12.0, pad.gain_db, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::GainDb as u32, v))
                                                .style(theme::slider_style(accent)),
                                            text(format!("Pan {:+.2}", pad.pan)).width(Length::Fixed(60.0)).size(11.5).color(theme::text_secondary()),
                                            slider(-1.0..=1.0, pad.pan, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::Pan as u32, v))
                                                .style(theme::slider_style(accent)),
                                            text(format!("Tune {:+.0}st", pad.tune_semitones)).width(Length::Fixed(64.0)).size(11.5).color(theme::text_secondary()),
                                            slider(-24.0..=24.0, pad.tune_semitones, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::TuneSemitones as u32, v))
                                                .style(theme::slider_style(accent)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            DeviceKind::SoundFont {
                                asset,
                                bank,
                                program,
                                volume,
                                pan,
                                expression,
                                reverb_send,
                                chorus_send,
                                gain_db,
                                ..
                            } => {
                                let raw_presets = self
                                    .soundfonts
                                    .get(asset)
                                    .map(|sf| kits::soundfont_presets_from_sf(sf))
                                    .filter(|v| !v.is_empty())
                                    .unwrap_or_else(|| {
                                        kits::SOUNDFONT_PRESETS
                                            .iter()
                                            .map(|&(name, b, p)| (name.to_string(), b, p))
                                            .collect()
                                    });
                                let cur_name = raw_presets
                                    .iter()
                                    .find(|(_, b, p)| *b == *bank && *p == *program)
                                    .map(|(n, _, _)| n.clone())
                                    .unwrap_or_else(|| kits::soundfont_preset_name(*bank, *program));
                                let preset_choices: Vec<SfPresetChoice> = raw_presets
                                    .into_iter()
                                    .map(|(name, b, p)| SfPresetChoice { name, bank: b, program: p })
                                    .collect();
                                let cur_preset = SfPresetChoice {
                                    name: cur_name,
                                    bank: *bank,
                                    program: *program,
                                };
                                let mut card = column![
                                    row![
                                        icon(IconKind::SoundFontKeys, 14.0, accent),
                                        text("SoundFont Player").size(13.0).color(theme::text_primary()),
                                        space::horizontal(),
                                        button(text("Load .sf2").size(12.0)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::LoadCustomSoundFont),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    row![
                                        text("Preset").size(12.5).color(theme::text_secondary()),
                                        pick_list(preset_choices, Some(cur_preset), Message::SelectSoundFontPreset)
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(12.5)
                                            .width(Length::Fixed(180.0)),
                                        container(text(format!("B{bank}:P{program}")).size(12.0).color(theme::lcd_teal())).padding([3, 7]).style(theme::well_style),
                                        button(text("-").size(12.0)).style(theme::btn_control).padding([3, 6]).on_press(Message::SoundFontProgramChanged(program.saturating_sub(1))),
                                        button(text("+").size(12.0)).style(theme::btn_control).padding([3, 6]).on_press(Message::SoundFontProgramChanged(program.saturating_add(1).min(127))),
                                    ]
                                    .spacing(5)
                                    .align_y(iced::Alignment::Center),
                                ]
                                .spacing(6);
                                let vals = [
                                    (SoundFontParamId::Volume as u32, *volume as f32),
                                    (SoundFontParamId::Pan as u32, *pan as f32),
                                    (SoundFontParamId::Expression as u32, *expression as f32),
                                    (SoundFontParamId::ReverbSend as u32, *reverb_send as f32),
                                    (SoundFontParamId::ChorusSend as u32, *chorus_send as f32),
                                    (SoundFontParamId::GainDb as u32, *gain_db),
                                ];
                                for (desc, (_, val)) in SOUNDFONT_PARAMS.iter().zip(vals.iter()) {
                                    let id = desc.id;
                                    card = card.push(
                                        row![
                                            text(desc.name).width(Length::Fixed(104.0)).size(12.5).color(theme::text_secondary()),
                                            slider(desc.min..=desc.max, *val, move |v| Message::SoundFontParamChanged(id, v))
                                                .style(theme::slider_style(accent)),
                                            container(text(format!("{val:.1}")).size(11.5).color(theme::lcd_teal()))
                                                .padding([2, 6])
                                                .width(Length::Fixed(48.0))
                                                .style(theme::well_style),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            DeviceKind::Clap { plugin_name, format, .. } => {
                                let dev_id = inst.id;
                                let ed_open = self.clap_instances.get(&dev_id).is_some_and(|c| c.is_editor_open());
                                let loaded = self.clap_instances.contains_key(&dev_id);
                                let mut card = column![
                                    row![
                                        icon(IconKind::ClapPlug, 14.0, if loaded { theme::lcd_teal() } else { theme::accent_red() }),
                                        text(format!("{}: {plugin_name}", format.label())).size(13.0).color(if loaded {
                                            theme::text_primary()
                                        } else {
                                            theme::accent_red()
                                        }),
                                        space::horizontal(),
                                        icon_label_btn(
                                            IconKind::ExternalUi,
                                            if ed_open { "Close Window" } else { "Pop-out UI" },
                                            if ed_open { iced::Color::WHITE } else { theme::text_primary() },
                                            Message::ToggleClapEditor(dev_id),
                                            if ed_open { theme::btn_blue } else { theme::btn_neutral },
                                        ),
                                        button(text("Save State").size(12.0))
                                            .style(theme::btn_neutral)
                                            .padding([5, 8])
                                            .on_press(Message::SaveClapStates),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    text("The plugin opens in its own window.")
                                        .size(11.0)
                                        .color(theme::text_muted()),
                                ]
                                .spacing(5);
                                if !loaded {
                                    card = card.push(
                                        container(
                                            row![
                                                text(self.plugin_problem(dev_id))
                                                    .size(11.5)
                                                    .color(theme::accent_yellow())
                                                    .width(Length::Fill),
                                                button(text("Rescan").size(11.0))
                                                    .style(theme::btn_control)
                                                    .padding([3, 8])
                                                    .on_press(Message::ScanClapPlugins),
                                            ]
                                            .spacing(8)
                                            .align_y(iced::Alignment::Center),
                                        )
                                        .padding([6, 8])
                                        .width(Length::Fill)
                                        .style(theme::well_style),
                                    );
                                } else if let Some(params) = self.clap_params.get(&dev_id) {
                                    let q = self.clap_param_filter.trim().to_lowercase();
                                    let filtered: Vec<&ClapParamInfo> = params
                                        .iter()
                                        .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q))
                                        .collect();
                                    let show_limit = if self.clap_show_all_params { filtered.len() } else { 12 };
                                    card = card.push(
                                        row![
                                            text_input("Filter params...", &self.clap_param_filter)
                                                .id(iced::widget::Id::new(TEXT_INPUT_IDS[2]))
                                                .style(theme::text_input_style)
                                                .on_input(Message::ClapFilterChanged)
                                                .on_submit(Message::ClapFilterSubmit)
                                                .size(12.0)
                                                .padding([3, 7])
                                                .width(Length::Fill),
                                            button(text("Clear").size(11.0))
                                                .style(theme::btn_ghost)
                                                .padding([3, 6])
                                                .on_press(Message::ClearClapFilter),
                                            button(text(if self.clap_show_all_params {
                                                "Top 12".to_string()
                                            } else {
                                                format!("All ({})", filtered.len())
                                            }).size(11.0))
                                                .style(theme::btn_control)
                                                .padding([3, 7])
                                                .on_press(Message::ToggleClapShowAll),
                                        ]
                                        .spacing(4)
                                        .align_y(iced::Alignment::Center),
                                    );
                                    for p in filtered.into_iter().take(show_limit) {
                                        let pid = p.id;
                                        card = card.push(
                                            row![
                                                text(&p.name).width(Length::Fixed(130.0)).size(12.0).color(theme::text_secondary()),
                                                slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(dev_id, pid, v))
                                                    .style(theme::slider_style(accent)),
                                                container(text(format!("{:.2}", p.current)).size(11.0).color(theme::lcd_teal()))
                                                    .padding([2, 5])
                                                    .width(Length::Fixed(52.0))
                                                    .style(theme::well_style),
                                            ]
                                            .spacing(6)
                                            .align_y(iced::Alignment::Center),
                                        );
                                    }
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            _ => {
                                left_col = left_col.push(text(inst.display_name()).size(13.5));
                            }
                        }
                    } else {
                        let audio_sel = sel_track.and_then(|t| {
                            self.selected_clip.and_then(|cid| {
                                t.clips.iter().find(|c| c.id() == cid && matches!(c, Clip::Audio { .. })).map(|c| (t.id, c.id()))
                            })
                        });
                        let mut acard = column![
                            text("Audio Track — insert effects on the right.").size(13.0).color(theme::text_muted()),
                        ]
                        .spacing(8);
                        if let Some((tid, cid)) = audio_sel {
                            acard = acard.push(
                                row![
                                    button(text("Turn Melody into Notes").size(12.0))
                                        .style(theme::btn_blue)
                                        .padding([5, 10])
                                        .on_press(Message::ConvertClipToMidi(tid, cid)),
                                    button(text("Split Vocals / Music").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([5, 10])
                                        .on_press(Message::SeparateClipStems(tid, cid, true)),
                                    button(text("Turn into Notes (several at once)").size(12.0))
                                        .style(theme::btn_control)
                                        .padding([5, 10])
                                        .on_press(Message::ExtractPolyMidi(tid, cid)),
                                ]
                                .spacing(6),
                            );
                            let version = self.clip_clean_version(tid, cid);
                            let mut clean_row = row![
                                text("Clean Vocal").size(13.0).color(theme::text_primary()),
                            ]
                            .spacing(6)
                            .align_y(iced::Alignment::Center);
                            for s in clean_vocal::CleanStrength::ALL {
                                let active = version.is_some_and(|(v, on)| on && v.strength_db == s.db());
                                clean_row = clean_row.push(
                                    button(text(s.label()).size(12.0))
                                        .style(theme::btn_tab(active))
                                        .padding([5, 10])
                                        .on_press(Message::CleanClip(tid, cid, s)),
                                );
                            }
                            if let Some((_, on)) = version {
                                clean_row = clean_row.push(
                                    button(text(if on { "Hear Before" } else { "Hear After" }).size(12.0))
                                        .style(theme::btn_control)
                                        .padding([5, 10])
                                        .on_press(Message::ToggleCleanVersion(tid, cid)),
                                );
                            }
                            acard = acard.push(clean_row);
                            if let Some(takes) = self.takes_row(tid, cid) {
                                acard = acard.push(takes);
                            }
                            acard = acard.push(self.clip_speed_row(tid, cid));
                            acard = acard.push(with_tooltip(
                                button(text("Add Vocal Polish").size(12.0))
                                    .style(theme::btn_control)
                                    .padding([5, 10])
                                    .on_press(Message::AddVocalPolish(tid)),
                                "Adds a low-cut filter, EQ and compressor for a clear, even voice",
                            ));
                        }
                        left_col = left_col.push(
                            container(acard)
                                .padding(12)
                                .style(theme::card_style),
                        );
                    }

                    // Right column: Track FX | Master Bus scope switcher + always-visible CLAP card
                    let mut fx_col = column![
                        row![
                            icon(IconKind::SmartControls, 13.0, theme::lcd_teal()),
                            text(if self.fx_scope_master { "Master Effects" } else { "Track Effects" })
                                .size(13.0)
                                .color(theme::text_primary()),
                            space::horizontal(),
                            button(text("Track").size(11.5))
                                .style(theme::btn_tab(!self.fx_scope_master))
                                .padding([3, 8])
                                .on_press(Message::SetFxScopeMaster(false)),
                            button(text("Master").size(11.5))
                                .style(theme::btn_tab(self.fx_scope_master))
                                .padding([3, 8])
                                .on_press(Message::SetFxScopeMaster(true)),
                        ]
                        .spacing(4)
                        .align_y(iced::Alignment::Center),
                    ]
                    .spacing(6)
                    .width(Length::FillPortion(2));

                    if self.fx_scope_master {
                        fx_col = fx_col
                            .push(
                                container(
                                    column![
                                        row![
                                            text("Master Volume").size(11.0).color(theme::text_muted()),
                                            space::horizontal(),
                                            text(format!("{:+.1} dB", self.project.master.gain_db)).size(11.5).color(theme::lcd_teal()),
                                        ],
                                        slider(-24.0..=6.0, self.project.master.gain_db, Message::MasterGainChanged)
                                            .step(0.5_f32)
                                            .style(theme::fader_style),
                                        row![
                                            text("Master Pan").size(11.0).color(theme::text_muted()),
                                            space::horizontal(),
                                            text(format!("{:+.2}", self.project.master.pan)).size(11.5).color(theme::text_secondary()),
                                        ],
                                        slider(-1.0..=1.0, self.project.master.pan, Message::MasterPanChanged)
                                            .step(0.01_f32)
                                            .style(theme::slider_style(theme::lcd_teal())),
                                    ]
                                    .spacing(4),
                                )
                                .padding(8)
                                .style(theme::card_style),
                            )
                            .push(
                                row![
                                    button(text("+Filter").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_filter())),
                                    button(text("+EQ").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_eq())),
                                    button(text("+Comp").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_compressor())),
                                    button(text("+Delay").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_delay())),
                                    button(text("+Reverb").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_reverb())),
                                    button(text("+Drive").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_drive())),
                                    widgets::with_tooltip(
                                        button(text("+Tune").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddMasterEffect(EffectParams::default_vocal_tune())),
                                        "Vocal Tune: moves singing onto the right notes, from natural to robot",
                                    ),
                                ]
                                .spacing(3)
                                .wrap(),
                            );
                        for fx in &self.project.master.effects {
                            let fx_id = fx.id;
                            match &fx.kind {
                                DeviceKind::BuiltinEffect(params) => {
                                    let mut card = column![
                                        row![
                                            icon_btn(
                                                IconKind::Power,
                                                if fx.bypassed { theme::text_muted() } else { iced::Color::WHITE },
                                                Message::ToggleMasterEffectBypass(fx_id),
                                                if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                [3, 5],
                                            ),
                                            text(params.kind_name()).size(13.0).color(if fx.bypassed { theme::text_muted() } else { theme::text_primary() }),
                                            space::horizontal(),
                                            icon_btn(IconKind::Close, theme::text_secondary(), Message::RemoveMasterEffect(fx_id), theme::btn_ghost, [3, 5]),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(4);
                                    for d in params.descriptors() {
                                        let val = params.get(d.id).unwrap_or(d.default);
                                        let pid = d.id;
                                        let val_label = format_fx_param(val, d);
                                        card = card.push(
                                            row![
                                                text(d.name).width(Length::Fixed(78.0)).size(11.5).color(theme::text_secondary()),
                                                slider(d.min..=d.max, val, move |v| Message::MasterEffectParamChanged(fx_id, pid, v))
                                                    .style(theme::slider_style(theme::accent_yellow())),
                                                container(text(val_label).size(11.0).color(theme::lcd_teal()))
                                                    .padding([1, 4])
                                                    .width(Length::Fixed(58.0))
                                                    .style(theme::well_style),
                                            ]
                                            .spacing(5)
                                            .align_y(iced::Alignment::Center),
                                        );
                                    }
                                    fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                }
                                DeviceKind::Clap { plugin_name, format, .. } => {
                                    let ed_open = self.clap_instances.get(&fx_id).is_some_and(|c| c.is_editor_open());
                                    let loaded = self.clap_instances.contains_key(&fx_id);
                                    let mut card = column![
                                        row![
                                            icon_btn(
                                                IconKind::Power,
                                                if fx.bypassed { theme::text_muted() } else { iced::Color::WHITE },
                                                Message::ToggleMasterEffectBypass(fx_id),
                                                if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                [3, 5],
                                            ),
                                            text(format!("{}: {plugin_name}", format.label())).size(12.5).color(if loaded { theme::text_primary() } else { theme::accent_red() }),
                                            space::horizontal(),
                                            icon_btn(IconKind::ExternalUi, if ed_open { iced::Color::WHITE } else { theme::text_primary() }, Message::ToggleClapEditor(fx_id), if ed_open { theme::btn_blue } else { theme::btn_neutral }, [3, 5]),
                                            icon_btn(IconKind::Close, theme::text_secondary(), Message::RemoveMasterEffect(fx_id), theme::btn_ghost, [3, 5]),
                                        ]
                                        .spacing(4)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(4);
                                    if !loaded {
                                        card = card.push(text(self.plugin_problem(fx_id)).size(11.5).color(theme::accent_yellow()));
                                    } else if let Some(params) = self.clap_params.get(&fx_id) {
                                        let fx_limit = if self.clap_show_all_params { params.len() } else { 6 };
                                        for p in params.iter().take(fx_limit) {
                                            let pid = p.id;
                                            card = card.push(
                                                row![
                                                    text(&p.name).width(Length::Fixed(86.0)).size(11.5).color(theme::text_secondary()),
                                                    slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v))
                                                        .style(theme::slider_style(theme::lcd_teal())),
                                                    container(text(format!("{:.2}", p.current)).size(11.0).color(theme::lcd_teal()))
                                                        .padding([1, 4])
                                                        .width(Length::Fixed(44.0))
                                                        .style(theme::well_style),
                                                ]
                                                .spacing(4)
                                                .align_y(iced::Alignment::Center),
                                            );
                                        }
                                        if params.len() > 6 {
                                            card = card.push(
                                                button(text(if self.clap_show_all_params { "Show Less".into() } else { format!("All ({})", params.len()) }).size(11.0))
                                                    .style(theme::btn_ghost)
                                                    .padding([2, 6])
                                                    .on_press(Message::ToggleClapShowAll),
                                            );
                                        }
                                    }
                                    fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                }
                                _ => {}
                            }
                        }
                    } else {
                        fx_col = fx_col.push(
                            row![
                                button(text("+Filter").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_filter())),
                                button(text("+EQ").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_eq())),
                                button(text("+Comp").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_compressor())),
                                button(text("+Delay").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_delay())),
                                button(text("+Reverb").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_reverb())),
                                button(text("+Drive").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_drive())),
                                widgets::with_tooltip(
                                    button(text("+Tune").size(11.5)).style(theme::btn_neutral).padding([4, 6]).on_press(Message::AddBuiltinEffect(EffectParams::default_vocal_tune())),
                                    "Vocal Tune: moves singing onto the right notes, from natural to robot",
                                ),
                            ]
                            .spacing(3)
                            .wrap(),
                        );

                        if let Some(t) = sel_track {
                            for fx in &t.strip.effects {
                                let fx_id = fx.id;
                                match &fx.kind {
                                    DeviceKind::BuiltinEffect(params) => {
                                        let mut card = column![
                                            row![
                                                icon_btn(
                                                    IconKind::Power,
                                                    if fx.bypassed { theme::text_muted() } else { iced::Color::WHITE },
                                                    Message::ToggleEffectBypass(fx_id),
                                                    if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                    [3, 5],
                                                ),
                                                text(params.kind_name()).size(13.0).color(if fx.bypassed {
                                                    theme::text_muted()
                                                } else {
                                                    theme::text_primary()
                                                }),
                                                space::horizontal(),
                                                icon_btn(IconKind::Close, theme::text_secondary(), Message::RemoveEffect(fx_id), theme::btn_ghost, [3, 5]),
                                            ]
                                            .spacing(6)
                                            .align_y(iced::Alignment::Center),
                                        ]
                                        .spacing(4);
                                        for d in params.descriptors() {
                                            let val = params.get(d.id).unwrap_or(d.default);
                                            let pid = d.id;
                                            let val_label = format_fx_param(val, d);
                                            card = card.push(
                                                row![
                                                    text(d.name).width(Length::Fixed(78.0)).size(11.5).color(theme::text_secondary()),
                                                    slider(d.min..=d.max, val, move |v| Message::EffectParamChanged(fx_id, pid, v))
                                                        .style(theme::slider_style(theme::accent_blue())),
                                                    container(text(val_label).size(11.0).color(theme::lcd_teal()))
                                                        .padding([1, 4])
                                                        .width(Length::Fixed(58.0))
                                                        .style(theme::well_style),
                                                ]
                                                .spacing(5)
                                                .align_y(iced::Alignment::Center),
                                            );
                                        }
                                        fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                    }
                                    DeviceKind::Clap { plugin_name, format, .. } => {
                                        let ed_open = self.clap_instances.get(&fx_id).is_some_and(|c| c.is_editor_open());
                                        let loaded = self.clap_instances.contains_key(&fx_id);
                                        let mut card = column![
                                            row![
                                                icon_btn(
                                                    IconKind::Power,
                                                    if fx.bypassed { theme::text_muted() } else { iced::Color::WHITE },
                                                    Message::ToggleEffectBypass(fx_id),
                                                    if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                    [3, 5],
                                                ),
                                                text(format!("{}: {plugin_name}", format.label())).size(12.5).color(if loaded {
                                                    theme::text_primary()
                                                } else {
                                                    theme::accent_red()
                                                }),
                                                space::horizontal(),
                                                icon_btn(
                                                    IconKind::ExternalUi,
                                                    if ed_open { iced::Color::WHITE } else { theme::text_primary() },
                                                    Message::ToggleClapEditor(fx_id),
                                                    if ed_open { theme::btn_blue } else { theme::btn_neutral },
                                                    [3, 5],
                                                ),
                                                icon_btn(IconKind::Close, theme::text_secondary(), Message::RemoveEffect(fx_id), theme::btn_ghost, [3, 5]),
                                            ]
                                            .spacing(4)
                                            .align_y(iced::Alignment::Center),
                                        ]
                                        .spacing(4);
                                        if !loaded {
                                            card = card.push(
                                                row![
                                                    text(self.plugin_problem(fx_id)).size(11.5).color(theme::accent_yellow()).width(Length::Fill),
                                                    button(text("Rescan").size(11.0))
                                                        .style(theme::btn_control)
                                                        .padding([2, 7])
                                                        .on_press(Message::ScanClapPlugins),
                                                ]
                                                .align_y(iced::Alignment::Center),
                                            );
                                        } else if let Some(params) = self.clap_params.get(&fx_id) {
                                            let fx_limit = if self.clap_show_all_params { params.len() } else { 6 };
                                            for p in params.iter().take(fx_limit) {
                                                let pid = p.id;
                                                card = card.push(
                                                    row![
                                                        text(&p.name).width(Length::Fixed(86.0)).size(11.5).color(theme::text_secondary()),
                                                        slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v))
                                                            .style(theme::slider_style(theme::lcd_teal())),
                                                        container(text(format!("{:.2}", p.current)).size(11.0).color(theme::lcd_teal()))
                                                            .padding([1, 4])
                                                            .width(Length::Fixed(44.0))
                                                            .style(theme::well_style),
                                                    ]
                                                    .spacing(4)
                                                    .align_y(iced::Alignment::Center),
                                                );
                                            }
                                            if params.len() > 6 {
                                                card = card.push(
                                                    button(text(if self.clap_show_all_params { "Show Less".into() } else { format!("All ({})", params.len()) }).size(11.0))
                                                        .style(theme::btn_ghost)
                                                        .padding([2, 6])
                                                        .on_press(Message::ToggleClapShowAll),
                                                );
                                            }
                                        }
                                        fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    // Always-visible CLAP Plugins card (no hidden dropdowns!)
                    let mut clap_card = column![
                        row![
                            icon(IconKind::ClapPlug, 12.0, theme::lcd_teal()),
                            text(if self.scanned_plugins.is_empty() {
                                "Plugins".to_string()
                            } else {
                                format!("Plugins ({})", self.scanned_plugins.len())
                            })
                            .size(12.0)
                            .color(theme::text_primary()),
                            space::horizontal(),
                            button(text(if self.scanned_plugins.is_empty() { "Scan..." } else { "Browse..." }).size(11.5))
                                .style(theme::btn_control)
                                .padding([3, 8])
                                .on_press(Message::ToggleClapBrowser),
                        ]
                        .spacing(5)
                        .align_y(iced::Alignment::Center),
                    ]
                    .spacing(5);
                    if !self.scanned_plugins.is_empty() {
                        let clap_insts: Vec<ClapChoice> = self
                            .scanned_plugins
                            .iter()
                            .filter(|p| p.is_instrument)
                            .map(|p| ClapChoice { id: p.id.clone(), name: p.name.clone() })
                            .collect();
                        let clap_fxs: Vec<ClapChoice> = self
                            .scanned_plugins
                            .iter()
                            .filter(|p| !p.is_instrument)
                            .map(|p| ClapChoice { id: p.id.clone(), name: p.name.clone() })
                            .collect();
                        if !clap_insts.is_empty() {
                            clap_card = clap_card.push(
                                pick_list(clap_insts, None::<ClapChoice>, Message::AddClapInstrument)
                                    .style(theme::pick_list_style)
                                    .menu_style(theme::menu_style)
                                    .text_size(12.0)
                                    .placeholder("+ Add Plugin Instrument Track...")
                                    .width(Length::Fill),
                            );
                        }
                        if !clap_fxs.is_empty() {
                            clap_card = clap_card.push(
                                pick_list(clap_fxs, None::<ClapChoice>, if self.fx_scope_master { Message::AddClapMasterEffect } else { Message::AddClapEffect })
                                    .style(theme::pick_list_style)
                                    .menu_style(theme::menu_style)
                                    .text_size(12.0)
                                    .placeholder(if self.fx_scope_master { "+ Add Master Plugin Effect..." } else { "+ Add Track Plugin Effect..." })
                                    .width(Length::Fill),
                            );
                        }
                    } else {
                        clap_card = clap_card.push(
                            text("Click Scan... to discover installed CLAP & VST3 synths & effects.").size(11.0).color(theme::text_muted()),
                        );
                    }
                    fx_col = fx_col.push(container(clap_card).padding(8).style(theme::well_style));

                    row![
                        scrollable(container(left_col).padding([0, 10]))
                            .style(theme::scrollable_style)
                            .height(Length::Fill)
                            .width(Length::FillPortion(3)),
                        scrollable(container(fx_col).padding([0, 10]))
                            .style(theme::scrollable_style)
                            .height(Length::Fill)
                            .width(Length::FillPortion(2)),
                    ]
                    .spacing(10)
                    .height(Length::Fill)
                    .into()
                }
            };

            container(column![tab_bar, helper_bar, drawer_body].spacing(5))
                .padding(7)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::panel_style)
                .into()
        };

        // Compose docked center column with draggable horizontal splitter
        if editor_docked {
            let h_splitter = mouse_area(
                container(
                    row![
                        space::horizontal(),
                        container(space::horizontal().width(44))
                            .width(Length::Fixed(44.0))
                            .height(Length::Fixed(3.0))
                            .style(theme::divider_v_style),
                        space::horizontal(),
                    ]
                    .align_y(iced::Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fixed(7.0))
                .align_y(iced::Alignment::Center),
            )
            .on_press(Message::BeginDrag(DragHandle::EditorSplit))
            .interaction(mouse::Interaction::ResizingVertically);

            center_col = center_col.push(h_splitter).push(
                container(build_editor_panel(false))
                    .width(Length::Fill)
                    .height(Length::FillPortion(ed_portion)),
            );
        }

        // Compose docked workspace with draggable vertical splitter
        let insp_docked = self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked);
        let workspace: Element<'_, Message> = if insp_docked {
            let v_splitter = mouse_area(
                container(
                    column![
                        space::vertical(),
                        container(space::vertical().height(44))
                            .width(Length::Fixed(3.0))
                            .height(Length::Fixed(44.0))
                            .style(theme::divider_v_style),
                        space::vertical(),
                    ]
                    .align_x(iced::Alignment::Center),
                )
                .width(Length::Fixed(7.0))
                .height(Length::Fill)
                .align_x(iced::Alignment::Center),
            )
            .on_press(Message::BeginDrag(DragHandle::InspectorSplit))
            .interaction(mouse::Interaction::ResizingHorizontally);

            row![
                container(inspector_inner.take().unwrap()).width(Length::Fixed(self.inspector_w)).height(Length::Fill),
                v_splitter,
                center_col,
            ]
            .padding(7)
            .height(Length::Fill)
            .into()
        } else {
            row![center_col].padding(7).height(Length::Fill).into()
        };

        // Collapsed bottom dock rail when any panel is minimized
        let insp_min = self.inspector_open && matches!(self.inspector_mode, PanelMode::Minimized);
        let ed_min = self.drawer_open && matches!(self.editor_mode, PanelMode::Minimized);
        let mut base_col = column![topbar, workspace].height(Length::Fill);
        if self.mic_bar_open {
            let captured_sec = self.mic_rec_buffer.len() as f32
                / (self.mic_rec_sr.max(1) * self.mic_rec_channels.max(1) as u32) as f32;
            base_col = base_col.push(app_mic::render_mic_bar(
                self.mic_armed,
                self.mic_rec_active,
                self.mic_monitor_on,
                self.app_config.mic_input_gain_db,
                self.mic_level,
                self.mic_peak_hold,
                &self.mic_devices,
                self.selected_mic_label(),
                captured_sec,
            ));
        }
        if self.looper_open {
            let loop_len = (self.project.loop_end.0 - self.project.loop_start.0).max(1);
            let rel = (playhead_tick.0 - self.project.loop_start.0).rem_euclid(loop_len);
            let progress = rel as f32 / loop_len as f32;
            base_col = base_col.push(looper::render_looper_bar(
                &self.project.tracks,
                self.selected_track,
                self.recording,
                self.playing,
                self.looper_bars,
                progress,
                self.quantize_idx,
                self.win_size.width,
            ));
        }
        if self.keys_strip_open {
            let strip_accent = sel_track
                .map(|t| theme::track_color(t.color_index))
                .unwrap_or(theme::accent_blue());
            let drum_labels = sel_track.and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                Some(DeviceKind::DrumSampler { pads, .. }) => {
                    let bp = pads; // these keys always play notes 36-51, i.e. Bank A
                    let mut v = vec![String::new(); 16];
                    for p in bp {
                        if (p.index as usize) < 16 {
                            v[p.index as usize] = p.name.clone();
                        }
                    }
                    Some(v)
                }
                _ => None,
            });
            let held_now = self.kb.held_pitches();
            base_col = base_col.push(
                container(
                    row![
                        column![
                            row![
                                text(format!("O{}", self.kb.octave)).size(11.0).font(theme::FONT_NUMBERS).color(theme::lcd_teal()).width(Length::Fixed(18.0)),
                                button(text("-").size(11.0)).style(theme::btn_control).padding([1, 5]).on_press(Message::OctaveDown),
                                button(text("+").size(11.0)).style(theme::btn_control).padding([1, 5]).on_press(Message::OctaveUp),
                            ]
                            .spacing(2)
                            .align_y(iced::Alignment::Center),
                            row![
                                text(format!("V{}", self.kb.velocity)).size(11.0).font(theme::FONT_NUMBERS).color(theme::text_secondary()).width(Length::Fixed(28.0)),
                                button(text("-").size(11.0)).style(theme::btn_control).padding([1, 4]).on_press(Message::VelocityDown),
                                button(text("+").size(11.0)).style(theme::btn_control).padding([1, 4]).on_press(Message::VelocityUp),
                            ]
                            .spacing(2)
                            .align_y(iced::Alignment::Center),
                        ]
                        .spacing(3),
                        Element::from(
                            Canvas::new(KeysStripCanvas {
                                octave: self.kb.octave,
                                velocity: self.kb.velocity,
                                held_pitches: held_now,
                                accent: strip_accent,
                                drum_labels,
                            })
                            .width(Length::Fill)
                            .height(Length::Fixed(62.0)),
                        )
                        .map(Message::KeysStrip),
                    ]
                    .spacing(6)
                    .align_y(iced::Alignment::Center),
                )
                .padding([2, 8])
                .width(Length::Fill)
                .style(theme::topbar_style),
            );
        }
        if insp_min || ed_min {
            let mut rail = row![text("Dock:").size(11.0).color(theme::text_muted())].spacing(6).align_y(iced::Alignment::Center);
            if insp_min {
                rail = rail.push(icon_label_btn(IconKind::Redock, "Restore Inspector", theme::lcd_teal(), Message::RedockPanel(PanelId::Inspector), theme::btn_control));
            }
            if ed_min {
                rail = rail.push(icon_label_btn(IconKind::Redock, "Restore Editor", theme::lcd_teal(), Message::RedockPanel(PanelId::Editor), theme::btn_control));
            }
            rail = rail.push(space::horizontal());
        let notice_short = crate::timeline::truncate_canvas_text(&self.notice, 260.0, 9.5);
        if !notice_short.is_empty() {
            rail = rail.push(text(notice_short).size(11.0).color(theme::accent_yellow()));
        }
            base_col = base_col.push(
                container(rail)
                    .padding([4, 12])
                    .width(Length::Fill)
                    .style(theme::topbar_style),
            );
        }

        // Layer floating undocked panels + interactive Manual overlay using Stack
        let mut layers = Stack::new().push(
            container(base_col)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::root_style),
        );

        if self.inspector_open
            && let PanelMode::Undocked { x, y, w, h } = self.inspector_mode
        {
            let resize_corner = mouse_area(
                container(text("◢").size(11.0).color(theme::text_muted())).padding([0, 3]),
            )
            .on_press(Message::BeginDrag(DragHandle::FloatResize(PanelId::Inspector)))
            .interaction(mouse::Interaction::ResizingDiagonallyDown);
            let floating = container(column![
                container(inspector_inner.take().unwrap()).width(Length::Fixed(w)).height(Length::Fixed(h)),
                row![space::horizontal(), resize_corner],
            ])
            .style(theme::root_style);
            layers = layers.push(
                column![
                    space::vertical().height(Length::Fixed(y)),
                    row![space::horizontal().width(Length::Fixed(x)), floating, space::horizontal()],
                    space::vertical(),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            );
        }

        if self.drawer_open
            && let PanelMode::Undocked { x, y, w, h } = self.editor_mode
        {
            let resize_corner = mouse_area(
                container(text("◢").size(11.0).color(theme::text_muted())).padding([0, 3]),
            )
            .on_press(Message::BeginDrag(DragHandle::FloatResize(PanelId::Editor)))
            .interaction(mouse::Interaction::ResizingDiagonallyDown);
            let floating = container(column![
                container(build_editor_panel(true)).width(Length::Fixed(w)).height(Length::Fixed(h)),
                row![space::horizontal(), resize_corner],
            ])
            .style(theme::root_style);
            layers = layers.push(
                column![
                    space::vertical().height(Length::Fixed(y)),
                    row![space::horizontal().width(Length::Fixed(x)), floating, space::horizontal()],
                    space::vertical(),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            );
        }

        if let Some((tid, cid, mx, my)) = self.clip_menu {
            let clip_ref = self
                .project
                .tracks
                .iter()
                .find(|t| t.id == tid)
                .and_then(|t| t.clips.iter().find(|c| c.id() == cid));
            let is_audio = clip_ref.is_some_and(|c| matches!(c, Clip::Audio { .. }));
            let is_looped = clip_ref.is_some_and(|c| c.loop_enabled());
            let has_fades = clip_ref.is_some_and(|c| c.fade_in_ticks().0 > 0 || c.fade_out_ticks().0 > 0);
            let in_curve = clip_ref.map(|c| c.fade_in_curve()).unwrap_or(AutomationCurve::Linear);
            let out_curve = clip_ref.map(|c| c.fade_out_curve()).unwrap_or(AutomationCurve::Linear);
            let bar_ticks = Tick(ticks_per_bar(self.project.time_sig));
            let insp_off = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                self.inspector_w + 14.0
            } else {
                8.0
            };
            // The menu is 300 wide. A rough height is enough: it scrolls if the window is too low.
            let high = (if is_audio { 570.0_f32 } else { 380.0 }).min(self.win_size.height - 76.0);
            let px = (insp_off + mx).clamp(16.0, (self.win_size.width - 316.0).max(16.0));
            let py = (my + 110.0).clamp(60.0, (self.win_size.height - high - 12.0).max(60.0));
            let mut mcol = column![
                text(if is_audio { "Audio Clip" } else { "MIDI Clip" }).size(11.0).color(theme::lcd_teal()),
            ]
            .spacing(3);
            if is_audio {
                let is_rev = clip_ref.is_some_and(|c| c.is_reversed());
                mcol = mcol
                    .push(
                        button(text(if is_rev { "Un-reverse Clip" } else { "Reverse Clip" }).size(12.5))
                            .style(if is_rev { theme::btn_blue } else { theme::btn_control })
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::ToggleClipReverse(tid, cid)),
                    )
                    .push(
                        button(text("Normalize (as loud as possible)").size(12.5))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::NormalizeClip(tid, cid)),
                    )
                    .push(
                        button(text("Reset Gain (0.0 dB)").size(12.5))
                            .style(theme::btn_neutral)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::ResetClipGainFor(tid, cid)),
                    )
                    .push(
                        button(text("Turn Melody into Notes").size(12.5))
                            .style(theme::btn_blue)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::ConvertClipToMidi(tid, cid)),
                    )
                    .push(
                        button(text("Clean Vocal (remove noise)").size(12.5))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::CleanClip(tid, cid, clean_vocal::CleanStrength::Normal)),
                    )
                    .push(
                        button(text("Split Vocals / Music").size(12.5))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::SeparateClipStems(tid, cid, true)),
                    )
                    .push(
                        button(text("Split Vocals / Drums / Bass / Other").size(12.5))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::SeparateClipStems(tid, cid, false)),
                    )
                    .push(
                        button(text("Turn into Notes (several at once)").size(12.5))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::ExtractPolyMidi(tid, cid)),
                    );
            } else {
                mcol = mcol.push(
                    button(text("Edit in Piano Roll").size(12.5))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::EditClipInPianoRoll(tid, cid)),
                );
            }
            mcol = mcol
                .push(
                    button(text(if is_looped { "Stop Looping (Ctrl+L)" } else { "Loop Clip (Ctrl+L)" }).size(12.5))
                        .style(if is_looped { theme::btn_blue } else { theme::btn_control })
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::ToggleClipLoop(tid, cid)),
                )
                .push(
                    button(text("Duplicate").size(12.5))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::DuplicateClip(tid, cid)),
                )
                .push(
                    button(text("Split at Playhead").size(12.5))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::SplitClipAtPlayhead(tid, cid)),
                );
            if is_audio {
                mcol = mcol.push(
                    button(text("Crossfade into Next Clip").size(12.5))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::CrossfadeClip(tid, cid)),
                );
            }
            if !is_audio {
                mcol = mcol.push(
                    button(text("Quantize").size(12.5))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::QuantizeActiveClip),
                );
            }
            mcol = mcol
                .push(text("Fade in").size(10.5).color(theme::text_muted()))
                .push(
                    row![
                        button(text("1 bar").size(11.5))
                            .style(theme::btn_neutral)
                            .padding([3, 6])
                            .on_press(Message::ApplyClipFadeIn(tid, cid, bar_ticks)),
                        button(text("Even").size(11.5))
                            .style(if in_curve == AutomationCurve::Linear { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeInCurve(tid, cid, AutomationCurve::Linear)),
                        button(text("Slow start").size(11.5))
                            .style(if in_curve == AutomationCurve::EaseIn { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeInCurve(tid, cid, AutomationCurve::EaseIn)),
                        button(text("Slow end").size(11.5))
                            .style(if in_curve == AutomationCurve::EaseOut { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeInCurve(tid, cid, AutomationCurve::EaseOut)),
                    ]
                    .spacing(3),
                )
                .push(text("Fade out").size(10.5).color(theme::text_muted()))
                .push(
                    row![
                        button(text("1 bar").size(11.5))
                            .style(theme::btn_neutral)
                            .padding([3, 6])
                            .on_press(Message::ApplyClipFadeOut(tid, cid, bar_ticks)),
                        button(text("Even").size(11.5))
                            .style(if out_curve == AutomationCurve::Linear { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeOutCurve(tid, cid, AutomationCurve::Linear)),
                        button(text("Slow start").size(11.5))
                            .style(if out_curve == AutomationCurve::EaseIn { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeOutCurve(tid, cid, AutomationCurve::EaseIn)),
                        button(text("Slow end").size(11.5))
                            .style(if out_curve == AutomationCurve::EaseOut { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeOutCurve(tid, cid, AutomationCurve::EaseOut)),
                    ]
                    .spacing(3),
                );
            if has_fades {
                mcol = mcol.push(
                    button(text("Clear Fades").size(12.0))
                        .style(theme::btn_neutral)
                        .padding([4, 8])
                        .width(Length::Fill)
                        .on_press(Message::ClearClipFades(tid, cid)),
                );
            }
            mcol = mcol.push(
                button(text("Delete Clip").size(12.5))
                    .style(theme::btn_red)
                    .padding([5, 10])
                    .width(Length::Fill)
                    .on_press(Message::Timeline(TimelineMsg::DeleteClip(tid, cid))),
            );
            let card = container(scrollable(mcol))
                .padding(8)
                .max_height((self.win_size.height - py - 8.0).max(120.0))
                .width(Length::Fixed(300.0))
                .style(theme::panel_style);
            let backdrop = mouse_area(
                column![
                    space::vertical().height(Length::Fixed(py)),
                    row![space::horizontal().width(Length::Fixed(px)), card, space::horizontal()],
                    space::vertical(),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .on_press(Message::CloseClipMenu);
            layers = layers.push(backdrop);
        }

        if self.file_menu_open {
            let item = |ic: Option<IconKind>, label: &'static str, msg: Message| -> Element<'_, Message> {
                let content: Element<'_, Message> = if let Some(k) = ic {
                    row![icon(k, 12.0, theme::text_secondary()), text(label).size(13.0).color(theme::text_primary())]
                        .spacing(7)
                        .align_y(iced::Alignment::Center)
                        .into()
                } else {
                    row![space::horizontal().width(Length::Fixed(12.0)), text(label).size(13.0).color(theme::text_primary())]
                        .spacing(7)
                        .align_y(iced::Alignment::Center)
                        .into()
                };
                button(content)
                    .style(theme::btn_ghost)
                    .padding([5, 10])
                    .width(Length::Fill)
                    .on_press(msg)
                    .into()
            };
            let menu_card = container(
                column![
                    item(Some(IconKind::FileNew), Template::Blank.label(), Message::NewProject(Template::Blank)),
                    item(None, Template::Beat.label(), Message::NewProject(Template::Beat)),
                    item(None, Template::Vocals.label(), Message::NewProject(Template::Vocals)),
                    item(None, Template::Song.label(), Message::NewProject(Template::Song)),
                    item(Some(IconKind::FolderOpen), "Open Project…", Message::OpenProject),
                    item(None, "Recent Projects…", Message::ToggleRecentMenu),
                    container(space::horizontal().width(Length::Fill)).height(Length::Fixed(1.0)).style(theme::divider_v_style),
                    item(Some(IconKind::Save), "Save  (Ctrl+S)", Message::SaveProject),
                    item(Some(IconKind::Save), "Save As (.alo)…  (Ctrl+Shift+S)", Message::SaveProjectAs),
                    item(None, "Save Copy for Sharing…", Message::SaveSharingCopy),
                    container(space::horizontal().width(Length::Fill)).height(Length::Fixed(1.0)).style(theme::divider_v_style),
                    item(Some(IconKind::ImportAudio), "Import Audio (WAV / MP3 / FLAC)…", Message::ImportAudio),
                    item(None, "Import MIDI (.mid)…", Message::ImportMidiFile),
                    container(space::horizontal().width(Length::Fill)).height(Length::Fixed(1.0)).style(theme::divider_v_style),
                    item(Some(IconKind::Bounce), "Export Audio (WAV/MP3/FLAC)…", Message::BounceWav),
                    item(None, "Export MIDI (.mid)…", Message::ExportMidiFile),
                    item(None, "Export Track Stems (.wav)…", Message::BounceStems),
                ]
                .spacing(2),
            )
            .padding(6)
            .width(Length::Fixed(318.0))
            .style(theme::panel_style);
            let close_bg = button(space::horizontal().width(Length::Fill).height(Length::Fill))
                .style(|_, _| button::Style {
                    background: Some(iced::Background::Color(iced::Color::TRANSPARENT)),
                    ..Default::default()
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .on_press(Message::ToggleFileMenu);
            layers = layers.push(close_bg);
            layers = layers.push(
                column![
                    space::vertical().height(Length::Fixed(42.0)),
                    row![space::horizontal().width(Length::Fixed(170.0)), menu_card, space::horizontal()],
                    space::vertical(),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            );
        }

        if self.recent_menu_open {
            let mut list_col = column![].spacing(4);
            if self.app_config.recent_projects.is_empty() {
                list_col = list_col.push(
                    text("No recent projects yet. Open or save a .alo project to see it here.")
                        .size(12.5)
                        .color(theme::text_muted()),
                );
            } else {
                for p in &self.app_config.recent_projects {
                    let is_alo = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case(project_io::ALO_EXT));
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| p.display().to_string());
                    let badge = if is_alo { "ALO" } else { "Old" };
                    let badge_col = if is_alo { theme::lcd_teal() } else { theme::accent_amber() };
                    let exists = p.exists();
                    let full_str = p.display().to_string();
                    list_col = list_col.push(
                        row![
                            button(
                                row![
                                    container(text(badge).size(10.5).color(iced::Color::from_rgb(0.06, 0.07, 0.09)))
                                        .padding([2, 5])
                                        .style(move |_| container::Style {
                                            background: Some(iced::Background::Color(badge_col)),
                                            border: iced::Border { radius: 3.0.into(), ..Default::default() },
                                            ..Default::default()
                                        }),
                                    column![
                                        text(name).size(13.0).color(if exists { theme::text_primary() } else { theme::text_muted() }),
                                        text(full_str).size(11.0).color(theme::text_muted()),
                                    ]
                                    .spacing(1),
                                ]
                                .spacing(8)
                                .align_y(iced::Alignment::Center),
                            )
                            .style(theme::btn_neutral)
                            .padding([6, 9])
                            .width(Length::Fill)
                            .on_press(Message::OpenRecentProject(p.clone())),
                            icon_btn(
                                IconKind::Close,
                                theme::text_muted(),
                                Message::RemoveRecentProject(p.clone()),
                                theme::btn_ghost,
                                [4, 6],
                            ),
                        ]
                        .spacing(4)
                        .align_y(iced::Alignment::Center),
                    );
                }
            }
            let card = container(
                column![
                    row![
                        text("Recent Projects").size(14.0).color(theme::text_primary()),
                        space::horizontal(),
                        button(text("Close").size(12.0))
                            .style(theme::btn_neutral)
                            .padding([4, 8])
                            .on_press(Message::ToggleRecentMenu),
                    ]
                    .align_y(iced::Alignment::Center),
                    scrollable(list_col).height(Length::Fixed(280.0)),
                ]
                .spacing(10),
            )
            .padding(14)
            .width(Length::Fixed(520.0))
            .style(theme::panel_style);
            layers = layers.push(iced::widget::opaque(
                container(card)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .style(|_| container::Style {
                        background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                        ..Default::default()
                    }),
            ));
        }

        if self.clap_browser_open {
            let has_track = self.selected_track.is_some();
            layers = layers.push(iced::widget::opaque(
                container(clap_browser::render_clap_browser(
                    self.win_size,
                    &self.scanned_plugins,
                    self.plugin_scan_rx.is_some(),
                    &self.clap_browser_search,
                    self.clap_browser_format,
                    has_track,
                    Message::PluginBrowserSearchChanged,
                    Message::PluginBrowserSearchSubmit,
                    Message::ClearPluginBrowserSearch,
                    Message::PluginBrowserFormatSelected,
                    Message::ScanClapPlugins,
                    Message::ToggleClapBrowser,
                    self.free_plugins_open,
                    self.ai_task.is_some(),
                    Message::ToggleFreePlugins,
                    Message::InstallFreePlugin,
                    |id, name| Message::AddClapInstrument(ClapChoice { id, name }),
                    |id, name| Message::SwitchTrackInstrument(InstrumentChoice::Clap(ClapChoice { id, name })),
                    |id, name| Message::AddClapEffect(ClapChoice { id, name }),
                    |id, name| Message::AddClapMasterEffect(ClapChoice { id, name }),
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_| container::Style {
                    background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
            ));
        }

        if self.settings_open {
            layers = layers.push(iced::widget::opaque(
                container(settings::render_settings(
                    self.settings_tab,
                    self.win_size,
                    &self.app_config,
                    &self.keymap,
                    self.listening_shortcut,
                    &self.installed_models,
                    &self.mic_devices,
                    self.midi_inputs.as_ref().map_or(&[], |m| m.devices()),
                    &self.asio_drivers,
                    self.selected_mic_label(),
                    &self.layout_name_draft,
                    &self.plugin_path_draft,
                    self.agent_bridge.as_ref().map(|h| (h.port, h.token.as_str())),
                    self.agent_bridge_error.as_deref(),
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_| container::Style {
                    background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
            ));
        }

        if self.manual_open {
            layers = layers.push(iced::widget::opaque(
                container(manual::render_manual(
                    self.win_size,
                    self.manual_section,
                    &self.keymap,
                    Message::SelectManualSection,
                    Message::StartGuidedTour,
                    Message::SkipGuidedTourToPrefs,
                    Message::ToggleManual,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_| container::Style {
                    background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
            ));
        }

        if self.pending_recovery.is_none()
            && !self.settings_open
            && !self.manual_open
            && !self.clap_browser_open
            && !self.close_confirm_open
        {
            match self.tour_state {
                tour::TourState::WelcomePrompt => {
                    layers = layers.push(
                        container(tour::render_welcome_card(self.win_size.width))
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(iced::alignment::Horizontal::Right)
                            .align_y(iced::alignment::Vertical::Bottom)
                            .padding(iced::Padding { top: 0.0, right: 16.0, bottom: 86.0, left: 0.0 }),
                    );
                }
                tour::TourState::Active(idx) => {
                    layers = layers.push(
                        container(tour::render_coach_card(idx, self.win_size.width))
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(iced::alignment::Horizontal::Right)
                            .align_y(iced::alignment::Vertical::Bottom)
                            .padding(iced::Padding { top: 0.0, right: 16.0, bottom: 86.0, left: 0.0 }),
                    );
                }
                tour::TourState::Inactive => {}
            }
        }

        if self.pending_recovery.is_some() {
            let card = container(
                column![
                    text("Recover Unsaved Song").size(15.0).color(theme::accent_yellow()),
                    text("Anti-Logic was closed last time before your song was saved. Do you want it back?")
                        .size(13.0)
                        .color(theme::text_secondary()),
                    row![
                        button(text("Discard").size(13.0))
                            .style(theme::btn_neutral)
                            .padding([6, 14])
                            .on_press(Message::DiscardAutosave),
                        space::horizontal(),
                        button(text("Recover Project").size(13.0))
                            .style(theme::btn_blue)
                            .padding([6, 14])
                            .on_press(Message::RecoverAutosave),
                    ]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
                ]
                .spacing(12),
            )
            .padding(18)
            .width(Length::Fixed(460.0))
            .style(theme::panel_style);
            layers = layers.push(
                container(card)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .style(|_| container::Style {
                        background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
                        ..Default::default()
                    }),
            );
        }

        if self.close_confirm_open {
            let is_quit = matches!(self.pending_action, Some(PendingDiscardAction::Quit) | None);
            let card = container(
                column![
                    text("Unsaved Changes").size(15.0).color(theme::accent_amber()),
                    text(format!(
                        "'{}' has unsaved changes. Save before {}?",
                        self.project.name,
                        if is_quit { "closing Anti-Logic" } else { "replacing the open project" }
                    ))
                    .size(13.0)
                    .color(theme::text_secondary()),
                    row![
                        button(text("Cancel").size(13.0))
                            .style(theme::btn_neutral)
                            .padding([6, 12])
                            .on_press(Message::CancelQuit),
                        space::horizontal(),
                        button(text(if is_quit { "Discard & Quit" } else { "Discard & Continue" }).size(13.0))
                            .style(theme::btn_red)
                            .padding([6, 12])
                            .on_press(Message::ConfirmDiscardAndQuit),
                        button(text(if is_quit { "Save & Quit" } else { "Save & Continue" }).size(13.0))
                            .style(theme::btn_blue)
                            .padding([6, 12])
                            .on_press(Message::ConfirmSaveAndQuit),
                    ]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
                ]
                .spacing(12),
            )
            .padding(18)
            .width(Length::Fixed(460.0))
            .style(theme::panel_style);
            layers = layers.push(
                container(card)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .style(|_| container::Style {
                        background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
                        ..Default::default()
                    }),
            );
        }

        if let Some(card) = self.background_cards() {
            layers = layers.push(card);
        }

        // Top-level notice/error toast rendered ABOVE modals so feedback never disappears
        // when the editor is hidden or Settings/Plugins is open.
        if !self.notice.is_empty() {
            let max_toast_w = (self.win_size.width - 36.0).clamp(240.0, 560.0);
            let is_warn = {
                let low = self.notice.to_ascii_lowercase();
                low.contains("fail") || low.contains("error") || low.contains("missing") || low.contains("locked") || low.contains("conflict") || low.contains("shadow")
            };
            let toast_border = if is_warn { theme::accent_amber() } else { theme::lcd_teal() };
            let toast = container(
                row![
                    text(&self.notice)
                        .size(12.0)
                        .color(if is_warn { theme::accent_yellow() } else { theme::text_primary() }),
                    with_tooltip(
                        icon_btn(IconKind::Close, theme::text_muted(), Message::DismissNotice, theme::btn_ghost, [2, 5]),
                        "Dismiss message",
                    ),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            )
            .padding([6, 10])
            .max_width(max_toast_w)
            .style(move |_| container::Style {
                background: Some(iced::Background::Color(iced::Color::from_rgba(0.10, 0.11, 0.13, 0.96))),
                border: iced::Border {
                    color: toast_border,
                    width: 1.2,
                    radius: 6.0.into(),
                },
                shadow: iced::Shadow::default(),
                snap: true,
                text_color: None,
            });
            layers = layers.push(
                container(toast)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Left)
                    .align_y(iced::alignment::Vertical::Bottom)
                    .padding(iced::Padding { top: 0.0, right: 16.0, bottom: 86.0, left: 266.0 }),
            );
        }

        layers.into()
    }
}

