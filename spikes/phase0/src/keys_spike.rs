//! Phase 0 Spike: Log physical key press, release, repeat, and window focus gained/lost events
//! on the active Wayland compositor (`kwin_wayland`) using `iced 0.14.0`.

use iced::event::{self, Event};
use iced::keyboard::{Event as KbEvent, Key, key::Physical};
use iced::widget::{column, container, text};
use iced::window::Event as WinEvent;
use iced::{Element, Length, Size, Subscription, Theme};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

struct State {
    held: BTreeSet<String>,
    logs: Vec<String>,
    repeats: u64,
    presses: u64,
    releases: u64,
    focus_lost: u64,
    focus_gained: u64,
    start: Instant,
    auto_exit_secs: u64,
}

#[derive(Debug, Clone)]
enum Msg {
    AppEvent(Event),
    Tick,
}

impl Default for State {
    fn default() -> Self {
        let auto_exit_secs = std::env::args()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(15);
        Self {
            held: BTreeSet::new(),
            logs: vec!["Press/hold keys or change window focus...".into()],
            repeats: 0,
            presses: 0,
            releases: 0,
            focus_lost: 0,
            focus_gained: 0,
            start: Instant::now(),
            auto_exit_secs,
        }
    }
}

impl State {
    fn push_log(&mut self, line: String) {
        println!("{line}");
        self.logs.push(line);
        if self.logs.len() > 24 {
            self.logs.remove(0);
        }
    }

    fn update(&mut self, msg: Msg) -> iced::Task<Msg> {
        match msg {
            Msg::Tick => {
                if self.auto_exit_secs > 0 && self.start.elapsed() >= Duration::from_secs(self.auto_exit_secs) {
                    println!(
                        "keys_spike summary: presses={} repeats={} releases={} focus_gained={} focus_lost={} held_at_exit={}",
                        self.presses,
                        self.repeats,
                        self.releases,
                        self.focus_gained,
                        self.focus_lost,
                        self.held.len()
                    );
                    return iced::exit();
                }
            }
            Msg::AppEvent(ev) => match ev {
                Event::Keyboard(KbEvent::KeyPressed {
                    physical_key,
                    key,
                    repeat,
                    ..
                }) => {
                    let phys = format_physical(&physical_key);
                    let logical = format_logical(&key);
                    let dup = !self.held.insert(phys.clone());
                    if repeat || dup {
                        self.repeats += 1;
                        self.push_log(format!(
                            "[REPEAT] phys={phys} logical={logical} iced_repeat={repeat} already_held={dup}"
                        ));
                    } else {
                        self.presses += 1;
                        self.push_log(format!("[PRESS ] phys={phys} logical={logical}"));
                    }
                }
                Event::Keyboard(KbEvent::KeyReleased {
                    physical_key, key, ..
                }) => {
                    let phys = format_physical(&physical_key);
                    let logical = format_logical(&key);
                    self.held.remove(&phys);
                    self.releases += 1;
                    self.push_log(format!("[RELEAS] phys={phys} logical={logical}"));
                }
                Event::Window(WinEvent::Focused) => {
                    self.focus_gained += 1;
                    self.push_log("[FOCUS ] Window gained focus".into());
                }
                Event::Window(WinEvent::Unfocused) => {
                    self.focus_lost += 1;
                    let cleared = self.held.len();
                    self.held.clear();
                    self.push_log(format!("[UNFOCU] Window lost focus -> ALL NOTES OFF (cleared {cleared})"));
                }
                _ => {}
            },
        }
        iced::Task::none()
    }

    fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            event::listen().map(Msg::AppEvent),
            iced::window::frames().map(|_| Msg::Tick),
        ])
    }

    fn view(&self) -> Element<'_, Msg> {
        let mut col = column![
            text(format!(
                "Takt Phase 0 Keys Spike | presses={} repeats={} releases={} focus+={} focus-={} held={}",
                self.presses,
                self.repeats,
                self.releases,
                self.focus_gained,
                self.focus_lost,
                self.held.len()
            ))
            .size(16)
        ]
        .spacing(4);
        for line in &self.logs {
            col = col.push(text(line).size(13));
        }
        container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(16)
            .into()
    }
}

fn format_physical(p: &Physical) -> String {
    match p {
        Physical::Code(c) => format!("{c:?}"),
        Physical::Unidentified(u) => format!("Unidentified({u:?})"),
    }
}

fn format_logical(k: &Key) -> String {
    match k {
        Key::Character(c) => format!("Char({c})"),
        Key::Named(n) => format!("Named({n:?})"),
        Key::Unidentified => "Unidentified".into(),
    }
}

fn main() -> iced::Result {
    iced::application(State::default, State::update, State::view)
        .title("Takt Phase 0 Keys Spike")
        .subscription(State::subscription)
        .window_size(Size::new(760.0, 480.0))
        .theme(Theme::Dark)
        .run()
}
