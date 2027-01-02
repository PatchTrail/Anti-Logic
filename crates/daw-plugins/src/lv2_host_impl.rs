//! Native Linux LV2 plugin hosting built directly on `liblilv-0` and shared `x11_wrapper`.
//!
//! Features:
//! - Crash-safe bundle discovery helper for out-of-process `daw-scan`
//! - Pre-mapped URID table (`urid:map`, `urid:unmap`), `buf-size:boundedBlockLength`, `options:options`
//! - Lock-free `AtomicU32` control-port bridge between main thread, X11 UI, and audio thread
//! - Real-time-safe `ExternalAudioProcessor` with zero heap allocations in `process()`:
//!   mono/stereo audio routing, `atom:Sequence` MIDI events (`NoteOn`/`NoteOff`/`PitchBend`/CC 123),
//!   `time:Position` tempo/time-signature transport updates, and latency port reporting (PDC)
//! - Portable JSON symbol-keyed control-port state persistence (zero audio-thread lock contention)
//! - Direct `ui:X11UI` embedding inside Anti-Logic's dark `X11WrapperWindow` (no GTK/suil needed)
//!
//! Non-Linux targets compile with clean stubs returning an explicit unsupported message.

use crate::EditorAction;
use crate::host::ClapParamInfo;
use crate::scanner::ScannedPlugin;
use daw_engine::ExternalAudioProcessor;
use std::path::Path;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::x11_wrapper::X11WrapperWindow;
    use daw_core::PluginFormat;
    use daw_engine::MAX_CHUNK_FRAMES;
    use serde::{Deserialize, Serialize};
    use std::collections::{BTreeMap, HashMap};
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    // ---- LV2 URI constants ----
    const URI_INSTRUMENT_PLUGIN: &str = "http://lv2plug.in/ns/lv2core#InstrumentPlugin";
    const URI_ATOM_SEQUENCE: &str = "http://lv2plug.in/ns/ext/atom#Sequence";
    const URI_ATOM_OBJECT: &str = "http://lv2plug.in/ns/ext/atom#Object";
    const URI_ATOM_INT: &str = "http://lv2plug.in/ns/ext/atom#Int";
    const URI_ATOM_LONG: &str = "http://lv2plug.in/ns/ext/atom#Long";
    const URI_ATOM_FLOAT: &str = "http://lv2plug.in/ns/ext/atom#Float";
    const URI_MIDI_EVENT: &str = "http://lv2plug.in/ns/ext/midi#MidiEvent";
    const URI_URID_MAP: &str = "http://lv2plug.in/ns/ext/urid#map";
    const URI_URID_UNMAP: &str = "http://lv2plug.in/ns/ext/urid#unmap";
    const URI_BUF_SIZE_BOUNDED: &str = "http://lv2plug.in/ns/ext/buf-size#boundedBlockLength";
    const URI_BUF_SIZE_MIN: &str = "http://lv2plug.in/ns/ext/buf-size#minBlockLength";
    const URI_BUF_SIZE_MAX: &str = "http://lv2plug.in/ns/ext/buf-size#maxBlockLength";
    const URI_BUF_SIZE_NOMINAL: &str = "http://lv2plug.in/ns/ext/buf-size#nominalBlockLength";
    const URI_BUF_SIZE_SEQ_SIZE: &str = "http://lv2plug.in/ns/ext/buf-size#sequenceSize";
    const URI_OPTIONS_OPTIONS: &str = "http://lv2plug.in/ns/ext/options#options";
    const URI_TIME_POSITION: &str = "http://lv2plug.in/ns/ext/time#Position";
    const URI_TIME_FRAME: &str = "http://lv2plug.in/ns/ext/time#frame";
    const URI_TIME_BPM: &str = "http://lv2plug.in/ns/ext/time#beatsPerMinute";
    const URI_TIME_BEATS_PER_BAR: &str = "http://lv2plug.in/ns/ext/time#beatsPerBar";
    const URI_TIME_BEAT_UNIT: &str = "http://lv2plug.in/ns/ext/time#beatUnit";
    const URI_TIME_SPEED: &str = "http://lv2plug.in/ns/ext/time#speed";
    const URI_TIME_BAR: &str = "http://lv2plug.in/ns/ext/time#bar";
    const URI_TIME_BAR_BEAT: &str = "http://lv2plug.in/ns/ext/time#barBeat";
    const URI_UI_PARENT: &str = "http://lv2plug.in/ns/extensions/ui#parent";
    const URI_UI_RESIZE: &str = "http://lv2plug.in/ns/extensions/ui#resize";
    const URI_UI_PORT_MAP: &str = "http://lv2plug.in/ns/extensions/ui#portMap";

    const ATOM_SEQ_CAPACITY_BYTES: usize = 8192;
    const ATOM_SEQ_U64_LEN: usize = ATOM_SEQ_CAPACITY_BYTES / 8;
    const MIDI_QUEUE_CAP: usize = 128;
    const LV2_STATE_MAGIC: &str = "anti-logic-lv2-state-v1";

    // ---- Opaque lilv C types ----
    #[repr(C)]
    struct LilvWorld {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvPlugins {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvPlugin {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvPluginClass {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvPort {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvNode {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvNodes {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvUIs {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvUI {
        _priv: [u8; 0],
    }
    #[repr(C)]
    struct LilvIter {
        _priv: [u8; 0],
    }

    #[repr(C)]
    struct Lv2Feature {
        uri: *const c_char,
        data: *mut c_void,
    }

    #[repr(C)]
    struct Lv2Descriptor {
        uri: *const c_char,
        instantiate: Option<
            unsafe extern "C" fn(
                *const Lv2Descriptor,
                f64,
                *const c_char,
                *const *const Lv2Feature,
            ) -> *mut c_void,
        >,
        connect_port: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void)>,
        activate: Option<unsafe extern "C" fn(*mut c_void)>,
        run: Option<unsafe extern "C" fn(*mut c_void, u32)>,
        deactivate: Option<unsafe extern "C" fn(*mut c_void)>,
        cleanup: Option<unsafe extern "C" fn(*mut c_void)>,
        extension_data: Option<unsafe extern "C" fn(*const c_char) -> *const c_void>,
    }

    #[repr(C)]
    struct LilvInstance {
        lv2_descriptor: *const Lv2Descriptor,
        lv2_handle: *mut c_void,
        pimpl: *mut c_void,
    }

    #[repr(C)]
    struct Lv2UridMap {
        handle: *mut c_void,
        map: unsafe extern "C" fn(*mut c_void, *const c_char) -> u32,
    }

    #[repr(C)]
    struct Lv2UridUnmap {
        handle: *mut c_void,
        unmap: unsafe extern "C" fn(*mut c_void, u32) -> *const c_char,
    }

    #[repr(C)]
    struct Lv2OptionsOption {
        context: u32,
        subject: u32,
        key: u32,
        size: u32,
        value_type: u32,
        value: *const c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lv2Atom {
        size: u32,
        atom_type: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lv2AtomSequenceBody {
        unit: u32,
        pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lv2AtomSequence {
        atom: Lv2Atom,
        body: Lv2AtomSequenceBody,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lv2AtomEvent {
        time_frames: i64,
        body: Lv2Atom,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lv2AtomObjectBody {
        id: u32,
        otype: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lv2AtomPropertyBody {
        key: u32,
        context: u32,
        value: Lv2Atom,
    }

    type Lv2UiWriteFunc = Option<unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const c_void)>;

    #[repr(C)]
    struct Lv2UiDescriptor {
        uri: *const c_char,
        instantiate: Option<
            unsafe extern "C" fn(
                *const Lv2UiDescriptor,
                *const c_char,
                *const c_char,
                Lv2UiWriteFunc,
                *mut c_void,
                *mut *mut c_void,
                *const *const Lv2Feature,
            ) -> *mut c_void,
        >,
        cleanup: Option<unsafe extern "C" fn(*mut c_void)>,
        port_event: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const c_void)>,
        extension_data: Option<unsafe extern "C" fn(*const c_char) -> *const c_void>,
    }

    #[repr(C)]
    struct Lv2UiResize {
        handle: *mut c_void,
        ui_resize: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int>,
    }

    #[repr(C)]
    struct Lv2UiPortMap {
        handle: *mut c_void,
        port_index: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> u32>,
    }

    #[repr(C)]
    struct Lv2UiIdleInterface {
        idle: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    }

    #[link(name = "lilv-0")]
    unsafe extern "C" {
        fn lilv_free(ptr: *mut c_void);
        fn lilv_file_uri_parse(uri: *const c_char, hostname: *mut *mut c_char) -> *mut c_char;
        fn lilv_new_uri(world: *mut LilvWorld, uri: *const c_char) -> *mut LilvNode;
        fn lilv_new_file_uri(
            world: *mut LilvWorld,
            host: *const c_char,
            path: *const c_char,
        ) -> *mut LilvNode;
        fn lilv_node_free(val: *mut LilvNode);
        fn lilv_node_as_uri(value: *const LilvNode) -> *const c_char;
        fn lilv_node_as_string(value: *const LilvNode) -> *const c_char;
        fn lilv_node_is_float(value: *const LilvNode) -> bool;
        fn lilv_node_is_int(value: *const LilvNode) -> bool;
        fn lilv_node_as_float(value: *const LilvNode) -> f32;
        fn lilv_node_as_int(value: *const LilvNode) -> c_int;

        fn lilv_world_new() -> *mut LilvWorld;
        fn lilv_world_free(world: *mut LilvWorld);
        fn lilv_world_load_bundle(world: *mut LilvWorld, bundle_uri: *const LilvNode);
        fn lilv_world_load_specifications(world: *mut LilvWorld);
        fn lilv_world_load_plugin_classes(world: *mut LilvWorld);
        fn lilv_world_get_all_plugins(world: *const LilvWorld) -> *const LilvPlugins;

        fn lilv_plugins_begin(coll: *const LilvPlugins) -> *mut LilvIter;
        fn lilv_plugins_next(coll: *const LilvPlugins, i: *mut LilvIter) -> *mut LilvIter;
        fn lilv_plugins_is_end(coll: *const LilvPlugins, i: *const LilvIter) -> bool;
        fn lilv_plugins_get(coll: *const LilvPlugins, i: *const LilvIter) -> *const LilvPlugin;
        fn lilv_plugins_get_by_uri(
            plugins: *const LilvPlugins,
            uri: *const LilvNode,
        ) -> *const LilvPlugin;

        fn lilv_nodes_free(coll: *mut LilvNodes);
        fn lilv_nodes_begin(coll: *const LilvNodes) -> *mut LilvIter;
        fn lilv_nodes_next(coll: *const LilvNodes, i: *mut LilvIter) -> *mut LilvIter;
        fn lilv_nodes_is_end(coll: *const LilvNodes, i: *const LilvIter) -> bool;
        fn lilv_nodes_get(coll: *const LilvNodes, i: *const LilvIter) -> *const LilvNode;

        fn lilv_plugin_get_uri(plugin: *const LilvPlugin) -> *const LilvNode;
        fn lilv_plugin_get_bundle_uri(plugin: *const LilvPlugin) -> *const LilvNode;
        fn lilv_plugin_get_name(plugin: *const LilvPlugin) -> *mut LilvNode;
        fn lilv_plugin_get_author_name(plugin: *const LilvPlugin) -> *mut LilvNode;
        fn lilv_plugin_get_class(plugin: *const LilvPlugin) -> *const LilvPluginClass;
        fn lilv_plugin_class_get_uri(cls: *const LilvPluginClass) -> *const LilvNode;
        fn lilv_plugin_is_replaced(plugin: *const LilvPlugin) -> bool;
        fn lilv_plugin_get_required_features(plugin: *const LilvPlugin) -> *mut LilvNodes;
        fn lilv_plugin_get_num_ports(plugin: *const LilvPlugin) -> u32;
        fn lilv_plugin_get_port_by_index(
            plugin: *const LilvPlugin,
            index: u32,
        ) -> *const LilvPort;
        fn lilv_plugin_has_latency(plugin: *const LilvPlugin) -> bool;
        fn lilv_plugin_get_latency_port_index(plugin: *const LilvPlugin) -> u32;
        fn lilv_plugin_instantiate(
            plugin: *const LilvPlugin,
            sample_rate: f64,
            features: *const *const Lv2Feature,
        ) -> *mut LilvInstance;
        fn lilv_instance_free(instance: *mut LilvInstance);

        fn lilv_port_get_symbol(
            plugin: *const LilvPlugin,
            port: *const LilvPort,
        ) -> *const LilvNode;
        fn lilv_port_get_name(plugin: *const LilvPlugin, port: *const LilvPort) -> *mut LilvNode;
        fn lilv_port_is_a(
            plugin: *const LilvPlugin,
            port: *const LilvPort,
            port_class: *const LilvNode,
        ) -> bool;
        fn lilv_port_has_property(
            plugin: *const LilvPlugin,
            port: *const LilvPort,
            property: *const LilvNode,
        ) -> bool;
        fn lilv_port_supports_event(
            plugin: *const LilvPlugin,
            port: *const LilvPort,
            event_type: *const LilvNode,
        ) -> bool;
        fn lilv_port_get_range(
            plugin: *const LilvPlugin,
            port: *const LilvPort,
            def: *mut *mut LilvNode,
            min: *mut *mut LilvNode,
            max: *mut *mut LilvNode,
        );

        fn lilv_plugin_get_uis(plugin: *const LilvPlugin) -> *mut LilvUIs;
        fn lilv_uis_free(coll: *mut LilvUIs);
        fn lilv_uis_begin(coll: *const LilvUIs) -> *mut LilvIter;
        fn lilv_uis_next(coll: *const LilvUIs, i: *mut LilvIter) -> *mut LilvIter;
        fn lilv_uis_is_end(coll: *const LilvUIs, i: *const LilvIter) -> bool;
        fn lilv_uis_get(coll: *const LilvUIs, i: *const LilvIter) -> *const LilvUI;
        fn lilv_ui_get_uri(ui: *const LilvUI) -> *const LilvNode;
        fn lilv_ui_is_a(ui: *const LilvUI, class_uri: *const LilvNode) -> bool;
        fn lilv_ui_get_bundle_uri(ui: *const LilvUI) -> *const LilvNode;
        fn lilv_ui_get_binary_uri(ui: *const LilvUI) -> *const LilvNode;
    }

    // ---- Helpers ----
    unsafe fn node_str(node: *const LilvNode) -> Option<String> {
        if node.is_null() {
            return None;
        }
        let s = unsafe { lilv_node_as_string(node) };
        if s.is_null() {
            return None;
        }
        Some(unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
    }

    unsafe fn node_uri(node: *const LilvNode) -> Option<String> {
        if node.is_null() {
            return None;
        }
        let s = unsafe { lilv_node_as_uri(node) };
        if s.is_null() {
            return None;
        }
        Some(unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
    }

    unsafe fn node_num(node: *const LilvNode) -> Option<f32> {
        if node.is_null() {
            return None;
        }
        if unsafe { lilv_node_is_float(node) } {
            Some(unsafe { lilv_node_as_float(node) })
        } else if unsafe { lilv_node_is_int(node) } {
            Some(unsafe { lilv_node_as_int(node) } as f32)
        } else {
            None
        }
    }

    unsafe fn uri_node_to_path(node: *const LilvNode) -> Option<String> {
        let uri_c = unsafe { lilv_node_as_uri(node) };
        if uri_c.is_null() {
            return None;
        }
        let raw = unsafe { lilv_file_uri_parse(uri_c, ptr::null_mut()) };
        if raw.is_null() {
            return None;
        }
        let path = unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned();
        unsafe { lilv_free(raw.cast()) };
        Some(path)
    }

    fn ensure_trailing_slash(mut path: String) -> String {
        if !path.ends_with('/') {
            path.push('/');
        }
        path
    }

    struct NodeGuard(*mut LilvNode);
    impl Drop for NodeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { lilv_node_free(self.0) };
            }
        }
    }

    struct WorldGuard(*mut LilvWorld);
    // Safety: after `load_split` returns, `WorldGuard` is immutable and only freed when the last
    // `Arc<WorldGuard>` drops (strictly after `lilv_instance_free`).
    unsafe impl Send for WorldGuard {}
    unsafe impl Sync for WorldGuard {}
    impl Drop for WorldGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { lilv_world_free(self.0) };
            }
        }
    }

    // ---- Shared URID registry ----
    struct UridInner {
        by_uri: HashMap<String, u32>,
        // Stored as leaked `Box<CStr>` or `CString` inside `Vec` — `unmap` returns pointer valid
        // for the lifetime of `UridTable` (we never mutate/reallocate individual `CString` buffers).
        by_id: Vec<CString>,
    }

    struct UridTable {
        inner: Mutex<UridInner>,
    }

    impl UridTable {
        fn new() -> Self {
            Self {
                inner: Mutex::new(UridInner {
                    by_uri: HashMap::new(),
                    by_id: Vec::new(),
                }),
            }
        }

        fn map(&self, uri: &str) -> u32 {
            let mut g = match self.inner.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            if let Some(&id) = g.by_uri.get(uri) {
                return id;
            }
            let Ok(cs) = CString::new(uri) else {
                return 0;
            };
            let id = g.by_id.len() as u32 + 1;
            g.by_id.push(cs);
            g.by_uri.insert(uri.to_string(), id);
            id
        }

        fn unmap(&self, urid: u32) -> *const c_char {
            if urid == 0 {
                return ptr::null();
            }
            let g = match self.inner.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            g.by_id
                .get((urid - 1) as usize)
                .map_or(ptr::null(), |c| c.as_ptr())
        }
    }

    unsafe extern "C" fn cb_urid_map(handle: *mut c_void, uri: *const c_char) -> u32 {
        if handle.is_null() || uri.is_null() {
            return 0;
        }
        let table = unsafe { &*(handle as *const UridTable) };
        let Ok(s) = unsafe { CStr::from_ptr(uri) }.to_str() else {
            return 0;
        };
        table.map(s)
    }

    unsafe extern "C" fn cb_urid_unmap(handle: *mut c_void, urid: u32) -> *const c_char {
        if handle.is_null() {
            return ptr::null();
        }
        let table = unsafe { &*(handle as *const UridTable) };
        table.unmap(urid)
    }

    // Holds `UridTable` + CStrings alive across both main thread and audio thread.
    struct SharedFeatures {
        urids: Box<UridTable>,
        map_feat: Box<Lv2UridMap>,
        unmap_feat: Box<Lv2UridUnmap>,
        _uri_strings: Vec<CString>,
        _opt_ints: Box<[i32; 4]>,
        _options: Box<[Lv2OptionsOption; 5]>,
        _features_storage: Box<[Lv2Feature; 4]>,
        feature_ptrs: Box<[*const Lv2Feature; 5]>,
        // Pre-mapped URIDs used on the RT audio thread with zero mutex access.
        u_atom_seq: u32,
        u_atom_obj: u32,
        u_atom_long: u32,
        u_atom_float: u32,
        u_midi_event: u32,
        u_time_pos: u32,
        u_time_frame: u32,
        u_time_bpm: u32,
        u_time_bpb: u32,
        u_time_beat_unit: u32,
        u_time_speed: u32,
        u_time_bar: u32,
        u_time_bar_beat: u32,
    }

    // Safety: `urids` is Mutex-protected; feature pointers are immutable after construction and
    // reference heap boxes owned by `SharedFeatures` itself until `Arc` drops.
    unsafe impl Send for SharedFeatures {}
    unsafe impl Sync for SharedFeatures {}

    impl SharedFeatures {
        fn new() -> Arc<Self> {
            let urids = Box::new(UridTable::new());
            let map_ptr: *mut c_void = (&*urids as *const UridTable).cast_mut().cast();
            let map_feat = Box::new(Lv2UridMap {
                handle: map_ptr,
                map: cb_urid_map,
            });
            let unmap_feat = Box::new(Lv2UridUnmap {
                handle: map_ptr,
                unmap: cb_urid_unmap,
            });

            let u_atom_int = urids.map(URI_ATOM_INT);
            let u_min = urids.map(URI_BUF_SIZE_MIN);
            let u_max = urids.map(URI_BUF_SIZE_MAX);
            let u_nom = urids.map(URI_BUF_SIZE_NOMINAL);
            let u_seq_sz = urids.map(URI_BUF_SIZE_SEQ_SIZE);

            let opt_ints = Box::new([1i32, MAX_CHUNK_FRAMES as i32, MAX_CHUNK_FRAMES as i32, ATOM_SEQ_CAPACITY_BYTES as i32]);
            let zero_opt = Lv2OptionsOption {
                context: 0,
                subject: 0,
                key: 0,
                size: 0,
                value_type: 0,
                value: ptr::null(),
            };
            let options = Box::new([
                Lv2OptionsOption {
                    context: 0,
                    subject: 0,
                    key: u_min,
                    size: std::mem::size_of::<i32>() as u32,
                    value_type: u_atom_int,
                    value: (&opt_ints[0] as *const i32).cast(),
                },
                Lv2OptionsOption {
                    context: 0,
                    subject: 0,
                    key: u_max,
                    size: std::mem::size_of::<i32>() as u32,
                    value_type: u_atom_int,
                    value: (&opt_ints[1] as *const i32).cast(),
                },
                Lv2OptionsOption {
                    context: 0,
                    subject: 0,
                    key: u_nom,
                    size: std::mem::size_of::<i32>() as u32,
                    value_type: u_atom_int,
                    value: (&opt_ints[2] as *const i32).cast(),
                },
                Lv2OptionsOption {
                    context: 0,
                    subject: 0,
                    key: u_seq_sz,
                    size: std::mem::size_of::<i32>() as u32,
                    value_type: u_atom_int,
                    value: (&opt_ints[3] as *const i32).cast(),
                },
                zero_opt,
            ]);

            let uri_strings = vec![
                CString::new(URI_URID_MAP).unwrap(),
                CString::new(URI_URID_UNMAP).unwrap(),
                CString::new(URI_BUF_SIZE_BOUNDED).unwrap(),
                CString::new(URI_OPTIONS_OPTIONS).unwrap(),
            ];
            let features_storage = Box::new([
                Lv2Feature {
                    uri: uri_strings[0].as_ptr(),
                    data: (&*map_feat as *const Lv2UridMap).cast_mut().cast(),
                },
                Lv2Feature {
                    uri: uri_strings[1].as_ptr(),
                    data: (&*unmap_feat as *const Lv2UridUnmap).cast_mut().cast(),
                },
                Lv2Feature {
                    uri: uri_strings[2].as_ptr(),
                    data: ptr::null_mut(),
                },
                Lv2Feature {
                    uri: uri_strings[3].as_ptr(),
                    data: options.as_ptr().cast_mut().cast(),
                },
            ]);
            let feature_ptrs = Box::new([
                &features_storage[0] as *const Lv2Feature,
                &features_storage[1] as *const Lv2Feature,
                &features_storage[2] as *const Lv2Feature,
                &features_storage[3] as *const Lv2Feature,
                ptr::null(),
            ]);

            let u_atom_seq = urids.map(URI_ATOM_SEQUENCE);
            let u_atom_obj = urids.map(URI_ATOM_OBJECT);
            let u_atom_long = urids.map(URI_ATOM_LONG);
            let u_atom_float = urids.map(URI_ATOM_FLOAT);
            let u_midi_event = urids.map(URI_MIDI_EVENT);
            let u_time_pos = urids.map(URI_TIME_POSITION);
            let u_time_frame = urids.map(URI_TIME_FRAME);
            let u_time_bpm = urids.map(URI_TIME_BPM);
            let u_time_bpb = urids.map(URI_TIME_BEATS_PER_BAR);
            let u_time_beat_unit = urids.map(URI_TIME_BEAT_UNIT);
            let u_time_speed = urids.map(URI_TIME_SPEED);
            let u_time_bar = urids.map(URI_TIME_BAR);
            let u_time_bar_beat = urids.map(URI_TIME_BAR_BEAT);

            Arc::new(Self {
                urids,
                map_feat,
                unmap_feat,
                _uri_strings: uri_strings,
                _opt_ints: opt_ints,
                _options: options,
                _features_storage: features_storage,
                feature_ptrs,
                u_atom_seq,
                u_atom_obj,
                u_atom_long,
                u_atom_float,
                u_midi_event,
                u_time_pos,
                u_time_frame,
                u_time_bpm,
                u_time_bpb,
                u_time_beat_unit,
                u_time_speed,
                u_time_bar,
                u_time_bar_beat,
            })
        }

        fn as_ptr(&self) -> *const *const Lv2Feature {
            self.feature_ptrs.as_ptr()
        }
    }

    // ---- Shared lock-free control port bridge ----
    struct ControlPortMeta {
        port_index: u32,
        symbol: String,
        name: String,
        min: f32,
        max: f32,
        default: f32,
        is_input: bool,
    }

    struct SharedControls {
        metas: Vec<ControlPortMeta>,
        port_to_ctrl: HashMap<u32, usize>,
        symbol_to_port: HashMap<String, u32>,
        values: Box<[AtomicU32]>,
        latency_frames: AtomicU32,
    }

    impl SharedControls {
        fn get(&self, port_index: u32) -> Option<f32> {
            let idx = *self.port_to_ctrl.get(&port_index)?;
            Some(f32::from_bits(self.values[idx].load(Ordering::Relaxed)))
        }

        fn set_input(&self, port_index: u32, value: f32) {
            if !value.is_finite() {
                return; // NaN would be saved as `null` and make the whole state unreadable
            }
            if let Some(&idx) = self.port_to_ctrl.get(&port_index) {
                let meta = &self.metas[idx];
                if meta.is_input {
                    let clamped = value.clamp(meta.min, meta.max);
                    self.values[idx].store(clamped.to_bits(), Ordering::Relaxed);
                }
            }
        }
    }

    #[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
    pub(super) struct Lv2SavedProperty {
        key_uri: String,
        type_uri: String,
        flags: u32,
        data_hex: String,
    }

    #[derive(Serialize, Deserialize)]
    pub(super) struct Lv2SavedState {
        format: String,
        uri: String,
        pub(super) ports: BTreeMap<String, f32>,
        #[serde(default)]
        pub(super) properties: Vec<Lv2SavedProperty>,
    }

    const LV2_STATE_IS_POD: u32 = 1;
    const LV2_STATE_IS_PORTABLE: u32 = 2;
    const LV2_STATE_SUCCESS: i32 = 0;
    const LV2_STATE_ERR_BAD_FLAGS: i32 = 3;
    const LV2_STATE_MAX_PROP_BYTES: usize = 16 * 1024 * 1024;

    type Lv2StateStoreFn = unsafe extern "C" fn(
        *mut c_void,
        u32,
        *const c_void,
        usize,
        u32,
        u32,
    ) -> i32;
    type Lv2StateRetrieveFn = unsafe extern "C" fn(
        *mut c_void,
        u32,
        *mut usize,
        *mut u32,
        *mut u32,
    ) -> *const c_void;

    #[repr(C)]
    struct Lv2StateInterface {
        save: Option<
            unsafe extern "C" fn(
                *mut c_void,
                Lv2StateStoreFn,
                *mut c_void,
                u32,
                *const *const Lv2Feature,
            ) -> i32,
        >,
        restore: Option<
            unsafe extern "C" fn(
                *mut c_void,
                Lv2StateRetrieveFn,
                *mut c_void,
                u32,
                *const *const Lv2Feature,
            ) -> i32,
        >,
    }

    pub(super) fn encode_hex(bytes: &[u8]) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut s = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 0x0F) as usize] as char);
        }
        s
    }

    pub(super) fn decode_hex(s: &str) -> Option<Vec<u8>> {
        if !s.len().is_multiple_of(2) {
            return None;
        }
        let nib = |b: u8| -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        };
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.chunks_exact(2) {
            out.push((nib(pair[0])? << 4) | nib(pair[1])?);
        }
        Some(out)
    }

    struct StateStoreCtx<'a> {
        urids: &'a UridTable,
        props: Vec<Lv2SavedProperty>,
    }

    unsafe extern "C" fn cb_state_store(
        handle: *mut c_void,
        key: u32,
        value: *const c_void,
        size: usize,
        value_type: u32,
        flags: u32,
    ) -> i32 {
        if handle.is_null() || value.is_null() || size == 0 || size > LV2_STATE_MAX_PROP_BYTES {
            return LV2_STATE_ERR_BAD_FLAGS;
        }
        if (flags & LV2_STATE_IS_POD) == 0 || (flags & LV2_STATE_IS_PORTABLE) == 0 {
            return LV2_STATE_ERR_BAD_FLAGS;
        }
        let ctx = unsafe { &mut *(handle as *mut StateStoreCtx<'_>) };
        let key_ptr = ctx.urids.unmap(key);
        let type_ptr = ctx.urids.unmap(value_type);
        if key_ptr.is_null() || type_ptr.is_null() {
            return LV2_STATE_ERR_BAD_FLAGS;
        }
        let Ok(key_uri) = unsafe { CStr::from_ptr(key_ptr) }.to_str().map(String::from) else {
            return LV2_STATE_ERR_BAD_FLAGS;
        };
        let Ok(type_uri) = unsafe { CStr::from_ptr(type_ptr) }.to_str().map(String::from) else {
            return LV2_STATE_ERR_BAD_FLAGS;
        };
        let slice = unsafe { std::slice::from_raw_parts(value.cast::<u8>(), size) };
        ctx.props.push(Lv2SavedProperty {
            key_uri,
            type_uri,
            flags,
            data_hex: encode_hex(slice),
        });
        LV2_STATE_SUCCESS
    }

    struct StateRetrieveCtx {
        entries: Vec<(u32, u32, u32, Vec<u8>)>,
    }

    unsafe extern "C" fn cb_state_retrieve(
        handle: *mut c_void,
        key: u32,
        size: *mut usize,
        value_type: *mut u32,
        flags: *mut u32,
    ) -> *const c_void {
        if handle.is_null() {
            return ptr::null();
        }
        let ctx = unsafe { &*(handle as *const StateRetrieveCtx) };
        let Some((_, t_urid, f, data)) = ctx.entries.iter().find(|(k, _, _, _)| *k == key) else {
            return ptr::null();
        };
        unsafe {
            if !size.is_null() {
                *size = data.len();
            }
            if !value_type.is_null() {
                *value_type = *t_urid;
            }
            if !flags.is_null() {
                *flags = *f;
            }
        }
        data.as_ptr().cast()
    }

    // ---- Port layout inside Lv2AudioProc ----
    enum PortBuf {
        AudioIn(usize),
        AudioOut(usize),
        ControlIn { ctrl_idx: usize, val: Box<f32> },
        ControlOut { ctrl_idx: usize, val: Box<f32> },
        AtomIn(usize),
        AtomOut(usize),
        Cv(Box<[f32]>),
        Unconnected,
    }

    struct AtomSeqBuf {
        words: Box<[u64]>,
        accepts_midi: bool,
        accepts_time: bool,
    }

    impl AtomSeqBuf {
        fn new(accepts_midi: bool, accepts_time: bool) -> Self {
            Self {
                words: vec![0u64; ATOM_SEQ_U64_LEN].into_boxed_slice(),
                accepts_midi,
                accepts_time,
            }
        }

        fn bytes_mut(&mut self) -> &mut [u8] {
            unsafe {
                std::slice::from_raw_parts_mut(
                    self.words.as_mut_ptr().cast::<u8>(),
                    self.words.len() * 8,
                )
            }
        }

        fn reset_empty_seq(&mut self, u_atom_seq: u32) {
            let seq = Lv2AtomSequence {
                atom: Lv2Atom {
                    size: std::mem::size_of::<Lv2AtomSequenceBody>() as u32,
                    atom_type: u_atom_seq,
                },
                body: Lv2AtomSequenceBody { unit: 0, pad: 0 },
            };
            unsafe {
                ptr::write(self.bytes_mut().as_mut_ptr().cast::<Lv2AtomSequence>(), seq);
            }
        }

        fn reset_capacity(&mut self, u_atom_chunk: u32) {
            let header = Lv2Atom {
                size: (self.words.len() * 8 - std::mem::size_of::<Lv2Atom>()) as u32,
                atom_type: u_atom_chunk,
            };
            unsafe {
                ptr::write(self.bytes_mut().as_mut_ptr().cast::<Lv2Atom>(), header);
            }
        }
    }

    struct SeqWriter<'a> {
        buf: &'a mut [u8],
        write_off: usize,
        cap: usize,
    }

    impl<'a> SeqWriter<'a> {
        fn begin(seq_buf: &'a mut AtomSeqBuf, u_atom_seq: u32) -> Self {
            let cap = seq_buf.words.len() * 8;
            let bytes = seq_buf.bytes_mut();
            let seq = Lv2AtomSequence {
                atom: Lv2Atom {
                    size: std::mem::size_of::<Lv2AtomSequenceBody>() as u32,
                    atom_type: u_atom_seq,
                },
                body: Lv2AtomSequenceBody { unit: 0, pad: 0 },
            };
            unsafe {
                ptr::write(bytes.as_mut_ptr().cast::<Lv2AtomSequence>(), seq);
            }
            Self {
                buf: bytes,
                write_off: std::mem::size_of::<Lv2AtomSequence>(),
                cap,
            }
        }

        #[inline]
        fn pad8(n: usize) -> usize {
            (n + 7) & !7
        }

        fn push_midi(&mut self, frame: i64, u_midi: u32, msg: &[u8]) {
            let event_size = std::mem::size_of::<Lv2AtomEvent>() + msg.len();
            let aligned = Self::pad8(event_size);
            if self.write_off + aligned > self.cap {
                return;
            }
            let ev = Lv2AtomEvent {
                time_frames: frame,
                body: Lv2Atom {
                    size: msg.len() as u32,
                    atom_type: u_midi,
                },
            };
            unsafe {
                let dst = self.buf.as_mut_ptr().add(self.write_off);
                ptr::write(dst.cast::<Lv2AtomEvent>(), ev);
                ptr::copy_nonoverlapping(
                    msg.as_ptr(),
                    dst.add(std::mem::size_of::<Lv2AtomEvent>()),
                    msg.len(),
                );
            }
            self.write_off += aligned;
        }

        fn finish(self) {
            let body_plus_events = (self.write_off - std::mem::size_of::<Lv2Atom>()) as u32;
            unsafe {
                (*self.buf.as_mut_ptr().cast::<Lv2Atom>()).size = body_plus_events;
            }
        }
    }

    /// Lets the main thread ask a running plugin for its settings. LV2 allows `save()` while
    /// `run()` is busy, but not during activate/deactivate/free, which is what `busy` excludes.
    struct LiveInstance {
        instance: std::sync::atomic::AtomicPtr<LilvInstance>,
        busy: AtomicBool,
    }

    impl LiveInstance {
        fn try_lock(&self) -> bool {
            self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok()
        }

        /// Never call on the audio thread.
        fn lock(&self) {
            while !self.try_lock() {
                std::thread::yield_now();
            }
        }

        fn unlock(&self) {
            self.busy.store(false, Ordering::Release);
        }
    }

    /// Ask the plugin for its `state:interface` properties (POD + portable only).
    /// `None` when it has no such interface or reports an error.
    ///
    /// # Safety
    /// `instance` must be alive and not be activated, deactivated or freed during the call.
    unsafe fn save_properties(
        instance: *mut LilvInstance,
        urids: &UridTable,
    ) -> Option<Vec<Lv2SavedProperty>> {
        unsafe {
            let ext_fn = (*(*instance).lv2_descriptor).extension_data?;
            let s_ptr = ext_fn(c"http://lv2plug.in/ns/ext/state#interface".as_ptr());
            if s_ptr.is_null() {
                return None;
            }
            let save_fn = (*s_ptr.cast::<Lv2StateInterface>()).save?;
            let empty_feats: [*const Lv2Feature; 1] = [ptr::null()];
            let mut sctx = StateStoreCtx { urids, props: Vec::new() };
            let rc = save_fn(
                (*instance).lv2_handle,
                cb_state_store,
                (&mut sctx as *mut StateStoreCtx<'_>).cast(),
                LV2_STATE_IS_POD | LV2_STATE_IS_PORTABLE,
                empty_feats.as_ptr(),
            );
            (rc == LV2_STATE_SUCCESS).then_some(sctx.props)
        }
    }

    // ---- Real-time audio processor ----
    pub struct Lv2AudioProc {
        live: Arc<LiveInstance>,
        /// A reset that had to wait because the main thread was reading the settings.
        reset_pending: bool,
        instance: *mut LilvInstance,
        // Keep `LilvWorld` alive until strictly after `lilv_instance_free()` (lilv 0.28 frees sord nodes on teardown).
        _world: Arc<WorldGuard>,
        _features: Arc<SharedFeatures>,
        controls: Arc<SharedControls>,
        ports: Vec<(u32, PortBuf)>,
        audio_in: Vec<Box<[f32]>>,
        audio_out: Vec<Box<[f32]>>,
        atom_in: Vec<AtomSeqBuf>,
        atom_out: Vec<AtomSeqBuf>,
        u_atom_chunk: u32,
        u_atom_int: u32,
        latency_port: Option<u32>,
        is_instrument: bool,
        sample_rate: f64,
        ts_num: u16,
        ts_den: u16,
        beat: Option<f64>,
        midi_q: [([u8; 3], u8); MIDI_QUEUE_CAP],
        midi_len: usize,
        _activated: bool,
    }

    // Safety: `LilvInstance` is exclusively owned by `Lv2AudioProc` and runs on one audio thread;
    // `SharedFeatures` and `SharedControls` are thread-safe.
    unsafe impl Send for Lv2AudioProc {}

    impl Lv2AudioProc {
        /// LV2 plugins only tell their latency while running: play one silent block to learn it.
        pub fn learn_latency(&mut self) {
            if self.latency_port.is_some() {
                let (mut l, mut r) = ([0.0; MAX_CHUNK_FRAMES], [0.0; MAX_CHUNK_FRAMES]);
                self.process(&mut l, &mut r, false, 0, 120.0);
                self.reset();
            }
        }

        fn enqueue_midi(&mut self, msg: [u8; 3], len: u8) {
            if self.midi_len < MIDI_QUEUE_CAP {
                self.midi_q[self.midi_len] = (msg, len);
                self.midi_len += 1;
            } else if matches!(msg[0] & 0xF0, 0x80 | 0xB0) {
                // Losing a note-off would leave a note hanging: release everything instead.
                self.midi_q[MIDI_QUEUE_CAP - 1] = ([0xB0, 123, 0], 3);
            }
        }
    }

    impl Drop for Lv2AudioProc {
        fn drop(&mut self) {
            if !self.instance.is_null() {
                self.live.lock();
                self.live.instance.store(ptr::null_mut(), Ordering::Release);
                unsafe {
                    if self._activated
                        && let Some(deact) = (*(*self.instance).lv2_descriptor).deactivate
                    {
                        deact((*self.instance).lv2_handle);
                    }
                    lilv_instance_free(self.instance);
                }
                self.instance = ptr::null_mut();
                self.live.unlock();
            }
        }
    }

    impl ExternalAudioProcessor for Lv2AudioProc {
        fn note_on(&mut self, pitch: u8, velocity: u8) {
            self.enqueue_midi([0x90, pitch & 0x7F, velocity.max(1) & 0x7F], 3);
        }

        fn note_off(&mut self, pitch: u8) {
            self.enqueue_midi([0x80, pitch & 0x7F, 0], 3);
        }

        fn pitch_bend(&mut self, value: i16) {
            let mapped = (value as i32 + 8192).clamp(0, 16_383) as u16;
            self.enqueue_midi([0xE0, (mapped & 0x7F) as u8, ((mapped >> 7) & 0x7F) as u8], 3);
        }

        fn control_change(&mut self, cc: u8, value: u8) {
            self.enqueue_midi([0xB0, cc & 0x7F, value & 0x7F], 3);
        }

        fn set_param(&mut self, param_id: u32, value: f64) {
            self.controls.set_input(param_id, value as f32);
        }

        fn all_notes_off(&mut self) {
            self.enqueue_midi([0xB0, 123, 0], 3);
        }

        fn reset(&mut self) {
            self.midi_len = 0;
            if !self.instance.is_null() {
                if !self.live.try_lock() {
                    self.reset_pending = true;
                    return;
                }
                self.reset_pending = false;
                unsafe {
                    let desc = (*self.instance).lv2_descriptor;
                    let handle = (*self.instance).lv2_handle;
                    if let Some(deact) = (*desc).deactivate {
                        deact(handle);
                    }
                    if let Some(act) = (*desc).activate {
                        act(handle);
                    }
                }
                self.live.unlock();
            }
        }

        fn set_beat(&mut self, quarter_notes: f64) {
            self.beat = Some(quarter_notes);
        }

        fn set_time_signature(&mut self, num: u16, den: u16) {
            self.ts_num = num.max(1);
            self.ts_den = den.max(1);
        }

        fn process(
            &mut self,
            left: &mut [f32],
            right: &mut [f32],
            is_playing: bool,
            sample_pos: u64,
            tempo_bpm: f64,
        ) {
            let n = left.len().min(right.len()).min(MAX_CHUNK_FRAMES);
            if n == 0 || self.instance.is_null() {
                return;
            }
            if self.reset_pending && self.live.try_lock() {
                self.reset_pending = false;
                unsafe {
                    let desc = (*self.instance).lv2_descriptor;
                    let handle = (*self.instance).lv2_handle;
                    if let Some(deact) = (*desc).deactivate {
                        deact(handle);
                    }
                    if let Some(act) = (*desc).activate {
                        act(handle);
                    }
                }
                self.live.unlock();
            }

            // Copy stereo audio into plugin input ports (supports mono 1-in and stereo 2-in).
            match self.audio_in.len() {
                0 => {}
                1 => {
                    for i in 0..n {
                        self.audio_in[0][i] = 0.5 * (left[i] + right[i]);
                    }
                }
                _ => {
                    self.audio_in[0][..n].copy_from_slice(&left[..n]);
                    self.audio_in[1][..n].copy_from_slice(&right[..n]);
                }
            }
            for out in &mut self.audio_out {
                out[..n].fill(0.0);
            }

            // Sync control input ports from lock-free atomics.
            for (_, pbuf) in &mut self.ports {
                if let PortBuf::ControlIn { ctrl_idx, val } = pbuf {
                    **val = f32::from_bits(self.controls.values[*ctrl_idx].load(Ordering::Relaxed));
                }
            }

            let beat = self.beat.take();
            // Populate atom input sequences (time:Position + queued MIDI events).
            for a_in in &mut self.atom_in {
                let accepts_time = a_in.accepts_time;
                let accepts_midi = a_in.accepts_midi;
                if accepts_midi || accepts_time {
                    let mut w = SeqWriter::begin(a_in, self._features.u_atom_seq);
                    if accepts_time {
                        w.push_time_position_no_lock(
                            &self._features,
                            self.u_atom_int,
                            is_playing,
                            sample_pos,
                            self.sample_rate,
                            tempo_bpm,
                            beat,
                            self.ts_num,
                            self.ts_den,
                        );
                    }
                    if accepts_midi {
                        for i in 0..self.midi_len {
                            let (bytes, len) = self.midi_q[i];
                            w.push_midi(0, self._features.u_midi_event, &bytes[..len as usize]);
                        }
                    }
                    w.finish();
                } else {
                    a_in.reset_empty_seq(self._features.u_atom_seq);
                }
            }
            self.midi_len = 0;

            for a_out in &mut self.atom_out {
                a_out.reset_capacity(self.u_atom_chunk);
            }

            unsafe {
                let desc = (*self.instance).lv2_descriptor;
                let handle = (*self.instance).lv2_handle;
                if let Some(run) = (*desc).run {
                    run(handle, n as u32);
                }
            }

            // Mirror control output ports back into lock-free atomics (including latency port).
            for &(port_idx, ref pbuf) in &self.ports {
                if let PortBuf::ControlOut { ctrl_idx, val } = pbuf {
                    let v = **val;
                    self.controls.values[*ctrl_idx].store(v.to_bits(), Ordering::Relaxed);
                    if self.latency_port == Some(port_idx) && v.is_finite() && v >= 0.0 {
                        self.controls
                            .latency_frames
                            .store(v.round() as u32, Ordering::Relaxed);
                    }
                }
            }

            // Copy plugin outputs back to caller (sum for instruments, replace for effects).
            match self.audio_out.len() {
                0 => {}
                1 => {
                    if self.is_instrument {
                        for i in 0..n {
                            left[i] += self.audio_out[0][i];
                            right[i] += self.audio_out[0][i];
                        }
                    } else {
                        left[..n].copy_from_slice(&self.audio_out[0][..n]);
                        right[..n].copy_from_slice(&self.audio_out[0][..n]);
                    }
                }
                _ => {
                    if self.is_instrument {
                        for i in 0..n {
                            left[i] += self.audio_out[0][i];
                            right[i] += self.audio_out[1][i];
                        }
                    } else {
                        left[..n].copy_from_slice(&self.audio_out[0][..n]);
                        right[..n].copy_from_slice(&self.audio_out[1][..n]);
                    }
                }
            }
        }

        fn latency_samples(&self) -> u32 {
            self.controls.latency_frames.load(Ordering::Relaxed)
        }
    }

    impl SeqWriter<'_> {
        #[allow(clippy::too_many_arguments)]
        fn push_time_position_no_lock(
            &mut self,
            feats: &SharedFeatures,
            u_atom_int: u32,
            is_playing: bool,
            sample_pos: u64,
            sample_rate: f64,
            tempo_bpm: f64,
            beat: Option<f64>,
            ts_num: u16,
            ts_den: u16,
        ) {
            let prop_bytes = 7 * 24;
            let obj_body_bytes = std::mem::size_of::<Lv2AtomObjectBody>() + prop_bytes;
            let total_ev = std::mem::size_of::<Lv2AtomEvent>() + obj_body_bytes;
            let aligned = Self::pad8(total_ev);
            if self.write_off + aligned > self.cap {
                return;
            }
            let base = self.write_off;
            let ev = Lv2AtomEvent {
                time_frames: 0,
                body: Lv2Atom {
                    size: obj_body_bytes as u32,
                    atom_type: feats.u_atom_obj,
                },
            };
            let obj = Lv2AtomObjectBody {
                id: 0,
                otype: feats.u_time_pos,
            };
            let beats_per_bar = ts_num.max(1) as f32;
            let beat_unit = ts_den.max(1) as i32;
            let sec = sample_pos as f64 / sample_rate.max(1.0);
            let total_beats = beat.unwrap_or(sec * tempo_bpm.max(20.0) / 60.0);
            // `total_beats` counts quarter notes; bars and `barBeat` count the signature's own beats.
            let sig_beats = total_beats * beat_unit as f64 / 4.0;
            let bar = (sig_beats / beats_per_bar as f64).floor() as i64;
            let bar_beat = (sig_beats - bar as f64 * beats_per_bar as f64) as f32;
            let speed = if is_playing { 1.0f32 } else { 0.0f32 };

            unsafe {
                let mut p = self.buf.as_mut_ptr().add(base);
                ptr::write(p.cast::<Lv2AtomEvent>(), ev);
                p = p.add(std::mem::size_of::<Lv2AtomEvent>());
                ptr::write(p.cast::<Lv2AtomObjectBody>(), obj);
                p = p.add(std::mem::size_of::<Lv2AtomObjectBody>());

                let write_i64 = |ptr: &mut *mut u8, key: u32, v: i64| {
                    let prop = Lv2AtomPropertyBody {
                        key,
                        context: 0,
                        value: Lv2Atom {
                            size: 8,
                            atom_type: feats.u_atom_long,
                        },
                    };
                    ptr::write(ptr.cast::<Lv2AtomPropertyBody>(), prop);
                    *ptr = ptr.add(std::mem::size_of::<Lv2AtomPropertyBody>());
                    ptr::write(ptr.cast::<i64>(), v);
                    *ptr = ptr.add(8);
                };
                let write_f32 = |ptr: &mut *mut u8, key: u32, v: f32| {
                    let prop = Lv2AtomPropertyBody {
                        key,
                        context: 0,
                        value: Lv2Atom {
                            size: 4,
                            atom_type: feats.u_atom_float,
                        },
                    };
                    ptr::write(ptr.cast::<Lv2AtomPropertyBody>(), prop);
                    *ptr = ptr.add(std::mem::size_of::<Lv2AtomPropertyBody>());
                    ptr::write(ptr.cast::<f32>(), v);
                    ptr::write(ptr.add(4).cast::<u32>(), 0);
                    *ptr = ptr.add(8);
                };
                let write_i32 = |ptr: &mut *mut u8, key: u32, v: i32| {
                    let prop = Lv2AtomPropertyBody {
                        key,
                        context: 0,
                        value: Lv2Atom {
                            size: 4,
                            atom_type: u_atom_int,
                        },
                    };
                    ptr::write(ptr.cast::<Lv2AtomPropertyBody>(), prop);
                    *ptr = ptr.add(std::mem::size_of::<Lv2AtomPropertyBody>());
                    ptr::write(ptr.cast::<i32>(), v);
                    ptr::write(ptr.add(4).cast::<u32>(), 0);
                    *ptr = ptr.add(8);
                };

                write_i64(&mut p, feats.u_time_frame, sample_pos as i64);
                write_f32(&mut p, feats.u_time_bpm, tempo_bpm.max(20.0) as f32);
                write_f32(&mut p, feats.u_time_bpb, beats_per_bar);
                write_i32(&mut p, feats.u_time_beat_unit, beat_unit);
                write_f32(&mut p, feats.u_time_speed, speed);
                write_i64(&mut p, feats.u_time_bar, bar);
                write_f32(&mut p, feats.u_time_bar_beat, bar_beat);
            }
            self.write_off += aligned;
        }
    }

    // ---- Native X11 UI state ----
    struct UiResizeBridge {
        pending_w: AtomicU32,
        pending_h: AtomicU32,
        has_request: AtomicBool,
    }

    unsafe extern "C" fn cb_ui_resize(handle: *mut c_void, width: c_int, height: c_int) -> c_int {
        if handle.is_null() || width <= 0 || height <= 0 {
            return 1;
        }
        let bridge = unsafe { &*(handle as *const UiResizeBridge) };
        bridge.pending_w.store(width as u32, Ordering::Relaxed);
        bridge.pending_h.store(height as u32, Ordering::Relaxed);
        bridge.has_request.store(true, Ordering::Release);
        0
    }

    unsafe extern "C" fn cb_ui_port_index(handle: *mut c_void, symbol: *const c_char) -> u32 {
        if handle.is_null() || symbol.is_null() {
            return u32::MAX;
        }
        let controls = unsafe { &*(handle as *const SharedControls) };
        let Ok(sym) = unsafe { CStr::from_ptr(symbol) }.to_str() else {
            return u32::MAX;
        };
        controls.symbol_to_port.get(sym).copied().unwrap_or(u32::MAX)
    }

    unsafe extern "C" fn cb_ui_write(
        controller: *mut c_void,
        port_index: u32,
        buffer_size: u32,
        port_protocol: u32,
        buffer: *const c_void,
    ) {
        if controller.is_null() || buffer.is_null() {
            return;
        }
        // Protocol 0 = ui:floatProtocol for lv2:ControlPort input.
        if port_protocol == 0 && buffer_size == std::mem::size_of::<f32>() as u32 {
            let controls = unsafe { &*(controller as *const SharedControls) };
            let val = unsafe { ptr::read_unaligned(buffer.cast::<f32>()) };
            if val.is_finite() {
                controls.set_input(port_index, val);
            }
        }
    }

    struct Lv2UiCandidate {
        uri: String,
        bundle_path: String,
        binary_path: String,
    }

    struct Lv2OpenEditor {
        window: X11WrapperWindow,
        dl_handle: *mut c_void,
        descriptor: *const Lv2UiDescriptor,
        ui_handle: *mut c_void,
        idle_iface: Option<*const Lv2UiIdleInterface>,
        resize_iface: Option<*const Lv2UiResize>,
        _resize_bridge: Box<UiResizeBridge>,
        _resize_feat: Box<Lv2UiResize>,
        _port_map_feat: Box<Lv2UiPortMap>,
        _uri_strings: Vec<CString>,
        last_sent: Vec<f32>,
    }

    // ---- Main-thread hosted instance ----
    pub struct Lv2HostedInstance {
        _world: Arc<WorldGuard>,
        _features: Arc<SharedFeatures>,
        controls: Arc<SharedControls>,
        live: Arc<LiveInstance>,
        saved_props: Vec<Lv2SavedProperty>,
        pub plugin_id: String,
        pub plugin_name: String,
        pub is_instrument: bool,
        pub latency: u32,
        ui_candidate: Option<Lv2UiCandidate>,
        editor: Option<Lv2OpenEditor>,
    }

    impl Lv2HostedInstance {
        pub fn load_split(
            bundle_path: &Path,
            plugin_uri: &str,
            plugin_name: &str,
            is_instrument: bool,
            sample_rate: u32,
            saved_state: &[u8],
        ) -> Result<(Self, Lv2AudioProc), String> {
            let world = Arc::new(WorldGuard(unsafe { lilv_world_new() }));
            if world.0.is_null() {
                return Err("lilv_world_new failed".into());
            }
            let b_str = ensure_trailing_slash(bundle_path.display().to_string());
            let b_c = CString::new(b_str).map_err(|_| "Invalid LV2 bundle path".to_string())?;
            let b_node = NodeGuard(unsafe { lilv_new_file_uri(world.0, ptr::null(), b_c.as_ptr()) });
            if b_node.0.is_null() {
                return Err(format!("Failed to build LV2 bundle URI for {}", bundle_path.display()));
            }
            unsafe {
                lilv_world_load_specifications(world.0);
                lilv_world_load_plugin_classes(world.0);
                lilv_world_load_bundle(world.0, b_node.0);
            }

            let uri_c = CString::new(plugin_uri).map_err(|_| "Invalid LV2 plugin URI".to_string())?;
            let uri_node = NodeGuard(unsafe { lilv_new_uri(world.0, uri_c.as_ptr()) });
            let all = unsafe { lilv_world_get_all_plugins(world.0) };
            let plugin = unsafe { lilv_plugins_get_by_uri(all, uri_node.0) };
            if plugin.is_null() {
                return Err(format!("LV2 plugin '{plugin_uri}' not found in {}", bundle_path.display()));
            }

            // Refuse plugins requiring unsupported LV2 host features (per LV2 spec).
            let req = unsafe { lilv_plugin_get_required_features(plugin) };
            if !req.is_null() {
                let mut iter = unsafe { lilv_nodes_begin(req) };
                while !unsafe { lilv_nodes_is_end(req, iter) } {
                    let n = unsafe { lilv_nodes_get(req, iter) };
                    if let Some(u) = unsafe { node_uri(n) }
                        && !matches!(
                            u.as_str(),
                            URI_URID_MAP
                                | URI_URID_UNMAP
                                | URI_BUF_SIZE_BOUNDED
                                | URI_OPTIONS_OPTIONS
                                | "http://lv2plug.in/ns/lv2core#hardRTCapable"
                                | "http://lv2plug.in/ns/lv2core#isLive"
                                | "http://lv2plug.in/ns/lv2core#inPlaceBroken"
                        )
                    {
                        unsafe { lilv_nodes_free(req) };
                        return Err(format!(
                            "LV2 plugin '{plugin_name}' requires unsupported host feature: {u}"
                        ));
                    }
                    iter = unsafe { lilv_nodes_next(req, iter) };
                }
                unsafe { lilv_nodes_free(req) };
            }

            let features = SharedFeatures::new();
            let n_audio_class = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/lv2core#AudioPort".as_ptr()) });
            let n_ctrl_class = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/lv2core#ControlPort".as_ptr()) });
            let n_atom_class = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/ext/atom#AtomPort".as_ptr()) });
            let n_cv_class = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/lv2core#CVPort".as_ptr()) });
            let n_in_class = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/lv2core#InputPort".as_ptr()) });
            let n_out_class = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/lv2core#OutputPort".as_ptr()) });
            let n_opt_prop = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/lv2core#connectionOptional".as_ptr()) });
            let n_midi_ev = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/ext/midi#MidiEvent".as_ptr()) });
            let n_time_pos = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/ext/time#Position".as_ptr()) });
            let n_x11_ui = NodeGuard(unsafe { lilv_new_uri(world.0, c"http://lv2plug.in/ns/extensions/ui#X11UI".as_ptr()) });

            let num_ports = unsafe { lilv_plugin_get_num_ports(plugin) };
            let mut ctrl_metas = Vec::new();
            let mut port_to_ctrl = HashMap::new();
            let mut symbol_to_port = HashMap::new();
            let mut ports_buf = Vec::with_capacity(num_ports as usize);
            let mut audio_in = Vec::new();
            let mut audio_out = Vec::new();
            let mut atom_in = Vec::new();
            let mut atom_out = Vec::new();

            // Optional saved state (JSON map of symbol -> float value + optional LV2 state:interface properties).
            let parsed_state = if !saved_state.is_empty() {
                serde_json::from_slice::<Lv2SavedState>(saved_state)
                    .ok()
                    .filter(|s| s.format == LV2_STATE_MAGIC && s.uri == plugin_uri)
            } else {
                None
            };
            let (saved_map, saved_props_in): (BTreeMap<String, f32>, Vec<Lv2SavedProperty>) =
                match parsed_state {
                    Some(s) => (s.ports, s.properties),
                    None => (BTreeMap::new(), Vec::new()),
                };

            let mut init_ctrl_vals = Vec::new();
            for pi in 0..num_ports {
                let port = unsafe { lilv_plugin_get_port_by_index(plugin, pi) };
                if port.is_null() {
                    ports_buf.push((pi, PortBuf::Unconnected));
                    continue;
                }
                let sym = unsafe { node_str(lilv_port_get_symbol(plugin, port)) }
                    .unwrap_or_else(|| format!("port_{pi}"));
                symbol_to_port.insert(sym.clone(), pi);

                let is_in = unsafe { lilv_port_is_a(plugin, port, n_in_class.0) };
                let is_out = unsafe { lilv_port_is_a(plugin, port, n_out_class.0) };
                let is_audio = unsafe { lilv_port_is_a(plugin, port, n_audio_class.0) };
                let is_ctrl = unsafe { lilv_port_is_a(plugin, port, n_ctrl_class.0) };
                let is_atom = unsafe { lilv_port_is_a(plugin, port, n_atom_class.0) };
                let is_cv = unsafe { lilv_port_is_a(plugin, port, n_cv_class.0) };
                let is_opt = unsafe { lilv_port_has_property(plugin, port, n_opt_prop.0) };

                if is_audio && is_in {
                    let idx = audio_in.len();
                    audio_in.push(vec![0.0f32; MAX_CHUNK_FRAMES].into_boxed_slice());
                    ports_buf.push((pi, PortBuf::AudioIn(idx)));
                } else if is_audio && is_out {
                    let idx = audio_out.len();
                    audio_out.push(vec![0.0f32; MAX_CHUNK_FRAMES].into_boxed_slice());
                    ports_buf.push((pi, PortBuf::AudioOut(idx)));
                } else if is_ctrl {
                    let mut def_n: *mut LilvNode = ptr::null_mut();
                    let mut min_n: *mut LilvNode = ptr::null_mut();
                    let mut max_n: *mut LilvNode = ptr::null_mut();
                    unsafe { lilv_port_get_range(plugin, port, &mut def_n, &mut min_n, &mut max_n) };
                    let min = unsafe { node_num(min_n) }.unwrap_or(0.0);
                    let max = unsafe { node_num(max_n) }.unwrap_or(1.0).max(min);
                    let def = unsafe { node_num(def_n) }.unwrap_or(min).clamp(min, max);
                    let _g = (NodeGuard(def_n), NodeGuard(min_n), NodeGuard(max_n));
                    let name_node = NodeGuard(unsafe { lilv_port_get_name(plugin, port) });
                    let name = unsafe { node_str(name_node.0) }.unwrap_or_else(|| sym.clone());
                    let cur = if is_in {
                        saved_map.get(&sym).copied().unwrap_or(def).clamp(min, max)
                    } else {
                        def
                    };
                    let c_idx = ctrl_metas.len();
                    port_to_ctrl.insert(pi, c_idx);
                    ctrl_metas.push(ControlPortMeta {
                        port_index: pi,
                        symbol: sym,
                        name,
                        min,
                        max,
                        default: def,
                        is_input: is_in,
                    });
                    init_ctrl_vals.push(AtomicU32::new(cur.to_bits()));
                    if is_in {
                        ports_buf.push((pi, PortBuf::ControlIn { ctrl_idx: c_idx, val: Box::new(cur) }));
                    } else {
                        ports_buf.push((pi, PortBuf::ControlOut { ctrl_idx: c_idx, val: Box::new(cur) }));
                    }
                } else if is_atom && is_in {
                    let accepts_midi = unsafe { lilv_port_supports_event(plugin, port, n_midi_ev.0) };
                    let accepts_time = unsafe { lilv_port_supports_event(plugin, port, n_time_pos.0) };
                    let idx = atom_in.len();
                    atom_in.push(AtomSeqBuf::new(accepts_midi, accepts_time));
                    ports_buf.push((pi, PortBuf::AtomIn(idx)));
                } else if is_atom && is_out {
                    let idx = atom_out.len();
                    atom_out.push(AtomSeqBuf::new(false, false));
                    ports_buf.push((pi, PortBuf::AtomOut(idx)));
                } else if is_cv {
                    ports_buf.push((pi, PortBuf::Cv(vec![0.0f32; MAX_CHUNK_FRAMES].into_boxed_slice())));
                } else if is_opt {
                    ports_buf.push((pi, PortBuf::Unconnected));
                } else {
                    ports_buf.push((pi, PortBuf::Unconnected));
                }
            }

            let latency_port = if unsafe { lilv_plugin_has_latency(plugin) } {
                Some(unsafe { lilv_plugin_get_latency_port_index(plugin) })
            } else {
                None
            };

            let instance = unsafe {
                lilv_plugin_instantiate(plugin, sample_rate as f64, features.as_ptr())
            };
            if instance.is_null() {
                return Err(format!("lilv_plugin_instantiate failed for '{plugin_name}'"));
            }

            // Connect every port buffer stably (all Vecs below are frozen in length after this point).
            unsafe {
                let conn = (*(*instance).lv2_descriptor).connect_port;
                let handle = (*instance).lv2_handle;
                if let Some(connect_port) = conn {
                    for (pi, pbuf) in &mut ports_buf {
                        let ptr_loc: *mut c_void = match pbuf {
                            PortBuf::AudioIn(i) => audio_in[*i].as_mut_ptr().cast(),
                            PortBuf::AudioOut(i) => audio_out[*i].as_mut_ptr().cast(),
                            PortBuf::ControlIn { val, .. } => (&mut **val as *mut f32).cast(),
                            PortBuf::ControlOut { val, .. } => (&mut **val as *mut f32).cast(),
                            PortBuf::AtomIn(i) => atom_in[*i].words.as_mut_ptr().cast(),
                            PortBuf::AtomOut(i) => atom_out[*i].words.as_mut_ptr().cast(),
                            PortBuf::Cv(buf) => buf.as_mut_ptr().cast(),
                            PortBuf::Unconnected => ptr::null_mut(),
                        };
                        connect_port(handle, *pi, ptr_loc);
                    }
                }
            }

            // Restore & snapshot non-port `state:interface` POD+PORTABLE properties strictly on the
            // main thread before `activate()` and before handing `instance` to the audio thread.
            let mut captured_props: Vec<Lv2SavedProperty> = Vec::new();
            unsafe {
                let desc = (*instance).lv2_descriptor;
                let handle = (*instance).lv2_handle;
                if let Some(ext_fn) = (*desc).extension_data {
                    let s_ptr = ext_fn(c"http://lv2plug.in/ns/ext/state#interface".as_ptr());
                    if !s_ptr.is_null() {
                        let iface = &*s_ptr.cast::<Lv2StateInterface>();
                        let empty_feats: [*const Lv2Feature; 1] = [ptr::null()];
                        if !saved_props_in.is_empty()
                            && let Some(restore_fn) = iface.restore
                        {
                            let mut entries = Vec::with_capacity(saved_props_in.len());
                            for p in &saved_props_in {
                                if let Some(bytes) = decode_hex(&p.data_hex) {
                                    let k = features.urids.map(&p.key_uri);
                                    let t = features.urids.map(&p.type_uri);
                                    if k != 0 && t != 0 {
                                        entries.push((k, t, p.flags, bytes));
                                    }
                                }
                            }
                            let mut rctx = StateRetrieveCtx { entries };
                            let _ = restore_fn(
                                handle,
                                cb_state_retrieve,
                                (&mut rctx as *mut StateRetrieveCtx).cast(),
                                0,
                                empty_feats.as_ptr(),
                            );
                        }
                        if let Some(props) = save_properties(instance, &features.urids) {
                            captured_props = props;
                        }
                    }
                }
                if let Some(activate) = (*desc).activate {
                    activate(handle);
                }
            }
            if captured_props.is_empty() && !saved_props_in.is_empty() {
                captured_props = saved_props_in;
            }

            // Discover native X11 UI metadata before dropping `world`.
            let mut ui_candidate = None;
            let uis = unsafe { lilv_plugin_get_uis(plugin) };
            if !uis.is_null() {
                let mut iter = unsafe { lilv_uis_begin(uis) };
                while !unsafe { lilv_uis_is_end(uis, iter) } {
                    let ui = unsafe { lilv_uis_get(uis, iter) };
                    if unsafe { lilv_ui_is_a(ui, n_x11_ui.0) } {
                        if let (Some(u), Some(ub), Some(bin)) = (
                            unsafe { node_uri(lilv_ui_get_uri(ui)) },
                            unsafe { uri_node_to_path(lilv_ui_get_bundle_uri(ui)) },
                            unsafe { uri_node_to_path(lilv_ui_get_binary_uri(ui)) },
                        ) {
                            ui_candidate = Some(Lv2UiCandidate {
                                uri: u,
                                bundle_path: ensure_trailing_slash(ub),
                                binary_path: bin,
                            });
                            break;
                        }
                    }
                    iter = unsafe { lilv_uis_next(uis, iter) };
                }
                unsafe { lilv_uis_free(uis) };
            }

            let controls = Arc::new(SharedControls {
                metas: ctrl_metas,
                port_to_ctrl,
                symbol_to_port,
                values: init_ctrl_vals.into_boxed_slice(),
                latency_frames: AtomicU32::new(0),
            });

            let u_atom_chunk = features.urids.map("http://lv2plug.in/ns/ext/atom#Chunk");
            let u_atom_int = features.urids.map(URI_ATOM_INT);
            let live = Arc::new(LiveInstance {
                instance: std::sync::atomic::AtomicPtr::new(instance),
                busy: AtomicBool::new(false),
            });
            let proc = Lv2AudioProc {
                live: Arc::clone(&live),
                reset_pending: false,
                instance,
                _world: Arc::clone(&world),
                _features: Arc::clone(&features),
                controls: Arc::clone(&controls),
                ports: ports_buf,
                audio_in,
                audio_out,
                atom_in,
                atom_out,
                u_atom_chunk,
                u_atom_int,
                latency_port,
                is_instrument,
                sample_rate: sample_rate as f64,
                ts_num: 4,
                ts_den: 4,
                beat: None,
                midi_q: [([0u8; 3], 0); MIDI_QUEUE_CAP],
                midi_len: 0,
                _activated: true,
            };

            let inst = Self {
                _world: world,
                _features: features,
                controls,
                live,
                saved_props: captured_props,
                plugin_id: plugin_uri.to_string(),
                plugin_name: plugin_name.to_string(),
                is_instrument,
                latency: 0,
                ui_candidate,
                editor: None,
            };
            Ok((inst, proc))
        }

        /// The latency, when it differs from the last time this was asked.
        pub fn latency_change(&mut self) -> Option<u32> {
            let now = self.controls.latency_frames.load(Ordering::Relaxed);
            (std::mem::replace(&mut self.latency, now) != now).then_some(now)
        }

        pub fn params(&mut self, max_count: usize) -> Vec<ClapParamInfo> {
            self.controls
                .metas
                .iter()
                .filter(|m| m.is_input)
                .take(max_count)
                .map(|m| ClapParamInfo {
                    id: m.port_index,
                    name: m.name.clone(),
                    min: m.min as f64,
                    max: m.max as f64,
                    default: m.default as f64,
                    current: self.controls.get(m.port_index).unwrap_or(m.default) as f64,
                })
                .collect()
        }

        pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
            self.live.lock();
            let instance = self.live.instance.load(Ordering::Acquire);
            if !instance.is_null()
                && let Some(props) = unsafe { save_properties(instance, &self._features.urids) }
                && !(props.is_empty() && !self.saved_props.is_empty())
            {
                self.saved_props = props;
            }
            self.live.unlock();
            let mut ports = BTreeMap::new();
            for m in &self.controls.metas {
                if m.is_input {
                    let v = self.controls.get(m.port_index).unwrap_or(m.default);
                    ports.insert(m.symbol.clone(), v);
                }
            }
            let st = Lv2SavedState {
                format: LV2_STATE_MAGIC.to_string(),
                uri: self.plugin_id.clone(),
                ports,
                properties: self.saved_props.clone(),
            };
            serde_json::to_vec(&st)
                .map_err(|e| format!("LV2 state save failed for {}: {e}", self.plugin_name))
        }

        pub fn open_editor_with_meta(
            &mut self,
            track_name: &str,
            accent_rgb: u32,
        ) -> Result<(), String> {
            if self.editor.is_some() {
                return Ok(());
            }
            let Some(cand) = self.ui_candidate.as_ref() else {
                return Err(format!(
                    "LV2 plugin '{}' has no native X11UI — use Anti-Logic's dark Controls view.",
                    self.plugin_name
                ));
            };

            let track_label = if track_name.trim().is_empty() {
                format!("ANTI-LOGIC  |  {}  [LV2]", self.plugin_name)
            } else {
                format!(
                    "ANTI-LOGIC  |  {}  -  {}  [LV2]",
                    track_name.trim(),
                    self.plugin_name
                )
            };
            let title = if track_name.trim().is_empty() {
                format!("Anti-Logic - {} [LV2]", self.plugin_name)
            } else {
                format!(
                    "Anti-Logic - {} ({}) [LV2]",
                    self.plugin_name,
                    track_name.trim()
                )
            };

            let bin_c = CString::new(cand.binary_path.as_str())
                .map_err(|_| "Invalid LV2 UI binary path".to_string())?;
            let dl_handle = unsafe { libc::dlopen(bin_c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if dl_handle.is_null() {
                return Err(format!("Failed to load LV2 UI library {}", cand.binary_path));
            }
            let sym_fn = unsafe { libc::dlsym(dl_handle, c"lv2ui_descriptor".as_ptr()) };
            if sym_fn.is_null() {
                unsafe { libc::dlclose(dl_handle) };
                return Err(format!("LV2 UI library missing lv2ui_descriptor: {}", cand.binary_path));
            }
            let get_desc: unsafe extern "C" fn(u32) -> *const Lv2UiDescriptor =
                unsafe { std::mem::transmute(sym_fn) };
            let mut found_desc: *const Lv2UiDescriptor = ptr::null();
            let mut idx = 0u32;
            loop {
                let d = unsafe { get_desc(idx) };
                if d.is_null() {
                    break;
                }
                let u_ptr = unsafe { (*d).uri };
                if !u_ptr.is_null()
                    && unsafe { CStr::from_ptr(u_ptr) }.to_string_lossy() == cand.uri
                {
                    found_desc = d;
                    break;
                }
                idx += 1;
            }
            if found_desc.is_null() {
                unsafe { libc::dlclose(dl_handle) };
                return Err(format!("LV2 UI descriptor '{}' not found", cand.uri));
            }

            let mut window = X11WrapperWindow::open(&title, track_label, accent_rgb, 840, 520, true)?;
            let resize_bridge = Box::new(UiResizeBridge {
                pending_w: AtomicU32::new(0),
                pending_h: AtomicU32::new(0),
                has_request: AtomicBool::new(false),
            });
            let resize_feat = Box::new(Lv2UiResize {
                handle: (&*resize_bridge as *const UiResizeBridge).cast_mut().cast(),
                ui_resize: Some(cb_ui_resize),
            });
            let port_map_feat = Box::new(Lv2UiPortMap {
                handle: Arc::as_ptr(&self.controls).cast_mut().cast(),
                port_index: Some(cb_ui_port_index),
            });
            let uri_strings = vec![
                CString::new(URI_UI_PARENT).unwrap(),
                CString::new(URI_UI_RESIZE).unwrap(),
                CString::new(URI_UI_PORT_MAP).unwrap(),
                CString::new(URI_URID_MAP).unwrap(),
                CString::new(URI_URID_UNMAP).unwrap(),
            ];
            let feats = [
                Lv2Feature {
                    uri: uri_strings[0].as_ptr(),
                    data: window.child_window_id() as usize as *mut c_void,
                },
                Lv2Feature {
                    uri: uri_strings[1].as_ptr(),
                    data: (&*resize_feat as *const Lv2UiResize).cast_mut().cast(),
                },
                Lv2Feature {
                    uri: uri_strings[2].as_ptr(),
                    data: (&*port_map_feat as *const Lv2UiPortMap).cast_mut().cast(),
                },
                Lv2Feature {
                    uri: uri_strings[3].as_ptr(),
                    data: (&*self._features.map_feat as *const Lv2UridMap).cast_mut().cast(),
                },
                Lv2Feature {
                    uri: uri_strings[4].as_ptr(),
                    data: (&*self._features.unmap_feat as *const Lv2UridUnmap).cast_mut().cast(),
                },
            ];
            let feat_ptrs = [
                &feats[0] as *const Lv2Feature,
                &feats[1] as *const Lv2Feature,
                &feats[2] as *const Lv2Feature,
                &feats[3] as *const Lv2Feature,
                &feats[4] as *const Lv2Feature,
                ptr::null(),
            ];
            let plugin_uri_c = CString::new(self.plugin_id.as_str()).unwrap();
            let ui_bundle_c = CString::new(cand.bundle_path.as_str()).unwrap();
            let mut widget: *mut c_void = ptr::null_mut();
            let instantiate = unsafe { (*found_desc).instantiate };
            let ui_handle = if let Some(inst_fn) = instantiate {
                unsafe {
                    inst_fn(
                        found_desc,
                        plugin_uri_c.as_ptr(),
                        ui_bundle_c.as_ptr(),
                        Some(cb_ui_write),
                        Arc::as_ptr(&self.controls).cast_mut().cast(),
                        &mut widget,
                        feat_ptrs.as_ptr(),
                    )
                }
            } else {
                ptr::null_mut()
            };
            if ui_handle.is_null() {
                window.close();
                unsafe { libc::dlclose(dl_handle) };
                return Err(format!(
                    "LV2 UI instantiate failed for '{}' (may require instance-access; use Controls view).",
                    self.plugin_name
                ));
            }

            let ext_fn = unsafe { (*found_desc).extension_data };
            let idle_iface = ext_fn.and_then(|f| {
                let p = unsafe { f(c"http://lv2plug.in/ns/extensions/ui#idleInterface".as_ptr()) };
                (!p.is_null()).then_some(p.cast::<Lv2UiIdleInterface>())
            });
            let resize_iface = ext_fn.and_then(|f| {
                let p = unsafe { f(c"http://lv2plug.in/ns/extensions/ui#resize".as_ptr()) };
                (!p.is_null()).then_some(p.cast::<Lv2UiResize>())
            });

            // Push initial control port values into the UI.
            let mut last_sent = Vec::with_capacity(self.controls.metas.len());
            if let Some(pe) = unsafe { (*found_desc).port_event } {
                for (i, m) in self.controls.metas.iter().enumerate() {
                    let v = f32::from_bits(self.controls.values[i].load(Ordering::Relaxed));
                    unsafe { pe(ui_handle, m.port_index, 4, 0, (&v as *const f32).cast()) };
                    last_sent.push(v);
                }
            } else {
                last_sent.resize(self.controls.metas.len(), 0.0);
            }

            if resize_bridge.has_request.swap(false, Ordering::AcqRel) {
                let rw = resize_bridge.pending_w.load(Ordering::Relaxed);
                let rh = resize_bridge.pending_h.load(Ordering::Relaxed);
                if rw >= 200 && rh >= 120 {
                    window.resize_to_plugin(rw as u16, rh as u16);
                }
            }

            self.editor = Some(Lv2OpenEditor {
                window,
                dl_handle,
                descriptor: found_desc,
                ui_handle,
                idle_iface,
                resize_iface,
                _resize_bridge: resize_bridge,
                _resize_feat: resize_feat,
                _port_map_feat: port_map_feat,
                _uri_strings: uri_strings,
                last_sent,
            });
            Ok(())
        }

        pub fn poll_editor(&mut self) -> Vec<EditorAction> {
            let mut actions = Vec::new();
            let Some(ed) = self.editor.as_mut() else {
                return actions;
            };
            // Sync changed control port values (both inputs & meters) into the open UI.
            if let Some(pe) = unsafe { (*ed.descriptor).port_event } {
                for (i, m) in self.controls.metas.iter().enumerate() {
                    let cur = f32::from_bits(self.controls.values[i].load(Ordering::Relaxed));
                    if (cur - ed.last_sent[i]).abs() > 1e-6 {
                        unsafe {
                            pe(ed.ui_handle, m.port_index, 4, 0, (&cur as *const f32).cast());
                        }
                        ed.last_sent[i] = cur;
                    }
                }
            }
            if let Some(idle_ptr) = ed.idle_iface
                && let Some(idle_fn) = unsafe { (*idle_ptr).idle }
                && unsafe { idle_fn(ed.ui_handle) } != 0
            {
                self.close_editor();
                actions.push(EditorAction::Closed);
                return actions;
            }
            if ed._resize_bridge.has_request.swap(false, Ordering::AcqRel) {
                let rw = ed._resize_bridge.pending_w.load(Ordering::Relaxed);
                let rh = ed._resize_bridge.pending_h.load(Ordering::Relaxed);
                if rw >= 200 && rh >= 120 {
                    ed.window.resize_to_plugin(rw as u16, rh as u16);
                }
            }
            let outcome = ed.window.poll_events(&[]);
            actions.extend(outcome.actions);
            if outcome.should_close {
                self.close_editor();
                actions.push(EditorAction::Closed);
                return actions;
            }
            if let Some((w, h)) = outcome.resize_to {
                ed.window.resize_child(w, h);
                if let Some(r_ptr) = ed.resize_iface
                    && let Some(r_fn) = unsafe { (*r_ptr).ui_resize }
                {
                    unsafe { r_fn(ed.ui_handle, w as c_int, h as c_int) };
                }
            }
            actions
        }

        pub fn close_editor(&mut self) {
            if let Some(ed) = self.editor.take() {
                if !ed.ui_handle.is_null()
                    && let Some(cleanup) = unsafe { (*ed.descriptor).cleanup }
                {
                    unsafe { cleanup(ed.ui_handle) };
                }
                ed.window.close();
                if !ed.dl_handle.is_null() {
                    unsafe { libc::dlclose(ed.dl_handle) };
                }
            }
        }

        pub fn is_editor_open(&self) -> bool {
            self.editor.is_some()
        }
    }

    impl Drop for Lv2HostedInstance {
        fn drop(&mut self) {
            self.close_editor();
        }
    }

    /// Inspect a single `.lv2` bundle directory using `liblilv-0` (intended for `daw-scan`).
    pub fn scan_lv2_bundle_in_process(bundle_path: &Path) -> Result<Vec<ScannedPlugin>, String> {
        let world = WorldGuard(unsafe { lilv_world_new() });
        if world.0.is_null() {
            return Err("lilv_world_new failed".into());
        }
        let b_str = ensure_trailing_slash(bundle_path.display().to_string());
        let b_c = CString::new(b_str).map_err(|_| "Invalid LV2 bundle path".to_string())?;
        let b_node = NodeGuard(unsafe { lilv_new_file_uri(world.0, ptr::null(), b_c.as_ptr()) });
        if b_node.0.is_null() {
            return Err(format!("Failed to build LV2 bundle URI for {}", bundle_path.display()));
        }
        unsafe {
            lilv_world_load_specifications(world.0);
            lilv_world_load_plugin_classes(world.0);
            lilv_world_load_bundle(world.0, b_node.0);
        }

        let all = unsafe { lilv_world_get_all_plugins(world.0) };
        let mut plugins = Vec::new();
        let mut iter = unsafe { lilv_plugins_begin(all) };
        while !unsafe { lilv_plugins_is_end(all, iter) } {
            let p = unsafe { lilv_plugins_get(all, iter) };
            iter = unsafe { lilv_plugins_next(all, iter) };
            if p.is_null() || unsafe { lilv_plugin_is_replaced(p) } {
                continue;
            }
            let Some(uri) = (unsafe { node_uri(lilv_plugin_get_uri(p)) }) else {
                continue;
            };
            let name_node = NodeGuard(unsafe { lilv_plugin_get_name(p) });
            let name = unsafe { node_str(name_node.0) }.unwrap_or_else(|| uri.clone());
            let author_node = NodeGuard(unsafe { lilv_plugin_get_author_name(p) });
            let vendor = unsafe { node_str(author_node.0) }.unwrap_or_default();
            let cls_uri = unsafe { node_uri(lilv_plugin_class_get_uri(lilv_plugin_get_class(p))) }
                .unwrap_or_default();
            let is_instrument = cls_uri == URI_INSTRUMENT_PLUGIN
                || cls_uri.to_ascii_lowercase().contains("instrument");
            let actual_bundle = unsafe { uri_node_to_path(lilv_plugin_get_bundle_uri(p)) }
                .map(PathBuf::from)
                .unwrap_or_else(|| bundle_path.to_path_buf());
            let mut features = Vec::new();
            if !cls_uri.is_empty() {
                if let Some(frag) = cls_uri.rsplit('#').next() {
                    features.push(frag.to_string());
                }
            }
            plugins.push(ScannedPlugin {
                id: uri,
                format: PluginFormat::Lv2,
                name,
                vendor,
                version: String::new(),
                path: actual_bundle,
                is_instrument,
                features,
            });
        }
        Ok(plugins)
    }

    use std::path::PathBuf;
}

#[cfg(target_os = "linux")]
pub use linux::{Lv2AudioProc, Lv2HostedInstance, scan_lv2_bundle_in_process};

// ---- Non-Linux stubs (Windows CI builds cleanly without liblilv) ----
#[cfg(not(target_os = "linux"))]
pub struct Lv2AudioProc;

#[cfg(not(target_os = "linux"))]
impl Lv2AudioProc {
    pub fn learn_latency(&mut self) {}
}

#[cfg(not(target_os = "linux"))]
impl ExternalAudioProcessor for Lv2AudioProc {
    fn note_on(&mut self, _pitch: u8, _velocity: u8) {}
    fn note_off(&mut self, _pitch: u8) {}
    fn pitch_bend(&mut self, _value: i16) {}
    fn set_param(&mut self, _param_id: u32, _value: f64) {}
    fn all_notes_off(&mut self) {}
    fn reset(&mut self) {}
    fn process(&mut self, _l: &mut [f32], _r: &mut [f32], _play: bool, _pos: u64, _bpm: f64) {}
}

#[cfg(not(target_os = "linux"))]
pub struct Lv2HostedInstance {
    pub plugin_id: String,
    pub plugin_name: String,
    pub is_instrument: bool,
    pub latency: u32,
}

#[cfg(not(target_os = "linux"))]
impl Lv2HostedInstance {
    pub fn load_split(
        _bundle_path: &Path,
        _plugin_uri: &str,
        _plugin_name: &str,
        _is_instrument: bool,
        _sample_rate: u32,
        _saved_state: &[u8],
    ) -> Result<(Self, Lv2AudioProc), String> {
        Err("LV2 hosting via lilv is currently Linux-only.".into())
    }
    pub fn latency_change(&mut self) -> Option<u32> {
        None
    }
    pub fn params(&mut self, _max_count: usize) -> Vec<ClapParamInfo> {
        Vec::new()
    }
    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
    pub fn open_editor_with_meta(&mut self, _t: &str, _c: u32) -> Result<(), String> {
        Err("LV2 hosting via lilv is currently Linux-only.".into())
    }
    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        Vec::new()
    }
    pub fn close_editor(&mut self) {}
    pub fn is_editor_open(&self) -> bool {
        false
    }
}

#[cfg(not(target_os = "linux"))]
pub fn scan_lv2_bundle_in_process(_bundle_path: &Path) -> Result<Vec<ScannedPlugin>, String> {
    Ok(Vec::new())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use daw_engine::MAX_CHUNK_FRAMES;

    #[test]
    fn latency_is_known_before_the_first_note() {
        let bundle = Path::new("/usr/lib/lv2/lsp-plugins.lv2/");
        if !bundle.exists() {
            return;
        }
        let uri = "http://lsp-plug.in/plugins/lv2/limiter_stereo";
        let (mut inst, mut proc) =
            Lv2HostedInstance::load_split(bundle, uri, "Limiter", false, 48_000, &[]).expect("load limiter");
        assert_eq!(proc.latency_samples(), 0);
        proc.learn_latency();
        let latency = proc.latency_samples();
        assert!(latency > 0);
        assert_eq!(inst.latency_change(), Some(latency));
        assert_eq!(inst.latency_change(), None);
    }

    #[test]
    fn lv2_scan_process_state_and_tempo_roundtrip_if_lsp_installed() {
        let bundle = Path::new("/usr/lib/lv2/lsp-plugins.lv2");
        if !bundle.exists() {
            return;
        }
        let scanned = scan_lv2_bundle_in_process(bundle).expect("scan lsp-plugins.lv2");
        assert!(
            !scanned.is_empty(),
            "lsp-plugins.lv2 should yield at least one LV2 plugin"
        );
        // Prefer limiter_stereo or comp_delay_stereo for a deterministic audio + param test.
        let target = scanned
            .iter()
            .find(|p| p.id.contains("limiter_stereo") || p.id.contains("comp_delay_stereo"))
            .or_else(|| scanned.first())
            .unwrap();
        let (mut inst, mut proc) = Lv2HostedInstance::load_split(
            &target.path,
            &target.id,
            &target.name,
            target.is_instrument,
            48_000,
            &[],
        )
        .expect("load LV2 plugin");

        let params = inst.params(32);
        assert!(!params.is_empty(), "LV2 plugin '{}' should expose control ports", target.name);

        // Update first parameter if it has a non-zero range, save state, and reload.
        let p0 = &params[0];
        let target_val = if (p0.max - p0.min).abs() > 1e-4 {
            p0.min + (p0.max - p0.min) * 0.25
        } else {
            p0.current
        };
        proc.set_param(p0.id, target_val);
        proc.set_time_signature(3, 4);

        let mut l = [0.0f32; MAX_CHUNK_FRAMES];
        let mut r = [0.0f32; MAX_CHUNK_FRAMES];
        for i in 0..MAX_CHUNK_FRAMES {
            let s = (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.4;
            l[i] = s;
            r[i] = s;
        }
        proc.process(&mut l, &mut r, true, 0, 120.0);
        let energy: f32 = l.iter().map(|s| s * s).sum();
        assert!(energy.is_finite(), "LV2 output must be finite");

        let state = inst.save_state().expect("save LV2 state");
        assert!(!state.is_empty(), "LV2 state JSON should be non-empty");
        drop(proc);
        drop(inst);

        // Restore into a fresh instance and verify the saved param stuck.
        let (mut inst2, _proc2) = Lv2HostedInstance::load_split(
            &target.path,
            &target.id,
            &target.name,
            target.is_instrument,
            48_000,
            &state,
        )
        .expect("reload LV2 plugin with saved state");
        let restored = inst2.params(32);
        let r0 = restored.iter().find(|p| p.id == p0.id).expect("restored param present");
        assert!(
            (r0.current - target_val).abs() < 1e-3,
            "expected restored param {} ~= {target_val}, got {}",
            r0.name,
            r0.current
        );
    }

    #[test]
    fn lv2_lsp_suite_sweep_if_installed() {
        let bundle = Path::new("/usr/lib/lv2/lsp-plugins.lv2");
        if !bundle.exists() {
            return;
        }
        let scanned = scan_lv2_bundle_in_process(bundle).expect("scan lsp-plugins.lv2");
        let keys = [
            "limiter_stereo",
            "para_equalizer_x16_stereo",
            "comp_delay_stereo",
            "chorus_stereo",
            "compressor_stereo",
        ];
        let mut tested = 0usize;
        for key in keys {
            let Some(p) = scanned.iter().find(|p| p.id.ends_with(key)) else {
                continue;
            };
            let (mut inst, mut proc) = Lv2HostedInstance::load_split(
                &p.path,
                &p.id,
                &p.name,
                p.is_instrument,
                48_000,
                &[],
            )
            .unwrap_or_else(|e| panic!("failed to load {}: {e}", p.id));
            assert!(!inst.params(8).is_empty(), "{} should have control ports", p.name);
            let mut l = [0.0f32; MAX_CHUNK_FRAMES];
            let mut r = [0.0f32; MAX_CHUNK_FRAMES];
            for i in 0..MAX_CHUNK_FRAMES {
                let s = (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.3;
                l[i] = s;
                r[i] = s;
            }
            proc.process(&mut l, &mut r, true, 0, 128.0);
            assert!(
                l.iter().chain(r.iter()).all(|s| s.is_finite()),
                "{} produced non-finite samples",
                p.name
            );
            let _lat = proc.latency_samples();
            let st = inst.save_state().expect("save state");
            assert!(!st.is_empty());
            tested += 1;
        }
        assert!(tested >= 3, "expected to sweep at least 3 LSP stereo plugins, got {tested}");
    }

    /// Settings are read from the running plugin: while audio plays, across resets, and after it is gone.
    #[test]
    fn lv2_settings_can_be_saved_while_audio_runs() {
        let bundle = Path::new("/usr/lib/lv2/lsp-plugins.lv2");
        if !bundle.exists() {
            return;
        }
        let scanned = scan_lv2_bundle_in_process(bundle).unwrap();
        let target = scanned.iter().find(|p| p.id.ends_with("para_equalizer_x8_stereo")).unwrap();
        let (mut inst, mut proc) =
            Lv2HostedInstance::load_split(&target.path, &target.id, &target.name, false, 48_000, &[]).unwrap();
        let audio = std::thread::spawn(move || {
            let (mut l, mut r) = ([0.1f32; 128], [0.1f32; 128]);
            for i in 0..3000u64 {
                if i % 50 == 0 {
                    proc.reset();
                }
                proc.process(&mut l, &mut r, true, i * 128, 120.0);
            }
        });
        let mut saves = 0;
        while !audio.is_finished() || saves == 0 {
            assert!(!inst.save_state().unwrap().is_empty());
            saves += 1;
        }
        audio.join().unwrap();
        let st: serde_json::Value = serde_json::from_slice(&inst.save_state().unwrap()).unwrap();
        assert!(st["ports"].as_object().is_some_and(|p| !p.is_empty()));
    }

    #[test]
    #[ignore = "requires live X11/XWayland DISPLAY"]
    fn lv2_x11_editor_smoke_ignored() {
        let bundle = Path::new("/usr/lib/lv2/lsp-plugins.lv2");
        if !bundle.exists() || std::env::var("DISPLAY").is_err() {
            return;
        }
        let scanned = scan_lv2_bundle_in_process(bundle).expect("scan lsp-plugins.lv2");
        let target = scanned
            .iter()
            .find(|p| p.id.ends_with("limiter_stereo"))
            .expect("limiter_stereo installed");
        let (mut inst, _proc) = Lv2HostedInstance::load_split(
            &target.path,
            &target.id,
            &target.name,
            false,
            48_000,
            &[],
        )
        .expect("load limiter_stereo");
        inst.open_editor_with_meta("QA Track", 0x3A82F7)
            .expect("open LV2 X11UI inside X11WrapperWindow");
        assert!(inst.is_editor_open());
        let _ = inst.poll_editor();
        inst.close_editor();
        assert!(!inst.is_editor_open());
    }

    #[test]
    fn lv2_state_hex_and_legacy_json_compat() {
        let sample = vec![0x00u8, 0x7f, 0x80, 0xfe, 0xff, 0x42];
        let enc = linux::encode_hex(&sample);
        assert_eq!(enc, "007f80feff42");
        assert_eq!(linux::decode_hex(&enc).as_deref(), Some(sample.as_slice()));
        assert!(linux::decode_hex("abc").is_none());
        assert!(linux::decode_hex("zz").is_none());

        // Legacy v2.6.0 state JSON without `properties` must still deserialize cleanly.
        let legacy = br#"{"format":"anti-logic-lv2-state-v1","uri":"urn:test","ports":{"gain":0.5}}"#;
        let parsed: linux::Lv2SavedState = serde_json::from_slice(legacy).unwrap();
        assert!(parsed.properties.is_empty());
        assert_eq!(parsed.ports.get("gain").copied(), Some(0.5));
    }
}
