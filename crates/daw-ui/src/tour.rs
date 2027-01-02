//! Interactive widget-highlighted Guided Tour (no fragile pixel-cutout coordinates).
//! Highlights the actual UI controls with a bright teal/amber ring and auto-advances
//! as the user plays, loops a clip (`Ctrl+L`), duplicates a track, records keys (`R`),
//! flips dual-bank drums / locks a track, and visits Plugins / Settings.

use crate::icons::{IconKind, icon};
use crate::theme;
use crate::types::Message;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Background, Border, Color, Element, Length, Shadow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TourHighlight {
    None,
    Play,
    TimelineLoopClip,
    DuplicateTrack,
    LoopRecAndKeys,
    LockAndDrums,
    PluginsAndPrefs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TourEvent {
    Played,
    LoopedClip,
    DuplicatedTrack,
    ToggledLoopRec,
    LockedOrFlippedDrum,
    OpenedPluginsOrPrefs,
}

#[derive(Debug, Clone, Copy)]
pub struct TourStep {
    pub title: &'static str,
    pub body: &'static str,
    pub action_hint: &'static str,
    pub highlight: TourHighlight,
}

pub const TOUR_STEPS: &[TourStep] = &[
    TourStep {
        title: "1/6 · Play the French-House Intro",
        body: "Welcome to Robot Intro (8 bars, 122 BPM). Notice 'House Drums' is only 2 bars and 'French Chords' is 4 bars, while 'Filter Bass' fills all 8 bars.",
        action_hint: "Press Space (or click the highlighted Play button).",
        highlight: TourHighlight::Play,
    },
    TourStep {
        title: "2/6 · Repeat Any Clip (Without Getting Stuck)",
        body: "Unlike the yellow global Cycle bar, per-clip looping repeats a single clip forward across the song while the playhead keeps moving freely — even on tracks that already have music.",
        action_hint: "With the highlighted clip selected, press Ctrl+L (or right-click → Loop Clip).",
        highlight: TourHighlight::TimelineLoopClip,
    },
    TourStep {
        title: "3/6 · Duplicate Track & Swap Instruments",
        body: "Clone any track with its instrument, preset, clips, FX, and automation intact — then swap the copy from Electric Piano to Organ, Synth, or anything else. Shared SoundFonts reuse RAM automatically.",
        action_hint: "Click the highlighted Copy icon next to the Lock icon under Selected Track (or Ctrl+D).",
        highlight: TourHighlight::DuplicateTrack,
    },
    TourStep {
        title: "4/6 · Record Keys & Loop Your Take",
        body: "Select 'Lead Keys', press R (LOOP REC) in the Looper bar below to overdub with your typing keys (A–L), press R again to stop, then press Ctrl+L to loop that clip across the song.",
        action_hint: "Press R or click LOOP REC [R] in the Looper bar below.",
        highlight: TourHighlight::LoopRecAndKeys,
    },
    TourStep {
        title: "5/6 · Dual-Bank Drums (9 / Shift) & Track Lock",
        body: "Every drum track holds 32 pads (Bank A + Bank B) simultaneously. Press 9 to flip banks, hold Shift inside Instrument & FX to peek the other bank, and click the padlock to lock finished tracks.",
        action_hint: "Click the Lock padlock icon on any track (or press 9 on a drum track).",
        highlight: TourHighlight::LockAndDrums,
    },
    TourStep {
        title: "6/6 · Plugins, Hotkey Remapping & Manual",
        body: "Use 'Plugins' to scan CLAP/VST3/LV2 plugins, 'Prefs' to set your Plugins & Export folders and click-to-rebind any hotkey, and '?' for the full Anti-Logic manual.",
        action_hint: "Click 'Finish Tour' anytime, or explore Plugins / Prefs / ? now.",
        highlight: TourHighlight::PluginsAndPrefs,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TourState {
    Inactive,
    WelcomePrompt,
    Active(usize),
}

impl TourState {
    pub fn highlight(self) -> TourHighlight {
        match self {
            Self::Active(idx) => TOUR_STEPS.get(idx).map(|s| s.highlight).unwrap_or(TourHighlight::None),
            _ => TourHighlight::None,
        }
    }
}

/// Apply a glowing teal border around a real UI control when targeted by the active tour step.
pub fn highlight_box<'a>(
    active: bool,
    inner: Element<'a, Message>,
) -> Element<'a, Message> {
    if !active {
        return inner;
    }
    container(inner)
        .padding(2)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.18, 0.85, 0.78, 0.14))),
            border: Border {
                color: theme::lcd_teal(),
                width: 2.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
            snap: true,
            text_color: None,
        })
        .into()
}

pub fn render_welcome_card<'a>(win_w: f32) -> Element<'a, Message> {
    let w = (win_w - 32.0).clamp(280.0, 430.0);
    let card = container(
        column![
            row![
                icon(IconKind::Play, 14.0, theme::lcd_teal()),
                text("Welcome to Anti-Logic").size(14.0).color(theme::text_primary()),
                space::horizontal(),
                button(icon(IconKind::Close, 11.0, theme::text_muted()))
                    .style(theme::btn_ghost)
                    .padding([2, 5])
                    .on_press(Message::DismissTourBanner),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text("Take a quick 2-minute interactive tour on a clean French-house starter track ('Robot Intro'), or skip straight to setting up your Plugins & Export folders.")
                .size(12.5)
                .color(theme::text_secondary()),
            row![
                button(text("Start Tour (Robot Intro)").size(12.5))
                    .style(theme::btn_blue)
                    .padding([5, 11])
                    .on_press(Message::StartGuidedTour),
                button(text("Skip · Setup Folders").size(12.0))
                    .style(theme::btn_control)
                    .padding([5, 10])
                    .on_press(Message::SkipGuidedTourToPrefs),
                button(text("Not Now").size(12.0))
                    .style(theme::btn_neutral)
                    .padding([5, 9])
                    .on_press(Message::DismissTourBanner),
            ]
            .spacing(6),
        ]
        .spacing(8),
    )
    .padding(12)
    .width(Length::Fixed(w))
    .style(|_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.11, 0.12, 0.14, 0.96))),
        border: Border {
            color: theme::lcd_teal(),
            width: 1.5,
            radius: 7.0.into(),
        },
        shadow: Shadow::default(),
        snap: true,
        text_color: None,
    });
    card.into()
}

pub fn render_coach_card<'a>(step_idx: usize, win_w: f32) -> Element<'a, Message> {
    let w = (win_w - 32.0).clamp(270.0, 360.0);
    let idx = step_idx.min(TOUR_STEPS.len() - 1);
    let step = &TOUR_STEPS[idx];
    let is_last = idx + 1 >= TOUR_STEPS.len();
    let card = container(
        column![
            row![
                text("Guided Tour").size(11.0).color(theme::lcd_teal()),
                space::horizontal(),
                button(text("Skip Tour").size(11.0))
                    .style(theme::btn_ghost)
                    .padding([2, 6])
                    .on_press(Message::TourStop),
            ]
            .align_y(Alignment::Center),
            text(step.title).size(14.0).color(theme::text_primary()),
            text(step.body).size(12.0).color(theme::text_secondary()),
            container(text(step.action_hint).size(11.5).color(theme::accent_yellow()))
                .padding([4, 7])
                .width(Length::Fill)
                .style(theme::well_style),
            row![
                if idx > 0 {
                    button(text("Back").size(11.5))
                        .style(theme::btn_neutral)
                        .padding([4, 9])
                        .on_press(Message::TourBack)
                } else {
                    button(text("Back").size(11.5))
                        .style(theme::btn_neutral)
                        .padding([4, 9])
                },
                space::horizontal(),
                button(text(if is_last { "Finish Tour" } else { "Next →" }).size(12.0))
                    .style(theme::btn_blue)
                    .padding([4, 11])
                    .on_press(if is_last { Message::TourStop } else { Message::TourNext }),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(7),
    )
    .padding(12)
    .width(Length::Fixed(w))
    .style(|_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.11, 0.12, 0.14, 0.96))),
        border: Border {
            color: theme::lcd_teal(),
            width: 1.5,
            radius: 7.0.into(),
        },
        shadow: Shadow::default(),
        snap: true,
        text_color: None,
    });
    card.into()
}
