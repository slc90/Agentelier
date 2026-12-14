#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod mcp;

pub use mcp::{
    McpCatalog, McpConnection, McpDirectory, McpEntry, McpServer, McpServers, McpTransport,
    RequestError, TransportConfig, is_mcp_name_character, is_mcp_reference_start,
};
