//! Built-in interactive User Manual / Quick Reference for Anti-Logic.
//! Rendered as a cohesive dark-charcoal floating guide toggled from the Control Bar (`?`).

use crate::icons::{IconKind, icon};
use crate::theme;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualSection {
    Layout,
    Tracks,
    Mixer,
    Timeline,
    Editors,
    KeysAndCli,
}

impl ManualSection {
    pub const ALL: [ManualSection; 6] = [
        ManualSection::Layout,
        ManualSection::Tracks,
        ManualSection::Mixer,
        ManualSection::Timeline,
        ManualSection::Editors,
        ManualSection::KeysAndCli,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ManualSection::Layout => "Layout & Docks",
            ManualSection::Tracks => "Tracks & Instruments",
            ManualSection::Mixer => "Volume & Mixer",
            ManualSection::Timeline => "Timeline & Minimap",
            ManualSection::Editors => "Piano Roll & Auto",
            ManualSection::KeysAndCli => "Keys & CLI",
        }
    }
}

fn section_heading<'a, M: 'a>(title: &'a str) -> Element<'a, M> {
    text(title).size(13).color(theme::LCD_TEAL).into()
}

fn bullet<'a, M: 'a>(lead: &'a str, body: &'a str) -> Element<'a, M> {
    row![
        text("•").size(11.5).color(theme::ACCENT_BLUE),
        text(format!("{lead}: ")).size(11.5).color(theme::TEXT_PRIMARY),
        text(body).size(11.5).color(theme::TEXT_SECONDARY),
    ]
    .spacing(3)
    .align_y(Alignment::Start)
    .into()
}

fn paragraph<'a, M: 'a>(body: &'a str) -> Element<'a, M> {
    text(body).size(11.5).color(theme::TEXT_SECONDARY).into()
}

pub fn render_manual<'a, M: Clone + 'a>(
    active: ManualSection,
    on_select: impl Fn(ManualSection) -> M + 'a,
    on_close: M,
) -> Element<'a, M> {
    let mut tabs = column![].spacing(4).width(Length::Fixed(164.0));
    for sec in ManualSection::ALL {
        let is_on = sec == active;
        tabs = tabs.push(
            button(text(sec.label()).size(11.5))
                .style(theme::btn_tab(is_on))
                .padding([6, 10])
                .width(Length::Fill)
                .on_press(on_select(sec)),
        );
    }

    let body: Element<'a, M> = match active {
        ManualSection::Layout => column![
            section_heading("Single-Window Studio Layout"),
            paragraph("Anti-Logic is organized into four cohesive zones inspired by Logic Pro: the Top Control Bar & LCD, Left Inspector / Channel Strip, Center Timeline with Overview Minimap, and Bottom Editor Dock."),
            bullet("Resize Panels", "Drag the thin vertical splitter beside the Inspector, or the horizontal splitter between the Timeline and Editor Dock, to adjust proportions."),
            bullet("Undock Panels", "Click the undock icon in the Inspector or Editor header to float it over the workspace. Drag a floating panel's title bar to move it, or its bottom-right corner to resize it."),
            bullet("Minimize & Redock", "Click the minimize icon to collapse a panel into the slim bottom dock rail so the Timeline fills the screen. Click Redock to tile it back in; if the window is too narrow/short, Anti-Logic keeps it minimized on the rail and notifies you."),
            bullet("Top LCD Display", "Shows live Bar.Beat.Tick position, editable BPM tempo, Time Signature (3/4, 4/4, 6/8), and audio CPU load / xrun count."),
        ]
        .spacing(8)
        .into(),

        ManualSection::Tracks => column![
            section_heading("Adding Tracks & Switching Instruments"),
            bullet("Add a Track", "Use the '+ Add Track' dropdown at the top of the Inspector to create a Subtractive Synth, Acoustic 16-Pad Drums, Electronic 16-Pad Drums, SoundFont Player (GS), Audio Track, or any scanned CLAP instrument."),
            bullet("Switch an Instrument", "Select a track, then use the 'Instrument' dropdown inside the Channel Strip to swap its instrument in place while keeping its MIDI clips, volume, pan, automation, and insert effects."),
            bullet("SoundFont Presets", "When a SoundFont track is selected, open 'Instrument & FX' and use the 'Preset' dropdown to pick sounds by name (Steel Guitar, 12-String Guitar, Mandolin, Grand Piano, Slow Strings, Finger Bass, Warm Pad, etc.)."),
            bullet("CLAP & VST3 Plugins", "Click 'Plugins' in the top bar to scan installed CLAP and VST3 plugins in /usr/lib/{clap,vst3}/ and ~/.{clap,vst3}/. Third-party X11 plugins (such as Surge XT or Dexed) float in Anti-Logic's dark wrapped X11 window via 'Pop-out UI' with Controls, Save, Pin, and Close buttons."),
        ]
        .spacing(8)
        .into(),

        ManualSection::Mixer => column![
            section_heading("Volume, Pan, Mute, Solo & Master Output"),
            bullet("Track Volume Fader", "Adjusts the selected track's output level before summing into Master (-48 dB silent, 0.0 dB unity, +6.0 dB boost)."),
            bullet("Pan Slider", "Positions the track across the stereo field (-1.00 full Left, 0.00 Center, +1.00 full Right) using equal-power panning."),
            bullet("Mute (M - Blue)", "Silences the track immediately. Engaged M buttons glow blue, matching Logic Pro."),
            bullet("Solo (S - Yellow)", "Isolates one or more tracks so all non-soloed tracks are muted. Engaged S buttons glow yellow."),
            bullet("Master Output Meter", "The 16-segment dual L/R LED bar shows the combined peak of all active tracks (green safe, yellow hot, red > -0.5 dBFS). Lower individual track faders or insert a Compressor if it hits red."),
        ]
        .spacing(8)
        .into(),

        ManualSection::Timeline => column![
            section_heading("Timeline & Whole-Track Overview Minimap"),
            bullet("Overview Minimap", "The slim bar above the Timeline displays your entire song in miniature — all colored regions, loop range, playhead, and a bright box marking what is currently zoomed in."),
            bullet("Navigate Fast", "Left-click or drag anywhere on the Overview Minimap to jump the Timeline viewport there immediately. Right-click on the minimap to seek the playhead directly. Click 'Fit' to show the entire song."),
            bullet("Edit, Split & Convert Regions", "Click an empty lane to create a MIDI region; drag to move; click to open in Piano Roll. Right-click any clip for Edit / Duplicate / Split at Playhead / Quantize / Convert Melody to MIDI (CPU) / Delete Clip. Delete/Backspace or 'Del Clip' still removes the selected clip immediately (undoable)."),
            bullet("Ruler, Cycle & Metronome", "Click or drag the lower half of the ruler to scrub the playhead. Toggle Cycle (or drag the yellow bar edges to resize, body to slide, right-click or click 'Free Loop' in Looper to free/clear it). Toggle 'Click' for the beat-1-accented metronome."),
            bullet("Inline Track Headers", "Click a track's header to select it, or click its inline M/S badges directly inside the Timeline. Scroll the mouse wheel over the Timeline to scroll down through tracks even while the Editor Dock is open."),
        ]
        .spacing(8)
        .into(),

        ManualSection::Editors => column![
            section_heading("Piano Roll, Drum Editor & Automation"),
            bullet("Purpose of Piano Roll", "The Piano Roll edits MIDI notes inside the selected region. Vertical axis = pitch (or drum pad names on drum tracks); horizontal axis = bars and beats. Brightness shows velocity."),
            bullet("Adding, Selecting & Moving Notes", "Click empty grid to add a note. Drag a note (or selected group) to move; drag right edge to resize; right-click deletes; middle-click mutes. Shift+LMB drag draws a blue marquee box (Del/Mute/drag group, Esc clears). Alt+LMB drag sweeps an amber box to quick-mute/unmute enclosed notes."),
            bullet("Piano Roll Zoom, Scroll, Ruler & Isolation", "Use -, +, Fit (or Ctrl+Wheel; Alt+Wheel changes row span). Pan left/right with Shift+Wheel, horizontal trackpad scroll, or the bottom scrollbar. Toggle 'Follow' in either the Timeline or Piano Roll to auto-follow playback. Click/drag the mini-ruler to scrub, or 'Solo Sel' (Ctrl+I) to non-destructively isolate selected notes."),
            bullet("Dual-Bank 32-Pad Drums", "Every drum track preloads Bank A (MIDI 36-51) and Bank B (MIDI 52-67) simultaneously with bank-isolated choke groups (zero cut tails). Use the A:/B: dropdowns in Instrument & FX to assign any kit to either bank, press 9 / Numpad 9 to flip active bank, hold Shift inside Instrument & FX to momentarily peek the opposite bank, and use 1-8 / Numpad 1-8 (or Numpad . + 1-8 for Pads 9-16)."),
            bullet("Velocity & Pitch Bend", "Drag inside the VELOCITY lollipop lane to adjust how hard notes hit (green soft, amber medium, red accent). Drag the PITCH BEND lane for smooth pitch sweeps."),
            bullet("Automation Curves", "Switch to the Automation tab, choose a Target (Track Gain, Pan, Synth/FX/CLAP param) and Curve shape (Linear, Step, EaseIn, EaseOut). Click to add nodes, drag to reshape, right-click to delete."),
        ]
        .spacing(8)
        .into(),

        ManualSection::KeysAndCli => column![
            section_heading("Live Looper, Typing Keyboard & CLI"),
            bullet("Live MIDI Looper", "Click 'Looper' in the top bar (or press R) to arm loop-overdub recording like a standalone hardware MIDI board. Choose 1/2/4/8 bars, toggle the sample-accurate Click metronome, press R again to stop recording while playback keeps looping, press Q to quantize, or Shift+R / Clear to wipe the active loop."),
            bullet("F1-F9 Live Track Mutes", "With F1-F9 freed from drums, pressing F1 through F9 instantly mutes/unmutes Tracks 1 through 9 while looping. Space toggles Play/Stop."),
            bullet("Play with PC Keys", "While focus is not in a text input, the typing keyboard plays the selected track live. Toggle the bottom 'Keys' strip next to O-/O+ V-/V+ to see every QWERTY-to-note keycap light up in real time (and click keys to audition)."),
            bullet("CLAP Plugin Browser", "Click 'CLAP' in the Control Bar to scan and open the Plugin Browser modal with one-click + New Track, Use on Track, + Track FX, and + Master FX buttons. Use the filter box and All (N) toggle inside Instrument & FX to tune deep plugin parameters."),
            bullet("Master Bus FX", "Switch the right column of Instrument & FX between Track and Master to adjust Master Gain/Pan and insert or edit master-bus effects."),
            bullet("Panic (! Button)", "Immediately silences all stuck notes and clears held typing keys. Losing window focus also triggers automatic All-Notes-Off."),
            bullet("Project Files (.alo & Legacy)", "Saved .alo files are self-contained ZIP archives bundling manifest.json, project.json, assets/, and future neural_cache/ with zero stray sidecar files (FNV-64 checksum + path safety checks). Older v1 plain-JSON .alo files and project.json folders still open automatically."),
            bullet("Open a Project (CLI)", "anti-logic --open /path/to/MySong.alo  (or legacy ProjectFolder)"),
            bullet("Headless WAV Bounce", "anti-logic --bounce /path/to/ProjectFolder /path/to/output.wav"),
            bullet("Real-Time Soak Test", "anti-logic --headless-soak 15"),
            bullet("Audio Backend", "Runs on PipeWire (48 kHz / 128 frames) with direct POSIX SCHED_FIFO priority 65 and zero-allocation audio callback."),
        ]
        .spacing(8)
        .into(),
    };

    let header = row![
        icon(IconKind::Help, 16.0, theme::LCD_TEAL),
        text("ANTI-LOGIC USER MANUAL").size(13).color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(
            row![icon(IconKind::Close, 12.0, theme::TEXT_SECONDARY), text("Close").size(11)]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .style(theme::btn_neutral)
        .padding([4, 9])
        .on_press(on_close),
    ]
    .spacing(8)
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
    .width(Length::Fixed(780.0))
    .height(Length::Fixed(470.0))
    .style(theme::panel_style)
    .into()
}
