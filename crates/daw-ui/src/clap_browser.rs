//! Cohesive dark-charcoal CLAP & VST3 Plugin Browser overlay.
//! Triggered from the top Control Bar `Plugins` button so scanning and loading
//! third-party instruments/effects is obvious and one-click.

use crate::icons::{IconKind, icon};
use crate::theme;
use daw_plugins::ScannedPlugin;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length};

pub fn render_clap_browser<'a, M: Clone + 'a>(
    plugins: &'a [ScannedPlugin],
    has_track: bool,
    on_rescan: M,
    on_close: M,
    on_add_inst_track: impl Fn(String, String) -> M + 'a,
    on_use_inst_on_track: impl Fn(String, String) -> M + 'a,
    on_add_track_fx: impl Fn(String, String) -> M + 'a,
    on_add_master_fx: impl Fn(String, String) -> M + 'a,
) -> Element<'a, M> {
    let header = row![
        icon(IconKind::ClapPlug, 16.0, theme::LCD_TEAL),
        text(format!("PLUGIN BROWSER — CLAP & VST3 ({})", plugins.len())).size(13).color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text("Rescan").size(11))
            .style(theme::btn_control)
            .padding([4, 10])
            .on_press(on_rescan),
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

    let insts: Vec<&ScannedPlugin> = plugins.iter().filter(|p| p.is_instrument).collect();
    let fxs: Vec<&ScannedPlugin> = plugins.iter().filter(|p| !p.is_instrument).collect();

    let mut inst_col = column![
        text(format!("INSTRUMENTS ({})", insts.len())).size(10).color(theme::LCD_TEAL),
    ]
    .spacing(5);

    if insts.is_empty() {
        inst_col = inst_col.push(
            text("No CLAP or VST3 instruments found in /usr/lib/{clap,vst3}/ or ~/.{clap,vst3}/.").size(11).color(theme::TEXT_MUTED),
        );
    } else {
        for p in insts {
            let mut acts = row![
                button(text("+ New Track").size(10.5))
                    .style(theme::btn_blue)
                    .padding([4, 9])
                    .on_press(on_add_inst_track(p.id.clone(), p.name.clone())),
            ]
            .spacing(4);
            if has_track {
                acts = acts.push(
                    button(text("Use on Track").size(10.5))
                        .style(theme::btn_neutral)
                        .padding([4, 8])
                        .on_press(on_use_inst_on_track(p.id.clone(), p.name.clone())),
                );
            }
            inst_col = inst_col.push(
                container(
                    row![
                        column![
                            row![
                                container(text(p.format.label()).size(8.5).color(theme::LCD_TEAL))
                                    .padding([1, 4])
                                    .style(theme::lcd_style),
                                text(&p.name).size(12).color(theme::TEXT_PRIMARY),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                            text(&p.id).size(9).color(theme::TEXT_MUTED),
                        ]
                        .spacing(1),
                        space::horizontal(),
                        acts,
                    ]
                    .align_y(Alignment::Center),
                )
                .padding(8)
                .width(Length::Fill)
                .style(theme::card_style),
            );
        }
    }

    let mut fx_col = column![
        text(format!("EFFECTS ({})", fxs.len())).size(10).color(theme::LCD_TEAL),
    ]
    .spacing(5);

    if fxs.is_empty() {
        fx_col = fx_col.push(
            text("No CLAP or VST3 effects found in /usr/lib/{clap,vst3}/ or ~/.{clap,vst3}/.").size(11).color(theme::TEXT_MUTED),
        );
    } else {
        for p in fxs {
            let mut acts = row![].spacing(4);
            if has_track {
                acts = acts.push(
                    button(text("+ Track FX").size(10.5))
                        .style(theme::btn_green)
                        .padding([4, 9])
                        .on_press(on_add_track_fx(p.id.clone(), p.name.clone())),
                );
            }
            acts = acts.push(
                button(text("+ Master FX").size(10.5))
                    .style(theme::btn_neutral)
                    .padding([4, 8])
                    .on_press(on_add_master_fx(p.id.clone(), p.name.clone())),
            );
            fx_col = fx_col.push(
                container(
                    row![
                        column![
                            row![
                                container(text(p.format.label()).size(8.5).color(theme::LCD_TEAL))
                                    .padding([1, 4])
                                    .style(theme::lcd_style),
                                text(&p.name).size(12).color(theme::TEXT_PRIMARY),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                            text(&p.id).size(9).color(theme::TEXT_MUTED),
                        ]
                        .spacing(1),
                        space::horizontal(),
                        acts,
                    ]
                    .align_y(Alignment::Center),
                )
                .padding(8)
                .width(Length::Fill)
                .style(theme::card_style),
            );
        }
    }

    let hint = text(
        "Tip: After adding a plugin, tune all of its parameters inside Instrument & FX using Anti-Logic's dark Controls view, or click Pop-out UI for its native X11 editor.",
    )
    .size(10)
    .color(theme::TEXT_MUTED);

    container(
        column![
            header,
            hint,
            container(space::horizontal().width(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(theme::divider_v_style),
            scrollable(
                column![
                    inst_col,
                    space::vertical().height(Length::Fixed(8.0)),
                    fx_col,
                ]
                .spacing(6)
                .width(Length::Fill),
            )
            .style(theme::scrollable_style)
            .height(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .padding(14)
    .width(Length::Fixed(760.0))
    .height(Length::Fixed(480.0))
    .style(theme::panel_style)
    .into()
}
