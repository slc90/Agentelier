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
    LogPlugin {
        custom_layer: |app| {
            Some(Box::new(
                SvgIdentityTransformFilter.and_then(file_layer(app)),
            ))
        },
        ..config
    }
}

struct SvgIdentityTransformFilter;

impl Layer<Registry> for SvgIdentityTransformFilter {
    fn event_enabled(&self, event: &Event<'_>, _context: Context<'_, Registry>) -> bool {
        let metadata = event.metadata();
        if *metadata.level() != Level::WARN || metadata.target() != "log" {
            return true;
        }

        // Merman emits this CSS value for label fallbacks. usvg warns, then uses the identity transform.
        let mut warning = SvgWarning::default();
        event.record(&mut warning);
        !(warning.from_svg_parser && warning.identity_transform)
    }
}

#[derive(Default)]
struct SvgWarning {
    from_svg_parser: bool,
    identity_transform: bool,
}

impl Visit for SvgWarning {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "log.target" {
            self.from_svg_parser = value == "usvg::parser::svgtree";
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.identity_transform =
                format!("{value:?}") == "Failed to parse transform value: 'none'.";
        }
    }
}
