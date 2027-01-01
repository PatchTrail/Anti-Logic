//! Top-level Anti-Logic UI layout (`impl TaktApp` view composition).
//! Extracted from `main.rs` so state/update logic and UI layout stay cleanly separated.

use super::*;
use iced::widget::column;

fn format_fx_param(val: f32, d: &daw_core::ParamDescriptor) -> String {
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
        let proj_title: String = {
            let base = crate::timeline::truncate_canvas_text(&self.project.name, 96.0, 11.0);
            if self.dirty { format!("{base} *") } else { base }
        };
        let left_controls = row![
            image(self.logo_handle.clone()).width(Length::Fixed(22.0)).height(Length::Fixed(22.0)),
            text("ANTI-LOGIC").size(12.5).color(theme::TEXT_PRIMARY),
            text("/").size(11).color(theme::TEXT_MUTED),
            text(proj_title).size(11.0).color(theme::LCD_TEAL),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(20.0)).style(theme::divider_v_style),
            icon_btn(IconKind::FileNew, theme::TEXT_SECONDARY, Message::NewProject, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::FolderOpen, theme::TEXT_SECONDARY, Message::OpenProject, theme::btn_ghost, [5, 6]),
            button(text("Recent").size(10))
                .style(theme::btn_tab(self.recent_menu_open))
                .padding([5, 6])
                .on_press(Message::ToggleRecentMenu),
            icon_btn(IconKind::Save, theme::TEXT_SECONDARY, Message::SaveProject, theme::btn_ghost, [5, 6]),
            button(text(".alo").size(10))
                .style(theme::btn_control)
                .padding([5, 6])
                .on_press(Message::SaveProjectAs),
            icon_btn(IconKind::ImportAudio, theme::TEXT_SECONDARY, Message::ImportAudio, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::Bounce, theme::TEXT_SECONDARY, Message::BounceWav, theme::btn_ghost, [5, 6]),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(20.0)).style(theme::divider_v_style),
            icon_btn(IconKind::Undo, theme::TEXT_SECONDARY, Message::Undo, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::Redo, theme::TEXT_SECONDARY, Message::Redo, theme::btn_ghost, [5, 6]),
            tour::highlight_box(
                tour_hl == tour::TourHighlight::PluginsAndPrefs,
                button(
                    row![
                        icon(IconKind::Plugin, 12.0, if self.scanned_plugins.is_empty() { theme::TEXT_SECONDARY } else { theme::LCD_TEAL }),
                        text(if self.plugin_scan_rx.is_some() && self.scanned_plugins.is_empty() {
                            "Scanning...".to_string()
                        } else if self.scanned_plugins.is_empty() {
                            "Plugins".to_string()
                        } else {
                            format!("Plugins ({})", self.scanned_plugins.len())
                        })
                        .size(11),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .style(if self.clap_browser_open { theme::btn_blue } else { theme::btn_control })
                .padding([5, 8])
                .on_press(Message::ToggleClapBrowser)
                .into(),
            ),
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center);

        let transport_cluster = row![
            icon_btn(IconKind::Rewind, theme::TEXT_PRIMARY, Message::Rewind, theme::btn_control, [6, 8]),
            icon_btn(IconKind::Stop, theme::TEXT_PRIMARY, Message::Stop, theme::btn_control, [6, 8]),
            tour::highlight_box(
                tour_hl == tour::TourHighlight::Play,
                icon_btn(
                    if self.playing { IconKind::Pause } else { IconKind::Play },
                    if self.playing { iced::Color::WHITE } else { theme::ACCENT_GREEN },
                    Message::TogglePlay,
                    if self.playing { theme::btn_green } else { theme::btn_control },
                    [6, 10],
                )
                .into(),
            ),
            icon_btn(
                IconKind::Record,
                if self.recording { iced::Color::WHITE } else { theme::ACCENT_RED },
                Message::ToggleRecord,
                if self.recording { theme::btn_red } else { theme::btn_control },
                [6, 8],
            ),
            icon_btn(
                IconKind::Cycle,
                if self.project.loop_enabled {
                    iced::Color::from_rgb(0.08, 0.07, 0.03)
                } else {
                    theme::ACCENT_YELLOW
                },
                Message::ToggleLoop,
                theme::btn_cycle(self.project.loop_enabled),
                [6, 8],
            ),
            button(text(if self.metronome_on { "Click ON" } else { "Click" }).size(10))
                .style(theme::btn_tab(self.metronome_on))
                .padding([5, 8])
                .on_press(Message::ToggleMetronome),
        ]
        .spacing(3)
        .align_y(iced::Alignment::Center);

        let lcd = container(
            row![
                column![
                    text("POSITION").size(7.5).color(theme::LCD_MUTED),
                    text(bbt).size(13).font(iced::Font::MONOSPACE).color(theme::LCD_TEXT),
                ]
                .width(Length::Fixed(78.0))
                .spacing(1)
                .align_x(iced::Alignment::Center),
                container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(22.0)).style(theme::divider_v_style),
                column![
                    text("TEMPO").size(7.5).color(theme::LCD_MUTED),
                    text_input("BPM", &self.bpm_draft)
                        .id(iced::widget::Id::new(TEXT_INPUT_IDS[0]))
                        .style(theme::lcd_input_style)
                        .font(iced::Font::MONOSPACE)
                        .on_input(Message::BpmInputChanged)
                        .on_submit(Message::BpmCommit)
                        .size(11.5)
                        .padding([1, 3])
                        .width(Length::Fixed(44.0)),
                ]
                .width(Length::Fixed(46.0))
                .spacing(1)
                .align_x(iced::Alignment::Center),
                column![
                    text("SIG").size(7.5).color(theme::LCD_MUTED),
                    button(
                        text(format!("{}/{}", self.project.time_sig.0, self.project.time_sig.1))
                            .size(11.5)
                            .font(iced::Font::MONOSPACE)
                            .color(theme::LCD_TEAL),
                    )
                    .style(theme::btn_ghost)
                    .padding([0, 2])
                    .on_press(Message::CycleTimeSig),
                ]
                .width(Length::Fixed(34.0))
                .spacing(1)
                .align_x(iced::Alignment::Center),
                container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(22.0)).style(theme::divider_v_style),
                column![
                    text("CPU / XR").size(7.5).color(theme::LCD_MUTED),
                    text(format!("{:5.1}% | {:<2}", self.cpu_load * 100.0, self.xruns))
                        .size(10)
                        .font(iced::Font::MONOSPACE)
                        .color(if self.xruns > 0 { theme::ACCENT_RED } else { theme::LCD_TEXT }),
                ]
                .width(Length::Fixed(74.0))
                .spacing(2)
                .align_x(iced::Alignment::Center),
                container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(22.0)).style(theme::divider_v_style),
                column![
                    text("NOTE").size(7.5).color(theme::LCD_MUTED),
                    text(&self.last_note_label)
                        .size(10)
                        .font(iced::Font::MONOSPACE)
                        .wrapping(iced::widget::text::Wrapping::None)
                        .color(theme::LCD_TEAL),
                ]
                .width(Length::Fixed(88.0))
                .height(Length::Fixed(28.0))
                .spacing(2)
                .clip(true)
                .align_x(iced::Alignment::Center),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center),
        )
        .padding([3, 8])
        .style(theme::lcd_style);

        let right_controls = row![
            tour::highlight_box(
                tour_hl == tour::TourHighlight::LoopRecAndKeys,
                icon_label_btn(
                    IconKind::Cycle,
                    "Loop",
                    if self.looper_open { iced::Color::WHITE } else { theme::ACCENT_YELLOW },
                    Message::ToggleLooperBar,
                    theme::btn_tab(self.looper_open),
                )
                .into(),
            ),
            icon_label_btn(
                IconKind::SoundFontKeys,
                "Keys",
                if self.keys_strip_open { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                Message::ToggleKeysStrip,
                theme::btn_tab(self.keys_strip_open),
            ),
            icon_btn(IconKind::Panic, theme::ACCENT_AMBER, Message::Panic, theme::btn_control, [5, 6]),
            tour::highlight_box(
                tour_hl == tour::TourHighlight::PluginsAndPrefs,
                button(text("Prefs").size(10.5))
                    .style(theme::btn_tab(self.settings_open))
                    .padding([5, 7])
                    .on_press(Message::ToggleSettings)
                    .into(),
            ),
            icon_label_btn(
                IconKind::Help,
                "?",
                if self.manual_open { iced::Color::WHITE } else { theme::LCD_TEAL },
                Message::ToggleManual,
                if self.manual_open { theme::btn_blue } else { theme::btn_control },
            ),
            icon_btn(
                IconKind::Drawer,
                if self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized) {
                    iced::Color::WHITE
                } else {
                    theme::TEXT_SECONDARY
                },
                Message::ToggleInspector,
                theme::btn_tab(self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized)),
                [5, 6],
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
                        text(label).size(11.0),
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
                        icon(IconKind::Drawer, 11.0, theme::LCD_TEAL),
                        text("INSPECTOR (drag)").size(9.5).color(theme::TEXT_PRIMARY),
                        space::horizontal(),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .on_press(Message::BeginDrag(DragHandle::FloatMove(PanelId::Inspector)))
                .interaction(mouse::Interaction::Grab),
                icon_btn(IconKind::Minimize, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Inspector, PanelMode::Minimized), theme::btn_ghost, [2, 4]),
                icon_btn(IconKind::Redock, theme::LCD_TEAL, Message::RedockPanel(PanelId::Inspector), theme::btn_ghost, [2, 4]),
            ]
            .spacing(2)
            .align_y(iced::Alignment::Center)
            .into()
        } else {
            row![
                text("TRACKS · click to select").size(9.5).color(theme::TEXT_MUTED),
                space::horizontal(),
                icon_btn(
                    IconKind::Undock,
                    theme::TEXT_SECONDARY,
                    Message::SetPanelMode(PanelId::Inspector, PanelMode::Undocked { x: 24.0, y: 74.0, w: self.inspector_w.max(260.0), h: 560.0 }),
                    theme::btn_ghost,
                    [2, 4],
                ),
                icon_btn(
                    IconKind::Minimize,
                    theme::TEXT_SECONDARY,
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
                .text_size(11)
                .placeholder("+ Add Track...")
                .width(Length::Fill),
            scrollable(track_list).style(theme::scrollable_style).height(Length::Fixed(186.0)),
            container(space::vertical().height(1)).width(Length::Fill).height(Length::Fixed(1.0)).style(theme::divider_v_style),
            text("CHANNEL STRIP").size(9.5).color(theme::TEXT_MUTED),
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
                        .size(12)
                        .padding([4, 7]),
                )
                .push(
                    column![
                        text("INSTRUMENT").size(8.5).color(theme::TEXT_MUTED),
                        pick_list(inst_opts, Some(cur_inst), Message::SwitchTrackInstrument)
                            .style(theme::pick_list_style)
                            .menu_style(theme::menu_style)
                            .text_size(11)
                            .width(Length::Fill),
                        text(format!(
                            "{} · {} clip(s){}{}",
                            inst_label,
                            t.clips.len(),
                            if t.clips.iter().any(|c| c.loop_enabled()) { " · LOOP" } else { "" },
                            if t.locked { " · LOCKED" } else { "" }
                        ))
                            .size(9.5)
                            .color(theme::TEXT_MUTED),
                    ]
                    .spacing(3),
                )
                .push(
                    row![
                        button(text("M").size(11))
                            .style(theme::btn_mute(t.strip.muted))
                            .padding([4, 10])
                            .on_press(Message::ToggleMute(tid)),
                        button(text("S").size(11))
                            .style(theme::btn_solo(t.solo))
                            .padding([4, 10])
                            .on_press(Message::ToggleSolo(tid)),
                        button(
                            row![
                                icon(
                                    IconKind::Mic,
                                    11.0,
                                    if self.mic_armed { iced::Color::WHITE } else { theme::ACCENT_RED }
                                ),
                                text("Mic").size(9.5),
                            ]
                            .spacing(3)
                            .align_y(iced::Alignment::Center),
                        )
                        .style(if self.mic_armed { theme::btn_red } else { theme::btn_control })
                        .padding([4, 7])
                        .on_press(Message::ToggleMicArm),
                        space::horizontal(),
                        tour::highlight_box(
                            tour_hl == tour::TourHighlight::DuplicateTrack,
                            icon_btn(
                                IconKind::Copy,
                                theme::TEXT_SECONDARY,
                                Message::DuplicateTrack(tid),
                                theme::btn_neutral,
                                [4, 6],
                            )
                            .into(),
                        ),
                        tour::highlight_box(
                            tour_hl == tour::TourHighlight::LockAndDrums,
                            icon_btn(
                                if t.locked { IconKind::Lock } else { IconKind::Unlock },
                                if t.locked { iced::Color::from_rgb(0.10, 0.07, 0.02) } else { theme::TEXT_SECONDARY },
                                Message::ToggleTrackLock(tid),
                                if t.locked { theme::btn_yellow } else { theme::btn_neutral },
                                [4, 6],
                            )
                            .into(),
                        ),
                        icon_btn(
                            IconKind::Trash,
                            if t.locked { theme::TEXT_MUTED } else { theme::TEXT_SECONDARY },
                            Message::DeleteTrack(tid),
                            theme::btn_neutral,
                            [4, 6],
                        ),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .push(
                    container(
                        column![
                            row![
                                text("VOLUME (Track Level)").size(8.5).color(theme::TEXT_MUTED),
                                space::horizontal(),
                                text(format!("{:+.1} dB", t.strip.gain_db)).size(10.5).color(theme::LCD_TEAL),
                            ],
                            slider(-48.0..=6.0, t.strip.gain_db, Message::TrackGainChanged)
                                .step(0.5_f32)
                                .style(theme::fader_style),
                            row![
                                text("PAN (L / R)").size(8.5).color(theme::TEXT_MUTED),
                                space::horizontal(),
                                text(format!("{:+.2}", t.strip.pan)).size(10.5).color(theme::TEXT_SECONDARY),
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
        inspector_col = inspector_col
            .push(space::vertical())
            .push(
                container(
                    column![
                        row![
                            text("MASTER OUTPUT (L/R)").size(9).color(theme::TEXT_MUTED),
                            space::horizontal(),
                            text(peak_db_label(peak_max))
                                .size(10)
                                .color(if peak_max > 0.95 {
                                    theme::ACCENT_RED
                                } else if peak_max > 0.72 {
                                    theme::ACCENT_YELLOW
                                } else {
                                    theme::LCD_TEAL
                                }),
                        ],
                        Canvas::new(MeterProgram {
                            peak_l: self.peak_l,
                            peak_r: self.peak_r,
                        })
                        .width(Length::Fill)
                        .height(Length::Fixed(24.0)),
                        text("Combined peak of all active tracks").size(8.5).color(theme::TEXT_MUTED),
                    ]
                    .spacing(3),
                )
                .padding(7)
                .style(theme::well_style),
            )
            .push(text(&self.status_line).size(9.5).color(theme::TEXT_MUTED));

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
            selected_clip: self.selected_clip,
            modifiers: self.kb_modifiers,
            scroll_x_beats: self.scroll_x_beats,
            scroll_y_px: self.scroll_y_px,
            px_per_beat: self.px_per_beat,
            grid_cache: &self.grid_cache,
            clips_cache: &self.clips_cache,
            peaks: &self.peaks,
            live_rec_preview,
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
                    .size(11.0)
                    .color(theme::TEXT_PRIMARY),
                text("·").size(10.0).color(theme::TEXT_MUTED),
                text("Right-click clip = menu / fades")
                    .size(9.5)
                    .color(theme::TEXT_MUTED),
                space::horizontal(),
                button(
                    row![
                        icon(
                            IconKind::Mic,
                            11.0,
                            if self.mic_armed || self.mic_rec_active {
                                iced::Color::WHITE
                            } else {
                                theme::ACCENT_RED
                            }
                        ),
                        text(if self.mic_rec_active { "REC" } else { "Mic" }).size(9.5),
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
                button(text("+Chords").size(9.5))
                    .style(theme::btn_blue)
                    .padding([3, 6])
                    .on_press(Message::InsertChordProgression(self.chord_mood)),
                button(text(self.chord_mood.label()).size(9.0))
                    .style(theme::btn_ghost)
                    .padding([3, 5])
                    .on_press(Message::CycleChordMood),
                button(text("+MID").size(9.5))
                    .style(theme::btn_control)
                    .padding([3, 6])
                    .on_press(Message::ImportMidiFile),
                button(text("MID↗").size(9.5))
                    .style(theme::btn_control)
                    .padding([3, 6])
                    .on_press(Message::ExportMidiFile),
                button(text("Stems").size(9.5))
                    .style(theme::btn_control)
                    .padding([3, 6])
                    .on_press(Message::BounceStems),
                button(text("Follow").size(10.0))
                    .style(theme::btn_tab(self.timeline_follow_playhead))
                    .padding([3, 7])
                    .on_press(Message::ToggleTimelineFollow),
                button(text("Del Clip").size(10.5))
                    .style(theme::btn_control)
                    .padding([3, 8])
                    .on_press(Message::DeleteSelectedClip),
                button(text("Fit").size(10.5)).style(theme::btn_control).padding([3, 8]).on_press(Message::FitTimeline),
                icon_btn(IconKind::ZoomOut, theme::TEXT_SECONDARY, Message::ZoomOut, theme::btn_ghost, [3, 5]),
                icon_btn(IconKind::ZoomIn, theme::TEXT_SECONDARY, Message::ZoomIn, theme::btn_ghost, [3, 5]),
                icon_label_btn(
                    IconKind::Drawer,
                    if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) { "Hide Editor" } else { "Editor" },
                    if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::ToggleDrawer,
                    theme::btn_tab(self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized)),
                ),
            ]
            .spacing(5)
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
                        .size(10.0)
                        .color(theme::ACCENT_YELLOW),
                        space::horizontal(),
                        button(text("Dismiss").size(9.5))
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
                    if self.drawer_tab == DrawerTab::PianoRoll { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::SelectDrawerTab(DrawerTab::PianoRoll),
                    theme::btn_tab(self.drawer_tab == DrawerTab::PianoRoll),
                ),
                icon_label_btn(
                    IconKind::Automation,
                    "Automation",
                    if self.drawer_tab == DrawerTab::Automation { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::SelectDrawerTab(DrawerTab::Automation),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Automation),
                ),
                icon_label_btn(
                    IconKind::SmartControls,
                    "Instrument & FX",
                    if self.drawer_tab == DrawerTab::Instrument { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::SelectDrawerTab(DrawerTab::Instrument),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Instrument),
                ),
                space::horizontal(),
            ]
            .spacing(5)
            .align_y(iced::Alignment::Center);

            if is_float {
                tab_bar = tab_bar.push(
                    mouse_area(text("⠿ Drag").size(10).color(theme::LCD_TEAL))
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
                        .push(icon_btn(IconKind::ChevronDown, theme::TEXT_SECONDARY, Message::PianoOctDown, theme::btn_control, [4, 6]))
                        .push(icon_btn(IconKind::ChevronUp, theme::TEXT_SECONDARY, Message::PianoOctUp, theme::btn_control, [4, 6]));
                }
                let sel_count = self.selected_notes.len();
                let iso_label = if self.piano_isolate_notes && sel_count > 0 {
                    format!("Solo Sel ({sel_count})")
                } else if sel_count > 1 {
                    format!("Solo Sel ({sel_count})")
                } else {
                    "Solo Sel".into()
                };
                let mute_label = if sel_count > 1 { format!("Mute ({sel_count})") } else { "Mute Note".into() };
                let del_label = if sel_count > 1 { format!("Del ({sel_count})") } else { "Del Note".into() };
                let iso_on = self.piano_isolate_notes && sel_count > 0;
                tab_bar = tab_bar
                    .push(
                        button(text("Follow").size(10.0))
                            .style(theme::btn_tab(self.piano_follow_playhead))
                            .padding([4, 7])
                            .on_press(Message::TogglePianoFollow),
                    )
                    .push(button(text("-").size(10.5)).style(theme::btn_control).padding([4, 7]).on_press(Message::PianoZoomOut))
                    .push(button(text("+").size(10.5)).style(theme::btn_control).padding([4, 7]).on_press(Message::PianoZoomIn))
                    .push(button(text("Fit").size(10.0)).style(theme::btn_control).padding([4, 7]).on_press(Message::PianoZoomFit))
                    .push(
                        button(text(iso_label).size(10.5))
                            .style(theme::btn_cycle(iso_on))
                            .padding([4, 8])
                            .on_press(Message::ToggleIsolateNotes),
                    )
                    .push(button(text(mute_label).size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::ToggleSelectedNoteMute))
                    .push(button(text(del_label).size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::DeleteSelectedNote));
            }
            if is_float {
                tab_bar = tab_bar
                    .push(icon_btn(IconKind::Minimize, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Editor, PanelMode::Minimized), theme::btn_ghost, [3, 5]))
                    .push(icon_btn(IconKind::Redock, theme::LCD_TEAL, Message::RedockPanel(PanelId::Editor), theme::btn_ghost, [3, 5]));
            } else {
                tab_bar = tab_bar
                    .push(icon_btn(IconKind::Undock, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Editor, PanelMode::Undocked { x: 260.0, y: 310.0, w: 960.0, h: 420.0 }), theme::btn_ghost, [3, 5]))
                    .push(icon_btn(IconKind::Minimize, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Editor, PanelMode::Minimized), theme::btn_ghost, [3, 5]));
            }

            let helper_bar: Element<'_, Message> = row![
                text(match self.drawer_tab {
                    DrawerTab::PianoRoll => "Click = add · Drag = move · Shift+drag = select · Alt+drag = mute · Ctrl+wheel = zoom",
                    DrawerTab::Automation => "Click = add node · Drag = reshape curve · Right-click = delete node",
                    DrawerTab::Instrument => "Edit instrument params, SoundFont presets, or insert/toggle FX",
                })
                .size(9.5)
                .color(theme::TEXT_MUTED),
                space::horizontal(),
                text(crate::timeline::truncate_canvas_text(&self.notice, 260.0, 9.5))
                    .size(9.5)
                    .color(theme::ACCENT_YELLOW),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center)
            .into();

            let drawer_body: Element<'_, Message> = match self.drawer_tab {
                DrawerTab::PianoRoll => {
                    if let Some(tid) = self.selected_track
                        && let Some(track) = self.project.tracks.iter().find(|t| t.id == tid)
                        && let Some(cid) = self.selected_clip
                        && let Some(clip) = track.clips.iter().find(|c| c.id() == cid)
                        && matches!(clip, Clip::Midi { .. })
                    {
                        let drum_pads = match track.instrument.as_ref().map(|d| &d.kind) {
                            Some(DeviceKind::DrumSampler { pads, .. }) => Some(pads.as_slice()),
                            _ => None,
                        };
                        let (lo, hi) = if drum_pads.is_some() {
                            (36, 51)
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
                    } else {
                        container(text("Select or create a MIDI region on the timeline.").color(theme::TEXT_MUTED))
                            .padding(16)
                            .into()
                    }
                }
                DrawerTab::Automation => {
                    let choices = self.automation_choices();
                    if let (Some(tid), false) = (self.selected_track, choices.is_empty()) {
                        let sel_idx = self.auto_target_idx.min(choices.len() - 1);
                        let sel = choices[sel_idx].clone();
                        let lane = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .and_then(|t| t.automation.iter().find(|l| l.target == sel.target));
                        let total_beats = self
                            .project
                            .end_tick(&self.tempo_map, self.sample_rate)
                            .as_beats_f64()
                            .max(16.0) as f32;
                        let curve_opts = vec![
                            "Linear".to_string(),
                            "Step".to_string(),
                            "EaseIn".to_string(),
                            "EaseOut".to_string(),
                        ];
                        let cur_curve = format!("{:?}", self.auto_curve);
                        let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                            self.inspector_w + 14.0
                        } else {
                            0.0
                        };
                        let avail_w = (self.win_size.width - insp - 96.0).max(200.0);
                        let fit_ppb = (avail_w / total_beats).clamp(2.0, 120.0);
                        let controls = row![
                            text("Target").size(11).color(theme::TEXT_MUTED),
                            pick_list(choices, Some(sel.clone()), Message::SelectAutoTarget)
                                .style(theme::pick_list_style)
                                .menu_style(theme::menu_style)
                                .text_size(11),
                            text("Curve").size(11).color(theme::TEXT_MUTED),
                            pick_list(curve_opts, Some(cur_curve), Message::SelectAutoCurve)
                                .style(theme::pick_list_style)
                                .menu_style(theme::menu_style)
                                .text_size(11),
                            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(18.0)).style(theme::divider_v_style),
                            button(text("Fade In").size(10.5))
                                .style(theme::btn_control)
                                .padding([3, 8])
                                .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::FadeIn)),
                            button(text("Fade Out").size(10.5))
                                .style(theme::btn_control)
                                .padding([3, 8])
                                .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::FadeOut)),
                            button(text("Swell").size(10.5))
                                .style(theme::btn_control)
                                .padding([3, 8])
                                .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::Swell)),
                            button(text("Clear").size(10.5))
                                .style(theme::btn_neutral)
                                .padding([3, 8])
                                .on_press(Message::ApplyAutoPreset(automation_view::AutoPreset::Clear)),
                        ]
                        .spacing(6)
                        .align_y(iced::Alignment::Center);
                        let canvas = Element::from(
                            Canvas::new(AutomationCanvas {
                                track_id: tid,
                                target: sel.target,
                                lane,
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
                    } else {
                        container(text("Select a track to edit automation.").color(theme::TEXT_MUTED))
                            .padding(16)
                            .into()
                    }
                }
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
                                        text("SUBTRACTIVE SYNTH").size(11.5).color(theme::TEXT_PRIMARY),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    row![
                                        text("Waveform").width(Length::Fixed(92.0)).size(11).color(theme::TEXT_SECONDARY),
                                        pick_list(opts, Some(wf_label), Message::WaveformSelected)
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(11),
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
                                            text(desc.name).width(Length::Fixed(92.0)).size(11).color(theme::TEXT_SECONDARY),
                                            slider(desc.min..=desc.max, val, move |v| Message::SynthParamChanged(id, v))
                                                .style(theme::slider_style(accent))
                                                .width(Length::Fill),
                                            container(
                                                text(format!("{val:.1} {}", desc.unit))
                                                    .size(10)
                                                    .color(theme::LCD_TEAL),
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
                                        text("DUAL-BANK DRUMS").size(11.0).color(theme::TEXT_PRIMARY),
                                        button(text(badge_label).size(9.5))
                                            .style(move |th, st| {
                                                if peeking {
                                                    theme::btn_cycle(true)(th, st)
                                                } else {
                                                    theme::btn_tab(active_b)(th, st)
                                                }
                                            })
                                            .padding([3, 7])
                                            .on_press(Message::ToggleDrumBank),
                                        space::horizontal(),
                                        text("A:").size(9.5).color(theme::TEXT_MUTED),
                                        pick_list(all_kits.clone(), cur_a, |k| Message::SelectDrumBankKit { bank_b: false, kit_id: k.id })
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(10.0)
                                            .width(Length::Fixed(132.0)),
                                        text("B:").size(9.5).color(theme::TEXT_MUTED),
                                        pick_list(all_kits, cur_b, |k| Message::SelectDrumBankKit { bank_b: true, kit_id: k.id })
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(10.0)
                                            .width(Length::Fixed(132.0)),
                                    ]
                                    .spacing(5)
                                    .align_y(iced::Alignment::Center),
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
                                            button(text(label).size(10.5))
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
                                            text(format!("Bank {} Pad {} ({}) choke={:?}  |  1-8/NP 1-8 · NP.+1-8 (9-16) · 9 Flip Bank · Hold Shift Peek", if active_b { "B" } else { "A" }, pi + 1, pad.name, pad.choke_group)).size(9.5).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            button(text(if pad.muted { "Unmute" } else { "Mute" }).size(10.5))
                                                .style(theme::btn_mute(pad.muted))
                                                .padding([3, 8])
                                                .on_press(Message::DrumPadToggleMute(pi)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                    card = card.push(
                                        row![
                                            text(format!("Gain {:.1}dB", pad.gain_db)).width(Length::Fixed(72.0)).size(10).color(theme::LCD_TEAL),
                                            slider(-48.0..=12.0, pad.gain_db, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::GainDb as u32, v))
                                                .style(theme::slider_style(accent)),
                                            text(format!("Pan {:+.2}", pad.pan)).width(Length::Fixed(60.0)).size(10).color(theme::TEXT_SECONDARY),
                                            slider(-1.0..=1.0, pad.pan, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::Pan as u32, v))
                                                .style(theme::slider_style(accent)),
                                            text(format!("Tune {:+.0}st", pad.tune_semitones)).width(Length::Fixed(64.0)).size(10).color(theme::TEXT_SECONDARY),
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
                                        text("SOUNDFONT PLAYER (SF2)").size(11.5).color(theme::TEXT_PRIMARY),
                                        space::horizontal(),
                                        button(text("Load .sf2").size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::LoadCustomSoundFont),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    row![
                                        text("Preset").size(11).color(theme::TEXT_SECONDARY),
                                        pick_list(preset_choices, Some(cur_preset), Message::SelectSoundFontPreset)
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(11)
                                            .width(Length::Fixed(180.0)),
                                        container(text(format!("B{bank}:P{program}")).size(10.5).color(theme::LCD_TEAL)).padding([3, 7]).style(theme::well_style),
                                        button(text("-").size(10.5)).style(theme::btn_control).padding([3, 6]).on_press(Message::SoundFontProgramChanged(program.saturating_sub(1))),
                                        button(text("+").size(10.5)).style(theme::btn_control).padding([3, 6]).on_press(Message::SoundFontProgramChanged(program.saturating_add(1).min(127))),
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
                                            text(desc.name).width(Length::Fixed(104.0)).size(11).color(theme::TEXT_SECONDARY),
                                            slider(desc.min..=desc.max, *val, move |v| Message::SoundFontParamChanged(id, v))
                                                .style(theme::slider_style(accent)),
                                            container(text(format!("{val:.1}")).size(10).color(theme::LCD_TEAL))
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
                                        icon(IconKind::ClapPlug, 14.0, if loaded { theme::LCD_TEAL } else { theme::ACCENT_RED }),
                                        text(format!("{}: {plugin_name}", format.label())).size(11.5).color(if loaded {
                                            theme::TEXT_PRIMARY
                                        } else {
                                            theme::ACCENT_RED
                                        }),
                                        space::horizontal(),
                                        icon_label_btn(
                                            IconKind::ExternalUi,
                                            if ed_open { "Close Window" } else { "Pop-out UI" },
                                            if ed_open { iced::Color::WHITE } else { theme::TEXT_PRIMARY },
                                            Message::ToggleClapEditor(dev_id),
                                            if ed_open { theme::btn_blue } else { theme::btn_neutral },
                                        ),
                                        button(text("Save State").size(10.5))
                                            .style(theme::btn_neutral)
                                            .padding([5, 8])
                                            .on_press(Message::SaveClapStates),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    text("X11 CLAP/VST3 plugins float in a wrapped dark window while audio runs inside Anti-Logic.")
                                        .size(9.5)
                                        .color(theme::TEXT_MUTED),
                                ]
                                .spacing(5);
                                if !loaded {
                                    card = card.push(
                                        container(
                                            row![
                                                text("Plugin not installed — saved state & parameters are preserved safely.")
                                                    .size(10.0)
                                                    .color(theme::ACCENT_YELLOW),
                                                space::horizontal(),
                                                button(text("Rescan").size(9.5))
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
                                                .size(10.5)
                                                .padding([3, 7])
                                                .width(Length::Fill),
                                            button(text("Clear").size(9.5))
                                                .style(theme::btn_ghost)
                                                .padding([3, 6])
                                                .on_press(Message::ClearClapFilter),
                                            button(text(if self.clap_show_all_params {
                                                "Top 12".to_string()
                                            } else {
                                                format!("All ({})", filtered.len())
                                            }).size(9.5))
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
                                                text(&p.name).width(Length::Fixed(130.0)).size(10.5).color(theme::TEXT_SECONDARY),
                                                slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(dev_id, pid, v))
                                                    .style(theme::slider_style(accent)),
                                                container(text(format!("{:.2}", p.current)).size(9.5).color(theme::LCD_TEAL))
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
                                left_col = left_col.push(text(inst.display_name()).size(12));
                            }
                        }
                    } else {
                        let audio_sel = sel_track.and_then(|t| {
                            self.selected_clip.and_then(|cid| {
                                t.clips.iter().find(|c| c.id() == cid && matches!(c, Clip::Audio { .. })).map(|c| (t.id, c.id()))
                            })
                        });
                        let mut acard = column![
                            text("Audio Track — insert effects on the right.").size(11.5).color(theme::TEXT_MUTED),
                        ]
                        .spacing(8);
                        if let Some((tid, cid)) = audio_sel {
                            acard = acard.push(
                                row![
                                    button(text("Convert Melody to MIDI (CPU)").size(10.5))
                                        .style(theme::btn_blue)
                                        .padding([5, 10])
                                        .on_press(Message::ConvertClipToMidi(tid, cid)),
                                    button(text("Separate Stems (Demucs)").size(10.5))
                                        .style(theme::btn_control)
                                        .padding([5, 10])
                                        .on_press(Message::SeparateClipStems(tid, cid)),
                                    button(text("Poly MIDI (Basic Pitch)").size(10.5))
                                        .style(theme::btn_control)
                                        .padding([5, 10])
                                        .on_press(Message::ExtractPolyMidi(tid, cid)),
                                ]
                                .spacing(6),
                            );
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
                            icon(IconKind::SmartControls, 13.0, theme::LCD_TEAL),
                            text(if self.fx_scope_master { "MASTER BUS FX" } else { "TRACK INSERT FX" })
                                .size(11.5)
                                .color(theme::TEXT_PRIMARY),
                            space::horizontal(),
                            button(text("Track").size(10))
                                .style(theme::btn_tab(!self.fx_scope_master))
                                .padding([3, 8])
                                .on_press(Message::SetFxScopeMaster(false)),
                            button(text("Master").size(10))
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
                                            text("MASTER GAIN").size(9).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            text(format!("{:+.1} dB", self.project.master.gain_db)).size(10).color(theme::LCD_TEAL),
                                        ],
                                        slider(-24.0..=6.0, self.project.master.gain_db, Message::MasterGainChanged)
                                            .step(0.5_f32)
                                            .style(theme::fader_style),
                                        row![
                                            text("MASTER PAN").size(9).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            text(format!("{:+.2}", self.project.master.pan)).size(10).color(theme::TEXT_SECONDARY),
                                        ],
                                        slider(-1.0..=1.0, self.project.master.pan, Message::MasterPanChanged)
                                            .step(0.01_f32)
                                            .style(theme::slider_style(theme::LCD_TEAL)),
                                    ]
                                    .spacing(4),
                                )
                                .padding(8)
                                .style(theme::card_style),
                            )
                            .push(
                                row![
                                    button(text("+Filt").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_filter())),
                                    button(text("+EQ").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_eq())),
                                    button(text("+Cmp").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_compressor())),
                                    button(text("+Dly").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_delay())),
                                    button(text("+Rev").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_reverb())),
                                    button(text("+Drv").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_drive())),
                                    button(text("+Tune").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_pitch_correct())),
                                ]
                                .spacing(3),
                            );
                        for fx in &self.project.master.effects {
                            let fx_id = fx.id;
                            match &fx.kind {
                                DeviceKind::BuiltinEffect(params) => {
                                    let mut card = column![
                                        row![
                                            icon_btn(
                                                IconKind::Power,
                                                if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                Message::ToggleMasterEffectBypass(fx_id),
                                                if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                [3, 5],
                                            ),
                                            text(params.kind_name()).size(11.5).color(if fx.bypassed { theme::TEXT_MUTED } else { theme::TEXT_PRIMARY }),
                                            space::horizontal(),
                                            icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveMasterEffect(fx_id), theme::btn_ghost, [3, 5]),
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
                                                text(d.name).width(Length::Fixed(78.0)).size(10).color(theme::TEXT_SECONDARY),
                                                slider(d.min..=d.max, val, move |v| Message::MasterEffectParamChanged(fx_id, pid, v))
                                                    .style(theme::slider_style(theme::ACCENT_YELLOW)),
                                                container(text(val_label).size(9.5).color(theme::LCD_TEAL))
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
                                                if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                Message::ToggleMasterEffectBypass(fx_id),
                                                if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                [3, 5],
                                            ),
                                            text(format!("{}: {plugin_name}", format.label())).size(11).color(if loaded { theme::TEXT_PRIMARY } else { theme::ACCENT_RED }),
                                            space::horizontal(),
                                            icon_btn(IconKind::ExternalUi, if ed_open { iced::Color::WHITE } else { theme::TEXT_PRIMARY }, Message::ToggleClapEditor(fx_id), if ed_open { theme::btn_blue } else { theme::btn_neutral }, [3, 5]),
                                            icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveMasterEffect(fx_id), theme::btn_ghost, [3, 5]),
                                        ]
                                        .spacing(4)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(4);
                                    if !loaded {
                                        card = card.push(text("Missing — state preserved").size(10).color(theme::ACCENT_YELLOW));
                                    } else if let Some(params) = self.clap_params.get(&fx_id) {
                                        for p in params.iter().take(6) {
                                            let pid = p.id;
                                            card = card.push(
                                                row![
                                                    text(&p.name).width(Length::Fixed(86.0)).size(10).color(theme::TEXT_SECONDARY),
                                                    slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v))
                                                        .style(theme::slider_style(theme::LCD_TEAL)),
                                                    container(text(format!("{:.2}", p.current)).size(9.5).color(theme::LCD_TEAL))
                                                        .padding([1, 4])
                                                        .width(Length::Fixed(44.0))
                                                        .style(theme::well_style),
                                                ]
                                                .spacing(4)
                                                .align_y(iced::Alignment::Center),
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
                                button(text("+Filt").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_filter())),
                                button(text("+EQ").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_eq())),
                                button(text("+Cmp").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_compressor())),
                                button(text("+Dly").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_delay())),
                                button(text("+Rev").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_reverb())),
                                button(text("+Drv").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_drive())),
                                button(text("+Tune").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_pitch_correct())),
                            ]
                            .spacing(3),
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
                                                    if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                    Message::ToggleEffectBypass(fx_id),
                                                    if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                    [3, 5],
                                                ),
                                                text(params.kind_name()).size(11.5).color(if fx.bypassed {
                                                    theme::TEXT_MUTED
                                                } else {
                                                    theme::TEXT_PRIMARY
                                                }),
                                                space::horizontal(),
                                                icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveEffect(fx_id), theme::btn_ghost, [3, 5]),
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
                                                    text(d.name).width(Length::Fixed(78.0)).size(10).color(theme::TEXT_SECONDARY),
                                                    slider(d.min..=d.max, val, move |v| Message::EffectParamChanged(fx_id, pid, v))
                                                        .style(theme::slider_style(theme::ACCENT_BLUE)),
                                                    container(text(val_label).size(9.5).color(theme::LCD_TEAL))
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
                                                    if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                    Message::ToggleEffectBypass(fx_id),
                                                    if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                    [3, 5],
                                                ),
                                                text(format!("{}: {plugin_name}", format.label())).size(11).color(if loaded {
                                                    theme::TEXT_PRIMARY
                                                } else {
                                                    theme::ACCENT_RED
                                                }),
                                                space::horizontal(),
                                                icon_btn(
                                                    IconKind::ExternalUi,
                                                    if ed_open { iced::Color::WHITE } else { theme::TEXT_PRIMARY },
                                                    Message::ToggleClapEditor(fx_id),
                                                    if ed_open { theme::btn_blue } else { theme::btn_neutral },
                                                    [3, 5],
                                                ),
                                                icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveEffect(fx_id), theme::btn_ghost, [3, 5]),
                                            ]
                                            .spacing(4)
                                            .align_y(iced::Alignment::Center),
                                        ]
                                        .spacing(4);
                                        if !loaded {
                                            card = card.push(
                                                row![
                                                    text("Plugin missing — state preserved").size(10).color(theme::ACCENT_YELLOW),
                                                    space::horizontal(),
                                                    button(text("Rescan").size(9.5))
                                                        .style(theme::btn_control)
                                                        .padding([2, 7])
                                                        .on_press(Message::ScanClapPlugins),
                                                ]
                                                .align_y(iced::Alignment::Center),
                                            );
                                        } else if let Some(params) = self.clap_params.get(&fx_id) {
                                            for p in params.iter().take(6) {
                                                let pid = p.id;
                                                card = card.push(
                                                    row![
                                                        text(&p.name).width(Length::Fixed(86.0)).size(10).color(theme::TEXT_SECONDARY),
                                                        slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v))
                                                            .style(theme::slider_style(theme::LCD_TEAL)),
                                                        container(text(format!("{:.2}", p.current)).size(9.5).color(theme::LCD_TEAL))
                                                            .padding([1, 4])
                                                            .width(Length::Fixed(44.0))
                                                            .style(theme::well_style),
                                                    ]
                                                    .spacing(4)
                                                    .align_y(iced::Alignment::Center),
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
                            icon(IconKind::ClapPlug, 12.0, theme::LCD_TEAL),
                            text(if self.scanned_plugins.is_empty() {
                                "PLUGINS (CLAP / VST3)".to_string()
                            } else {
                                format!("PLUGINS ({})", self.scanned_plugins.len())
                            })
                            .size(10.5)
                            .color(theme::TEXT_PRIMARY),
                            space::horizontal(),
                            button(text(if self.scanned_plugins.is_empty() { "Scan..." } else { "Browse..." }).size(10))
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
                                    .text_size(10.5)
                                    .placeholder("+ Add Plugin Instrument Track...")
                                    .width(Length::Fill),
                            );
                        }
                        if !clap_fxs.is_empty() {
                            clap_card = clap_card.push(
                                pick_list(clap_fxs, None::<ClapChoice>, if self.fx_scope_master { Message::AddClapMasterEffect } else { Message::AddClapEffect })
                                    .style(theme::pick_list_style)
                                    .menu_style(theme::menu_style)
                                    .text_size(10.5)
                                    .placeholder(if self.fx_scope_master { "+ Add Master Plugin Effect..." } else { "+ Add Track Plugin Effect..." })
                                    .width(Length::Fill),
                            );
                        }
                    } else {
                        clap_card = clap_card.push(
                            text("Click Scan... to discover installed CLAP & VST3 synths & effects.").size(9.5).color(theme::TEXT_MUTED),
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
                self.metronome_on,
                self.quantize_idx,
            ));
        }
        if self.keys_strip_open {
            let strip_accent = sel_track
                .map(|t| theme::track_color(t.color_index))
                .unwrap_or(theme::ACCENT_BLUE);
            let drum_labels = sel_track.and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                Some(DeviceKind::DrumSampler { pads, pads_b, .. }) => {
                    let bp = if self.effective_drum_bank_b() { pads_b } else { pads };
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
                                text(format!("O{}", self.kb.octave)).size(9.5).font(iced::Font::MONOSPACE).color(theme::LCD_TEAL).width(Length::Fixed(18.0)),
                                button(text("-").size(9.5)).style(theme::btn_control).padding([1, 5]).on_press(Message::OctaveDown),
                                button(text("+").size(9.5)).style(theme::btn_control).padding([1, 5]).on_press(Message::OctaveUp),
                            ]
                            .spacing(2)
                            .align_y(iced::Alignment::Center),
                            row![
                                text(format!("V{}", self.kb.velocity)).size(9.5).font(iced::Font::MONOSPACE).color(theme::TEXT_SECONDARY).width(Length::Fixed(28.0)),
                                button(text("-").size(9.5)).style(theme::btn_control).padding([1, 4]).on_press(Message::VelocityDown),
                                button(text("+").size(9.5)).style(theme::btn_control).padding([1, 4]).on_press(Message::VelocityUp),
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
            let mut rail = row![text("DOCK:").size(9.5).color(theme::TEXT_MUTED)].spacing(6).align_y(iced::Alignment::Center);
            if insp_min {
                rail = rail.push(icon_label_btn(IconKind::Redock, "Restore Inspector", theme::LCD_TEAL, Message::RedockPanel(PanelId::Inspector), theme::btn_control));
            }
            if ed_min {
                rail = rail.push(icon_label_btn(IconKind::Redock, "Restore Editor", theme::LCD_TEAL, Message::RedockPanel(PanelId::Editor), theme::btn_control));
            }
            rail = rail.push(space::horizontal());
        let notice_short = crate::timeline::truncate_canvas_text(&self.notice, 260.0, 9.5);
        if !notice_short.is_empty() {
            rail = rail.push(text(notice_short).size(9.5).color(theme::ACCENT_YELLOW));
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
                container(text("◢").size(9).color(theme::TEXT_MUTED)).padding([0, 3]),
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
                container(text("◢").size(9).color(theme::TEXT_MUTED)).padding([0, 3]),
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
            let px = (insp_off + mx).clamp(16.0, (self.win_size.width - 250.0).max(16.0));
            let py = (my + 110.0).clamp(60.0, (self.win_size.height - 350.0).max(60.0));
            let mut mcol = column![
                text(if is_audio { "AUDIO CLIP" } else { "MIDI CLIP" }).size(9.0).color(theme::LCD_TEAL),
            ]
            .spacing(3);
            if is_audio {
                mcol = mcol
                    .push(
                        button(text("Convert Melody to MIDI").size(11.0))
                            .style(theme::btn_blue)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::ConvertClipToMidi(tid, cid)),
                    )
                    .push(
                        button(text("Separate Stems (Demucs)").size(11.0))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::SeparateClipStems(tid, cid)),
                    )
                    .push(
                        button(text("Audio → MIDI (Basic Pitch)").size(11.0))
                            .style(theme::btn_control)
                            .padding([5, 10])
                            .width(Length::Fill)
                            .on_press(Message::ExtractPolyMidi(tid, cid)),
                    );
            } else {
                mcol = mcol.push(
                    button(text("Edit in Piano Roll").size(11.0))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::EditClipInPianoRoll(tid, cid)),
                );
            }
            mcol = mcol
                .push(
                    button(text(if is_looped { "Stop Looping (Ctrl+L)" } else { "Loop Clip (Ctrl+L)" }).size(11.0))
                        .style(if is_looped { theme::btn_blue } else { theme::btn_control })
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::ToggleClipLoop(tid, cid)),
                )
                .push(
                    button(text("Duplicate").size(11.0))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::DuplicateClip(tid, cid)),
                )
                .push(
                    button(text("Split at Playhead").size(11.0))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::SplitClipAtPlayhead(tid, cid)),
                );
            if !is_audio {
                mcol = mcol.push(
                    button(text("Quantize").size(11.0))
                        .style(theme::btn_neutral)
                        .padding([5, 10])
                        .width(Length::Fill)
                        .on_press(Message::QuantizeActiveClip),
                );
            }
            mcol = mcol
                .push(text("FADE IN (INDEPENDENT)").size(8.5).color(theme::TEXT_MUTED))
                .push(
                    row![
                        button(text("1b").size(10.0))
                            .style(theme::btn_neutral)
                            .padding([3, 6])
                            .on_press(Message::ApplyClipFadeIn(tid, cid, bar_ticks)),
                        button(text("Lin").size(10.0))
                            .style(if in_curve == AutomationCurve::Linear { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeInCurve(tid, cid, AutomationCurve::Linear)),
                        button(text("EaseIn").size(10.0))
                            .style(if in_curve == AutomationCurve::EaseIn { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeInCurve(tid, cid, AutomationCurve::EaseIn)),
                        button(text("EaseOut").size(10.0))
                            .style(if in_curve == AutomationCurve::EaseOut { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeInCurve(tid, cid, AutomationCurve::EaseOut)),
                    ]
                    .spacing(3),
                )
                .push(text("FADE OUT (INDEPENDENT)").size(8.5).color(theme::TEXT_MUTED))
                .push(
                    row![
                        button(text("1b").size(10.0))
                            .style(theme::btn_neutral)
                            .padding([3, 6])
                            .on_press(Message::ApplyClipFadeOut(tid, cid, bar_ticks)),
                        button(text("Lin").size(10.0))
                            .style(if out_curve == AutomationCurve::Linear { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeOutCurve(tid, cid, AutomationCurve::Linear)),
                        button(text("EaseIn").size(10.0))
                            .style(if out_curve == AutomationCurve::EaseIn { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeOutCurve(tid, cid, AutomationCurve::EaseIn)),
                        button(text("EaseOut").size(10.0))
                            .style(if out_curve == AutomationCurve::EaseOut { theme::btn_blue } else { theme::btn_neutral })
                            .padding([3, 5])
                            .width(Length::Fill)
                            .on_press(Message::SetClipFadeOutCurve(tid, cid, AutomationCurve::EaseOut)),
                    ]
                    .spacing(3),
                );
            if has_fades {
                mcol = mcol.push(
                    button(text("Clear Fades").size(10.5))
                        .style(theme::btn_neutral)
                        .padding([4, 8])
                        .width(Length::Fill)
                        .on_press(Message::ClearClipFades(tid, cid)),
                );
            }
            mcol = mcol.push(
                button(text("Delete Clip").size(11.0))
                    .style(theme::btn_red)
                    .padding([5, 10])
                    .width(Length::Fill)
                    .on_press(Message::Timeline(TimelineMsg::DeleteClip(tid, cid))),
            );
            let card = container(mcol)
                .padding(8)
                .width(Length::Fixed(238.0))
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

        if self.recent_menu_open {
            let mut list_col = column![].spacing(4);
            if self.app_config.recent_projects.is_empty() {
                list_col = list_col.push(
                    text("No recent projects yet. Open or save a .alo project to see it here.")
                        .size(11)
                        .color(theme::TEXT_MUTED),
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
                    let badge = if is_alo { "ALO" } else { "LEGACY" };
                    let badge_col = if is_alo { theme::LCD_TEAL } else { theme::ACCENT_AMBER };
                    let exists = p.exists();
                    let full_str = p.display().to_string();
                    list_col = list_col.push(
                        row![
                            button(
                                row![
                                    container(text(badge).size(8.5).color(iced::Color::from_rgb(0.06, 0.07, 0.09)))
                                        .padding([2, 5])
                                        .style(move |_| container::Style {
                                            background: Some(iced::Background::Color(badge_col)),
                                            border: iced::Border { radius: 3.0.into(), ..Default::default() },
                                            ..Default::default()
                                        }),
                                    column![
                                        text(name).size(11.5).color(if exists { theme::TEXT_PRIMARY } else { theme::TEXT_MUTED }),
                                        text(full_str).size(9.0).color(theme::TEXT_MUTED),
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
                                theme::TEXT_MUTED,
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
                        text("RECENT PROJECTS").size(12.5).color(theme::TEXT_PRIMARY),
                        space::horizontal(),
                        button(text("Close").size(10.5))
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
            layers = layers.push(
                container(card)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .style(|_| container::Style {
                        background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                        ..Default::default()
                    }),
            );
        }

        if self.clap_browser_open {
            let has_track = self.selected_track.is_some();
            layers = layers.push(
                container(clap_browser::render_clap_browser(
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
            );
        }

        if self.settings_open {
            layers = layers.push(
                container(settings::render_settings(
                    &self.app_config,
                    &self.keymap,
                    self.listening_shortcut,
                    &self.installed_models,
                    &self.mic_devices,
                    self.selected_mic_label(),
                    &self.layout_name_draft,
                    &self.plugin_path_draft,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_| container::Style {
                    background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
            );
        }

        if self.manual_open {
            layers = layers.push(
                container(manual::render_manual(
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
            );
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
                        container(tour::render_welcome_card())
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(iced::alignment::Horizontal::Right)
                            .align_y(iced::alignment::Vertical::Bottom)
                            .padding(iced::Padding { top: 0.0, right: 16.0, bottom: 86.0, left: 0.0 }),
                    );
                }
                tour::TourState::Active(idx) => {
                    layers = layers.push(
                        container(tour::render_coach_card(idx))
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

        if let Some(rec_path) = &self.pending_recovery {
            let card = container(
                column![
                    text("RECOVER UNSAVED SESSION").size(13.0).color(theme::ACCENT_YELLOW),
                    text("Anti-Logic found an autosaved recovery snapshot from an earlier session that was not saved or closed cleanly.")
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                    text(rec_path.display().to_string()).size(9.5).color(theme::TEXT_MUTED),
                    row![
                        button(text("Discard").size(11.5))
                            .style(theme::btn_neutral)
                            .padding([6, 14])
                            .on_press(Message::DiscardAutosave),
                        space::horizontal(),
                        button(text("Recover Project").size(11.5))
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
                    text("UNSAVED CHANGES").size(13.0).color(theme::ACCENT_AMBER),
                    text(format!(
                        "'{}' has unsaved changes. Save before {}?",
                        self.project.name,
                        if is_quit { "closing Anti-Logic" } else { "replacing the open project" }
                    ))
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
                    row![
                        button(text("Cancel").size(11.5))
                            .style(theme::btn_neutral)
                            .padding([6, 12])
                            .on_press(Message::CancelQuit),
                        space::horizontal(),
                        button(text(if is_quit { "Discard & Quit" } else { "Discard & Continue" }).size(11.5))
                            .style(theme::btn_red)
                            .padding([6, 12])
                            .on_press(Message::ConfirmDiscardAndQuit),
                        button(text(if is_quit { "Save & Quit" } else { "Save & Continue" }).size(11.5))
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

        layers.into()
    }
}

