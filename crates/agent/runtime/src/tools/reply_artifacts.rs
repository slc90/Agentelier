use super::{ToolDefinition, ToolResult, artifact_catalog};
use agentelier_agent_session_store::{
    ReplyArtifactDefinition, ReplyArtifactUpdate, TaskExecution, TaskResources,
};
use agentelier_agent_skills::SkillLibrary;
use serde_json::{Value, json};
use std::sync::Arc;

const PUBLISH: &str = "deliver_artifact";

pub(super) fn catalog_entry() -> Value {
    json!({
        "kind": "composition",
        "description": "Native layout and formatted text for a reply artifact.",
        "publish": PUBLISH,
        "skill_script": {
            "input": "Use an installed Skill's name and a script path relative to its directory. Omit the inline script field when using skill_script. Supply this reply's parameters, layout and any session image references as usual.",
            "example": {"skill": "booth-demo", "path": "scripts/booth.rhai"}
        },
        "read_state": "In world_execute, call reply_artifact_state(artifact_id) to read the selected and effective values in the artifact's owning conversation.",
        "update": {
            "call": "update_reply_artifact(artifact_id, expected_version, update) in world_execute",
            "parameters": artifact_catalog::parameters::<ReplyArtifactUpdate>(),
            "state": "Valid effective values carry over. Supply replacement_values or set excluded parameters in the revise event. During revise, state contains the previous values and params starts with the new defaults, compatible values and explicit replacements. Excluded old values are absent from params until explicitly replaced."
        },
        "layout": {
            "containers": "Use row or column with children, an array of nodes. A column may have preferred_width inside a row. For other node fields see artifact_catalog(\"nodes\").",
            "canvas": "canvas2d takes id and optional initial. canvas3d also requires view. Size is managed by the layout. Do not set width or height on canvas nodes.",
            "example": {"root":{"kind":"column","children":[
                {"kind":"markdown","markdown":"**Trend**"},
                {"kind":"canvas2d","id":"trend"}
            ]},"script":"let c = canvas2d([0,4],[0,2]); c.line([0,0],[4,2]); drawings.trend = c; params"}
        },
        "nodes": [
            {"kind": "markdown", "composition": "Display formatted text. This node has no children."},
            {"kind": "row", "composition": "Render children in order and wrap to additional lines in a narrow chat."},
            {"kind": "column", "composition": "Stack children vertically. Supply an optional preferred_width for a column within a row."},
            {"kind": "list", "composition": "Render the same template once per item, in data order. Use {{item.field}} in Markdown inside the template to show an item field."},
            {"kind": "image", "composition": "Use a saved image from the owning session. Use the same artifact:art_… or attachment:… reference as a Markdown image destination."},
            {"kind": "preview", "composition": "Omit background and foreground for surface and text, or use theme roles or exact #RRGGBB for the preview content. Preview colors affect the preview surface and its ordinary text."},
            {"kind": "slider", "composition": "Bind a slider to a local number parameter. Drag and keyboard steps set the shared value."},
            {"kind": "number_input", "composition": "Bind a numeric field to a local number parameter. A committed value must match its shared range and step."},
            {"kind": "preview_text", "composition": "Use a positive local number parameter as the font size of preview text."},
            {"kind": "choice", "composition": "Select a named value from the local choice parameter's options. Individual options can be disabled."},
            {"kind": "toggle", "composition": "Bind an on/off button to a local boolean parameter. Multiple toggles for the same parameter display the same accepted value."},
            {"kind": "when", "composition": "Display content when a choice or boolean parameter equals the declared value. Conditions can be nested."},
            {"kind": "text_input", "composition": "Edit a local text parameter. Input changes the shared value immediately. Enter submits only within the artifact. Set a unique id for the source control if needed."},
            {"kind": "bound_text", "composition": "Display the current value of a local text parameter as ordinary text."},
            {"kind": "canvas2d", "composition": "Render a clipped drawing with a stable canvas id. Set initial for a static starting batch or generate it with the local script."},
            {"kind": "canvas3d", "composition": "Render geometry in its own offscreen viewport. Supply a stable canvas id and an initial view."},
            {"kind": "button", "composition": "Run an artifact-local Rhai action. Set a unique id and choose primary or secondary intent. A playback button uses command play, pause or reset."},
        ],
        "parameters": artifact_catalog::parameters::<ReplyArtifactDefinition>(),
        "theme": {
            "policy": "Match Agentelier watercolor by default. Use native controls, the default translucent dark canvas surface, restrained accents, fine lines, readable labels and ample spacing. Preserve mathematical precision. Reserve #RRGGBB for meaningful colors (spectra, heatmaps, swatches, etc.) or requested styles.",
            "colors": "Use role names directly in JSON or theme.primary etc. in canvas scripts: primary, secondary, accent, surface, text, muted, grid, lavender, pink, mint, gold. theme.series(i) cycles lavender/pink/mint/gold from zero. Omitted colors use text for labels, surface for nodes, lavender otherwise.",
            "helpers": "In canvas scripts use let c = canvas2d([xmin,xmax],[ymin,ymax]); c.grid(); c.axes(); c.curve(points,theme.series(0)); drawings.plot = c; params. Optional c.grid(columns,rows). For flows use c.node(label,x,y) or c.node(label,x,y,[w,h]) and c.arrow([x1,y1],[x2,y2]) between edges, or c.arrow(start,control,end) for a quadratic bend. Each node and arrow emits two items. Use c.text(label,x,y) for standalone labels. Use ease(t) for smooth visual transitions over t=0..1, never distort measured data."
        },
        "script": {
            "syntax": "Use double-quoted strings. Avoid reserved words such as thread for names. Each event has a 100,000-operation budget. Reduce sampling density for large meshes or curves.",
            "style": "See artifact_catalog(\"theme\") for native Rhai drawing helpers and roles.",
            "input": "event is a map with kind and, for native events, source. Change events also have interaction, parameter and value. Submit events include parameter and value. Key events include key. state contains the last successful values. params includes the new input when present. A restore event receives the saved state and optional elapsed_ms; playback always restores paused.",
            "output": "Return a map of valid parameter updates. Returning params keeps the native proposed values.",
            "materials": "image_size(source) reads dimensions of declared images already validated within this session.",
            "drawings": "For artifacts with canvases, assign a complete replacement batch to drawings[id] on any event. On mount and restore, generate from params and event.elapsed_ms when present. Use the node's kind, canvas2d or canvas3d, in each scripted batch. Return params as usual.",
            "drawing_positions": "To move items in an existing batch, assign drawing_positions[canvas_id] = [[item, coordinates], ...]. Use a stable item ID or its zero-based index in the latest accepted batch. Coordinates are [x,y] for canvas2d or [x,y,z] for canvas3d. This moves the anchor or center of points, circles, ellipses, rectangles, nodes, 2D text and 3D labels. Use a complete batch for other geometry or appearance changes. Supply at most one update per item, and use one output form per canvas per event. Prefer a static initial batch and numeric indices when moving many items. Rebuild positions from params and event.elapsed_ms on mount and restore.",
            "playback": "Set playback.period_ms for periodic tick events while playing. With playback configured, elapsed_ms is also available on mount and ordinary input events. Tick events also have delta_ms. Reset starts with the values from mount and elapsed_ms zero. Set playback.play_after_reset to resume automatically after a successful reset."
        },
        "canvas2d": canvas2d_help(),
        "canvas3d": canvas3d_help(),
        "numeric_binding_example": {
            "parameters": {"size": {"kind": "number", "input": {"label": "Size", "min": 12, "max": 24, "step": 2, "initial": 16}}},
            "root": {"kind": "column", "children": [
                {"kind": "slider", "parameter": "size"},
                {"kind": "number_input", "parameter": "size"},
                {"kind": "preview_text", "text": "Preview sample", "font_size": "size"}
            ]}
        },
        "selection_example": {
            "parameters": {
                "candidate": {"kind": "choice", "label": "Candidate", "initial": "standard", "options": [
                    {"value": "standard", "label": "Standard"},
                    {"value": "compact", "label": "Compact"}
                ]},
                "details": {"kind": "boolean", "label": "Show details", "initial": false}
            },
            "root": {"kind": "column", "children": [
                {"kind": "choice", "parameter": "candidate"},
                {"kind": "toggle", "parameter": "details"},
                {"kind": "when", "parameter": "candidate", "equals": "compact", "content": {
                    "kind": "when", "parameter": "details", "equals": true, "content": {
                        "kind": "markdown", "markdown": "**Compact layout details**"
                    }
                }}
            ]}
        },
        "text_binding_example": {
            "parameters": {"title": {"kind": "text", "label": "Title", "initial": "Option A"}},
            "root": {"kind": "column", "children": [
                {"kind": "text_input", "parameter": "title", "id": "title_editor"},
                {"kind": "bound_text", "parameter": "title"}
            ]}
        },
        "action_example": {
            "parameters": {"title": {"kind": "text", "label": "Title", "initial": "Ready"}},
            "root": {"kind": "column", "children": [
                {"kind": "button", "id": "next", "label": "Next"},
                {"kind": "bound_text", "parameter": "title"}
            ]},
            "script": "if event.kind == \"click\" { params.title = \"Next step\"; } params"
        },
        "playback_example": {
            "parameters": {
                "step": {"kind": "number", "input": {"label": "Step", "min": 0, "max": 100, "step": 1, "initial": 0}},
                "caption": {"kind": "text", "label": "Caption", "initial": "Step 0"}
            },
            "playback": {"period_ms": 350, "play_after_reset": false},
            "root": {"kind": "column", "children": [
                {"kind": "button", "id": "play", "label": "Play", "command": "play"},
                {"kind": "button", "id": "pause", "label": "Pause", "command": "pause", "role": "secondary"},
                {"kind": "button", "id": "reset", "label": "Reset", "command": "reset", "role": "secondary"},
                {"kind": "bound_text", "parameter": "caption"}
            ]},
            "script": "if event.kind == \"tick\" && state.step < 100.0 { params.step = state.step + 1.0; params.caption = \"Step \" + params.step.to_int().to_string(); } params"
        },
        "example": {"root": {"kind": "row", "children": [
            {"kind": "column", "children": [
                {"kind": "markdown", "markdown": "**Option A**"},
                {"kind": "list", "items": [{"name": "Layout A"}], "template": {"kind": "markdown", "markdown": "{{item.name}}"}}
            ]},
            {"kind": "column", "children": [
                {"kind": "markdown", "markdown": "**Option B**"},
                {"kind": "list", "items": [{"name": "Layout B"}], "template": {"kind": "markdown", "markdown": "{{item.name}}"}}
            ]}
        ]}}
    })
}

fn canvas2d_help() -> Value {
    json!({
        "helpers": concat!(
            "For canvas id plot: let c = canvas2d([0,100],[0,50]); c.point([10,20],theme.pink); drawings.plot = c; params. ",
            "Use [x,y] pairs. Optional final color on point(at), line(a,b), path(points), curve(points), circle(center,radius), ellipse(center,[rx,ry]), rectangle(center,[w,h]), text(label,x,y), arrow(a,b), arrow(a,control,b), arrow_path(points). ",
            "Also point(x,y), circle(x,y,radius), node(label,x,y) or node(label,x,y,[w,h]), grid(), grid(columns,rows), axes()."
        ),
        "axes": "X points right and Y points up. Supply finite increasing x and y bounds. Use a 2:1 span ratio for equal units and round circles. The view clips geometry at its edges.",
        "items": "An item has a unique non-empty id, an optional theme color (see theme), and a geometry object. A node is a rounded outlined rectangle with center and size. Rectangle size and ellipse radii use task coordinates. Point radius, line width and text size are drawing style sizes.",
        "geometries": ["point", "line", "path", "circle", "ellipse", "rectangle", "node", "text"],
        "example": {
            "root": {
                "kind": "canvas2d",
                "id": "plan",
                "initial": {
                    "x": [0, 100], "y": [0, 50],
                    "items": [
                        {"id": "booth", "color": "surface", "geometry": {"kind": "rectangle", "center": [35, 25], "size": [27, 13]}},
                        {"id": "route", "color": "pink", "geometry": {"kind": "path", "points": [[-10, 9], [22, 9], [70, 31], [110, 31]]}},
                        {"id": "label", "color": "text", "geometry": {"kind": "text", "at": [52, 42], "content": "Tour route"}}
                    ]
                }
            }
        }
    })
}

fn canvas3d_help() -> Value {
    json!({
        "helpers": concat!(
            "Keep view on the canvas node. For canvas id scene: let c = canvas3d(); c.arrow([0,0,0],[0,1,0],theme.gold); drawings.scene = c; params. ",
            "Use [x,y,z] triples. Optional final color on point(at), line(a,b), path(points), arrow(a,b), mesh(vertices,triangles), label(content,at). For custom sizes or stable named IDs supply raw items."
        ),
        "axes": "Use [x, y, z] task coordinates with Y up. The view orbits target at the given distance, yaw zero views from positive Z and positive pitch raises the viewpoint.",
        "view": "The definition sets the first and reset views. The user can orbit, pan and zoom each viewport independently. These adjustments are saved with this artifact version. Drawing batches retain the user's view.",
        "items": "Use a unique id within each batch, optional theme color (see theme) and geometry. Point radius and line or arrow shaft radius use task units. An arrow can specify head_length and head_radius.",
        "geometries": ["point", "line", "path", "arrow", "mesh", "label"],
        "mesh": "Use vertices [[x,y,z], ...] and triangles [[a,b,c], ...]. Each triangle uses three zero-based vertex indices and must enclose a nonzero area. Themed mesh faces use soft two-sided shading. Exact #RRGGBB colors stay flat.",
        "label": "Use at [x,y,z], content and optional size in logical pixels (default 14). Text follows the anchor through this canvas camera and is clipped to the viewport.",
        "example": {
            "root": {
                "kind": "canvas3d", "id": "route",
                "view": {"target": [0, 0.5, 0], "yaw_degrees": 35, "pitch_degrees": 24, "distance": 8},
                "initial": {"items": [
                    {"id": "start", "color": "lavender", "geometry": {"kind": "point", "at": [-2, 0, 0]}},
                    {"id": "entrance", "color": "text", "geometry": {"kind": "label", "at": [-2, 0, 0], "content": "Entrance"}},
                    {"id": "route", "color": "pink", "geometry": {"kind": "path", "points": [[-2, 0, 0], [-1, 0, 1], [0, 1, 1]]}},
                    {"id": "next", "color": "gold", "geometry": {"kind": "arrow", "from": [0, 1, 1], "to": [2, 1.5, 0]}},
                    {"id": "platform", "color": "mint", "geometry": {"kind": "mesh", "vertices": [[0,0,-2],[2,0,-2],[2,1,0],[0,1,0]], "triangles": [[0,1,2],[0,2,3]]}}
                ]}
            }
        }
    })
}

pub(super) fn definition(skills: &Arc<SkillLibrary>) -> ToolDefinition {
    let skills = Arc::clone(skills);
    // Recursive layout and drawing schemas are available through artifact_catalog().
    let mut parameters = artifact_catalog::parameters::<ReplyArtifactDefinition>();
    parameters["properties"]["root"] = json!({
        "type": "object", "required": ["kind"],
        "properties": {
            "kind": {"type": "string"},
            "parameter": {"type": "string", "description": "Key in parameters, e.g. {kind:'toggle',parameter:'enabled'} binds a boolean. Labels and initial values belong to the parameter."},
            "children": {"type": "array", "items": {"type": "object"}}
        },
        "description": concat!(
            "Each node has kind plus the named fields. row/column: children (array of nodes). markdown: markdown. image: source. list: items,template. preview: background,foreground,content. ",
            "slider/number_input/choice/toggle/text_input/bound_text: parameter. when: parameter,equals,content. preview_text: text,font_size (number parameter key). button: label,id. ",
            "canvas2d: id,initial. canvas3d: id,view,initial. No width/height. Omit initial when script fills drawings[id]. For Rhai helpers query artifact_catalog(\"canvas2d\") or artifact_catalog(\"canvas3d\") in world_execute. Other topics include layout, script, theme and parameters."
        )
    });
    parameters
        .as_object_mut()
        .unwrap_or_else(|| panic!("Invalid reply artifact schema"))
        .remove("$defs");
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": PUBLISH, "strict": false,
            "description": concat!(
                "Preferred for inline diagrams, charts, 3D views and interactive demos. Publish native controls, layouts and canvases. ",
                "Flowchart example: root={kind:'canvas2d',id:'flow'}, script='let c=canvas2d([0,100],[0,50]); c.node(\"Ready?\",20,25); c.node(\"Start\",80,25); c.arrow([31,25],[69,25]); c.text(\"Yes\",50,30); drawings.flow=c; params'. ",
                "Match Agentelier watercolor by default. Use world_execute artifact_catalog(\"theme\") for Rhai helpers and semantic colors. Reserve exact hex for task-specific colors or requested styles. Insert the returned marker in its own Markdown paragraph or explain the failure."
            ),
            "parameters": parameters
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let skills = Arc::clone(&skills);
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let publish = || {
                        let definition: ReplyArtifactDefinition =
                            serde_json::from_str(&invocation.arguments)
                                .map_err(|error| format!("交互产物定义无效：{error}"))?;
                        let source = if let Some(link) = &definition.skill_script {
                            if definition.script.is_some() {
                                return Err("交互产物只能指定一种脚本来源".to_owned());
                            }
                            Some(
                                skills
                                    .read_reply_script(link)
                                    .map_err(|error| error.to_string())?
                                    .ok_or_else(|| {
                                        format!(
                                            "找不到 Skill {:?} 或其脚本 {:?}",
                                            link.skill, link.path
                                        )
                                    })?,
                            )
                        } else {
                            None
                        };
                        destination
                            .publish_reply_artifact(invocation.task.origin, definition, source)
                            .map_err(|error| error.to_string())
                    };
                    let (execution, text) = if cancel.is_cancelled() {
                        (
                            TaskExecution::Cancelled,
                            json!({"error": "交互产物交付已取消。"}),
                        )
                    } else {
                        match publish() {
                            Ok(artifact) => (
                                TaskExecution::Succeeded,
                                json!({
                                    "artifact_id": artifact.id.to_string(),
                                    "version": artifact.version,
                                    "marker": format!("::artifact[{}]", artifact.id),
                                }),
                            ),
                            Err(error) => (TaskExecution::Failed, json!({"error": error})),
                        }
                    };
                    ToolResult {
                        execution,
                        text: text.to_string(),
                        resources: TaskResources::None,
                        attachments: Vec::new(),
                    }
                })
                .await
                .unwrap_or_else(|error| panic!("Reply artifact publication worker failed: {error}"))
            })
        }),
    }
}
