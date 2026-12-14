use super::McpServers;
use agentelier_agent_references::ReferenceText;
use agentelier_agent_turns::SelectedMcpServer;
use std::collections::HashSet;

pub fn is_mcp_reference_start(text: &str, offset: usize) -> bool {
    if text.as_bytes().get(offset) != Some(&b'#') {
        return false;
    }
    let prefix = &text[..offset];
    let before_slashes = prefix.trim_end_matches('\\');
    (prefix.len() - before_slashes.len()).is_multiple_of(2)
        && !before_slashes
            .ends_with(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '#' | '/' | '_'))
}

impl McpServers {
    pub(crate) fn resolve_references(&self, message: ReferenceText<'_>) -> Vec<SelectedMcpServer> {
        let text = message.text();
        if !text.contains('#') {
            return Vec::new();
        }
        let names = text
            .match_indices('#')
            .filter(|(offset, _)| is_mcp_reference_start(text, *offset))
            .filter_map(|(offset, _)| {
                let suffix = message.suffix_after(offset)?;
                let end = suffix
                    .find(|ch| !super::is_mcp_name_character(ch))
                    .unwrap_or(suffix.len());
                (end != 0).then_some(&suffix[..end])
            });
        let Ok(catalog) = self.catalog() else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        names
            .filter_map(|name| {
                catalog
                    .servers
                    .iter()
                    .find(|server| server.name.eq_ignore_ascii_case(name))
            })
            .filter(|server| seen.insert(server.id))
            .map(|server| SelectedMcpServer {
                id: server.id,
                name: server.name.clone(),
            })
            .collect()
    }
}
