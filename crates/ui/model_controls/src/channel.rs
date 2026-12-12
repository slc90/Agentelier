use crate::row::{ModelControls, address};
use agentelier_ui_agent_host::ChatChannel;
use bevy::{
    input_focus::tab_navigation::TabIndex,
    prelude::*,
    ui::{Checked, InteractionDisabled},
    ui_widgets::ValueChange,
};
use bevy_widgetry::{
    segmented::{WidgetrySegmented, WidgetrySegmentedHeadless, WidgetrySegmentedOption},
    text::WidgetryText,
};

#[derive(EntityEvent)]
pub struct ChatChannelChanged {
    pub entity: Entity,
    pub channel: ChatChannel,
}

#[derive(Component)]
pub(super) struct Selector(Entity);

#[derive(Component)]
pub(super) struct FixedChannel(Entity);

const CODEX: usize = 0;
const API: usize = 1;

pub(super) fn field(row: Entity, scope: &'static str) -> impl Scene {
    bsn! {
        @WidgetrySegmented
        @address(scope, "channel.selector")
        template(move |_| Ok(Selector(row)))
        template(|_| Ok(AccessibleLabel::new("聊天渠道")))
        TabIndex(0)
        Node { height: px(36), flex_shrink: 0.0 }
        on(selected)
        Children [
            @WidgetrySegmentedOption Checked @address(scope, "channel.codex")
            Children [ Text("Codex") WidgetryText ]--
            @WidgetrySegmentedOption @address(scope, "channel.api")
            Children [ Text("API") WidgetryText ]
        ]
    }
}

pub(super) fn readout(row: Entity, scope: &'static str) -> impl Scene {
    bsn! {
        @address(scope, "channel.fixed")
        template(move |_| Ok(FixedChannel(row)))
        Text("") WidgetryText Pickable::IGNORE
    }
}

fn selected(event: On<ValueChange<usize>>, fields: Query<&Selector>, mut commands: Commands) {
    let field = fields
        .get(event.source)
        .unwrap_or_else(|error| panic!("Chat channel selector missing: {error}"));
    let channel = match event.value {
        CODEX => ChatChannel::Codex,
        API => ChatChannel::Api,
        index => panic!("Unexpected chat channel index {index}"),
    };
    commands.trigger(ChatChannelChanged {
        entity: field.0,
        channel,
    });
}

pub(super) fn sync(
    rows: Query<&ModelControls>,
    fields: Query<(Entity, &Selector, &Children)>,
    mut labels: Query<(&FixedChannel, &mut Text)>,
    checked: Query<(), With<Checked>>,
    disabled: Query<(), With<InteractionDisabled>>,
    mut commands: Commands,
) {
    for (entity, field, options) in &fields {
        let Ok(row) = rows.get(field.0) else { continue };
        let Some(selection) = row.selection.as_ref().filter(|_| !row.read_only) else {
            continue;
        };
        let selected = match row.channel {
            Some(ChatChannel::Codex) => CODEX,
            Some(ChatChannel::Api) => API,
            None => panic!("Chat selector requires a channel"),
        };
        if !checked.contains(options[selected]) {
            WidgetrySegmentedHeadless::set_selected(&mut commands, entity, selected);
        }
        let api = options[API];
        let enabled = ChatChannel::Api.supports(selection);
        if disabled.contains(api) == enabled {
            if enabled {
                commands.entity(api).remove::<InteractionDisabled>();
            } else {
                commands.entity(api).insert(InteractionDisabled);
            }
        }
    }
    for (field, mut text) in &mut labels {
        let Ok(row) = rows.get(field.0) else { continue };
        if !row.read_only {
            continue;
        }
        let label = match row.channel {
            Some(ChatChannel::Codex) => "Codex",
            Some(ChatChannel::Api) => "API",
            None => panic!("Chat readout requires a channel"),
        };
        if text.0 != label {
            text.0 = label.to_owned();
        }
    }
}
