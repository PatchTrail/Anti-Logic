//! Mixer tab: all tracks side by side, track groups, and the reverb and delay they share.

use crate::*;
use daw_core::{ChannelStrip, Device, DeviceKind, EffectParams, ParamId, Track, TrackGroup, TrackId};
use iced::widget::{column, vertical_slider};

#[derive(Debug, Clone)]
pub(crate) enum MixerMsg {
    Gain(TrackId, f32),
    Pan(TrackId, f32),
    /// 0 = reverb, 1 = delay.
    Send(TrackId, usize, f32),
    Group(TrackId, GroupChoice),
    GroupGain(u32, f32),
    GroupMute(u32),
    GroupName(u32, String),
    GroupDelete(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GroupChoice {
    None,
    Existing(u32, String),
    New,
}

impl std::fmt::Display for GroupChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::None => "No group",
            Self::Existing(_, name) => name,
            Self::New => "+ New group",
        })
    }
}

const STRIP_WIDTH: f32 = 104.0;

/// Level bar on the same scale as the fader next to it.
fn meter<'a>(peak: f32) -> Element<'a, Message> {
    let db = 20.0 * peak.max(1e-6).log10();
    let filled = (((db + 48.0) / 54.0).clamp(0.0, 1.0) * 1000.0) as u16;
    let color = if db > -0.1 {
        theme::accent_red()
    } else if db > -6.0 {
        theme::accent_yellow()
    } else {
        theme::accent_green()
    };
    let bar = |portion: u16, color: Option<iced::Color>| {
        container(space::vertical())
            .width(Length::Fixed(6.0))
            .height(Length::FillPortion(portion))
            .style(move |_| container::Style { background: color.map(Into::into), ..Default::default() })
    };
    let mut col = column![].width(Length::Fixed(6.0)).height(Length::Fill);
    if filled < 1000 {
        col = col.push(bar(1000 - filled, None));
    }
    if filled > 0 {
        col = col.push(bar(filled, Some(color)));
    }
    container(col).style(theme::well_style).into()
}

fn knob_row<'a>(label: &'a str, slider: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    row![text(label).size(10.5).color(theme::text_muted()).width(Length::Fixed(34.0)), slider.into()]
        .spacing(3)
        .align_y(iced::Alignment::Center)
        .into()
}

fn fader<'a>(gain_db: f32, peak: Option<f32>, on_change: impl Fn(f32) -> Message + 'a) -> Element<'a, Message> {
    let mut r = row![
        vertical_slider(-48.0..=6.0, gain_db, on_change).step(0.5_f32).default(0.0_f32).style(theme::fader_style),
    ]
    .spacing(6)
    .height(Length::Fill);
    if let Some(p) = peak {
        r = r.push(meter(p));
    }
    column![
        container(r).center_x(Length::Fill).height(Length::Fill),
        text(format!("{gain_db:+.1} dB")).size(11.0).color(theme::lcd_teal()),
    ]
    .spacing(2)
    .align_x(iced::Alignment::Center)
    .height(Length::Fill)
    .into()
}

fn strip<'a>(content: iced::widget::Column<'a, Message>, selected: bool) -> Element<'a, Message> {
    container(content.spacing(4).width(Length::Fill).height(Length::Fill))
        .padding(6)
        .width(Length::Fixed(STRIP_WIDTH))
        .height(Length::Fill)
        .style(move |t| {
            let mut s = theme::card_style(t);
            if selected {
                s.border.color = theme::lcd_teal();
            }
            s
        })
        .into()
}

impl TaktApp {
    pub(crate) fn mixer_view(&self) -> Element<'_, Message> {
        let mut strips = row![].spacing(5).height(Length::Fill);
        for t in &self.project.tracks {
            strips = strips.push(self.track_strip(t));
        }
        for g in &self.project.groups {
            strips = strips.push(self.group_strip(g));
        }
        for (fx, name) in self.project.shared_fx.iter().zip(["Shared Reverb", "Shared Delay"]) {
            strips = strips.push(shared_fx_card(fx, name));
        }
        let master = &self.project.master;
        let master_strip = strip(
            column![
                text("Master").size(12.5).color(theme::text_primary()),
                fader(master.gain_db, Some(self.peak_l.max(self.peak_r)), Message::MasterGainChanged),
            ],
            false,
        );
        row![
            scrollable(strips)
                .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(6).scroller_width(6)))
                .style(theme::scrollable_style)
                .width(Length::Fill)
                .height(Length::Fill),
            master_strip,
        ]
        .spacing(6)
        .height(Length::Fill)
        .into()
    }

    fn track_strip<'a>(&'a self, t: &'a Track) -> Element<'a, Message> {
        let tid = t.id;
        let mut groups = vec![GroupChoice::None];
        groups.extend(self.project.groups.iter().map(|g| GroupChoice::Existing(g.id, g.name.clone())));
        let current = groups
            .iter()
            .find(|g| matches!(g, GroupChoice::Existing(id, _) if Some(*id) == t.strip.group))
            .cloned()
            .unwrap_or(GroupChoice::None);
        groups.push(GroupChoice::New);
        let send = |label: &'a str, i: usize| {
            knob_row(
                label,
                slider(0.0..=1.0, t.strip.sends[i], move |v| Message::Mixer(MixerMsg::Send(tid, i, v)))
                    .step(0.01_f32)
                    .default(0.0_f32)
                    .style(theme::slider_style(theme::accent_blue())),
            )
        };
        strip(
            column![
                button(text(crate::timeline::truncate_canvas_text(&t.name, STRIP_WIDTH - 18.0, 11.0)).size(12.5))
                    .padding([1, 2])
                    .style(theme::btn_ghost)
                    .on_press(Message::SelectTrack(tid)),
                fader(t.strip.gain_db, Some(self.track_peaks.get(&tid).copied().unwrap_or(0.0)), move |v| {
                    Message::Mixer(MixerMsg::Gain(tid, v))
                }),
                knob_row(
                    "Pan",
                    slider(-1.0..=1.0, t.strip.pan, move |v| Message::Mixer(MixerMsg::Pan(tid, v)))
                        .step(0.01_f32)
                        .default(0.0_f32)
                        .style(theme::slider_style(theme::accent_yellow())),
                ),
                send("Reverb", 0),
                send("Delay", 1),
                row![
                    button(text("M").size(11.5)).style(theme::btn_mute(t.strip.muted)).padding([2, 8]).on_press(Message::ToggleMute(tid)),
                    button(text("S").size(11.5)).style(theme::btn_solo(t.solo)).padding([2, 8]).on_press(Message::ToggleSolo(tid)),
                ]
                .spacing(4),
                pick_list(groups, Some(current), move |g| Message::Mixer(MixerMsg::Group(tid, g)))
                    .style(theme::pick_list_style)
                    .menu_style(theme::menu_style)
                    .text_size(11.0)
                    .padding([2, 5])
                    .width(Length::Fill),
            ],
            self.selected_track == Some(tid),
        )
    }

    fn group_strip<'a>(&'a self, g: &'a TrackGroup) -> Element<'a, Message> {
        let id = g.id;
        strip(
            column![
                text_input("Group", &g.name)
                    .size(12.0)
                    .padding([2, 4])
                    .style(theme::text_input_style)
                    .on_input(move |s| Message::Mixer(MixerMsg::GroupName(id, s))),
                fader(g.gain_db, None, move |v| Message::Mixer(MixerMsg::GroupGain(id, v))),
                row![
                    button(text("M").size(11.5))
                        .style(theme::btn_mute(g.muted))
                        .padding([2, 8])
                        .on_press(Message::Mixer(MixerMsg::GroupMute(id))),
                    space::horizontal(),
                    with_tooltip(
                        icon_btn(
                            IconKind::Trash,
                            theme::text_secondary(),
                            Message::Mixer(MixerMsg::GroupDelete(id)),
                            theme::btn_neutral,
                            [3, 5],
                        ),
                        "Remove the group (its tracks stay)",
                    ),
                ]
                .align_y(iced::Alignment::Center),
            ],
            false,
        )
    }

    pub(crate) fn update_mixer(&mut self, msg: MixerMsg) {
        match msg {
            MixerMsg::Gain(tid, v) => self.set_track_gain(tid, v),
            MixerMsg::Pan(tid, v) => self.set_track_pan(tid, v),
            MixerMsg::Send(tid, i, v) => {
                if let Some(strip) = self.edit_strip(tid, "Shared Effect Amount") {
                    strip.sends[i.min(1)] = v;
                    self.ensure_shared_fx();
                    self.push_snapshot();
                }
            }
            MixerMsg::Group(tid, choice) => {
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked. Unlock it to change its mix.".into();
                    return;
                }
                let before = self.project.clone();
                let group = match choice {
                    GroupChoice::None => None,
                    GroupChoice::Existing(id, _) => Some(id),
                    GroupChoice::New => {
                        let n = (1..).find(|n| self.project.groups.iter().all(|g| g.name != format!("Group {n}")));
                        Some(self.group_named(&format!("Group {}", n.unwrap_or(1))))
                    }
                };
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.strip.group = group;
                }
                self.commit_edit("Track Group", before);
            }
            MixerMsg::GroupGain(id, v) => self.edit_group(id, "Group Volume", |g| g.gain_db = v),
            MixerMsg::GroupName(id, name) => {
                self.edit_group(id, "Rename Group", |g| g.name = name.chars().take(40).collect());
            }
            MixerMsg::GroupMute(id) => {
                self.edit_group(id, "Mute Group", |g| g.muted = !g.muted);
                self.undo.commit_group(&self.project);
            }
            MixerMsg::GroupDelete(id) => {
                let before = self.project.clone();
                self.project.groups.retain(|g| g.id != id);
                for t in self.project.tracks.iter_mut().filter(|t| t.strip.group == Some(id)) {
                    t.strip.group = None;
                }
                self.commit_edit("Remove Group", before);
            }
        }
    }

    fn edit_group(&mut self, id: u32, label: &'static str, edit: impl FnOnce(&mut TrackGroup)) {
        self.undo.begin_group(label, &self.project);
        if let Some(g) = self.project.groups.iter_mut().find(|g| g.id == id) {
            edit(g);
        }
        self.push_snapshot();
    }

    /// The id of the group with this name; it is created if there is none.
    pub(crate) fn group_named(&mut self, name: &str) -> u32 {
        let groups = &mut self.project.groups;
        if let Some(g) = groups.iter().find(|g| g.name == name) {
            return g.id;
        }
        let id = groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        groups.push(TrackGroup { id, name: name.to_string(), gain_db: 0.0, muted: false });
        id
    }

    /// The shared reverb and delay exist from the first time a track uses one.
    pub(crate) fn ensure_shared_fx(&mut self) {
        if !self.project.shared_fx.is_empty() {
            return;
        }
        for params in [
            EffectParams::Reverb { room_size: 0.75, damping: 0.4, mix: 1.0 },
            EffectParams::Delay { time_ms: 375.0, feedback: 0.35, mix: 1.0 },
        ] {
            let id = self.ids.device();
            if let Some(a) = &mut self.audio {
                a.install_processor(
                    id,
                    LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(params, self.sample_rate as f32))),
                );
            }
            self.project.shared_fx.push(Device { id, bypassed: false, kind: DeviceKind::BuiltinEffect(params) });
        }
    }

    fn edit_strip(&mut self, tid: TrackId, label: &'static str) -> Option<&mut ChannelStrip> {
        if self.is_track_locked(tid) {
            self.notice = "Track is locked. Unlock it to change its mix.".into();
            return None;
        }
        self.undo.begin_group(label, &self.project);
        self.project.tracks.iter_mut().find(|t| t.id == tid).map(|t| &mut t.strip)
    }

    pub(crate) fn set_track_gain(&mut self, tid: TrackId, v: f32) {
        if let Some(strip) = self.edit_strip(tid, "Track Volume") {
            strip.gain_db = v;
            if let Some(a) = &mut self.audio {
                a.send_param(ParamId::TrackGain(tid), v);
            }
            self.push_snapshot();
            self.grid_cache.clear();
        }
    }

    pub(crate) fn set_track_pan(&mut self, tid: TrackId, v: f32) {
        if let Some(strip) = self.edit_strip(tid, "Track Pan") {
            strip.pan = v;
            if let Some(a) = &mut self.audio {
                a.send_param(ParamId::TrackPan(tid), v);
            }
            self.push_snapshot();
        }
    }
}

fn shared_fx_card<'a>(fx: &'a Device, name: &'a str) -> Element<'a, Message> {
    let id = fx.id;
    let mut col = column![text(name).size(12.5).color(theme::text_primary())].spacing(6);
    if let DeviceKind::BuiltinEffect(params) = &fx.kind {
        // Always fully wet: how much each track gets is set on the track.
        for d in params.descriptors().iter().filter(|d| d.name != "Mix") {
            let (pid, value) = (d.id, params.get(d.id).unwrap_or(d.default));
            col = col.push(
                column![
                    text(format!("{} {}", d.name, views::format_fx_param(value, d))).size(11.0).color(theme::text_muted()),
                    slider(d.min..=d.max, value, move |v| Message::MasterEffectParamChanged(id, pid, v))
                        .step((d.max - d.min) / 200.0)
                        .style(theme::slider_style(theme::accent_blue())),
                ]
                .spacing(2),
            );
        }
    }
    strip(col, false)
}
