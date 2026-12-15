use super::{Worker, check_interruption, optional_interface, provider_error};
use crate::{DesktopError, DesktopResult};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::{
    Win32::UI::Accessibility::{
        IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextRange,
        IUIAutomationValuePattern, SupportedTextSelection_None, UIA_TextPatternId,
        UIA_ValuePatternId,
    },
    core::{BSTR, Interface},
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValueAction {
    Get,
    Set { value: String },
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TextAction {
    Document {
        #[serde(default = "default_limit")]
        max_chars: i32,
    },
    Find {
        text: String,
        #[serde(default)]
        backward: bool,
        #[serde(default)]
        ignore_case: bool,
        #[serde(default = "default_limit")]
        max_chars: i32,
    },
    Move {
        range: Uuid,
        unit: Unit,
        count: i32,
        endpoint: Option<Endpoint>,
        #[serde(default = "default_limit")]
        max_chars: i32,
    },
    Expand {
        range: Uuid,
        unit: Unit,
        #[serde(default = "default_limit")]
        max_chars: i32,
    },
    Read {
        range: Uuid,
        #[serde(default = "default_limit")]
        max_chars: i32,
    },
    Select {
        range: Uuid,
    },
    Selection {
        #[serde(default = "default_limit")]
        max_chars: i32,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum ValueData {
    Current { value: String, read_only: bool },
    Set { accepted: bool },
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum TextData {
    Range {
        #[serde(rename = "ref")]
        id: Uuid,
        text: String,
    },
    Read {
        text: String,
    },
    Select {
        accepted: bool,
    },
    Selection {
        ranges: Vec<String>,
    },
}

pub(super) struct BoundRange {
    owner: Uuid,
    element: IUIAutomationElement,
    range: IUIAutomationTextRange,
}

impl Worker {
    #[allow(unsafe_code)]
    pub(in crate::uia) fn value(
        &mut self,
        reference: Uuid,
        action: ValueAction,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<ValueData> {
        let binding = self.resolve(reference, interrupted)?;
        let pattern: IUIAutomationValuePattern = binding.pattern(UIA_ValuePatternId, "Value")?;
        let read_only = unsafe { pattern.CurrentIsReadOnly() }
            .map_err(provider_error)?
            .as_bool();
        check_interruption(interrupted)?;
        match action {
            ValueAction::Get => Ok(ValueData::Current {
                value: unsafe { pattern.CurrentValue() }
                    .map_err(provider_error)?
                    .to_string(),
                read_only,
            }),
            ValueAction::Set { value } => {
                if read_only {
                    return Err(DesktopError::new(
                        "uia_read_only",
                        "The control exposes a read-only Value.",
                    ));
                }
                unsafe { pattern.SetValue(&BSTR::from(value)) }.map_err(provider_error)?;
                Ok(ValueData::Set { accepted: true })
            }
        }
    }

    #[allow(unsafe_code)]
    pub(in crate::uia) fn text(
        &mut self,
        reference: Uuid,
        action: TextAction,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<TextData> {
        let binding = self.resolve(reference, interrupted)?;
        let pattern: IUIAutomationTextPattern = binding.pattern(UIA_TextPatternId, "Text")?;
        check_interruption(interrupted)?;
        match action {
            TextAction::Document { max_chars } => {
                let range = unsafe { pattern.DocumentRange() }.map_err(provider_error)?;
                self.remember_range(reference, binding.element, range, max_chars)
            }
            TextAction::Find {
                text,
                backward,
                ignore_case,
                max_chars,
            } => {
                if text.is_empty() {
                    return Err(DesktopError::new(
                        "invalid_uia_query",
                        "Text to find must be nonempty.",
                    ));
                }
                let document = unsafe { pattern.DocumentRange() }.map_err(provider_error)?;
                check_interruption(interrupted)?;
                let range = optional_interface(unsafe {
                    document.FindText(&BSTR::from(text), backward, ignore_case)
                })
                .map_err(provider_error)?
                .ok_or_else(|| {
                    DesktopError::new(
                        "uia_not_found",
                        "No matching text was found in the document.",
                    )
                })?;
                self.remember_range(reference, binding.element, range, max_chars)
            }
            TextAction::Move {
                range,
                unit,
                count,
                endpoint,
                max_chars,
            } => {
                use windows::Win32::UI::Accessibility as a;
                let copy = unsafe { self.text_range(reference, &binding.element, range)?.Clone() }
                    .map_err(provider_error)?;
                unsafe {
                    match endpoint {
                        None => copy.Move(unit.into(), count),
                        Some(side) => copy.MoveEndpointByUnit(
                            match side {
                                Endpoint::Start => a::TextPatternRangeEndpoint_Start,
                                Endpoint::End => a::TextPatternRangeEndpoint_End,
                            },
                            unit.into(),
                            count,
                        ),
                    }
                }
                .map_err(provider_error)?;
                self.remember_range(reference, binding.element, copy, max_chars)
            }
            TextAction::Expand {
                range,
                unit,
                max_chars,
            } => {
                let copy = unsafe { self.text_range(reference, &binding.element, range)?.Clone() }
                    .map_err(provider_error)?;
                unsafe { copy.ExpandToEnclosingUnit(unit.into()) }.map_err(provider_error)?;
                self.remember_range(reference, binding.element, copy, max_chars)
            }
            TextAction::Read { range, max_chars } => {
                let text = range_text(
                    self.text_range(reference, &binding.element, range)?,
                    max_chars,
                )?;
                Ok(TextData::Read { text })
            }
            TextAction::Select { range } => {
                let range = self.text_range(reference, &binding.element, range)?;
                check_selection(&pattern)?;
                check_interruption(interrupted)?;
                unsafe { range.Select() }.map_err(provider_error)?;
                Ok(TextData::Select { accepted: true })
            }
            TextAction::Selection { max_chars } => {
                check_selection(&pattern)?;
                let mut ranges = Vec::new();
                if let Some(selection) =
                    optional_interface(unsafe { pattern.GetSelection() }).map_err(provider_error)?
                {
                    for index in 0..unsafe { selection.Length() }.map_err(provider_error)? {
                        check_interruption(interrupted)?;
                        let range =
                            unsafe { selection.GetElement(index) }.map_err(provider_error)?;
                        ranges.push(range_text(&range, max_chars)?);
                    }
                }
                Ok(TextData::Selection { ranges })
            }
        }
    }

    fn remember_range(
        &mut self,
        owner: Uuid,
        element: IUIAutomationElement,
        range: IUIAutomationTextRange,
        max_chars: i32,
    ) -> DesktopResult<TextData> {
        let text = range_text(&range, max_chars)?;
        let id = Uuid::new_v4();
        self.ranges.insert(
            id,
            BoundRange {
                owner,
                element,
                range,
            },
        );
        Ok(TextData::Range { id, text })
    }

    fn text_range(
        &self,
        owner: Uuid,
        element: &IUIAutomationElement,
        range: Uuid,
    ) -> DesktopResult<&IUIAutomationTextRange> {
        let bound = self
            .ranges
            .get(&range)
            .filter(|bound| bound.owner == owner && bound.element.as_raw() == element.as_raw())
            .ok_or_else(|| {
                DesktopError::new(
                    "uia_reference_unavailable",
                    "The text range is unavailable for the current control.",
                )
            })?;
        Ok(&bound.range)
    }
}

#[allow(unsafe_code)]
fn check_selection(pattern: &IUIAutomationTextPattern) -> DesktopResult<()> {
    if unsafe { pattern.SupportedTextSelection() }.map_err(provider_error)?
        == SupportedTextSelection_None
    {
        Err(DesktopError::new(
            "uia_pattern_unsupported",
            "The control does not support text selection.",
        ))
    } else {
        Ok(())
    }
}

#[allow(unsafe_code)]
fn range_text(range: &IUIAutomationTextRange, max_chars: i32) -> DesktopResult<String> {
    if max_chars < -1 {
        return Err(DesktopError::new(
            "invalid_uia_query",
            "max_chars must be nonnegative or -1.",
        ));
    }
    unsafe { range.GetText(max_chars) }
        .map(|text| text.to_string())
        .map_err(provider_error)
}

fn default_limit() -> i32 {
    4096
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Endpoint {
    Start,
    End,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Character,
    Word,
    Line,
    Paragraph,
    Page,
    Document,
}

impl From<Unit> for windows::Win32::UI::Accessibility::TextUnit {
    fn from(unit: Unit) -> Self {
        use windows::Win32::UI::Accessibility as a;
        match unit {
            Unit::Character => a::TextUnit_Character,
            Unit::Word => a::TextUnit_Word,
            Unit::Line => a::TextUnit_Line,
            Unit::Paragraph => a::TextUnit_Paragraph,
            Unit::Page => a::TextUnit_Page,
            Unit::Document => a::TextUnit_Document,
        }
    }
}
