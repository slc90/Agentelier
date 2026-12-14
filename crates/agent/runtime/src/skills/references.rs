use super::{
    SkillCatalog, SkillDiagnostic, SkillLookupError, builtin_instructions, is_skill_name_character,
};
use agentelier_agent_references::ReferenceText;
use agentelier_agent_turns::SelectedSkill;
use pulldown_cmark::{Event, Options, Parser, TagEnd};
use std::{collections::HashSet, fmt, io, ops::Range};

#[derive(Debug)]
pub struct SkillReferenceError {
    pub name: String,
    pub reason: String,
}

impl fmt::Display for SkillReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Skill `${}` 无法使用。{}。", self.name, self.reason)
    }
}

impl std::error::Error for SkillReferenceError {}

pub(crate) fn resolve(
    message: ReferenceText<'_>,
    catalog: impl FnOnce() -> io::Result<SkillCatalog>,
) -> Result<Vec<SelectedSkill>, SkillReferenceError> {
    let text = message.text();
    let mut math = math_ranges(&message.math_source()).into_iter().peekable();
    let mut seen = HashSet::new();
    let names: Vec<_> = text
        .match_indices('$')
        .filter(|&(offset, _)| {
            while math.next_if(|range| range.end <= offset).is_some() {}
            !escaped(text, offset) && !math.peek().is_some_and(|range| range.contains(&offset))
        })
        .filter_map(|(offset, _)| name_prefix(message.suffix_after(offset)?))
        .filter(|name| seen.insert(*name))
        .collect();
    let catalog =
        if let Some(first_local) = names.iter().find(|name| !SkillCatalog::is_builtin(name)) {
            Some(catalog().map_err(|error| reference_error(first_local, error.to_string()))?)
        } else {
            None
        };
    names
        .into_iter()
        .map(|name| {
            if let Some(instructions) = builtin_instructions(name) {
                Ok(SelectedSkill {
                    name: name.to_owned(),
                    instructions: instructions.to_owned(),
                    source: None,
                })
            } else {
                let catalog = catalog
                    .as_ref()
                    .unwrap_or_else(|| panic!("Local Skill {name} has no catalog"));
                load(catalog, name)
            }
        })
        .collect()
}

fn load(catalog: &SkillCatalog, name: &str) -> Result<SelectedSkill, SkillReferenceError> {
    let skill = catalog
        .resolve(name)
        .map_err(|error| reference_error(name, lookup_reason(catalog, name, error)))?;
    let source = skill.instructions_path();
    let instructions = skill.read_instructions().map_err(|error| {
        reference_error(name, format!("无法读取 {}：{error}", source.display()))
    })?;
    Ok(SelectedSkill {
        name: name.to_owned(),
        instructions,
        source: Some(source),
    })
}

pub(super) fn lookup_reason(
    catalog: &SkillCatalog,
    name: &str,
    error: SkillLookupError<'_>,
) -> String {
    match error {
        SkillLookupError::NotFound => catalog
            .entries()
            .iter()
            .find(|entry| {
                entry.name.is_none() && entry.directory.file_name() == Some(name.as_ref())
            })
            .and_then(|entry| {
                entry.diagnostics.iter().find(|issue| {
                    matches!(
                        issue,
                        SkillDiagnostic::MissingInstructions
                            | SkillDiagnostic::UnreadableInstructions(_)
                    )
                })
            })
            .map_or_else(|| "找不到这个名称".to_owned(), ToString::to_string),
        SkillLookupError::Conflict => "多个本地 Skill 声明了相同名称".to_owned(),
        SkillLookupError::ReservedName => "该名称由应用保留".to_owned(),
        SkillLookupError::Invalid(diagnostics) => diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("；"),
    }
}

fn reference_error(name: &str, reason: String) -> SkillReferenceError {
    SkillReferenceError {
        name: name.to_owned(),
        reason,
    }
}

fn name_prefix(text: &str) -> Option<&str> {
    let end = text
        .find(|ch| !is_skill_name_character(ch))
        .unwrap_or(text.len());
    (end != 0).then_some(&text[..end])
}

fn math_ranges(text: &str) -> Vec<Range<usize>> {
    let mut math = Vec::new();
    let mut bracket = None;
    for (event, range) in Parser::new_ext(text, Options::ENABLE_MATH).into_offset_iter() {
        match event {
            Event::InlineMath(_) | Event::DisplayMath(_) => math.push(range),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item)
            | Event::Code(_)
            | Event::InlineHtml(_)
            | Event::Rule => bracket = None,
            Event::Text(_) => {
                let Some(slash) = range.start.checked_sub(1) else {
                    continue;
                };
                let bytes = text.as_bytes();
                if bytes[slash] != b'\\' || escaped(text, slash) {
                    continue;
                }
                match bytes[range.start] {
                    b'[' => bracket = Some((slash, b']')),
                    b'(' => bracket = Some((slash, b')')),
                    close
                        if let Some((open, expected)) = bracket
                            && close == expected =>
                    {
                        math.push(open..range.start + 1);
                        bracket = None;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    math.sort_unstable_by_key(|range| range.start);
    math
}

fn escaped(text: &str, offset: usize) -> bool {
    text.as_bytes()[..offset]
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count()
        % 2
        != 0
}
