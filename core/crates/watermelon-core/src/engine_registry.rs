//! Engine registry.
//!
//! Engines are registered by id. The registry is the only place that knows
//! which engines exist; the rest of the core asks for an engine by id.

use std::collections::BTreeMap;
use std::sync::Arc;

use watermelon_domain::{Capability, EngineId};
use watermelon_engine_api::{Engine, EngineDescriptor};

pub struct EngineRegistry {
    engines: BTreeMap<EngineId, Arc<dyn Engine>>,
    default_engine: EngineId,
}

impl EngineRegistry {
    pub fn new() -> Self {
        Self {
            engines: BTreeMap::new(),
            default_engine: EngineId::new("yt-dlp"),
        }
    }

    pub fn register(&mut self, engine: Arc<dyn Engine>) {
        self.engines.insert(engine.descriptor().id.clone(), engine);
    }

    pub fn set_default(&mut self, id: EngineId) {
        if self.engines.contains_key(&id) {
            self.default_engine = id;
        }
    }

    pub fn default_engine(&self) -> EngineId {
        self.default_engine.clone()
    }

    pub fn get(&self, id: &EngineId) -> Option<Arc<dyn Engine>> {
        self.engines.get(id).cloned()
    }

    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        self.engines
            .values()
            .map(|engine| engine.descriptor().clone())
            .collect()
    }

    /// Returns the first engine whose declared capabilities are satisfied.
    pub fn resolve_for(
        &self,
        requested: Option<&EngineId>,
        capabilities: &watermelon_domain::CapabilitySet,
    ) -> Option<Arc<dyn Engine>> {
        if let Some(requested) = requested {
            return self.engines.get(requested).cloned();
        }
        if let Some(engine) = self.engines.get(&self.default_engine) {
            let missing = capabilities.missing(&engine.descriptor().required_capabilities);
            if missing.is_empty() {
                return Some(engine.clone());
            }
        }
        self.engines
            .values()
            .find(|engine| {
                capabilities
                    .missing(&engine.descriptor().required_capabilities)
                    .is_empty()
            })
            .cloned()
    }

    /// Capability names required by the default engine.
    pub fn required_capabilities(&self) -> Vec<Capability> {
        self.engines
            .get(&self.default_engine)
            .map(|engine| engine.descriptor().required_capabilities.clone())
            .unwrap_or_default()
    }
}

impl Default for EngineRegistry {
    fn default() -> Self {
        Self::new()
    }
}
