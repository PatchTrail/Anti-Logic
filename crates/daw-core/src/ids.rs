use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! define_id {
    ($name:ident) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
        )]
        #[serde(transparent)]
        pub struct $name(pub u64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

define_id!(TrackId);
define_id!(DeviceId);
define_id!(ClipId);
define_id!(NoteId);
define_id!(AssetId);

/// Monotonic ID allocator persisted with projects or seeded from max existing ID + 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdGen {
    next: u64,
}

impl Default for IdGen {
    fn default() -> Self {
        Self { next: 1 }
    }
}

impl IdGen {
    pub fn new(start: u64) -> Self {
        Self { next: start.max(1) }
    }

    pub fn alloc(&mut self) -> u64 {
        let id = self.next;
        self.next = self.next.checked_add(1).expect("ID counter overflow");
        id
    }

    pub fn ensure_above(&mut self, seen: u64) {
        if seen >= self.next {
            self.next = seen.saturating_add(1);
        }
    }

    pub fn track(&mut self) -> TrackId {
        TrackId(self.alloc())
    }

    pub fn device(&mut self) -> DeviceId {
        DeviceId(self.alloc())
    }

    pub fn clip(&mut self) -> ClipId {
        ClipId(self.alloc())
    }

    pub fn note(&mut self) -> NoteId {
        NoteId(self.alloc())
    }

    pub fn asset(&mut self) -> AssetId {
        AssetId(self.alloc())
    }
}
