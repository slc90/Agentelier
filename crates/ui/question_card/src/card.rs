use crate::{Answer, Answers, Choice, QuestionSet};
use agentelier_ui_shell::flat_button::{flat_button, label};
use agentelier_ui_theme::{self as theme, Wash, surface};
use bevy::{
    picking::events::{PointerOut, PointerOver},
    prelude::*,
    text::LineBreak,
    ui_widgets::Activate,
};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonHeadless},
    scene::spawn_scene,
    scroll_area::WidgetryScrollArea,
    text::{WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
    text_field::{AutoSize, WidgetryTextField, WidgetryTextFieldHeadless},
};

#[derive(EntityEvent)]
pub struct Submitted {
    pub entity: Entity,
    pub answers: Answers,
}

#[derive(Clone, Copy, Component)]
pub enum Action {
    Toggle,
    Choose(usize),
    Back,
    Skip,
    Next,
}

#[derive(Clone, Component)]
pub struct QuestionCard {
    set: QuestionSet,
    answers: Answers,
    page: usize,
    expanded: bool,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Editing,
    Answered,
    Interrupted,
}

#[derive(Component, Default, Clone)]
struct Note;

#[derive(Component)]
struct OptionText(usize);

impl QuestionCard {
    pub fn edit(set: QuestionSet) -> impl Scene {
        let answers = Answers {
            answers: vec![None; set.questions.len()],
        };
        Self {
            set,
            answers,
            page: 0,
            expanded: true,
            mode: Mode::Editing,
        }
        .scene()
    }

    pub fn history(set: QuestionSet, answers: Option<Answers>) -> impl Scene {
        let mode = if answers.is_some() {
            Mode::Answered
        } else {
            Mode::Interrupted
        };
        let answers = answers.unwrap_or_else(|| Answers {
            answers: vec![None; set.questions.len()],
        });
        assert_eq!(answers.answers.len(), set.questions.len());
        Self {
            set,
            answers,
            page: 0,
            expanded: false,
            mode,
        }
        .scene()
    }

    pub fn page(&self) -> usize {
        self.page
    }
    pub fn expanded(&self) -> bool {
        self.expanded
    }
    pub fn questions(&self) -> &QuestionSet {
        &self.set
    }
    pub fn answers(&self) -> &Answers {
        &self.answers
    }

    fn scene(self) -> impl Scene {
        let content = self.content();
        bsn! {
            Name("QuestionCard") template(move |_| Ok(self.clone()))
            Node {
                width: px(440), min_width: percent(58), max_width: percent(100),
                align_self: AlignSelf::Start, flex_shrink: 0., flex_direction: FlexDirection::Column,
                padding: UiRect::axes(px(15), px(11)), border: UiRect::all(px(1)),
                border_radius: BorderRadius::new(px(14), px(5), px(14), px(5)),
            }
            BackgroundColor({theme::DIALOG.with_alpha(0.88)})
            BorderColor::all({theme::PRIMARY.with_alpha(0.55)}) @surface(Wash::Glaze)
            Children [@{content}]
        }
    }

    fn content(&self) -> impl Scene + use<> {
        let mut rows: Vec<Box<dyn Scene>> = Vec::new();
        if self.mode == Mode::Editing {
            let index = self.page;
            let count = self.set.questions.len();
            let q = &self.set.questions[index];
            let title = if count > 1 {
                format!("想问问你    {} / {}", index + 1, count)
            } else {
                "想问问你".to_owned()
            };
            rows.push(Box::new(bsn! {
                Node { align_items: AlignItems::Center, column_gap: px(10), min_height: px(27) }
                Children [
                    @spark(theme::PRIMARY)--
                    @caption(title, theme::PRIMARY, LineBreak::NoWrap)--
                    @rule()
                ]
            }));
            if self.expanded {
                let answer = self.answers.answers[index].clone().unwrap_or_default();
                let mut options: Vec<Box<dyn Scene>> = Vec::new();
                let kind = if q.multiple && !q.options.is_empty() && !q.prompt.contains("多选") {
                    "（可多选）"
                } else {
                    ""
                };
                options.push(Box::new(line(format!("{}{kind}", q.prompt))));
                for (i, option) in q.options.iter().enumerate() {
                    let selected = answer.selected.contains(&option.label);
                    let text = option_label(option, selected, q.multiple);
                    options.push(Box::new(choice(i, text, selected)));
                }
                let prompt_height = 32.;
                let choice_height = 43.;
                let height = px(prompt_height + choice_height * q.options.len() as f32);
                rows.push(Box::new(bsn! {
                    @WidgetryScrollArea { @children: bsn_list! {
                        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column, flex_shrink: 0., row_gap: px(4)}
                        Children [{options}]
                    }}
                    Node { height, max_height: Val::Vh(24.), min_height: px(0)}
                }));
                let note = answer.note;
                rows.push(Box::new(bsn! {
                    Name("QuestionNote") Note
                    @WidgetryTextField{ @value: {note.clone()}, @multiline: true, @auto_size: {Some(AutoSize{min_rows: 1, max_rows: 3})} }
                    template(|_| Ok(AccessibleLabel::new("补充说明或直接回答")))
                    Node { width: percent(100)}
                }));
                let next = if index + 1 < count {
                    "下一题"
                } else {
                    "提交回答"
                };
                let mut buttons: Vec<Box<dyn Scene>> = vec![Box::new(button("跳过", Action::Skip))];
                if index > 0 {
                    buttons.push(Box::new(button("上一题", Action::Back)));
                }
                buttons.push(Box::new(bsn! {
                    @WidgetryButton{ @children: {Some(Box::new(bsn_list! {@label(next)}) as Box<dyn SceneList>)} }
                    template(|_| Ok(Action::Next)) on(activate)
                }));
                rows.push(Box::new(bsn! {
                    Node { flex_wrap: FlexWrap::Wrap, column_gap: px(8), align_items: AlignItems::Center, justify_content: JustifyContent::End}
                    Children [{buttons}]
                }));
            }
        } else {
            for (index, (q, answer)) in self
                .set
                .questions
                .iter()
                .zip(&self.answers.answers)
                .enumerate()
            {
                if index > 0 {
                    rows.push(Box::new(rule()));
                }
                rows.push(Box::new(line(q.prompt.clone())));
                let (summary, ink) = match answer {
                    Some(a) => (
                        [a.selected.join("、"), a.note.clone()]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join("  ·  "),
                        theme::FOCUS,
                    ),
                    None if self.mode == Mode::Interrupted => ("已中断".into(), theme::PRIMARY),
                    None => ("已跳过".into(), theme::MUTED),
                };
                if answer.is_some() {
                    rows.push(Box::new(bsn! {
                        Node { width: percent(100), flex_direction: FlexDirection::Column,
                            padding: UiRect::new(px(22), px(4), px(2), px(2)) }
                        Children [
                            @spark(ink) Node { position_type: PositionType::Absolute, top: px(9), left: px(4) }--
                            @caption(summary, ink, LineBreak::WordOrCharacter)
                            Node { width: percent(100), min_width: px(0), overflow: Overflow::clip() }
                        ]
                    }));
                } else {
                    rows.push(Box::new(bsn! {
                        Node { align_self: AlignSelf::Start, align_items: AlignItems::Center,
                            column_gap: px(8), padding: UiRect::axes(px(10), px(4)), border_radius: BorderRadius::all(px(8)) }
                        BackgroundColor({ink.with_alpha(0.10)})
                        Children [@spark(ink)-- @caption(summary, ink, LineBreak::NoWrap)]
                    }));
                }
                if self.expanded {
                    for o in &q.options {
                        rows.push(Box::new(line(option_label(
                            o,
                            answer
                                .as_ref()
                                .is_some_and(|a| a.selected.contains(&o.label)),
                            q.multiple,
                        ))));
                    }
                }
            }
        }
        let show_switch =
            self.mode == Mode::Editing || self.set.questions.iter().any(|q| !q.options.is_empty());
        let hint = match (self.mode, self.expanded) {
            (Mode::Editing, true) => "收起提问",
            (Mode::Editing, false) => "展开提问",
            (_, true) => "收起选项",
            (_, false) => "查看全部选项",
        };
        let expanded = self.expanded;
        let inset = if show_switch { px(40) } else { px(0) };
        bsn! {
            Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
                padding: UiRect::right(inset), row_gap: px(7) }
            Children [
                {rows}--
                @{show_switch.then(||bsn! {
                    @crate::cord::scene(expanded,hint) template(|_|Ok(Action::Toggle)) on(activate)
                })}
            ]
        }
    }
}

fn rule() -> impl Scene {
    bsn! {
        Pickable::IGNORE Node { height: px(1), flex_grow: 1. }
        BackgroundColor({theme::PRIMARY.with_alpha(0.32)})
    }
}

fn spark(ink: Color) -> impl Scene {
    bsn! {
        Pickable::IGNORE Node { width: px(8), height: px(8), flex_shrink: 0., border_radius: BorderRadius::all(px(2)) }
        UiTransform { rotation: Rot2::degrees(45.) }
        BackgroundColor(ink)
    }
}

fn caption(text: String, ink: Color, linebreak: LineBreak) -> impl Scene {
    let colors = WidgetryTextColorOverrides {
        normal: WidgetryTextStateColorOverrides {
            foreground: Some(ink),
        },
        ..default()
    };
    bsn! {
        Pickable::IGNORE Text({text.clone()}) @WidgetryText { @colors: colors }
        TextFont { font_size: FontSize::Px(18.) }
        TextLayout { linebreak }
    }
}

fn option_label(option: &Choice, selected: bool, multiple: bool) -> String {
    let mark = match (selected, multiple) {
        (true, true) => "■",
        (false, true) => "□",
        (true, false) => "●",
        (false, false) => "○",
    };
    let tag = if option.recommended {
        "  ·  推荐"
    } else {
        ""
    };
    let mut text = format!("{mark}  {}{tag}", option.label);
    if !option.description.is_empty() {
        text.push_str("    ");
        text.push_str(&option.description);
    }
    text
}

fn choice_background(selected: bool) -> Color {
    if selected {
        theme::SELECTED
    } else {
        Color::NONE
    }
}

fn choice(index: usize, text: String, selected: bool) -> impl Scene {
    let background = choice_background(selected);
    bsn! {
        Name("QuestionOption") @WidgetryButtonHeadless
        Node {
            width: percent(100), min_width: px(0), flex_shrink: 0.,
            flex_direction: FlexDirection::Column, border_radius: BorderRadius::all(px(5)),
        }
        BackgroundColor(Color::NONE)
        template(move |_| Ok(Action::Choose(index))) on(activate)
        on(|event: On<PointerOver>, mut colors: Query<&mut BackgroundColor>|{
            if let Ok(mut color)=colors.get_mut(event.entity){color.0=theme::HOVER;}
        })
        on(|event: On<PointerOut>, mut colors: Query<&mut BackgroundColor>|{
            if let Ok(mut color)=colors.get_mut(event.entity){color.0=Color::NONE;}
        })
        Children [
            @line(text) template(move |_| Ok(OptionText(index)))
            Node { padding: UiRect::axes(px(10), px(7)), border_radius: BorderRadius::all(px(5)) }
            BackgroundColor(background)
        ]
    }
}

fn line(text: String) -> impl Scene {
    bsn! {
        Text({text.clone()}) WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
        Node { min_width: px(0), width: percent(100) } Pickable::IGNORE
    }
}

fn button(text: &str, action: Action) -> impl Scene + use<> {
    bsn! {
        @flat_button(JustifyContent::Center, bsn_list! {@label(text)})
        Node { width: Val::Auto, align_self: AlignSelf::Start}
        template(move |_| Ok(action)) on(activate)
    }
}

fn activate(
    event: On<Activate>,
    buttons: Query<&Action>,
    parents: Query<&ChildOf>,
    cards: Query<(), With<QuestionCard>>,
    mut commands: Commands,
) {
    let action = *buttons
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Question action missing: {error}"));
    let owner = parents
        .iter_ancestors(event.entity)
        .find(|id| cards.contains(*id))
        .unwrap_or_else(|| panic!("Question card missing"));
    commands.queue(move |world: &mut World| {
        apply(world, owner, action);
    });
}

pub fn apply(world: &mut World, entity: Entity, action: Action) -> bool {
    let field = world
        .query::<&Children>()
        .query(world)
        .iter_descendants(entity)
        .find(|id| world.get::<Note>(*id).is_some());
    let note = field.map(|id| {
        WidgetryTextFieldHeadless::text(world, id)
            .unwrap_or_else(|error| panic!("Question editor missing: {error}"))
            .to_string()
    });
    let Some(mut card) = world.get_mut::<QuestionCard>(entity) else {
        return false;
    };
    let i = card.page;
    let mut answer = card.answers.answers[i].clone().unwrap_or_default();
    if let Some(note) = note {
        answer.note = note;
        card.answers.answers[i] = (answer != Answer::default()).then(|| answer.clone());
    }
    if matches!(action, Action::Toggle) {
        card.expanded = !card.expanded;
    } else if card.mode != Mode::Editing || !card.expanded {
        return false;
    } else {
        match action {
            Action::Choose(index) => {
                let q = &card.set.questions[i];
                let Some(option) = q.options.get(index) else {
                    return false;
                };
                if answer.selected.contains(&option.label) {
                    answer.selected.retain(|s| s != &option.label);
                } else {
                    if !q.multiple {
                        answer.selected.clear();
                    }
                    answer.selected.push(option.label.clone());
                }
                let labels: Vec<_> = q
                    .options
                    .iter()
                    .map(|o| {
                        let selected = answer.selected.contains(&o.label);
                        (
                            option_label(o, selected, q.multiple),
                            choice_background(selected),
                        )
                    })
                    .collect();
                card.answers.answers[i] = Some(answer);
                let descendants: Vec<_> = world
                    .query::<&Children>()
                    .query(world)
                    .iter_descendants(entity)
                    .collect();
                let mut rows = world.query::<(&OptionText, &mut Text, &mut BackgroundColor)>();
                for id in descendants {
                    if let Ok((index, mut text, mut background)) = rows.get_mut(world, id) {
                        let (label, color) = &labels[index.0];
                        text.0.clone_from(label);
                        background.0 = *color;
                    }
                }
                return true;
            }
            Action::Back if i > 0 => card.page -= 1,
            Action::Next | Action::Skip => {
                if matches!(action, Action::Skip) {
                    card.answers.answers[i] = None;
                } else if answer.selected.is_empty() && answer.note.trim().is_empty() {
                    return false;
                }
                if i + 1 == card.set.questions.len() {
                    let answers = card.answers.clone();
                    world.trigger(Submitted { entity, answers });
                    return true;
                }
                card.page += 1;
            }
            _ => return false,
        }
    }
    let content = card.content();
    world.entity_mut(entity).despawn_children();
    let child = spawn_scene(world, content)
        .unwrap_or_else(|error| panic!("Cannot render question: {error}"));
    world.entity_mut(child).insert(ChildOf(entity));
    true
}
