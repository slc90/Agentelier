use super::{BrpError, Request, register_method};
use bevy::{
    ecs::{lifecycle::HookContext, world::DeferredWorld},
    prelude::*,
    ui_widgets::Button,
};
use bevy_widgetry::icon::WidgetryIcon;
use bevy_widgetry_asset::BuiltinIcon;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::HashMap};

#[derive(Clone, Component)]
#[component(immutable, on_insert = insert_entity, on_discard = discard_entity)]
pub struct BrpEntity {
    scope: &'static str,
    key: Cow<'static, str>,
}

impl BrpEntity {
    pub fn new(scope: &'static str, key: impl Into<Cow<'static, str>>) -> Self {
        Self {
            scope,
            key: key.into(),
        }
    }
}

pub fn register_close_button(world: &mut World, root: Entity, scope: &'static str) {
    register_close_button_at(world, root, BrpEntity::new(scope, "window.close"));
}

pub fn register_close_button_at(world: &mut World, root: Entity, address: BrpEntity) {
    let close_icon = BuiltinIcon::WindowClose.path();
    let button = world
        .query::<(&WidgetryIcon, &ChildOf)>()
        .iter(world)
        .filter(|(icon, _)| icon.path() == Some(&close_icon))
        .map(|(_, parent)| parent.parent())
        .find(|&button| {
            world.get::<Button>(button).is_some()
                && std::iter::successors(Some(button), |&entity| {
                    world.get::<ChildOf>(entity).map(ChildOf::parent)
                })
                .any(|entity| entity == root)
        })
        .unwrap_or_else(|| panic!("Window {root} has no Widgetry close button"));
    world.entity_mut(button).insert(address);
}

#[derive(Default, Resource)]
struct Registry {
    names: HashMap<&'static str, BrpEntity>,
    named_addresses: HashMap<Entity, BrpEntity>,
    scopes: HashMap<&'static str, HashMap<Cow<'static, str>, Entity>>,
}

impl Registry {
    fn insert(&mut self, address: BrpEntity, entity: Entity) {
        self.scopes
            .entry(address.scope)
            .or_default()
            .insert(address.key, entity);
    }

    fn discard(&mut self, address: &BrpEntity, entity: Entity) {
        if let Some(entities) = self.scopes.get_mut(address.scope)
            && entities.get(address.key.as_ref()) == Some(&entity)
        {
            entities.remove(address.key.as_ref());
        }
    }
}

pub fn track_named_entities(
    app: &mut App,
    scope: &'static str,
    names: &[(&'static str, &'static str)],
) {
    let Some(mut registry) = app.world_mut().get_resource_mut::<Registry>() else {
        return;
    };
    for &(name, key) in names {
        let previous = registry.names.insert(name, BrpEntity::new(scope, key));
        assert!(
            previous.is_none(),
            "Duplicate BRP registration for entity Name {name}"
        );
    }
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<Registry>()
        .add_observer(insert_named_entity)
        .add_observer(discard_named_entity);
    register_method(
        app,
        "resolve_entity",
        "Look up the current Entity ID by scope and stable key. A missing mapping returns a null entity.",
        resolve,
    );
    register_method(
        app,
        "list_entities",
        "List registered live entities. Optionally restrict results to a scope.",
        list,
    );
}

fn insert_entity(mut world: DeferredWorld, context: HookContext) {
    let address = world.get::<BrpEntity>(context.entity).cloned();
    if let (Some(address), Some(mut registry)) = (address, world.get_resource_mut::<Registry>()) {
        registry.insert(address, context.entity);
    }
}

fn discard_entity(mut world: DeferredWorld, context: HookContext) {
    let address = world.get::<BrpEntity>(context.entity).cloned();
    if let (Some(address), Some(mut registry)) = (address, world.get_resource_mut::<Registry>()) {
        registry.discard(&address, context.entity);
    }
}

fn insert_named_entity(
    event: On<Insert<Name>>,
    names: Query<&Name>,
    mut registry: ResMut<Registry>,
) {
    if let Ok(name) = names.get(event.entity)
        && let Some(address) = registry.names.get(name.as_str()).cloned()
    {
        registry.insert(address.clone(), event.entity);
        registry.named_addresses.insert(event.entity, address);
    }
}

fn discard_named_entity(event: On<Discard<Name>>, mut registry: ResMut<Registry>) {
    if let Some(address) = registry.named_addresses.remove(&event.entity) {
        registry.discard(&address, event.entity);
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EntityKey {
    scope: String,
    key: String,
}

#[derive(Serialize, JsonSchema)]
struct CurrentEntity {
    entity: Option<u64>,
}

fn resolve(
    In(params): Request<EntityKey>,
    registry: Res<Registry>,
) -> Result<CurrentEntity, BrpError> {
    let address = params?;
    let entity = registry
        .scopes
        .get(address.scope.as_str())
        .and_then(|entries| entries.get(address.key.as_str()))
        .copied()
        .map(Entity::to_bits);
    Ok(CurrentEntity { entity })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EntityFilter {
    scope: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct RegisteredEntity {
    scope: &'static str,
    key: Cow<'static, str>,
    entity: u64,
}

fn list(
    In(params): Request<EntityFilter>,
    registry: Res<Registry>,
) -> Result<Vec<RegisteredEntity>, BrpError> {
    let filter = params?;
    let mut entries = registry
        .scopes
        .iter()
        .filter(|&(&scope, _)| {
            filter
                .scope
                .as_deref()
                .is_none_or(|requested| requested == scope)
        })
        .flat_map(|(&scope, entities)| {
            entities.iter().map(move |(key, entity)| RegisteredEntity {
                scope,
                key: key.clone(),
                entity: entity.to_bits(),
            })
        })
        .collect::<Vec<_>>();
    entries.sort_unstable_by(|a, b| (a.scope, a.key.as_ref()).cmp(&(b.scope, b.key.as_ref())));
    Ok(entries)
}
