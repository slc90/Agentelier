use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};
use bevy_widgetry::{
    combo_box::WidgetryComboBoxParts,
    text_field::{WidgetryReadOnlyTextField, WidgetryTextField, WidgetryTextFieldHeadless},
    window::{WidgetryWindowMaximized, WidgetryWindowTitle},
};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wash {
    Paper,
    Glaze,
    Letter,
    Mist,
}

#[derive(AsBindGroup, Asset, TypePath, Clone)]
struct Watercolor {
    #[uniform(0)]
    cool: LinearRgba,
    #[uniform(1)]
    warm: LinearRgba,
    // Messages gather pigment at the speaker's corner. Other surfaces use an even wash.
    #[uniform(2)]
    corner: f32,
}

impl UiMaterial for Watercolor {
    fn fragment_shader() -> ShaderRef {
        agentelier_ui_assets::watercolor_shader().into()
    }
}

#[derive(Resource)]
struct Paints(HashMap<Wash, Handle<Watercolor>>);

pub(super) fn install(app: &mut App) {
    app.add_plugins(UiMaterialPlugin::<Watercolor>::default());
    let mut paints = app.world_mut().resource_mut::<Assets<Watercolor>>();
    let mut add = |cool: Color, warm: Color, corner: f32| {
        paints.add(Watercolor {
            cool: cool.to_linear(),
            warm: warm.to_linear(),
            corner,
        })
    };
    let glaze = add(
        Color::srgba_u8(151, 134, 219, 37),
        Color::srgba_u8(255, 171, 153, 23),
        0.0,
    );
    let paper = add(
        Color::srgba_u8(137, 135, 231, 19),
        Color::srgba_u8(212, 129, 175, 16),
        0.0,
    );
    let letter = add(
        Color::srgba_u8(255, 174, 112, 165),
        Color::srgba_u8(234, 138, 189, 115),
        -1.0,
    );
    let mist = add(
        Color::srgba_u8(143, 164, 249, 135),
        Color::srgba_u8(90, 211, 182, 175),
        1.0,
    );
    app.add_systems(
        PostUpdate,
        style_controls.before(bevy::ui::UiSystems::Prepare),
    );
    app.insert_resource(Paints(HashMap::from([
        (Wash::Paper, paper),
        (Wash::Glaze, glaze),
        (Wash::Letter, letter),
        (Wash::Mist, mist),
    ])));
}

pub fn surface(wash: Wash) -> impl Scene {
    bsn! {
        template(move |context| {
            let paints = context.entity.world().resource::<Paints>();
            Ok(MaterialNode(paints.0[&wash].clone()))
        })
    }
}

fn style_controls(
    fields: Query<
        &WidgetryTextFieldHeadless,
        Or<(Added<WidgetryTextField>, Added<WidgetryReadOnlyTextField>)>,
    >,
    selectors: Query<&WidgetryComboBoxParts, Added<WidgetryComboBoxParts>>,
    titles: Query<Entity, Added<WidgetryWindowTitle>>,
    windows: Query<(), With<WidgetryWindowMaximized>>,
    parents: Query<&ChildOf>,
    mut nodes: Query<&mut Node>,
    paints: Res<Paints>,
    mut commands: Commands,
) {
    const FIELD_RADIUS: f32 = 9.0;
    // Widgetry places the border and backing on the editor frame, above the field root.
    let frames = fields.iter().map(|field| {
        parents
            .get(field.editor)
            .unwrap_or_else(|error| panic!("Missing frame for editor {}: {error}", field.editor))
            .parent()
    });
    for field in frames.chain(selectors.iter().map(|parts| parts.trigger)) {
        let mut node = nodes
            .get_mut(field)
            .unwrap_or_else(|error| panic!("Missing field {field}: {error}"));
        node.border_radius = BorderRadius::all(px(FIELD_RADIUS));
        commands
            .entity(field)
            .insert(MaterialNode(paints.0[&Wash::Glaze].clone()));
    }
    // Only secondary windows supply a text title. The main frame paints its own illustration.
    for title in &titles {
        if let Some(root) = parents
            .iter_ancestors(title)
            .find(|&parent| windows.contains(parent))
        {
            commands
                .entity(root)
                .insert(MaterialNode(paints.0[&Wash::Paper].clone()));
        }
    }
}
