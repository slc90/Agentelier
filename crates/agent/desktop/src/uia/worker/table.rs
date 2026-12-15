use super::{Worker, check_interruption, optional_interface, provider_error, read_node};
use crate::uia::Node;
use crate::{DesktopError, DesktopResult};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::Win32::UI::Accessibility::{
    IUIAutomationGridPattern, IUIAutomationTablePattern, UIA_GridPatternId, UIA_TablePatternId,
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TableAction {
    Size,
    Cell { row: i32, column: i32 },
    RowHeaders,
    ColumnHeaders,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum TableData {
    Size {
        rows: i32,
        columns: i32,
    },
    Cell {
        row: i32,
        column: i32,
        cell: Box<Node>,
    },
    Headers {
        headers: Vec<Node>,
    },
}

impl Worker {
    #[allow(unsafe_code)]
    pub(in crate::uia) fn table(
        &mut self,
        reference: Uuid,
        action: TableAction,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<TableData> {
        let target = self.resolve(reference, interrupted)?;
        check_interruption(interrupted)?;
        match action {
            TableAction::Size | TableAction::Cell { .. } => {
                let pattern: IUIAutomationGridPattern =
                    target.pattern(UIA_GridPatternId, "Grid")?;
                let rows = unsafe { pattern.CurrentRowCount() }.map_err(provider_error)?;
                let columns = unsafe { pattern.CurrentColumnCount() }.map_err(provider_error)?;
                if let TableAction::Cell { row, column } = action {
                    if !(0..rows).contains(&row) || !(0..columns).contains(&column) {
                        return Err(DesktopError::new(
                            "uia_index_out_of_bounds",
                            format!(
                                "Cell ({row}, {column}) is outside the {rows}-row, {columns}-column grid."
                            ),
                        ));
                    }
                    check_interruption(interrupted)?;
                    let element = optional_interface(unsafe { pattern.GetItem(row, column) })
                        .map_err(provider_error)?
                        .ok_or_else(|| {
                            DesktopError::new(
                                "uia_not_found",
                                "The grid returned no cell at that position.",
                            )
                        })?;
                    let id = self.register(element.clone(), target.window);
                    let cell = read_node(&element, id, None, 0)?;
                    Ok(TableData::Cell {
                        row,
                        column,
                        cell: Box::new(cell),
                    })
                } else {
                    Ok(TableData::Size { rows, columns })
                }
            }
            TableAction::RowHeaders | TableAction::ColumnHeaders => {
                let pattern: IUIAutomationTablePattern =
                    target.pattern(UIA_TablePatternId, "Table")?;
                let array = optional_interface(unsafe {
                    if matches!(action, TableAction::RowHeaders) {
                        pattern.GetCurrentRowHeaders()
                    } else {
                        pattern.GetCurrentColumnHeaders()
                    }
                })
                .map_err(provider_error)?;
                let headers = match array {
                    Some(array) => self.read_elements(&array, target.window, interrupted)?,
                    None => Vec::new(),
                };
                Ok(TableData::Headers { headers })
            }
        }
    }
}
