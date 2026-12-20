use super::{
    McpServers,
    connection::{ConnectionState, Discovery},
};
use agentelier_agent_turns::McpToolTarget;
use std::collections::HashMap;
use uuid::Uuid;

impl McpServers {
    pub fn tool_targets(&self) -> HashMap<Uuid, McpToolTarget> {
        let registry = self.registry();
        let mut targets = HashMap::new();
        let Ok(configs) = &registry.configs else {
            return targets;
        };
        for config in configs {
            let Some(attempt) = registry.connections.attempts.get(&config.id) else {
                continue;
            };
            let ConnectionState::Connected(catalog) = &attempt.state else {
                continue;
            };
            let Discovery::Ready(_) = &catalog.tools else {
                continue;
            };
            let Some(generation) = catalog.tool_generation() else {
                continue;
            };
            if catalog.guard.stop.is_cancelled() || catalog.peer.is_transport_closed() {
                continue;
            }
            targets.insert(
                config.id,
                McpToolTarget {
                    server_id: config.id,
                    generation,
                },
            );
        }
        targets
    }
}
