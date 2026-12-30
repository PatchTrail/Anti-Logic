//! Phase 0 Spike: Load third-party CLAP plugins (`Surge XT.clap`, `DragonflyHallReverb.clap`,
//! and optionally `Dexed.clap`), open their editor windows in an X11/XWayland host window
//! with full `timer_support` and `posix_fd_support` pumping, resize (when supported), and close cleanly.

use clack_extensions::gui::{
    GuiApiType, GuiConfiguration, GuiSize, HostGui, HostGuiImpl, PluginGui, Window,
};
use clack_extensions::log::{HostLog, HostLogImpl, LogSeverity};
use clack_extensions::posix_fd::{FdFlags, HostPosixFd, HostPosixFdImpl, PluginPosixFd};
use clack_extensions::timer::{HostTimer, HostTimerImpl, PluginTimer, TimerId};
use clack_host::prelude::*;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt, CreateWindowAux,
    EventMask, PropMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

struct SpikeShared {
    callback_requested: AtomicBool,
    gui_closed: AtomicBool,
    gui_ext: OnceLock<Option<PluginGui>>,
    timer_ext: OnceLock<Option<PluginTimer>>,
    posix_fd_ext: OnceLock<Option<PluginPosixFd>>,
}

impl SpikeShared {
    fn new() -> Self {
        Self {
            callback_requested: AtomicBool::new(false),
            gui_closed: AtomicBool::new(false),
            gui_ext: OnceLock::new(),
            timer_ext: OnceLock::new(),
            posix_fd_ext: OnceLock::new(),
        }
    }
}

impl<'a> SharedHandler<'a> for SpikeShared {
    fn initializing(&self, instance: InitializingPluginHandle<'a>) {
        let _ = self.gui_ext.set(instance.get_extension());
        let _ = self.timer_ext.set(instance.get_extension());
        let _ = self.posix_fd_ext.set(instance.get_extension());
    }
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.callback_requested.store(true, Ordering::SeqCst);
    }
}

impl HostLogImpl for SpikeShared {
    fn log(&self, severity: LogSeverity, message: &str) {
        println!("  [plugin-log:{severity}] {message}");
    }
}

impl HostGuiImpl for SpikeShared {
    fn resize_hints_changed(&self) {
        println!("  [host-gui] resize_hints_changed");
    }
    fn request_resize(&self, new_size: GuiSize) -> Result<(), HostError> {
        println!("  [host-gui] request_resize {}x{}", new_size.width, new_size.height);
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        println!("  [host-gui] request_show");
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        println!("  [host-gui] request_hide");
        Ok(())
    }
    fn closed(&self, was_destroyed: bool) {
        println!("  [host-gui] closed(was_destroyed={was_destroyed})");
        self.gui_closed.store(true, Ordering::SeqCst);
    }
}

struct TimerEntry {
    period: Duration,
    next_fire: Instant,
}

struct SpikeMainThread<'a> {
    _shared: &'a SpikeShared,
    instance: OnceCell<InitializedPluginHandle<'a>>,
    next_timer_id: RefCell<u32>,
    timers: RefCell<HashMap<TimerId, TimerEntry>>,
    fds: RefCell<HashMap<RawFd, FdFlags>>,
}

impl<'a> MainThreadHandler<'a> for SpikeMainThread<'a> {
    fn initialized(&self, instance: InitializedPluginHandle<'a>) {
        let _ = self.instance.set(instance);
    }
}

impl<'a> HostTimerImpl for SpikeMainThread<'a> {
    fn register_timer(&self, period_ms: u32) -> Result<TimerId, HostError> {
        let mut next = self.next_timer_id.borrow_mut();
        let id = TimerId(*next);
        *next += 1;
        let clamped = period_ms.max(8);
        let period = Duration::from_millis(clamped as u64);
        self.timers.borrow_mut().insert(
            id,
            TimerEntry {
                period,
                next_fire: Instant::now() + period,
            },
        );
        println!("  [host-timer] registered id={id} period={period_ms}ms (clamped {clamped}ms)");
        Ok(id)
    }

    fn unregister_timer(&self, timer_id: TimerId) -> Result<(), HostError> {
        self.timers.borrow_mut().remove(&timer_id);
        println!("  [host-timer] unregistered id={timer_id}");
        Ok(())
    }
}

impl<'a> HostPosixFdImpl for SpikeMainThread<'a> {
    fn register_fd(&self, fd: RawFd, flags: FdFlags) -> Result<(), HostError> {
        self.fds.borrow_mut().insert(fd, flags);
        println!("  [host-fd] registered fd={fd} flags={flags:?}");
        Ok(())
    }

    fn modify_fd(&self, fd: RawFd, flags: FdFlags) -> Result<(), HostError> {
        self.fds.borrow_mut().insert(fd, flags);
        Ok(())
    }

    fn unregister_fd(&self, fd: RawFd) -> Result<(), HostError> {
        self.fds.borrow_mut().remove(&fd);
        println!("  [host-fd] unregistered fd={fd}");
        Ok(())
    }
}

struct SpikeHost;

impl HostHandlers for SpikeHost {
    type Shared<'a> = SpikeShared;
    type MainThread<'a> = SpikeMainThread<'a>;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder
            .register::<HostLog>()
            .register::<HostGui>()
            .register::<HostTimer>()
            .register::<HostPosixFd>();
    }
}

fn pump_events(
    instance: &mut PluginInstance<SpikeHost>,
    conn: &RustConnection,
    x11_win: u32,
    duration: Duration,
) -> (usize, usize, usize) {
    let deadline = Instant::now() + duration;
    let mut timer_fires = 0usize;
    let mut fd_fires = 0usize;
    let mut x11_events = 0usize;

    while Instant::now() < deadline {
        // Call main-thread callback if plugin requested one.
        if instance.access_shared_handler(|s| s.callback_requested.swap(false, Ordering::SeqCst)) {
            instance.call_on_main_thread_callback();
        }

        // Fire due timers.
        let now = Instant::now();
        let due: Vec<TimerId> = instance.access_handler(|h| {
            let mut timers = h.timers.borrow_mut();
            let mut out = Vec::new();
            for (&id, entry) in timers.iter_mut() {
                if now >= entry.next_fire {
                    out.push(id);
                    entry.next_fire = now + entry.period;
                }
            }
            out
        });
        if let Some(Some(timer_ext)) = instance.access_shared_handler(|s| s.timer_ext.get().copied()) {
            for id in due {
                let handle = instance.plugin_handle();
                timer_ext.on_timer(&handle, id);
                timer_fires += 1;
            }
        }

        // Poll X11 connection fd + any plugin-registered POSIX fds.
        let plugin_fds: Vec<(RawFd, FdFlags)> = instance.access_handler(|h| {
            h.fds.borrow().iter().map(|(&fd, &fl)| (fd, fl)).collect()
        });
        let x_fd = conn.stream().as_raw_fd();
        let mut pollfds = Vec::with_capacity(1 + plugin_fds.len());
        pollfds.push(libc::pollfd {
            fd: x_fd,
            events: libc::POLLIN,
            revents: 0,
        });
        for &(fd, flags) in &plugin_fds {
            let mut ev = 0i16;
            if flags.contains(FdFlags::READ) {
                ev |= libc::POLLIN;
            }
            if flags.contains(FdFlags::WRITE) {
                ev |= libc::POLLOUT;
            }
            if flags.contains(FdFlags::ERROR) {
                ev |= libc::POLLERR;
            }
            pollfds.push(libc::pollfd {
                fd,
                events: ev,
                revents: 0,
            });
        }
        unsafe {
            libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, 12);
        }

        // Dispatch ready plugin fds.
        if let Some(Some(fd_ext)) = instance.access_shared_handler(|s| s.posix_fd_ext.get().copied()) {
            for (i, &(fd, _)) in plugin_fds.iter().enumerate() {
                let rev = pollfds[i + 1].revents;
                if rev != 0 {
                    let mut out = FdFlags::empty();
                    if (rev & libc::POLLIN) != 0 {
                        out |= FdFlags::READ;
                    }
                    if (rev & libc::POLLOUT) != 0 {
                        out |= FdFlags::WRITE;
                    }
                    if (rev & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                        out |= FdFlags::ERROR;
                    }
                    let handle = instance.plugin_handle();
                    fd_ext.on_fd(&handle, fd, out);
                    fd_fires += 1;
                }
            }
        }

        // Drain X11 events.
        while let Ok(Some(ev)) = conn.poll_for_event() {
            x11_events += 1;
            if let XEvent::ConfigureNotify(cfg) = ev {
                if cfg.window == x11_win {
                    // Nothing destructive; plugin handles its own child window inside parent.
                }
            }
        }
        let _ = conn.flush();
    }
    (timer_fires, fd_fires, x11_events)
}

fn test_plugin(clap_path: &str, hold_secs: f32) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== Testing CLAP Plugin: {clap_path} ===");
    let entry = unsafe { PluginEntry::load(Path::new(clap_path))? };
    let factory = entry.get_plugin_factory().ok_or("missing plugin factory")?;
    let first = factory
        .plugin_descriptors()
        .next()
        .ok_or("no plugins in bundle")?;
    let plugin_id: &CStr = first.id().ok_or("plugin missing id")?;
    let plugin_name = first.name().and_then(|s| s.to_str().ok()).unwrap_or("?");
    println!("Plugin: {plugin_name} (id={})", plugin_id.to_string_lossy());

    let host_info = HostInfo::new("Takt Spike", "PatchTrail", "https://github.com/PatchTrail/takt-daw", "0.1.0")?;
    let mut instance = PluginInstance::<SpikeHost>::new(
        |_| SpikeShared::new(),
        |shared| SpikeMainThread {
            _shared: shared,
            instance: OnceCell::new(),
            next_timer_id: RefCell::new(1),
            timers: RefCell::new(HashMap::new()),
            fds: RefCell::new(HashMap::new()),
        },
        &entry,
        plugin_id,
        &host_info,
    )?;

    let gui_ext = instance
        .access_shared_handler(|s| s.gui_ext.get().copied().flatten())
        .ok_or("plugin does not implement clap.gui")?;

    let handle = instance.plugin_handle();
    let preferred = gui_ext.get_preferred_api(&handle);
    let x11_embedded = gui_ext.is_api_supported(
        &handle,
        GuiConfiguration {
            api_type: GuiApiType::X11,
            is_floating: false,
        },
    );
    let x11_floating = gui_ext.is_api_supported(
        &handle,
        GuiConfiguration {
            api_type: GuiApiType::X11,
            is_floating: true,
        },
    );
    let wl_embedded = gui_ext.is_api_supported(
        &handle,
        GuiConfiguration {
            api_type: GuiApiType::WAYLAND,
            is_floating: false,
        },
    );
    let wl_floating = gui_ext.is_api_supported(
        &handle,
        GuiConfiguration {
            api_type: GuiApiType::WAYLAND,
            is_floating: true,
        },
    );
    println!(
        "GUI APIs: preferred={:?} x11_embed={x11_embedded} x11_float={x11_floating} wl_embed={wl_embedded} wl_float={wl_floating}",
        preferred.map(|p| (p.api_type.0.to_string_lossy().into_owned(), p.is_floating))
    );

    let (conn, screen_num) = RustConnection::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let win_id = conn.generate_id()?;

    let use_embedded = x11_embedded;
    let config = if use_embedded {
        GuiConfiguration {
            api_type: GuiApiType::X11,
            is_floating: false,
        }
    } else if x11_floating {
        GuiConfiguration {
            api_type: GuiApiType::X11,
            is_floating: true,
        }
    } else {
        return Err("plugin supports neither embedded nor floating X11 GUI".into());
    };

    gui_ext.create(&handle, config)?;
    let initial_size = gui_ext.get_size(&handle).unwrap_or(GuiSize {
        width: 800,
        height: 500,
    });
    let can_resize = gui_ext.can_resize(&handle);
    let hints = gui_ext.get_resize_hints(&handle);
    println!(
        "Created GUI (embedded={use_embedded}): initial={}x{} can_resize={can_resize} hints={hints:?}",
        initial_size.width, initial_size.height
    );

    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win_id,
        screen.root,
        0,
        0,
        initial_size.width as u16,
        initial_size.height as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(screen.black_pixel)
            .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
    )?;
    let title = format!("Takt Spike - {plugin_name}");
    conn.change_property8(
        PropMode::REPLACE,
        win_id,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        title.as_bytes(),
    )?;
    conn.change_window_attributes(win_id, &ChangeWindowAttributesAux::new())?;

    conn.map_window(win_id)?;
    conn.sync()?;
    if use_embedded {
        let clap_win = Window::from_x11_handle(win_id as std::ffi::c_ulong);
        unsafe {
            gui_ext.set_parent(&handle, clap_win)?;
        }
    } else {
        let clap_win = Window::from_x11_handle(win_id as std::ffi::c_ulong);
        let _ = unsafe { gui_ext.set_transient(&handle, clap_win) };
        let ctitle = CString::new(title)?;
        gui_ext.suggest_title(&handle, &ctitle);
    }

    gui_ext.show(&handle)?;

    let (t1, f1, x1) = pump_events(&mut instance, &conn, win_id, Duration::from_secs_f32(hold_secs * 0.5));
    println!("Open phase pumped: timers={t1}, fds={f1}, x11_events={x1}");

    // Test resize!
    if can_resize && use_embedded {
        let handle = instance.plugin_handle();
        let req = GuiSize {
            width: initial_size.width + 120,
            height: initial_size.height + 80,
        };
        let adjusted = gui_ext.adjust_size(&handle, req).unwrap_or(req);
        let res = gui_ext.set_size(&handle, adjusted);
        conn.configure_window(
            win_id,
            &ConfigureWindowAux::new()
                .width(adjusted.width)
                .height(adjusted.height),
        )?;
        conn.flush()?;
        println!(
            "Resize test: req={}x{} -> adjusted={}x{} -> set_size={res:?}",
            req.width, req.height, adjusted.width, adjusted.height
        );
    } else {
        println!("Resize test: plugin reports fixed size (can_resize={can_resize})");
    }

    let (t2, f2, x2) = pump_events(&mut instance, &conn, win_id, Duration::from_secs_f32(hold_secs * 0.5));
    println!("Post-resize phase pumped: timers={t2}, fds={f2}, x11_events={x2}");

    let handle = instance.plugin_handle();
    let _ = gui_ext.hide(&handle);
    gui_ext.destroy(&handle);
    conn.destroy_window(win_id)?;
    conn.flush()?;
    drop(instance);
    println!("PASS: {plugin_name} opened, pumped, resized/checked, and closed cleanly");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let plugins: Vec<String> = if args.is_empty() {
        vec![
            "/usr/lib/clap/Surge XT.clap".into(),
            "/usr/lib/clap/DragonflyHallReverb.clap".into(),
            "/usr/lib/clap/Dexed.clap".into(),
        ]
    } else {
        args
    };
    let mut failed = 0;
    for p in plugins {
        if let Err(e) = test_plugin(&p, 2.0) {
            eprintln!("FAIL for {p}: {e}");
            failed += 1;
        }
    }
    if failed > 0 {
        std::process::exit(1);
    }
}
