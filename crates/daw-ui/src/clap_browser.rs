//! Cohesive dark-charcoal CLAP, VST3 & LV2 Plugin Browser overlay.
//! Triggered from the top Control Bar `Plugins` button so scanning and loading
//! third-party instruments/effects is obvious and one-click.

use crate::icons::{IconKind, icon};
use crate::theme;
use daw_core::PluginFormat;
use daw_plugins::ScannedPlugin;
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};

pub fn plugin_scroll_id() -> iced::widget::Id {
    iced::widget::Id::new("plugin_browser_scroll")
}

#[allow(clippy::too_many_arguments)]
pub fn render_clap_browser<'a, M: Clone + 'a>(
    win_size: iced::Size,
    plugins: &'a [ScannedPlugin],
    scanning: bool,
    search: &'a str,
    format_filter: Option<PluginFormat>,
    has_track: bool,
    on_search: impl Fn(String) -> M + 'a,
    on_search_submit: M,
    on_clear_search: M,
    on_format: impl Fn(Option<PluginFormat>) -> M + 'a,
    on_rescan: M,
    on_close: M,
    on_add_inst_track: impl Fn(String, String) -> M + 'a,
    on_use_inst_on_track: impl Fn(String, String) -> M + 'a,
    on_add_track_fx: impl Fn(String, String) -> M + 'a,
    on_add_master_fx: impl Fn(String, String) -> M + 'a,
) -> Element<'a, M> {
    let q = search.trim().to_ascii_lowercase();
    let filtered: Vec<&ScannedPlugin> = plugins
        .iter()
        .filter(|p| {
            format_filter.is_none_or(|f| p.format == f)
                && (q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.id.to_ascii_lowercase().contains(&q)
                    || p.vendor.to_ascii_lowercase().contains(&q))
        })
        .collect();

    let header = row![
        icon(IconKind::ClapPlug, 16.0, theme::LCD_TEAL),
        text(format!(
            "PLUGIN BROWSER — CLAP, VST3 & LV2 ({}/{})",
            filtered.len(),
            plugins.len()
        ))
        .size(13)
        .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text(if scanning { "Scanning..." } else { "Rescan" }).size(11))
            .style(theme::btn_control)
            .padding([4, 10])
            .on_press_maybe((!scanning).then_some(on_rescan)),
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

    let mut fmt_row = row![].spacing(4).align_y(Alignment::Center);
    for (label, val) in [
        ("All", None),
        ("CLAP", Some(PluginFormat::Clap)),
        ("VST3", Some(PluginFormat::Vst3)),
        ("LV2", Some(PluginFormat::Lv2)),
    ] {
        fmt_row = fmt_row.push(
            button(text(label).size(10))
                .style(if format_filter == val {
                    theme::btn_blue
                } else {
                    theme::btn_neutral
                })
                .padding([3, 8])
                .on_press(on_format(val)),
        );
    }
    let mut filter_bar = row![
        text_input("Search plugins (name, vendor, URI)...", search)
            .id(iced::widget::Id::new(crate::types::TEXT_INPUT_IDS[3]))
            .style(theme::text_input_style)
            .on_input(on_search)
            .on_submit(on_search_submit)
            .size(11)
            .padding([4, 8])
            .width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if !search.is_empty() {
        filter_bar = filter_bar.push(
            button(text("Clear").size(10))
                .style(theme::btn_neutral)
                .padding([3, 7])
                .on_press(on_clear_search),
        );
    }
    filter_bar = filter_bar.push(fmt_row);

    let insts: Vec<&ScannedPlugin> = filtered.iter().copied().filter(|p| p.is_instrument).collect();
    let fxs: Vec<&ScannedPlugin> = filtered.iter().copied().filter(|p| !p.is_instrument).collect();

    let mut inst_col = column![
        text(format!("INSTRUMENTS ({})", insts.len())).size(10).color(theme::LCD_TEAL),
    ]
    .spacing(5);

    if insts.is_empty() {
        inst_col = inst_col.push(
            text(if scanning && plugins.is_empty() {
                "Scanning installed CLAP, VST3 & LV2 plugins..."
            } else {
                "No CLAP, VST3, or LV2 instruments found in /usr/lib/{clap,vst3,lv2}/ or ~/.{clap,vst3,lv2}/."
            })
            .size(11)
            .color(theme::TEXT_MUTED),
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
                            text(match p.format {
                                PluginFormat::Clap => "CLAP · recommended cross-platform",
                                PluginFormat::Vst3 => "VST3 · audio & dark controls view",
                                PluginFormat::Lv2 => "LV2 · native Linux plugin",
                            })
                            .size(9.5)
                            .color(theme::TEXT_MUTED),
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
            text(if scanning && plugins.is_empty() {
                "Scanning installed CLAP, VST3 & LV2 plugins..."
            } else {
                "No CLAP, VST3, or LV2 effects found in /usr/lib/{clap,vst3,lv2}/ or ~/.{clap,vst3,lv2}/."
            })
            .size(11)
            .color(theme::TEXT_MUTED),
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
                            text(match p.format {
                                PluginFormat::Clap => "CLAP · recommended cross-platform",
                                PluginFormat::Vst3 => "VST3 · audio & dark controls view",
                                PluginFormat::Lv2 => "LV2 · native Linux plugin",
                            })
                            .size(9.5)
                            .color(theme::TEXT_MUTED),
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
        "Tip: After adding a plugin, tune all of its parameters inside Instrument & FX using Anti-Logic's dark Controls view, or click Pop-out UI for the plugin's own window.",
    )
    .size(10)
    .color(theme::TEXT_MUTED);

    container(
        column![
            header,
            filter_bar,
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
            .id(plugin_scroll_id())
            .style(theme::scrollable_style)
            .height(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .padding(14)
    .width(Length::Fixed((win_size.width - 40.0).clamp(360.0, 760.0)))
    .height(Length::Fixed((win_size.height - 48.0).clamp(300.0, 520.0)))
    .style(theme::panel_style)
    .into()
}
