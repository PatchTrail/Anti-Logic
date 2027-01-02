//! Comprehensive, visually coherent in-app User Manual & Shortcut Reference for Anti-Logic.
//! Covers every native workflow, dual-bank drum switching, per-clip vs global looping,
//! track locking/duplication, live hotkey remapping, plugins, mic recording, and CLI tools.

use crate::icons::{IconKind, icon};
use crate::keymap::{KeyMap, ShortcutAction};
use crate::theme;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Background, Border, Color, Element, Length};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualSection {
    Layout,
    Tracks,
    Looping,
    Drums,
    Editors,
    MixerAndMic,
    PluginsAndFiles,
    HotkeysAndCli,
}

impl ManualSection {
    pub const ALL: [ManualSection; 8] = [
        ManualSection::Layout,
        ManualSection::Tracks,
        ManualSection::Looping,
        ManualSection::Drums,
        ManualSection::Editors,
        ManualSection::MixerAndMic,
        ManualSection::PluginsAndFiles,
        ManualSection::HotkeysAndCli,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ManualSection::Layout => "Layout & Docks",
            ManualSection::Tracks => "Tracks & Copy",
            ManualSection::Looping => "Looping & Rec",
            ManualSection::Drums => "Dual-Bank Drums",
            ManualSection::Editors => "Piano Roll & Auto",
            ManualSection::MixerAndMic => "Mixer, FX & Mic",
            ManualSection::PluginsAndFiles => "Plugins & .alo",
            ManualSection::HotkeysAndCli => "Hotkeys & CLI",
        }
    }
}

fn heading<'a, M: 'a>(title: &'a str) -> Element<'a, M> {
    text(title).size(15.0).color(theme::lcd_teal()).into()
}

fn kbd<'a, M: 'a>(label: String) -> Element<'a, M> {
    container(text(label).size(11.0).font(theme::FONT_NUMBERS).color(theme::lcd_teal()))
        .padding([2, 6])
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb(0.08, 0.10, 0.12))),
            border: Border {
                color: theme::border_light(),
                width: 1.0,
                radius: 3.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn card<'a, M: 'a>(title: &'a str, items: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut col = column![text(title).size(12.0).color(theme::accent_yellow())].spacing(6);
    for it in items {
        col = col.push(it);
    }
    container(col)
        .padding(10)
        .width(Length::Fill)
        .style(theme::card_style)
        .into()
}

fn tip<'a, M: 'a>(lead: &'a str, body: &'a str) -> Element<'a, M> {
    row![
        text("•").size(12.5).color(theme::accent_blue()),
        column![
            text(lead).size(12.5).color(theme::text_primary()),
            text(body).size(12.0).color(theme::text_secondary()),
        ]
        .spacing(1)
        .width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Start)
    .into()
}

fn shortcut_row<'a, M: 'a>(action_label: &'a str, keys: String) -> Element<'a, M> {
    row![
        text(action_label).size(12.0).color(theme::text_secondary()).width(Length::Fill),
        kbd(keys),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

pub fn render_manual<'a, M: Clone + 'a>(
    win_size: iced::Size,
    active: ManualSection,
    keymap: &'a KeyMap,
    on_select: impl Fn(ManualSection) -> M + 'a,
    on_start_tour: M,
    on_open_settings: M,
    on_close: M,
) -> Element<'a, M> {
    let mut tabs = column![].spacing(4).width(Length::Fixed(164.0));
    for sec in ManualSection::ALL {
        let is_on = sec == active;
        tabs = tabs.push(
            button(text(sec.label()).size(12.5))
                .style(theme::btn_tab(is_on))
                .padding([6, 10])
                .width(Length::Fill)
                .on_press(on_select(sec)),
        );
    }

    let body: Element<'a, M> = match active {
        ManualSection::Layout => column![
            heading("Studio Workspace & Navigation"),
            card("4-Zone Logic-Inspired Layout", vec![
                tip("Top Control Bar & LCD", "Live Bar.Beat.Tick position, editable BPM tempo, Time Signature (4/4, 3/4, 6/8, 5/4, 7/8, 2/4), CPU/xrun meter, and fixed-height single-line NOTE readout."),
                tip("Left Inspector & Selected Track", "Manage tracks, add or duplicate tracks, swap instruments in place, lock/unlock tracks, toggle Mute/Solo/Mic, and tune track Volume & Pan."),
                tip("Record Dot (next to M and S)", "Arms a track: it gets everything you play on a MIDI keyboard or the letter keys, whichever track is selected. Without an armed track, the selected one is used. On an audio track it turns the microphone on and records it there."),
                tip("Timeline & Overview Minimap", "Click/drag the top minimap to jump anywhere across long songs (right-click to seek). Click 'Fit' to frame the whole song edge-to-edge."),
                tip("Timeline Scrolling", "Plain mouse wheel scrolls strictly vertically through tracks. Hold Shift + Wheel (or use horizontal trackpad scroll) to pan left/right. Hiding the editor clamps scroll cleanly."),
            ]),
            card("Docking & Workspace Layouts", vec![
                tip("Resize, Undock & Minimize", "Drag thin splitters between panels, click Undock to float any panel, or Minimize to collapse into the bottom dock rail so the Timeline fills the screen."),
                tip("Save Custom Layouts", "Open Prefs → Saved Workspace Layouts to save and switch between named layouts (e.g. Beatmaking, Mixing)."),
                tip("Themes", "Switch between Logic Graphite, Midnight OLED, and Warm Analog in Prefs, or export theme.json for full customization."),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::Tracks => column![
            heading("Tracks, Duplication, SoundFonts & Lock"),
            card("Multiple & Duplicated Tracks", vec![
                tip("+ Add Track...", "Add as many Subtractive Synth, Acoustic/Electronic Drums, SoundFont (GS), Audio, or CLAP/VST3/LV2 plugin tracks as you need — duplicate names auto-number (e.g. 'GeneralUser GS 2')."),
                tip("Duplicate Track (Copy Icon / Ctrl+D)", "Clones the selected track's instrument, preset, clips (including loop state & fades), FX chain, and automation. Swap the copy's instrument or SoundFont preset (e.g. Grand Piano → Organ) while keeping all chords and FX!"),
                tip("Rename Any Track", "Click a track and edit the 'Track name' box at the top of the left Inspector, then press Enter (works identically for built-in instruments, audio tracks, and plugins like Surge XT)."),
                tip("Shared SoundFont RAM Reuse", "Adding multiple GeneralUser GS tracks reuses the already-loaded 32 MB .sf2 asset in memory instead of loading it twice."),
            ]),
            card("Track Lock (Padlock Button)", vec![
                tip("Protect Finished Tracks", "Toggle the padlock on any track header or under Selected Track (or press Alt+L). Locked tracks glow amber and block deletes, clip move/trim/split/fade/loop edits, Piano Roll edits, and quantize/clear."),
                tip("Still Playable", "Locked tracks keep playing, and you can still Mute, Solo, select, or unlock them anytime."),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::Looping => column![
            heading("Looping Explained (3 Distinct Tools)"),
            card("Global Cycle vs Loop Rec vs Per-Clip Loop", vec![
                tip("1 · Global Yellow Cycle Bar (whole song section)", "Click the yellow Cycle button in the top bar (or drag/resize the yellow bar on the ruler). Repeats that section of the ENTIRE song while you rehearse or record. Right-click it or click 'Clear Cycle' to turn it off."),
                tip("2 · LOOP REC [R] (live MIDI overdub)", "Click 'Looper' in the top bar (or press R) to open the bottom bar and layer live notes onto the active clip inside the Cycle range. Press R again to stop recording while playback keeps looping."),
                tip("3 · Per-Clip Loop (Ctrl+L — Logic / GarageBand style)", "Repeats JUST that MIDI or Audio clip forward until the next clip on the same track or the end of the song — even with Cycle OFF, so the playhead keeps moving freely! Looped clips show dimmed/notched ghost repeats and a teal loop badge on the track header."),
            ]),
            card("Typical Song Workflow", vec![
                tip("Loop an Existing Track", "Click any 2-bar drum or 4-bar chord clip on a track that already has music and press Ctrl+L (or right-click → Loop Clip) to fill forward automatically."),
                tip("Jam & Loop New Keys", "Select an empty track, press R to jam with your PC keyboard (A–L), press R again to stop overdubbing, click 'Clear Cycle', then press Ctrl+L on your new clip."),
                tip("Why not plain L?", "Plain L plays note D+1 in Musical Typing, so Per-Clip Loop defaults to Ctrl+L — and you can rebind it anytime in Prefs!"),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::Drums => column![
            heading("Dual-Bank 32-Pad Drum Sampler"),
            card("Simultaneous Bank A + Bank B", vec![
                tip("32 Pads Always Loaded", "Every drum track keeps Bank A (MIDI 36–51) and Bank B (MIDI 52–67) preloaded simultaneously with bank-isolated choke groups (closed hats choke open hats inside each bank without cutting tails in the other bank)."),
                tip("Mix & Match 6+ Kits", "Open Instrument & FX → A: / B: dropdowns to pair any combination of Acoustic, Electronic (808/909), Lo-Fi, Synthwave, Trap, Percussion, or custom kit.json folders."),
            ]),
            card("Fast Keyboard Drum Switching", vec![
                shortcut_row("Flip Active Bank (A ↔ B)", "9  or  Numpad 9".into()),
                shortcut_row("Momentary Peek Opposite Bank", "Hold Shift (inside Instrument & FX)".into()),
                shortcut_row("Play Pads 1–8 of Visible Bank", "1–8  or  Numpad 1–8".into()),
                shortcut_row("Play Pads 9–16 of Visible Bank", "Hold 0 or Numpad . + 1–8  (or Shift + 1–8 outside Instrument & FX)".into()),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::Editors => column![
            heading("Piano Roll, Automation & Clip Tools"),
            card("Piano Roll & Drum Roll", vec![
                tip("Add, Move, Resize, Delete", "Click empty grid to add notes; drag to move; drag right edge to resize; right-click deletes; middle-click mutes."),
                tip("Marquee, Sweep & Isolation", "Shift+LMB drag selects multiple notes for group drag / Mute / Delete (Esc clears). Alt+LMB drag sweeps amber to quick-mute. Click 'Solo Sel' (Ctrl+I) to non-destructively audition only selected notes."),
                tip("Zoom, Scroll & Follow", "Use -, +, Fit, Ctrl+Wheel (horizontal zoom), Alt+Wheel (row span), Shift+Wheel or bottom scrollbar (pan), and independent Follow toggles in Timeline & Piano Roll."),
            ]),
            card("Automation & Clip Context Menu", vec![
                tip("Automation Curves (Track & Clip)", "Switch between Track and Clip scope. Track lanes default to Abs (exact fader value, legacy-safe) or toggle 'Mode: +Fader' to add onto the track fader. Clip lanes move, duplicate, and split with the clip (audio pre-FX; MIDI velocity), show a faint 'Track' line behind them, and display live (seconds, dB) readouts."),
                tip("Preview Clip (No Track Edit)", "In Clip automation scope or Waveform Editor, click 'Preview Clip' to hear only the selected clip with its own edits — track volume, pan, automation, and insert FX are bypassed non-destructively. Click 'Stop Preview' anytime to restore the full mix."),
                tip("Audio Waveform Editing", "Select any Audio clip to open the zoomed Waveform Editor: drag edges to trim, drag the interior (or Alt+Drag on the Timeline) to slip the audio window, drag the yellow horizontal line for Clip Gain, click Reverse (non-destructive), or Normalize to -1.0 dBFS."),
                tip("Right-Click Any Clip", "Loop Clip (Ctrl+L), Edit in Piano Roll, Duplicate, Split at Playhead, Quantize, independent Fade In / Fade Out curves, Turn Melody into Notes, Split Vocals / Music, or Delete Clip."),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::MixerAndMic => column![
            heading("Mixer, Built-in FX & Live Mic Recording"),
            card("Selected Track & Master Bus", vec![
                tip("Built-in Effects", "Filter, 3-Band EQ, Compressor, Delay, Reverb, Drive, and Vocal Tune (+Tune: pick the key and scale, then go from natural to robot). Small-range controls display 2 decimal precision."),
                tip("Master Bus FX", "Switch the right column of Instrument & FX between Track and Master to insert mastering EQ, compression, limiting, or third-party plugins."),
                tip("Panic Button (!)", "Immediately releases all stuck MIDI notes across built-in synths and CLAP/VST3/LV2 plugins. Losing window focus also triggers All-Notes-Off."),
            ]),
            card("Live Microphone Recording", vec![
                tip("Mic Bar & Arming", "Click 'Mic' in the Timeline toolbar to pick your input device, adjust Input Gain (-12..+18 dB), toggle headphone-safe 'Mon' monitoring (routes live through the armed track's insert FX!), and watch the live crimson waveform preview."),
                tip("Mic Latency Offset", "Open Prefs → Mic Latency Offset (-100..+100 ms) to align recorded vocal/guitar takes tightly against the beat."),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::PluginsAndFiles => column![
            heading("Plugins, .alo v2 Projects & Export"),
            card("CLAP, VST3 & LV2 Plugin Hosting", vec![
                tip("Non-Blocking Browser", "Click 'Plugins' to scan in the background (UI stays responsive). Filter by All / CLAP / VST3 / LV2 or search by name/vendor/URI. Add custom plugin directories inside Prefs."),
                tip("Native Editors, Presets & Controls", "Select a plugin track in Instrument & FX to tweak its inline sliders ('Top 12' or 'All' with 'Filter params...'), click 'Pop-out UI' to open the plugin's own editor window (e.g. browse Surge XT factory patches), and click 'Save State' to capture the patch into your .alo file. LV2 state:interface properties save cleanly alongside control ports."),
                tip("AI Agent Bridge (Opt-In Localhost)", "Enable in Prefs or pass --agent-port to let local scripts/agents read state, tweak mix/FX (including Master FX), load Surge XT .fxp patches, swap drum kits, edit MIDI notes, and bounce WAVs live — every edit respects Track Lock and pushes Undo history."),
                tip("Recommended Free Plugins (Optional)", "Surge XT (synth/FX), Dexed (DX7 FM), Dragonfly Reverb, and LSP Plugins (Linux LV2/CLAP/VST3 mastering suite)."),
            ]),
            card("Self-Contained .alo v2 Archives & Recovery", vec![
                tip("Single Portable File", "Saved .alo files are ZIP archives bundling manifest.json, project.json, embedded audio assets, and neural_cache/ with FNV-64 checksums — zero stray sidecars! Older v1 .alo and folder projects still open seamlessly."),
                tip("Persistent Crash Recovery", "Autosaves and unsaved mic/import session folders live in your user app-data folder (never /tmp), surviving reboots, with safe 14-day stale pruning."),
                tip("Multi-Format Audio Export", "Export WAV (float32), MP3 (320k), AAC (256k), FLAC, MIDI (.mid), or individual track stems."),
            ]),
        ]
        .spacing(8)
        .into(),

        ManualSection::HotkeysAndCli => column![
            heading("Live Remappable Hotkeys & CLI Tools"),
            card("Global Shortcuts (live from keymap.json — click Rebind in Prefs)",
                ShortcutAction::ALL
                    .iter()
                    .map(|&act| shortcut_row(act.label(), keymap.binding(act).to_string()))
                    .collect(),
            ),
            card("Fixed Studio & Typing Keys", vec![
                shortcut_row("Live Track Mute Pads (Tracks 1–9)", "F1–F9".into()),
                shortcut_row("Clear Active Loop Clip", "Shift+R".into()),
                shortcut_row("Turn Musical Typing on or off", "'Typing' in the top bar".into()),
                shortcut_row("Play Melodic Notes / Drum Pads", "A–L, W/E/T/Y/U/O/P".into()),
                shortcut_row("Octave / Velocity", "Z / X  and  C / V".into()),
                shortcut_row("Isolate Selected Notes (Piano Roll)", "Ctrl+I".into()),
                shortcut_row("Horizontal Timeline Scroll", "Shift + Wheel".into()),
            ]),
            card("Command-Line & Headless Modes", vec![
                tip("Open Project", "anti-logic --open /path/to/MySong.alo  (or pass MySong.alo directly)"),
                tip("Headless WAV Bounce", "anti-logic --bounce /path/to/MySong.alo /path/to/output.wav"),
                tip("Real-Time Soak Check", "anti-logic --headless-soak 5"),
                tip("Scan Plugins Only", "daw-scan --all"),
            ]),
        ]
        .spacing(8)
        .into(),
    };

    let header = row![
        icon(IconKind::Help, 16.0, theme::lcd_teal()),
        text("User Manual").size(15.0).color(theme::text_primary()),
        space::horizontal(),
        button(text("Replay Tour").size(12.0))
            .style(theme::btn_control)
            .padding([4, 9])
            .on_press(on_start_tour),
        button(text("Remap Hotkeys").size(12.0))
            .style(theme::btn_blue)
            .padding([4, 9])
            .on_press(on_open_settings),
        button(
            row![icon(IconKind::Close, 12.0, theme::text_secondary()), text("Close").size(12.5)]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .style(theme::btn_neutral)
        .padding([4, 9])
        .on_press(on_close),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    container(
        column![
            header,
            container(space::horizontal().width(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(theme::divider_v_style),
            row![
                tabs,
                container(space::vertical().height(Length::Fill))
                    .width(Length::Fixed(1.0))
                    .height(Length::Fill)
                    .style(theme::divider_v_style),
                scrollable(container(body).padding([4, 12]).width(Length::Fill))
                    .style(theme::scrollable_style)
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(12)
            .height(Length::Fill),
        ]
        .spacing(10)
        .height(Length::Fill),
    )
    .padding(14)
    .width(Length::Fixed((win_size.width - 40.0).clamp(360.0, 820.0)))
    .height(Length::Fixed((win_size.height - 48.0).clamp(300.0, 560.0)))
    .style(theme::panel_style)
    .into()
}
