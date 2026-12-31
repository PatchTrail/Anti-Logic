//! Format-agnostic X11/XWayland floating editor wrapper window with Anti-Logic's dark header chrome.
//!
//! Shared across plugin hosts (CLAP now, VST3 in v1.6.0) so every pop-out plugin window gets the
//! same graphite header bar, track-color accent strip, `Controls` / `Save` / `Pin` / `X` actions,
//! dark WM hints, and `WM_DELETE_WINDOW` handling with zero duplicated X11 code.

use std::os::unix::io::{AsRawFd, RawFd};
use std::time::Instant;
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeGCAux, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, CreateGCAux,
    CreateWindowAux, EventMask, PropMode, Rectangle as XRect, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

pub const WRAPPER_HEADER_H: u16 = 38;
const WRAPPER_BG: u32 = 0x2C2C30;
const WRAPPER_BORDER: u32 = 0x111113;
const WRAPPER_BEVEL: u32 = 0x3C3C42;
const WRAPPER_BTN_BG: u32 = 0x343438;
const WRAPPER_BTN_BLUE: u32 = 0x235EC4;
const WRAPPER_BTN_CLOSE: u32 = 0x7A242B;
const WRAPPER_TEXT: u32 = 0xE8E8EC;

/// User action triggered from Anti-Logic's floating X11 plugin wrapper header bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorAction {
    Closed,
    SaveState,
    ShowControls,
}

/// Result of pumping X11 wrapper events and optionally polling plugin POSIX FDs.
pub struct X11PollOutcome {
    pub actions: Vec<EditorAction>,
    pub should_close: bool,
    pub resize_to: Option<(u32, u32)>,
    /// Bitmask of `(fd, revents)` for non-zero plugin FDs polled alongside the X11 socket.
    pub fd_events: Vec<(RawFd, i16)>,
}

#[derive(Clone, Copy)]
struct BtnRect {
    x: i16,
    y: i16,
    w: u16,
    h: u16,
}

impl BtnRect {
    fn contains(self, px: i16, py: i16) -> bool {
        px >= self.x
            && px <= self.x + self.w as i16
            && py >= self.y
            && py <= self.y + self.h as i16
    }
}

fn wrapper_buttons(total_w: u16) -> (BtnRect, BtnRect, BtnRect, BtnRect) {
    let w = total_w as i16;
    let close = BtnRect { x: (w - 40).max(8), y: 7, w: 32, h: 24 };
    let pin = BtnRect { x: close.x - 52, y: 7, w: 46, h: 24 };
    let save = BtnRect { x: pin.x - 58, y: 7, w: 52, h: 24 };
    let controls = BtnRect { x: save.x - 78, y: 7, w: 72, h: 24 };
    (controls, save, pin, close)
}

/// Owns the outer X11 wrapper window (header bar + controls) and optional embedded child window.
pub struct X11WrapperWindow {
    conn: RustConnection,
    outer_id: u32,
    child_id: u32,
    gc: u32,
    width: u16,
    height: u16,
    embedded: bool,
    pinned: bool,
    track_label: String,
    accent_rgb: u32,
    wm_protocols: Option<u32>,
    wm_delete_window: Option<u32>,
    net_wm_state: Option<u32>,
    net_wm_state_above: Option<u32>,
    pub last_fd_dispatch: Instant,
}

impl X11WrapperWindow {
    /// Open and map a wrapped X11 host window. Calls `conn.sync()` before returning so embedded
    /// plugins can safely open their own Xlib/XCB connection for `set_parent()`.
    pub fn open(
        title: &str,
        track_label: String,
        accent_rgb: u32,
        plugin_w: u16,
        plugin_h: u16,
        embedded: bool,
    ) -> Result<Self, String> {
        let (conn, screen_num) =
            RustConnection::connect(None).map_err(|e| format!("X11 connect failed: {e}"))?;
        let screen = &conn.setup().roots[screen_num];
        let outer_id = conn.generate_id().map_err(|e| format!("X11 id error: {e}"))?;
        let win_id = conn.generate_id().map_err(|e| format!("X11 child id error: {e}"))?;
        let gc = conn.generate_id().map_err(|e| format!("X11 gc id error: {e}"))?;

        let p_w = plugin_w.max(320);
        let p_h = plugin_h.max(200);
        let header_h = if embedded { WRAPPER_HEADER_H } else { 0 };

        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            outer_id,
            screen.root,
            0,
            0,
            p_w,
            p_h.saturating_add(header_h),
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new()
                .background_pixel(WRAPPER_BG)
                .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY | EventMask::BUTTON_PRESS),
        )
        .map_err(|e| format!("X11 create_window failed: {e}"))?;

        let _ = conn.create_gc(
            gc,
            outer_id,
            &CreateGCAux::new().foreground(WRAPPER_TEXT).background(WRAPPER_BG),
        );

        let _ = conn.change_property8(
            PropMode::REPLACE,
            outer_id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        );
        let _ = conn.change_property8(
            PropMode::REPLACE,
            outer_id,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"anti-logic\0Anti-Logic\0",
        );
        if let (Some(net_wm_name), Some(utf8_string)) = (
            conn.intern_atom(false, b"_NET_WM_NAME").ok().and_then(|c| c.reply().ok()),
            conn.intern_atom(false, b"UTF8_STRING").ok().and_then(|c| c.reply().ok()),
        ) {
            let _ = conn.change_property8(
                PropMode::REPLACE,
                outer_id,
                net_wm_name.atom,
                utf8_string.atom,
                title.as_bytes(),
            );
            if let Some(gtk_dark) = conn
                .intern_atom(false, b"_GTK_THEME_VARIANT")
                .ok()
                .and_then(|c| c.reply().ok())
            {
                let _ = conn.change_property8(
                    PropMode::REPLACE,
                    outer_id,
                    gtk_dark.atom,
                    utf8_string.atom,
                    b"dark",
                );
            }
        }
        let wm_protocols = conn
            .intern_atom(false, b"WM_PROTOCOLS")
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom);
        let wm_delete_window = conn
            .intern_atom(false, b"WM_DELETE_WINDOW")
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom);
        if let (Some(proto), Some(del)) = (wm_protocols, wm_delete_window) {
            let _ = conn.change_property32(PropMode::REPLACE, outer_id, proto, AtomEnum::ATOM, &[del]);
        }
        let net_wm_state = conn
            .intern_atom(false, b"_NET_WM_STATE")
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom);
        let net_wm_state_above = conn
            .intern_atom(false, b"_NET_WM_STATE_ABOVE")
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom);

        let child_id = if embedded {
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                win_id,
                outer_id,
                0,
                header_h as i16,
                p_w,
                p_h,
                0,
                WindowClass::INPUT_OUTPUT,
                screen.root_visual,
                &CreateWindowAux::new()
                    .background_pixel(screen.black_pixel)
                    .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
            )
            .map_err(|e| format!("X11 create child window failed: {e}"))?;
            let _ = conn.map_window(win_id);
            win_id
        } else {
            outer_id
        };

        let _ = conn.map_window(outer_id);
        // Sync X11 before plugin opens its own Xlib connection for set_parent().
        conn.sync().map_err(|e| format!("X11 sync failed: {e}"))?;

        let wrapper = Self {
            conn,
            outer_id,
            child_id,
            gc,
            width: p_w,
            height: p_h.saturating_add(header_h),
            embedded,
            pinned: false,
            track_label,
            accent_rgb,
            wm_protocols,
            wm_delete_window,
            net_wm_state,
            net_wm_state_above,
            last_fd_dispatch: Instant::now(),
        };
        wrapper.draw_header();
        Ok(wrapper)
    }

    /// X11 window handle to hand to the embedded plugin (`set_parent`) or floating plugin (`set_transient`).
    pub fn child_window_id(&self) -> u32 {
        self.child_id
    }

    /// Redraw the Anti-Logic dark header bar and right-aligned action buttons.
    pub fn draw_header(&self) {
        if !self.embedded {
            return;
        }
        let c = &self.conn;
        let fill = |x: i16, y: i16, w: u16, h: u16, col: u32| {
            let _ = c.change_gc(self.gc, &ChangeGCAux::new().foreground(col));
            let _ = c.poly_fill_rectangle(
                self.outer_id,
                self.gc,
                &[XRect { x, y, width: w, height: h }],
            );
        };
        let label = |x: i16, y: i16, fg: u32, bg: u32, txt: &str| {
            let _ = c.change_gc(self.gc, &ChangeGCAux::new().foreground(fg).background(bg));
            let bytes: Vec<u8> = txt
                .bytes()
                .take(200)
                .map(|b| if b.is_ascii() { b } else { b' ' })
                .collect();
            let _ = c.image_text8(self.outer_id, self.gc, x, y, &bytes);
        };

        fill(0, 0, self.width, WRAPPER_HEADER_H, WRAPPER_BG);
        fill(0, 0, self.width, 1, WRAPPER_BEVEL);
        fill(0, (WRAPPER_HEADER_H - 1) as i16, self.width, 1, WRAPPER_BORDER);
        // Track-color accent bar on the left edge
        fill(0, 0, 5, WRAPPER_HEADER_H, self.accent_rgb);

        let (controls, save, pin, close) = wrapper_buttons(self.width);
        let max_chars = ((controls.x - 22).max(16) / 6) as usize;
        let mut title = self.track_label.clone();
        if title.len() > max_chars && max_chars > 3 {
            title.truncate(max_chars - 3);
            title.push_str("...");
        }
        label(14, 23, WRAPPER_TEXT, WRAPPER_BG, &title);

        let draw_btn = |r: BtnRect, bg: u32, txt: &str, tx_off: i16| {
            fill(r.x, r.y, r.w, r.h, WRAPPER_BEVEL);
            fill(r.x + 1, r.y + 1, r.w.saturating_sub(2), r.h.saturating_sub(2), bg);
            label(r.x + tx_off, r.y + 16, WRAPPER_TEXT, bg, txt);
        };
        draw_btn(controls, WRAPPER_BTN_BG, "Controls", 11);
        draw_btn(save, WRAPPER_BTN_BG, "Save", 12);
        draw_btn(pin, if self.pinned { WRAPPER_BTN_BLUE } else { WRAPPER_BTN_BG }, "Pin", 13);
        draw_btn(close, WRAPPER_BTN_CLOSE, "X", 13);
        let _ = c.flush();
    }

    pub fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        if let (Some(state_atom), Some(above_atom)) = (self.net_wm_state, self.net_wm_state_above) {
            let action = if self.pinned { 1u32 } else { 0u32 }; // _NET_WM_STATE_ADD / REMOVE
            let ev = ClientMessageEvent::new(
                32,
                self.outer_id,
                state_atom,
                [action, above_atom, 0, 1, 0],
            );
            let _ = self.conn.send_event(
                false,
                self.conn.setup().roots[0].root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            );
        }
        self.draw_header();
    }

    /// Poll the X11 socket plus any plugin POSIX FDs (`(fd, poll_events_mask)`) without blocking.
    pub fn poll_events(&mut self, extra_fds: &[(RawFd, i16)]) -> X11PollOutcome {
        let x_fd = self.conn.stream().as_raw_fd();
        let mut pollfds = Vec::with_capacity(1 + extra_fds.len());
        pollfds.push(libc::pollfd {
            fd: x_fd,
            events: libc::POLLIN,
            revents: 0,
        });
        for &(fd, ev) in extra_fds {
            pollfds.push(libc::pollfd { fd, events: ev, revents: 0 });
        }
        unsafe {
            libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, 0);
        }
        let mut fd_events = Vec::new();
        for (i, &(fd, _)) in extra_fds.iter().enumerate() {
            let rev = pollfds[i + 1].revents;
            if rev != 0 {
                fd_events.push((fd, rev));
            }
        }

        let mut actions = Vec::new();
        let mut resize_to: Option<(u32, u32)> = None;
        let mut need_redraw = false;
        let mut should_close = false;
        while let Ok(Some(ev)) = self.conn.poll_for_event() {
            match ev {
                XEvent::Expose(exp) if exp.window == self.outer_id => {
                    need_redraw = true;
                }
                XEvent::ButtonPress(bp) if bp.event == self.outer_id && self.embedded => {
                    let (controls, save, pin, close) = wrapper_buttons(self.width);
                    if controls.contains(bp.event_x, bp.event_y) {
                        actions.push(EditorAction::ShowControls);
                    } else if save.contains(bp.event_x, bp.event_y) {
                        actions.push(EditorAction::SaveState);
                    } else if pin.contains(bp.event_x, bp.event_y) {
                        self.toggle_pin();
                    } else if close.contains(bp.event_x, bp.event_y) {
                        should_close = true;
                    }
                }
                XEvent::ClientMessage(cm)
                    if cm.window == self.outer_id
                        && Some(cm.type_) == self.wm_protocols
                        && Some(cm.data.as_data32()[0]) == self.wm_delete_window =>
                {
                    should_close = true;
                }
                XEvent::ConfigureNotify(cfg) if cfg.window == self.outer_id && self.embedded => {
                    if cfg.width != self.width || cfg.height != self.height {
                        self.width = cfg.width;
                        self.height = cfg.height;
                        need_redraw = true;
                        let child_h = cfg.height.saturating_sub(WRAPPER_HEADER_H).max(120);
                        resize_to = Some((cfg.width as u32, child_h as u32));
                    }
                }
                _ => {}
            }
        }
        if need_redraw {
            self.draw_header();
        }
        let _ = self.conn.flush();
        X11PollOutcome {
            actions,
            should_close,
            resize_to,
            fd_events,
        }
    }

    pub fn resize_child(&self, width: u32, height: u32) {
        let _ = self.conn.configure_window(
            self.child_id,
            &ConfigureWindowAux::new().width(width).height(height),
        );
        let _ = self.conn.flush();
    }

    /// Resize both the outer wrapper window and embedded plugin child window to hug a reported plugin size.
    pub fn resize_to_plugin(&mut self, plugin_w: u16, plugin_h: u16) {
        let pw = plugin_w.max(320);
        let ph = plugin_h.max(200);
        let header_h = if self.embedded { WRAPPER_HEADER_H } else { 0 };
        self.width = pw;
        self.height = ph.saturating_add(header_h);
        let _ = self.conn.configure_window(
            self.outer_id,
            &ConfigureWindowAux::new()
                .width(self.width as u32)
                .height(self.height as u32),
        );
        if self.embedded {
            let _ = self.conn.configure_window(
                self.child_id,
                &ConfigureWindowAux::new().width(pw as u32).height(ph as u32),
            );
            self.draw_header();
        }
        let _ = self.conn.flush();
    }

    /// Destroy wrapper X11 resources after the embedded plugin has hidden and destroyed its GUI.
    pub fn close(self) {
        let _ = self.conn.free_gc(self.gc);
        if self.child_id != self.outer_id {
            let _ = self.conn.destroy_window(self.child_id);
        }
        let _ = self.conn.destroy_window(self.outer_id);
        let _ = self.conn.flush();
    }
}
