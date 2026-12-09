use super::{SliderAppearance, SliderDefinition, SliderTick, SliderVersion, invalid_input};
use crate::{Session, SessionStore, SliderInput, SliderScript, sessions::Entry};
use serde::Deserialize;
use std::{fs, io};
use uuid::Uuid;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliderInputUpdate {
    pub label: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub initial: Option<f64>,
}

impl SliderInputUpdate {
    fn apply(self, previous: SliderInput) -> SliderInput {
        SliderInput {
            label: self.label.unwrap_or(previous.label),
            min: self.min.unwrap_or(previous.min),
            max: self.max.unwrap_or(previous.max),
            step: self.step.unwrap_or(previous.step),
            initial: self.initial.unwrap_or(previous.initial),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliderAppearanceUpdate {
    pub track_height: Option<f32>,
    pub fill_color: Option<String>,
    pub remaining_color: Option<String>,
    pub thumb_size: Option<f32>,
    pub thumb_color: Option<String>,
    pub thumb_border_color: Option<String>,
    pub ticks: Option<Vec<SliderTick>>,
}

impl SliderAppearanceUpdate {
    fn apply(self, previous: SliderAppearance) -> SliderAppearance {
        SliderAppearance {
            track_height: self.track_height.unwrap_or(previous.track_height),
            fill_color: self.fill_color.unwrap_or(previous.fill_color),
            remaining_color: self.remaining_color.unwrap_or(previous.remaining_color),
            thumb_size: self.thumb_size.unwrap_or(previous.thumb_size),
            thumb_color: self.thumb_color.unwrap_or(previous.thumb_color),
            thumb_border_color: self
                .thumb_border_color
                .unwrap_or(previous.thumb_border_color),
            ticks: self.ticks.unwrap_or(previous.ticks),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliderUpdate {
    #[serde(default)]
    pub input: SliderInputUpdate,
    #[serde(default)]
    pub appearance: SliderAppearanceUpdate,
    pub script: Option<String>,
    pub replacement_value: Option<f64>,
}

pub struct SliderRevision {
    pub session: Session,
    pub version: u32,
    pub value: f64,
    pub result: String,
}

impl SessionStore {
    pub fn revise_slider(
        &self,
        target: SliderVersion,
        update: SliderUpdate,
        mounted_value: Option<(u32, f64)>,
    ) -> io::Result<SliderRevision> {
        let _guard = self.lock();
        let mut session = self.load_unlocked(target.session)?;
        let previous = session
            .slider(target.artifact)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "所属会话没有该滑块产物"))?;
        if previous.version != target.version {
            return Err(invalid_input(format!(
                "滑块定义已变更，预期版本 {}，当前为 {}",
                target.version, previous.version
            )));
        }
        let definition = previous.definition()?;
        let current = mounted_value
            .filter(|(version, _)| *version == previous.version)
            .map(|(_, value)| value)
            .or(previous.saved_value)
            .unwrap_or(definition.input.initial);
        let definition = SliderDefinition {
            input: update.input.apply(definition.input),
            appearance: update.appearance.apply(definition.appearance),
        };
        definition.validate()?;
        let value = if definition.input.contains(current) {
            current
        } else {
            let value = update.replacement_value.ok_or_else(|| {
                invalid_input(format!(
                    "当前值 {current} 不符合新定义，请提供 replacement_value"
                ))
            })?;
            if !definition.input.contains(value) {
                return Err(invalid_input(
                    "replacement_value 必须是新定义范围内可按步长选取的值",
                ));
            }
            value
        };
        let (source, replace_script) = if let Some(source) = update.script {
            let same = fs::read_to_string(self.slider_script_path(previous))
                .is_ok_and(|saved| saved == source);
            (source, !same)
        } else {
            (self.read_slider_script(previous)?, false)
        };
        let script =
            SliderScript::compile(definition.input.clone(), &source).map_err(invalid_input)?;
        let initial = script
            .initial()
            .map_err(|error| invalid_input(format!("初值计算失败：{error}")))?;
        let result = if value == definition.input.initial {
            initial
        } else {
            script
                .evaluate(value)
                .map_err(|error| invalid_input(format!("当前值 {value} 计算失败：{error}")))?
        };
        let mut artifact = previous.clone();
        let version = artifact
            .version
            .checked_add(1)
            .ok_or_else(|| invalid_input("滑块定义版本已达上限"))?;
        artifact.version = version;
        artifact.saved_value = Some(value);
        artifact.definition = serde_json::to_value(definition)?;
        if replace_script {
            artifact.script = Uuid::new_v4();
            self.save_slider_script(&artifact, &source)?;
        }
        self.commit_entry(&mut session, Entry::SliderRevised { artifact })
            .map_err(|error| {
                io::Error::new(error.kind(), format!("无法保存滑块新定义：{error}"))
            })?;
        Ok(SliderRevision {
            session,
            version,
            value,
            result,
        })
    }
}
