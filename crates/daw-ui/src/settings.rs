//! Audio, Plugin Path, Export Folder & Saved Workspace Layout Settings overlay modal.

use crate::config::AppConfig;
use crate::icons::{IconKind, icon};
use crate::theme;
use crate::types::Message;
use iced::widget::{button, column, container, pick_list, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};

const SAMPLE_RATES: &[u32] = &[44_100, 48_000, 96_000];
const BUFFER_SIZES: &[u32] = &[64, 128, 256, 512, 1024];

/// Steinberg asks for it wherever ASIO is switched on.
fn asio_logo() -> iced::widget::image::Handle {
    static LOGO: std::sync::OnceLock<iced::widget::image::Handle> = std::sync::OnceLock::new();
    let bytes: &[u8] = include_bytes!("../../../assets/branding/asio/asio-compatible-white.png");
    LOGO.get_or_init(|| iced::widget::image::Handle::from_bytes(bytes)).clone()
}

pub(crate) fn render_settings<'a>(
    active_tab: crate::types::SettingsTab,
    win_size: iced::Size,
    cfg: &'a AppConfig,
    keymap: &'a crate::keymap::KeyMap,
    listening_shortcut: Option<crate::keymap::ShortcutAction>,
    installed_models: &'a [crate::neural_models::InstalledModel],
    mic_devices: &'a [String],
    midi_devices: &[String],
    asio_drivers: &[String],
    selected_mic: String,
    layout_name_draft: &'a str,
    plugin_path_draft: &'a str,
    agent_live: Option<(u16, &'a str)>,
    agent_error: Option<&'a str>,
) -> Element<'a, Message> {
    let header = row![
        icon(IconKind::SmartControls, 15.0, theme::LCD_TEAL),
        text("SETTINGS").size(13).color(theme::TEXT_PRIMARY),
        text(concat!("Anti-Logic ", env!("CARGO_PKG_VERSION"))).size(10.5).color(theme::TEXT_MUTED),
        space::horizontal(),
        button(
            row![icon(IconKind::Close, 12.0, theme::TEXT_SECONDARY), text("Close").size(11)]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .style(theme::btn_neutral)
        .padding([4, 9])
        .on_press(Message::ToggleSettings),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut tab_row = row![].spacing(4).align_y(Alignment::Center);
    for &t in crate::types::SettingsTab::ALL {
        let on = active_tab == t;
        tab_row = tab_row.push(
            button(text(t.label()).size(10.5).wrapping(iced::widget::text::Wrapping::None))
                .style(theme::btn_tab(on))
                .padding([5, 10])
                .on_press(Message::SelectSettingsTab(t)),
        );
    }

    let sr_pick = pick_list(SAMPLE_RATES, Some(cfg.sample_rate), Message::SetConfigSampleRate)
        .style(theme::pick_list_style)
        .menu_style(theme::menu_style)
        .text_size(11)
        .width(Length::Fixed(110.0));
    let buf_pick = pick_list(BUFFER_SIZES, Some(cfg.buffer_size), Message::SetConfigBufferSize)
        .style(theme::pick_list_style)
        .menu_style(theme::menu_style)
        .text_size(11)
        .width(Length::Fixed(110.0));

    let theme_pick = pick_list(
        crate::config::ThemePreset::ALL,
        Some(cfg.theme_preset),
        Message::SetThemePreset,
    )
    .style(theme::pick_list_style)
    .menu_style(theme::menu_style)
    .text_size(11)
    .width(Length::Fixed(150.0));

    let startup_pick = pick_list(
        crate::config::StartupProjectMode::ALL,
        Some(cfg.startup_mode),
        Message::SetStartupMode,
    )
    .style(theme::pick_list_style)
    .menu_style(theme::menu_style)
    .text_size(11)
    .width(Length::Fixed(190.0));

    let sound_output: Option<Element<'a, Message>> = daw_audio::HAS_ASIO.then(|| {
        use crate::types::SoundOutput;
        let mut outputs = vec![SoundOutput(None)];
        outputs.extend(asio_drivers.iter().cloned().map(|d| SoundOutput(Some(d))));
        let hint = if asio_drivers.is_empty() {
            "No ASIO\u{ae} driver found. Your audio interface's maker has one on their website."
        } else {
            "ASIO\u{ae} drivers give the shortest delay when you play live."
        };
        row![
            text("Sound Output:").size(11).color(theme::TEXT_SECONDARY),
            pick_list(outputs, Some(SoundOutput(cfg.asio_driver.clone())), Message::SetSoundOutput)
                .style(theme::pick_list_style)
                .menu_style(theme::menu_style)
                .text_size(10.5)
                .width(Length::Fixed(240.0)),
            iced::widget::image(asio_logo()).height(Length::Fixed(34.0)),
            column![
                text(hint).size(9.0).color(theme::TEXT_MUTED),
                text("ASIO is a registered trademark of Steinberg Media Technologies GmbH.").size(8.0).color(theme::TEXT_MUTED),
            ]
            .spacing(2),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    });

    let audio_card = container(
        column![
            text("SOUND & THEME (restart the app to apply output, rate and buffer)").size(10).color(theme::LCD_TEAL),
            sound_output,
            row![
                text("Sample Rate (Hz):").size(11).color(theme::TEXT_SECONDARY),
                sr_pick,
                space::horizontal().width(Length::Fixed(12.0)),
                text("Buffer Size (larger = no crackles):").size(11).color(theme::TEXT_SECONDARY),
                buf_pick,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text("Mic Input:").size(11).color(theme::TEXT_SECONDARY),
                pick_list(mic_devices, Some(selected_mic), Message::SelectMicDevice)
                    .style(theme::pick_list_style)
                    .menu_style(theme::menu_style)
                    .text_size(10.5)
                    .width(Length::Fixed(280.0)),
                button(text("Refresh").size(9.5))
                    .style(theme::btn_neutral)
                    .padding([3, 7])
                    .on_press(Message::RefreshMicDevices),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text(format!("Mic Latency Offset: {:+.1} ms", cfg.mic_latency_offset_ms))
                    .size(10.5)
                    .font(iced::Font::MONOSPACE)
                    .color(theme::TEXT_SECONDARY)
                    .width(Length::Fixed(215.0)),
                iced::widget::slider(-100.0..=100.0, cfg.mic_latency_offset_ms, Message::SetMicLatencyOffsetMs)
                    .step(1.0_f32)
                    .width(Length::Fixed(180.0))
                    .style(theme::slider_style(theme::LCD_TEAL)),
                text("(shifts recorded takes)").size(9.0).color(theme::TEXT_MUTED),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text("MIDI Keyboards:").size(11).color(theme::TEXT_SECONDARY),
                button(text(if cfg.midi_input { "On" } else { "Off" }).size(10.0))
                    .style(theme::btn_tab(cfg.midi_input))
                    .padding([3, 10])
                    .on_press(Message::SetMidiInput(!cfg.midi_input)),
                text(if !cfg.midi_input {
                    "Keyboards and controllers are ignored".to_string()
                } else if midi_devices.is_empty() {
                    "None connected. Plug one in and it plays the selected track.".to_string()
                } else {
                    format!("Connected: {}", midi_devices.join(", "))
                })
                .size(10.0)
                .color(if cfg.midi_input && !midi_devices.is_empty() { theme::ACCENT_GREEN } else { theme::TEXT_MUTED })
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text("Theme Preset:").size(11).color(theme::TEXT_SECONDARY),
                theme_pick,
                button(text("Export Theme File").size(10.0))
                    .style(theme::btn_neutral)
                    .padding([3, 8])
                    .on_press(Message::ExportThemeJson),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text("Startup Project:").size(11).color(theme::TEXT_SECONDARY),
                crate::widgets::with_tooltip(
                    startup_pick,
                    "Choose what opens on launch: demo song or a blank project (applies next launch)",
                ),
                text("(applies on next launch)").size(9.0).color(theme::TEXT_MUTED),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(6),
    )
    .padding(10)
    .width(Length::Fill)
    .style(theme::card_style);

    let export_label = cfg
        .export_dir
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "Ask every time (default)".into());
    let paths_card = container(
        column![
            text("EXPORT & CUSTOM PLUGIN FOLDERS").size(10).color(theme::LCD_TEAL),
            row![
                text("Default Export:").size(11).color(theme::TEXT_SECONDARY),
                text(export_label).size(10.5).color(theme::TEXT_PRIMARY),
                space::horizontal(),
                button(text("Choose...").size(10.5))
                    .style(theme::btn_control)
                    .padding([3, 8])
                    .on_press(Message::PickExportDir),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                text_input("Add extra CLAP/VST3/LV2 folder path...", plugin_path_draft)
                    .style(theme::text_input_style)
                    .on_input(Message::PluginPathDraftChanged)
                    .on_submit(Message::AddCustomPluginDir)
                    .size(11)
                    .padding([4, 6])
                    .width(Length::Fill),
                button(text("+ CLAP/VST3/LV2").size(10.5))
                    .style(theme::btn_control)
                    .padding([4, 8])
                    .on_press(Message::AddCustomPluginDir),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(format!(
                "Custom dirs: {} CLAP, {} VST3, {} LV2  (auto-saved to config.json)",
                cfg.custom_clap_paths.len(),
                cfg.custom_vst3_paths.len(),
                cfg.custom_lv2_paths.len()
            ))
            .size(9.5)
            .color(theme::TEXT_MUTED),
        ]
        .spacing(6),
    )
    .padding(10)
    .width(Length::Fill)
    .style(theme::card_style);

    let mut layouts_col = column![
        text("SAVED WORKSPACE LAYOUTS").size(10).color(theme::LCD_TEAL),
        row![
            text_input("Layout name (e.g. Beatmaking)...", layout_name_draft)
                .style(theme::text_input_style)
                .on_input(Message::LayoutNameDraftChanged)
                .on_submit(Message::SaveCurrentLayout)
                .size(11)
                .padding([4, 6])
                .width(Length::Fill),
            button(text("Save Layout").size(10.5))
                .style(theme::btn_blue)
                .padding([4, 9])
                .on_press(Message::SaveCurrentLayout),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(5);

    if cfg.saved_layouts.is_empty() {
        layouts_col = layouts_col.push(
            text("No saved layouts yet — resize panels/strips and click Save Layout.").size(10).color(theme::TEXT_MUTED),
        );
    } else {
        for lay in &cfg.saved_layouts {
            layouts_col = layouts_col.push(
                row![
                    text(&lay.name).size(11).color(theme::TEXT_PRIMARY),
                    space::horizontal(),
                    button(text("Load").size(10))
                        .style(theme::btn_control)
                        .padding([3, 8])
                        .on_press(Message::LoadSavedLayout(lay.name.clone())),
                    button(text("Del").size(10))
                        .style(theme::btn_neutral)
                        .padding([3, 6])
                        .on_press(Message::DeleteSavedLayout(lay.name.clone())),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            );
        }
    }

    let layout_card = container(layouts_col)
        .padding(10)
        .width(Length::Fill)
        .style(theme::card_style);

    let mut keymap_col = column![
        row![
            text("KEYBOARD SHORTCUTS (click Rebind, then press any key combo)").size(10).color(theme::LCD_TEAL),
            space::horizontal(),
            button(text("Replay Tour").size(9.5))
                .style(theme::btn_control)
                .padding([3, 7])
                .on_press(Message::StartGuidedTour),
            button(text("Reset Defaults").size(9.5))
                .style(theme::btn_neutral)
                .padding([3, 7])
                .on_press(Message::ResetKeyMap),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    ]
    .spacing(4);
    if listening_shortcut.is_some() {
        keymap_col = keymap_col.push(
            container(
                text("Listening for shortcut… Press a key combo (e.g. Ctrl+Shift+L) or Esc to cancel.")
                    .size(9.5)
                    .color(theme::ACCENT_YELLOW),
            )
            .padding([3, 7])
            .width(Length::Fill)
            .style(theme::well_style),
        );
    }
    for &act in crate::keymap::ShortcutAction::ALL {
        let cur = keymap.binding(act).to_string();
        let is_listening = listening_shortcut == Some(act);
        let conflict = keymap.find_conflict(act, &cur);
        let reserved = crate::keymap::reserved_typing_conflict(&cur);
        keymap_col = keymap_col.push(
            row![
                text(act.label()).size(10.5).color(theme::TEXT_SECONDARY).width(Length::Fill),
                if let Some(other) = conflict {
                    text(format!("conflicts: {}", other.label()))
                        .size(10.0)
                        .color(theme::ACCENT_RED)
                } else if let Some(what) = reserved {
                    text(format!("shadows {what}"))
                        .size(9.5)
                        .color(theme::ACCENT_AMBER)
                } else {
                    text("").size(9.5)
                },
                container(
                    text(if is_listening { "Press key…".to_string() } else { cur })
                        .size(10.0)
                        .font(iced::Font::MONOSPACE)
                        .color(if is_listening { theme::ACCENT_YELLOW } else { theme::LCD_TEAL }),
                )
                .padding([2, 8])
                .width(Length::Fixed(110.0))
                .style(theme::lcd_style),
                button(text(if is_listening { "Cancel" } else { "Rebind" }).size(9.5))
                    .style(if is_listening { theme::btn_yellow } else { theme::btn_control })
                    .padding([3, 8])
                    .on_press(if is_listening {
                        Message::CancelKeyCapture
                    } else {
                        Message::StartKeyCapture(act)
                    }),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    let keymap_card = container(
        keymap_col.push(
            row![
                text("Split drum banks: Number row = Bank A, Numpad = Bank B (hold 0/Shift for pads 9–16)")
                    .size(9.5)
                    .color(theme::TEXT_SECONDARY)
                    .width(Length::Fill),
                button(text(if cfg.drum_split_numpad_banks { "On" } else { "Off" }).size(9.5))
                    .style(theme::btn_cycle(cfg.drum_split_numpad_banks))
                    .padding([3, 10])
                    .on_press(Message::ToggleSplitNumpadBanks),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ),
    )
    .padding(10)
    .width(Length::Fill)
    .style(theme::card_style);

    let models_dir_lbl = cfg
        .neural_models_dir
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "Not set (optional — no weights bundled in repo)".into());
    let separation_ready = crate::neural_worker::separation_available(cfg);
    let separation_card = container(
        column![
            row![
                text("VOCAL & INSTRUMENT SEPARATION").size(10).color(theme::LCD_TEAL),
                space::horizontal(),
                button(text(if separation_ready { "Reinstall" } else { "Install" }).size(10.0))
                    .style(if separation_ready { theme::btn_neutral } else { theme::btn_blue })
                    .padding([4, 12])
                    .on_press(Message::InstallSeparation),
            ]
            .align_y(Alignment::Center),
            text(if separation_ready {
                "Ready. Right-click an audio clip and choose a Split option."
            } else {
                "Splits a song into voice and music, or voice, drums, bass and other. One-time download of about 4 GB (7 GB on disk). Uses your graphics card if it can, otherwise the processor."
            })
            .size(10.0)
            .color(if separation_ready { theme::ACCENT_GREEN } else { theme::TEXT_SECONDARY }),
            row![
                text("Voice model").size(10.0).color(theme::TEXT_SECONDARY),
                pick_list(crate::config::VoiceModel::ALL, Some(cfg.voice_model), Message::SetVoiceModel)
                    .style(theme::pick_list_style)
                    .menu_style(theme::menu_style)
                    .text_size(11)
                    .width(Length::Fixed(150.0)),
                text(match cfg.voice_model {
                    crate::config::VoiceModel::Kim => "Clean voice. About 1 minute per song on a good graphics card.",
                    crate::config::VoiceModel::Viperx => {
                        "Can let fewer instruments through, takes about 2 minutes. Its maker has not published a license. Downloads 610 MB on first use."
                    }
                    crate::config::VoiceModel::Fast => "Takes seconds, and works without a graphics card. Less clean.",
                })
                .size(9.5)
                .color(theme::TEXT_MUTED)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text("The separated audio is saved inside your project, so anyone can play it without installing this.")
                .size(9.5)
                .color(theme::TEXT_MUTED),
        ]
        .spacing(5),
    )
    .padding(10)
    .width(Length::Fill)
    .style(theme::card_style);

    let mut models_col = column![
        row![
            text("NEURAL MODELS FOLDER (OPTIONAL — NO WEIGHTS IN GIT)").size(10).color(theme::LCD_TEAL),
            space::horizontal(),
            button(text("Rescan").size(9.5))
                .style(theme::btn_neutral)
                .padding([3, 7])
                .on_press(Message::RescanModels),
            button(text("Choose...").size(9.5))
                .style(theme::btn_control)
                .padding([3, 8])
                .on_press(Message::PickModelsDir),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
        text(format!("Folder: {models_dir_lbl}  ·  Detected local models: {}", installed_models.len()))
            .size(9.5)
            .color(theme::TEXT_SECONDARY),
        row![
            text(match crate::neural_worker::resolve_worker(cfg) {
                Some(p) => format!("Worker: Ready ({})", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                None => "Worker: Not configured (optional — see docs/neural-worker.md)".into(),
            })
            .size(9.0)
            .color(if crate::neural_worker::resolve_worker(cfg).is_some() { theme::ACCENT_GREEN } else { theme::TEXT_MUTED }),
            space::horizontal(),
            button(text("Clear").size(9.0))
                .style(theme::btn_neutral)
                .padding([2, 6])
                .on_press(Message::ClearWorkerPath),
            button(text("Choose Worker...").size(9.0))
                .style(theme::btn_control)
                .padding([2, 7])
                .on_press(Message::PickWorkerPath),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    ]
    .spacing(4);
    for info in crate::neural_models::COMPATIBLE_MODELS {
        models_col = models_col.push(
            column![
                row![
                    text(info.name).size(9.5).color(theme::TEXT_PRIMARY).width(Length::FillPortion(2)),
                    text(info.license).size(9.0).color(theme::ACCENT_YELLOW).width(Length::FillPortion(2)),
                    text(info.status).size(9.0).color(theme::LCD_TEAL).width(Length::FillPortion(1)),
                ]
                .spacing(6),
                text(format!("{} · {} · {}", info.task, info.backend, info.notes))
                    .size(8.5)
                    .color(theme::TEXT_MUTED),
            ]
            .spacing(1),
        );
    }
    if !installed_models.is_empty() {
        models_col = models_col.push(text("DETECTED LOCAL PACKS").size(9.0).color(theme::LCD_TEAL));
        for m in installed_models {
            let short_hash = m.checksum_fnv64.get(..8).unwrap_or(&m.checksum_fnv64);
            models_col = models_col.push(
                text(format!(
                    "{} ({:.1} KB, fnv64:{short_hash}) — {}",
                    m.manifest.name,
                    m.size_bytes as f64 / 1024.0,
                    m.file_path.display()
                ))
                .size(8.5)
                .color(theme::TEXT_SECONDARY),
            );
        }
    }
    models_col = models_col.push(
        text("Outputs generated with optional GPU models cache inside .alo v2 neural_cache/ for GPU-free playback.")
            .size(9.0)
            .color(theme::TEXT_MUTED),
    );
    let agent_status = match (agent_live, agent_error) {
        (Some((port, _)), _) => format!("Listening on http://127.0.0.1:{port} (loopback only)"),
        (None, Some(err)) => format!("Error: {err}"),
        (None, None) => "Disabled (opt-in localhost HTTP/JSON bridge)".into(),
    };
    let token_preview = agent_live
        .map(|(_, t)| t.to_string())
        .or_else(|| (!cfg.agent_bridge_token.is_empty()).then(|| cfg.agent_bridge_token.clone()))
        .unwrap_or_else(|| "(generated when enabled)".into());
    let agent_card = container(
        column![
            row![
                text("AI AGENT BRIDGE (LOCALHOST 127.0.0.1 ONLY · UNDO-SAFE)").size(10).color(theme::LCD_TEAL),
                space::horizontal(),
                button(text("Regenerate Token").size(9.5))
                    .style(theme::btn_neutral)
                    .padding([3, 7])
                    .on_press(Message::RegenerateAgentToken),
                button(text(if agent_live.is_some() { "Disable" } else { "Enable" }).size(9.5))
                    .style(theme::btn_cycle(agent_live.is_some()))
                    .padding([3, 10])
                    .on_press(Message::ToggleAgentBridge),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            text(agent_status)
                .size(9.5)
                .color(if agent_live.is_some() {
                    theme::ACCENT_GREEN
                } else if agent_error.is_some() {
                    theme::ACCENT_RED
                } else {
                    theme::TEXT_SECONDARY
                }),
            row![
                text("Bearer Token:").size(9.5).color(theme::TEXT_MUTED),
                container(text(token_preview).size(9.0).font(iced::Font::MONOSPACE).color(theme::LCD_TEAL))
                    .padding([2, 6])
                    .style(theme::lcd_style),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text("Endpoints: /v1/health, /v1/state, /v1/plugins, /v1/kits, /v1/notes, /v1/transport, /v1/track/{mix,select,drum_kit,fx/*,load_fxp}, /v1/undo, /v1/redo, /v1/project/*, /v1/bounce")
                .size(8.5)
                .color(theme::TEXT_MUTED),
        ]
        .spacing(5),
    )
    .padding(10)
    .width(Length::Fill)
    .style(theme::card_style);

    let models_card = container(models_col)
        .padding(10)
        .width(Length::Fill)
        .style(theme::card_style);

    let body: Element<'_, Message> = match active_tab {
        crate::types::SettingsTab::Audio => audio_card.into(),
        crate::types::SettingsTab::Paths => paths_card.into(),
        crate::types::SettingsTab::Shortcuts => keymap_card.into(),
        crate::types::SettingsTab::Layouts => layout_card.into(),
        crate::types::SettingsTab::Neural => column![separation_card, agent_card, models_card].spacing(8).into(),
    };
    let target_h = match active_tab {
        crate::types::SettingsTab::Audio => 390.0,
        crate::types::SettingsTab::Paths => 250.0,
        crate::types::SettingsTab::Layouts => 260.0,
        crate::types::SettingsTab::Shortcuts => 610.0,
        crate::types::SettingsTab::Neural => 660.0,
    };
    let modal_w = (win_size.width - 40.0).clamp(360.0, 740.0);
    let modal_h = (win_size.height - 48.0).clamp(240.0, target_h);

    container(
        column![
            header,
            tab_row,
            container(space::horizontal().width(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(theme::divider_v_style),
            scrollable(container(body).padding([2, 6]).width(Length::Fill))
                .style(theme::scrollable_style)
                .height(Length::Fill),
        ]
        .spacing(10)
        .height(Length::Fill),
    )
    .padding(14)
    .width(Length::Fixed(modal_w))
    .height(Length::Fixed(modal_h))
    .style(theme::panel_style)
    .into()
}
