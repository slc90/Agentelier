use super::{
    Binding, Cursor, Direction, Locator, LocatorQuery, Visit, Worker, check_interruption, neighbor,
    provider_error, read_node,
};
use crate::uia::{ControlType, FindQuery, Node, View};
use crate::{DesktopError, DesktopResult, WindowIdentity};
use uuid::Uuid;
use windows::{Win32::UI::Accessibility::IUIAutomationElement, core::Error};

impl Worker {
    pub(in crate::uia) fn find(
        &mut self,
        scope: Uuid,
        query: FindQuery,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Node> {
        if query.name.is_none()
            && query.name_contains.is_none()
            && query.automation_id.is_none()
            && query.class_name.is_none()
            && query.control_type.is_none()
        {
            return Err(DesktopError::new(
                "invalid_uia_query",
                "Supply at least one control property.",
            ));
        }
        let root = self.resolve(scope, interrupted)?;
        let mut binding = self
            .locate(&root, &query, root.window, interrupted)?
            .ok_or_else(|| {
                DesktopError::new("uia_not_found", "No control matches in this scope.")
            })?;
        let id = Uuid::new_v4();
        let node = read_node(&binding.element, id, None, 0)?;
        binding.locator = Some(Locator {
            scope,
            query: LocatorQuery::Tree(query),
        });
        self.elements.insert(id, binding);
        Ok(node)
    }

    pub(super) fn locate(
        &self,
        root: &Binding,
        query: &FindQuery,
        window: Option<WindowIdentity>,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Option<Binding>> {
        let mut cursor = Cursor {
            root: Uuid::nil(),
            view: query.view,
            depth: u32::MAX,
            window: root.window,
            walker: self.walker(query.view)?,
            stack: vec![Visit {
                element: root.element.clone(),
                reference: None,
            }],
        };
        let mut matched = None;
        while let Some(visit) = cursor.stack.last() {
            check_interruption(interrupted)?;
            if matches(&visit.element, query).map_err(provider_error)? {
                let owner = match root.window {
                    Some(window) => Some(window),
                    None => self.owning_window(&visit.element, interrupted)?,
                };
                if window.is_none() || window == owner {
                    if matched.is_some() {
                        return Err(DesktopError::new(
                            "uia_ambiguous",
                            "Multiple controls match in the original scope.",
                        ));
                    }
                    matched = Some(Binding {
                        element: visit.element.clone(),
                        window: owner,
                        locator: None,
                    });
                }
            }
            cursor.advance()?;
        }
        Ok(matched)
    }

    #[allow(unsafe_code)]
    pub(super) fn owning_window(
        &self,
        element: &IUIAutomationElement,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Option<WindowIdentity>> {
        let walker = self.walker(View::Raw)?;
        let mut candidate = Some(element.clone());
        while let Some(element) = candidate {
            check_interruption(interrupted)?;
            let hwnd = unsafe { element.CurrentNativeWindowHandle() }.map_err(provider_error)?;
            if let Some(window) = WindowIdentity::top_level(hwnd) {
                return Ok(Some(window));
            }
            candidate = neighbor(&walker, &element, Direction::Parent)?;
        }
        Ok(None)
    }
}

#[allow(unsafe_code)]
pub(super) fn matches(element: &IUIAutomationElement, query: &FindQuery) -> Result<bool, Error> {
    unsafe {
        if let Some(name) = &query.name
            && element.CurrentName()? != *name
        {
            return Ok(false);
        }
        if let Some(part) = &query.name_contains
            && !element
                .CurrentName()?
                .to_string()
                .to_lowercase()
                .contains(&part.to_lowercase())
        {
            return Ok(false);
        }
        if let Some(id) = &query.automation_id
            && element.CurrentAutomationId()? != *id
        {
            return Ok(false);
        }
        if let Some(class) = &query.class_name
            && element.CurrentClassName()? != *class
        {
            return Ok(false);
        }
        match &query.control_type {
            None => Ok(true),
            Some(ControlType::Id(id)) => Ok(element.CurrentControlType()?.0 == *id),
            Some(ControlType::Name(name)) => {
                let id = element.CurrentControlType()?.0;
                Ok(control_type_name(id) == Some(name.as_str())
                    || element.CurrentLocalizedControlType()? == *name)
            }
        }
    }
}

pub(super) fn control_type_name(id: i32) -> Option<&'static str> {
    // The UI Automation SDK assigns consecutive IDs starting with Button at 50000.
    const NAMES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    let index = usize::try_from(id.checked_sub(50_000)?).ok()?;
    NAMES.get(index).copied()
}
