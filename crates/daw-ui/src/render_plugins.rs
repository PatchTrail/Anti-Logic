//! Plugins of an export. They are made, looked after and removed on the main thread, as plugins expect;
//! the export itself runs on another one and borrows their audio processors.

use crate::*;
use daw_engine::{AudioEngine, ExternalAudioProcessor};
use std::sync::mpsc::{Receiver, Sender, channel};

type Processor = Box<dyn ExternalAudioProcessor>;

pub(crate) struct PluginOrder {
    pub(crate) meta: ScannedPlugin,
    pub(crate) is_instrument: bool,
    pub(crate) sample_rate: u32,
    pub(crate) state: Vec<u8>,
    pub(crate) param_values: Vec<(u32, f64)>,
}

impl PluginOrder {
    fn load(&self) -> Result<(HostedPlugin, Processor), String> {
        let o = self;
        load_external_plugin(&o.meta, o.is_instrument, o.sample_rate, &o.state, &o.param_values, true)
            .map(|(hosted, _, proc)| (hosted, proc))
    }
}

pub(crate) enum PluginRequest {
    Load(Box<PluginOrder>, Sender<Result<Processor, String>>),
    /// One rendering is finished: its processors come back and its plugins can go.
    Done(Vec<Processor>),
}

/// The engine of one rendering with its plugins.
pub(crate) struct RenderEngine {
    pub(crate) engine: AudioEngine,
    /// The app's main thread. Without a window this thread is the main thread.
    app: Option<Sender<PluginRequest>>,
    own: Vec<HostedPlugin>,
    asked: bool,
}

impl RenderEngine {
    pub(crate) fn new(engine: AudioEngine, app: Option<Sender<PluginRequest>>) -> Self {
        Self { engine, app, own: Vec::new(), asked: false }
    }

    /// Load a plugin into the engine and return its latency.
    pub(crate) fn add_plugin(&mut self, device: DeviceId, order: PluginOrder) -> Result<u32, String> {
        let proc = if let Some(app) = &self.app {
            let (tx, rx) = channel();
            self.asked = true;
            let gone = |_| "the app is closing".to_string();
            app.send(PluginRequest::Load(Box::new(order), tx)).map_err(|_| "the app is closing".to_string())?;
            rx.recv().map_err(gone)??
        } else {
            let (hosted, proc) = order.load()?;
            self.own.push(hosted);
            proc
        };
        let latency = proc.latency_samples();
        self.engine.install_processor_direct(device, LiveProcessorPayload::External(proc));
        Ok(latency)
    }

    /// Some plugins load their sounds after they were made, with the help of the main thread.
    pub(crate) fn let_plugins_settle(&self) {
        if self.asked {
            std::thread::sleep(Duration::from_millis(400));
        }
    }
}

impl Drop for RenderEngine {
    fn drop(&mut self) {
        let procs = self.engine.take_plugins();
        match &self.app {
            Some(app) if self.asked => {
                let _ = app.send(PluginRequest::Done(procs));
            }
            _ => drop(procs), // before the plugins they belong to
        }
    }
}

/// The main thread's side.
pub(crate) struct RenderPlugins {
    tx: Sender<PluginRequest>,
    rx: Receiver<PluginRequest>,
    loaded: Vec<HostedPlugin>,
}

impl RenderPlugins {
    pub(crate) fn new() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, loaded: Vec::new() }
    }

    pub(crate) fn sender(&self) -> Sender<PluginRequest> {
        self.tx.clone()
    }

    /// Once per frame.
    pub(crate) fn poll(&mut self) {
        while let Ok(request) = self.rx.try_recv() {
            match request {
                PluginRequest::Load(order, reply) => {
                    let res = order.load().map(|(hosted, proc)| {
                        self.loaded.push(hosted);
                        proc
                    });
                    let _ = reply.send(res);
                }
                PluginRequest::Done(procs) => {
                    drop(procs);
                    self.loaded.clear();
                }
            }
        }
        for plugin in &mut self.loaded {
            let _ = plugin.poll_editor(); // its timers and requests
        }
    }
}

/// Lets the sound through while a plugin is being switched off and on.
pub(crate) struct PassThrough;

impl ExternalAudioProcessor for PassThrough {
    fn note_on(&mut self, _: u8, _: u8) {}
    fn note_off(&mut self, _: u8) {}
    fn pitch_bend(&mut self, _: i16) {}
    fn set_param(&mut self, _: u32, _: f64) {}
    fn all_notes_off(&mut self) {}
    fn reset(&mut self) {}
    fn process(&mut self, _: &mut [f32], _: &mut [f32], _: bool, _: u64, _: f64) {}
}
