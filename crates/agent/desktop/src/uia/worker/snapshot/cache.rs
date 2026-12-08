use super::SnapshotNode;
use crate::uia::{
    Node,
    worker::{NODE_PATTERNS, control_type_name, events::runtime_id, provider_error},
};
use crate::{Bounds, DesktopResult};
use uuid::Uuid;
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationValuePattern,
    TreeScope_Element, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
    UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId, UIA_LocalizedControlTypePropertyId,
    UIA_NamePropertyId, UIA_PROPERTY_ID, UIA_ProcessIdPropertyId, UIA_ValuePatternId,
    UIA_ValueValuePropertyId,
};

const ATTRIBUTES: [UIA_PROPERTY_ID; 11] = [
    UIA_NamePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_LocalizedControlTypePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_ValueValuePropertyId,
];

pub(super) fn attributes() -> impl Iterator<Item = UIA_PROPERTY_ID> {
    ATTRIBUTES
        .into_iter()
        .chain(NODE_PATTERNS.into_iter().map(|(_, _, property)| property))
}

#[allow(unsafe_code)]
pub(super) fn request(client: &IUIAutomation) -> DesktopResult<IUIAutomationCacheRequest> {
    let request = unsafe { client.CreateCacheRequest() }.map_err(provider_error)?;
    unsafe { request.SetTreeScope(TreeScope_Element) }.map_err(provider_error)?;
    unsafe { request.AddPattern(UIA_ValuePatternId) }.map_err(provider_error)?;
    for property in attributes() {
        unsafe { request.AddProperty(property) }.map_err(provider_error)?;
    }
    Ok(request)
}

#[allow(unsafe_code)]
pub(super) fn node(
    element: &IUIAutomationElement,
    request: &IUIAutomationCacheRequest,
    id: Uuid,
    parent: Option<Uuid>,
    depth: usize,
) -> DesktopResult<SnapshotNode> {
    let cached = unsafe { element.BuildUpdatedCache(request) }.map_err(provider_error)?;
    let fields = || unsafe {
        let rect = cached.CachedBoundingRectangle()?;
        let control_type_id = cached.CachedControlType()?.0;
        let patterns = NODE_PATTERNS
            .into_iter()
            .filter_map(|(name, _, property)| {
                let value = cached.GetCachedPropertyValue(property).ok()?;
                bool::try_from(&value).ok()?.then_some(name)
            })
            .collect::<Vec<_>>();
        let value = if patterns.contains(&"Value") {
            cached
                .GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()
                .and_then(|pattern| pattern.CachedValue().ok())
                .map(|value| value.to_string())
        } else {
            None
        };
        Ok(SnapshotNode {
            node: Node {
                id,
                parent,
                depth,
                name: cached.CachedName()?.to_string(),
                automation_id: cached.CachedAutomationId()?.to_string(),
                class_name: cached.CachedClassName()?.to_string(),
                control_type: cached.CachedLocalizedControlType()?.to_string(),
                control_type_id,
                control_type_name: control_type_name(control_type_id),
                process_id: cached.CachedProcessId()?,
                enabled: cached.CachedIsEnabled()?.as_bool(),
                offscreen: cached.CachedIsOffscreen()?.as_bool(),
                focused: cached.CachedHasKeyboardFocus()?.as_bool(),
                bounds: Bounds {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                },
                patterns,
            },
            runtime_id: runtime_id(element),
            value,
        })
    };
    fields().map_err(provider_error)
}
