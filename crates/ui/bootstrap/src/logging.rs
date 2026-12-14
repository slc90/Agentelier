use bevy::log::{
    LogPlugin,
    tracing_subscriber::{Layer, layer::Context, registry::Registry},
};
use bevy_widgetry::app_logging::{file_layer, log_plugin};
use std::fmt::Debug;
use tracing::{
    Event, Level,
    field::{Field, Visit},
};

pub(super) fn plugin() -> LogPlugin {
    let mut config = log_plugin();
    // The SDK logs the entire server metadata, including instructions and inline icons.
    config.filter.push_str(",rmcp::service=warn");
    // A deforming mesh reallocates vertex ranges on each redraw.
    config.filter.push_str(",offset_allocator=warn");
    LogPlugin {
        custom_layer: |app| Some(Box::new(DependencyWarningFilter.and_then(file_layer(app)))),
        ..config
    }
}

struct DependencyWarningFilter;

impl Layer<Registry> for DependencyWarningFilter {
    fn event_enabled(&self, event: &Event<'_>, _context: Context<'_, Registry>) -> bool {
        let metadata = event.metadata();
        let target = metadata.target();
        if *metadata.level() != Level::WARN || !matches!(target, "log" | "bevy_text::text_edit") {
            return true;
        }
        let mut warning = DependencyWarning::default();
        event.record(&mut warning);
        if target == "bevy_text::text_edit" {
            return warning.message != "Failed to read clipboard for paste: ContentNotAvailable";
        }
        // Merman emits this CSS value for label fallbacks. usvg warns, then uses the identity transform.
        !(warning.from_svg_parser && warning.message == "Failed to parse transform value: 'none'.")
    }
}

#[derive(Default)]
struct DependencyWarning {
    from_svg_parser: bool,
    message: String,
}

impl Visit for DependencyWarning {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "log.target" {
            self.from_svg_parser = value == "usvg::parser::svgtree";
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        }
    }
}
